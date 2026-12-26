"""Draft candidate judgments for every unjudged pooled pair, resumably.

Responses are appended to ``responses.jsonl`` in the output directory as they
arrive, keyed by brief hash, drafter identity, model, pair, and document text
hash, so an interrupted run resumes where it stopped and a changed brief or
document never reuses a stale answer. ``emit`` rebuilds the sorted draft files
from that cache; it never calls the model.
"""

from __future__ import annotations

import hashlib
import json
import re
import sys
import threading
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from pathlib import Path

from .client import ChatClient, ClientError
from .judge import Brief, Document, JudgmentError, parse_judgment, qrel_rows, user_message
from .pool import Pool

_LLM_ID = re.compile(r"^llm:[^@\s]+@\S+$")
RESPONSES = "responses.jsonl"


class DraftError(RuntimeError):
    pass


def check_drafted_by(drafted_by: str, model_alias: str) -> None:
    """ADR-0028 decision 2: a pinned identity, never a moving alias."""

    if not _LLM_ID.match(drafted_by):
        raise DraftError("--drafted-by must be llm:<model-id>@<revision>")
    revision = drafted_by.rsplit("@", 1)[1]
    if revision in {model_alias, "latest", "main", "default"}:
        raise DraftError("--drafted-by needs an immutable revision, not the endpoint alias")


def stream_jsonl(path: Path):
    """The rows of a JSON Lines file one at a time, for files too large to hold."""

    with path.open(encoding="utf-8") as handle:
        for number, line in enumerate(handle, 1):
            if line.strip():
                try:
                    yield json.loads(line)
                except json.JSONDecodeError as exc:
                    raise DraftError(f"{path.name}:{number}: malformed JSON") from exc


def load_jsonl(path: Path) -> list[dict]:
    return list(stream_jsonl(path))


def corpus_hash(corpus_dir: Path) -> str:
    try:
        manifest = json.loads((corpus_dir / "manifest.json").read_text(encoding="utf-8"))
        return manifest["corpus_hash"]
    except (OSError, json.JSONDecodeError, KeyError) as exc:
        raise DraftError("the corpus directory has no readable manifest.json corpus_hash") from exc


def load_documents(corpus_dir: Path, wanted: set[str]) -> dict[str, Document]:
    """Documents and their canonical passages for the wanted ids only."""

    meta: dict[str, dict] = {}
    with (corpus_dir / "corpus.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            row = json.loads(line)
            if row.get("_id") in wanted:
                meta[row["_id"]] = row
    missing = sorted(wanted - set(meta))
    if missing:
        raise DraftError(f"pooled documents absent from the corpus: {missing[:5]}")
    passages: dict[str, list[tuple[int, str, str, str]]] = {doc: [] for doc in wanted}
    with (corpus_dir / "passages.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            row = json.loads(line)
            doc = row.get("document_id")
            if doc in passages:
                passages[doc].append((row["start_utf8"], row["_id"], row["text_sha256"], row["text"]))
    documents = {}
    for doc, row in meta.items():
        ordered = tuple((pid, sha, text) for _, pid, sha, text in sorted(passages[doc]))
        if not ordered:
            raise DraftError(f"document {doc} has no canonical passages")
        documents[doc] = Document(
            document_id=doc,
            text_sha256=row["metadata"]["text_sha256"],
            title=row.get("title", ""),
            metadata=row["metadata"],
            passages=ordered,
        )
    return documents


def response_key(brief: Brief, drafted_by: str, model: str, query_id: str, document: Document) -> str:
    material = {
        "brief_sha256": brief.sha256,
        "drafted_by": drafted_by,
        "model": model,
        "query_id": query_id,
        "document_id": document.document_id,
        "document_text_sha256": document.text_sha256,
    }
    return hashlib.sha256(json.dumps(material, sort_keys=True).encode("utf-8")).hexdigest()


def load_cache(output: Path) -> dict[str, dict]:
    path = output / RESPONSES
    cache: dict[str, dict] = {}
    if not path.exists():
        return cache
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            try:
                row = json.loads(line)
            except json.JSONDecodeError:
                continue  # a torn last line from an interrupted run
            if "judgment" in row:
                cache[row["key"]] = row
    return cache


@dataclass
class DraftContext:
    brief: Brief
    client: ChatClient
    model: str
    drafted_by: str
    queries: dict[str, dict]
    documents: dict[str, Document]
    max_attempts: int = 3


def draft_pair(context: DraftContext, query_id: str, document_id: str) -> dict:
    query = context.queries[query_id]
    document = context.documents[document_id]
    messages = [
        {"role": "system", "content": context.brief.text},
        {"role": "user", "content": user_message(query, document)},
    ]
    last_error = ""
    for attempt in range(1, context.max_attempts + 1):
        completion = context.client.complete(messages)
        try:
            judgment = parse_judgment(completion.content, query, document)
        except JudgmentError as exc:
            last_error = str(exc)
            messages = [
                *messages,
                {"role": "assistant", "content": completion.content},
                {"role": "user", "content": f"Invalid reply: {exc}. Reply again with the corrected JSON object only."},
            ]
            continue
        return {
            "query_id": query_id,
            "document_id": document_id,
            "judgment": judgment.as_dict(),
            "attempts": attempt,
            "fingerprint": completion.fingerprint,
            "usage": completion.usage,
        }
    return {"query_id": query_id, "document_id": document_id, "error": last_error, "attempts": context.max_attempts}


def run_drafts(
    context: DraftContext,
    targets: list[tuple[str, str]],
    output: Path,
    workers: int = 8,
    progress=sys.stderr,
) -> dict:
    output.mkdir(parents=True, exist_ok=True)
    cache = load_cache(output)
    todo = []
    for query_id, document_id in targets:
        key = response_key(context.brief, context.drafted_by, context.model, query_id, context.documents[document_id])
        if key not in cache:
            todo.append((key, query_id, document_id))
    lock = threading.Lock()
    counts = Counter()
    with (output / RESPONSES).open("a", encoding="utf-8", newline="\n") as sink:
        def work(item):
            key, query_id, document_id = item
            try:
                result = draft_pair(context, query_id, document_id)
            except ClientError as exc:
                result = {"query_id": query_id, "document_id": document_id, "error": str(exc), "attempts": 0}
            result["key"] = key
            with lock:
                sink.write(json.dumps(result, ensure_ascii=False, sort_keys=True) + "\n")
                sink.flush()
            return result

        with ThreadPoolExecutor(max_workers=max(1, workers)) as pool:
            futures = [pool.submit(work, item) for item in todo]
            for done, future in enumerate(as_completed(futures), 1):
                result = future.result()
                counts["ok" if "judgment" in result else "failed"] += 1
                if progress is not None and (done % 100 == 0 or done == len(futures)):
                    print(f"drafted {done}/{len(futures)} (failed {counts['failed']})", file=progress, flush=True)
    return {"cached": len(targets) - len(todo), "requested": len(todo), **counts}


def emit(
    context: DraftContext,
    pool: Pool,
    targets: list[tuple[str, str]],
    output: Path,
    judgment_set_id: str,
    run_files: list[dict],
    split: str,
    depth: int,
) -> dict:
    """Write the sorted draft files and a provenance summary from the cache."""

    cache = load_cache(output)
    documents_rows, passage_rows = [], []
    grades = Counter()
    fingerprints = set()
    missing = []
    for query_id, document_id in targets:
        document = context.documents[document_id]
        key = response_key(context.brief, context.drafted_by, context.model, query_id, document)
        entry = cache.get(key)
        if entry is None:
            missing.append([query_id, document_id])
            continue
        judgment = parse_judgment(json.dumps(entry["judgment"]), context.queries[query_id], document)
        document_row, rows = qrel_rows(
            judgment, query_id, document, judgment_set_id, context.drafted_by, context.brief.sha256
        )
        documents_rows.append(document_row)
        passage_rows.extend(rows)
        grades[judgment.grade] += 1
        if entry.get("fingerprint"):
            fingerprints.add(entry["fingerprint"])
    documents_rows.sort(key=lambda row: (row["query_id"], row["document_id"]))
    passage_rows.sort(key=lambda row: (row["query_id"], row["document_id"], row["passage_id"]))

    def write(name: str, rows: list[dict]) -> None:
        with (output / name).open("w", encoding="utf-8", newline="\n") as handle:
            for row in rows:
                handle.write(json.dumps(row, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n")

    write("pools.draft.jsonl", [row.as_dict() for row in pool.rows])
    write("qrels.draft.documents.jsonl", documents_rows)
    write("qrels.draft.passages.jsonl", passage_rows)
    summary = {
        "schema_version": 1,
        "judgment_set_id": judgment_set_id,
        "split": split,
        "depth": depth,
        "drafted_by": context.drafted_by,
        "endpoint_model_alias": context.model,
        "brief": {"version": context.brief.version, "llm_prompt_sha256": context.brief.sha256},
        "runs": run_files,
        "pool": pool.summary(),
        "drafted_pairs": len(documents_rows),
        "passage_judgments": len(passage_rows),
        "grade_counts": {str(grade): grades[grade] for grade in range(4)},
        "missing_pairs": len(missing),
        "missing_sample": missing[:20],
        "complete": not missing,
        "system_fingerprints": sorted(fingerprints),
    }
    (output / "draft-summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n"
    )
    return summary
