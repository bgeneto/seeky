"""Draft candidate judgments for every unjudged pooled pair, resumably.

Responses are appended to ``responses.jsonl`` in the output directory as they
arrive, keyed by brief hash, drafter identity, model, pair, and document text
hash, so an interrupted run resumes where it stopped and a changed brief or
document never reuses a stale answer. ``emit`` rebuilds the sorted draft files
from that cache; it never calls the model.

The pairs that a rule judges (``others.py``) are not sent: ``emit`` writes
their grade 0.
"""

from __future__ import annotations

import hashlib
import json
import re
import sys
import threading
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass, field, replace
from pathlib import Path
from typing import Iterable

from . import __version__
from .client import ChatClient, ClientError
from .judge import (
    FILES_WITHOUT_TEXT,
    Brief,
    Document,
    Judgment,
    JudgmentError,
    parse_judgment,
    qrel_rows,
    twin_passages,
    user_message,
)
from .pool import Pool, load_judged

_LLM_ID = re.compile(r"^llm:[^@\s]+@\S+$")
RESPONSES = "responses.jsonl"
SOURCE_SETS = Path(__file__).resolve().parents[3] / "bench" / "corpora" / "sdc" / "sources"
_SOURCE_SET_ID = re.compile(r"^[a-z0-9][a-z0-9-]*$")
# The rule for a pooled file that is not synthetic (SPEC-0004 5.6): it does not
# answer a question about an invented file. A model on this computer checks it.
RULE = {"name": "a_file_of_another_source_does_not_answer", "grade": 0, "question_leaves_from": 1}
RULE_SHA256 = hashlib.sha256(json.dumps(RULE, sort_keys=True).encode("utf-8")).hexdigest()
RULE_TOOL = f"tool:pool-drafter@{__version__}"

class DraftError(RuntimeError):
    pass


def check_drafted_by(drafted_by: str, model_alias: str, option: str = "--drafted-by") -> None:
    """ADR-0028 decision 2: a pinned identity, never a moving alias."""

    if not _LLM_ID.match(drafted_by):
        raise DraftError(f"{option} must be llm:<model-id>@<revision>")
    revision = drafted_by.rsplit("@", 1)[1]
    if revision in {model_alias, "latest", "main", "default"}:
        raise DraftError(f"{option} needs an immutable revision, not the endpoint alias")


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


def synthetic_set(source_set_id: object, sources_dir: Path) -> bool:
    """Whether every item of a source set is synthetic; an unknown set is refused."""

    path = sources_dir / f"{source_set_id}.json"
    if not (isinstance(source_set_id, str) and _SOURCE_SET_ID.match(source_set_id) and path.is_file()):
        raise DraftError(f"unknown source set {source_set_id!r}")
    items = json.loads(path.read_text(encoding="utf-8"))["items"]
    return bool(items) and all(item["origin"] == "synthetic" for item in items)


ALL_SOURCES_NOTE = (
    "pool-drafter: --all-sources: files that are not synthetic are sent to the model; "
    "it must run on this computer, or the maintainer must have allowed it"
)
ALL_SOURCES_HELP = (
    "also send files that are not synthetic: for a model on this computer, or for "
    "public texts that the maintainer has allowed for this corpus (ADR-0108)"
)


def require_synthetic(metadata: Iterable[dict], all_sources: bool, sources_dir: Path = SOURCE_SETS) -> None:
    """Refuse a run that would send a file that is not synthetic (ADR-0028), before its first request.

    ``metadata`` is that of every document that a request would show. The message
    has numbers and source set names only.
    """

    if all_sources:
        print(ALL_SOURCES_NOTE, file=sys.stderr)
        return
    counts = Counter(row.get("source_set_id") for row in metadata)
    foreign = {name: count for name, count in counts.items() if not synthetic_set(name, sources_dir)}
    if foreign:
        listed = ", ".join(f"{name}: {count}" for name, count in sorted(foreign.items()))
        raise DraftError(
            f"{sum(foreign.values())} of {sum(counts.values())} documents of this run are not synthetic "
            f"({listed}), and without --all-sources a hosted model reads synthetic files only (ADR-0108). Nothing was sent. "
            "For a model on this computer, or after a decision of the maintainer, pass --all-sources"
        )


class LostJudgments(DraftError):
    """An incomplete run that would take judgments out of its output."""


def require_unreviewed(output: Path, copied_queries: dict[str, dict] | None = None) -> None:
    """Refuse to write over what a review decided: a draft run writes every judgment as ``draft``.

    ``copied_queries`` are the questions that the run copies into the output, when
    it does. They can be verified already, so only one that differs was reviewed here.
    """

    def decided(row: dict) -> bool:
        provenance = row.get("provenance", {})
        return provenance.get("state") != "draft" and not as_the_rule_wrote(provenance)

    def changed(row: dict) -> bool:
        return row.get("provenance") != copied_queries.get(row.get("_id"), {}).get("provenance")

    reviewed = [
        name
        for name in ("qrels.draft.documents.jsonl", "qrels.draft.passages.jsonl")
        if (output / name).exists() and any(decided(row) for row in stream_jsonl(output / name))
    ]
    queries = output / "queries.draft.jsonl"
    if copied_queries is not None and queries.exists():
        if any(decided(row) and changed(row) for row in stream_jsonl(queries)):
            reviewed.append(queries.name)
    if reviewed:
        raise DraftError(
            f"--output holds reviewed records ({', '.join(reviewed)}), and writing the draft again would "
            "undo the review; nothing was written. Use another --output"
        )


def rule_row(query_id: str, document: Document, judgment_set_id: str, checker: str) -> dict:
    """The document judgment of the rule, which ``checker`` did not contradict."""

    row, _ = qrel_rows(Judgment(0, (), (), ""), query_id, document, judgment_set_id, RULE_TOOL, "")
    row["provenance"] = {
        "adjudicated_by": None,
        "drafted_by": RULE_TOOL,
        "state": "verified",
        "tool_config_sha256": RULE_SHA256,
        "verified_by": [checker],
    }
    return row


def as_the_rule_wrote(provenance: dict) -> bool:
    """A row of the rule that no reviewer has touched: a run writes it again."""

    return (
        str(provenance.get("drafted_by")).startswith("tool:pool-drafter@")
        and provenance.get("state") == "verified"
        and len(provenance.get("verified_by", ())) == 1
        and "disputed_by" not in provenance
    )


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
        if not ordered and row["metadata"].get("format") not in FILES_WITHOUT_TEXT:
            raise DraftError(f"document {doc} has no canonical passages")
        documents[doc] = Document(
            document_id=doc,
            text_sha256=row["metadata"]["text_sha256"],
            title=row.get("title", ""),
            metadata=row["metadata"],
            passages=ordered,
        )
    return documents


def reply_key(brief: Brief, model: str, document: Document, **asked: str) -> str:
    """The key of one cached reply; ``asked`` says who was asked about which question."""

    material = {
        "brief_sha256": brief.sha256,
        "model": model,
        "document_id": document.document_id,
        "document_text_sha256": document.text_sha256,
        **asked,
    }
    if document.excerpt:
        # Other hits, or another limit, send other parts of the same file.
        material["passages"] = [[passage_id, len(text)] for passage_id, _, text in document.passages]
    return hashlib.sha256(json.dumps(material, sort_keys=True).encode("utf-8")).hexdigest()


def response_key(brief: Brief, drafted_by: str, model: str, query: dict, document: Document) -> str:
    # The ID alone is a number that a new draft of the set gives to another question.
    asked = {"query_id": query["_id"], "query_text": query["text"]}
    return reply_key(brief, model, document, drafted_by=drafted_by, **asked)


def load_cache(output: Path, name: str = RESPONSES, answer: str = "judgment") -> dict[str, dict]:
    """The cached replies by key: the rows of ``name`` that have an ``answer``."""

    path = output / name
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
            if answer in row:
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
    # The files that are sent in part, for the pair that asks.
    excerpts: dict[tuple[str, str], Document] = field(default_factory=dict)
    # The copy that is judged for a pair; empty where every file has its own judgment.
    first: dict[tuple[str, str], str] = field(default_factory=dict)

    def asked(self, query_id: str, document_id: str) -> str:
        return self.first.get((query_id, document_id), document_id)

    def shown(self, query_id: str, document_id: str) -> Document:
        return self.excerpts.get((query_id, document_id)) or self.documents[document_id]

    def key(self, query_id: str, document_id: str) -> str:
        return response_key(
            self.brief, self.drafted_by, self.model, self.queries[query_id], self.shown(query_id, document_id)
        )


def draft_pair(context: DraftContext, query_id: str, document_id: str) -> dict:
    query = context.queries[query_id]
    document = context.shown(query_id, document_id)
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
        key = context.key(query_id, document_id)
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
    partial: bool = False,
    add_only: bool = False,
    ruled: dict[tuple[str, str], str] | None = None,
) -> dict:
    """Write the sorted draft files and a provenance summary from the cache.

    A missing reply writes nothing unless ``partial``: a new brief or a changed
    document has no cached reply, and the files would lose their judgments. With
    ``add_only`` an incomplete result is also written when it loses none.
    ``ruled`` has the pairs that the rule judges, each with its checker.
    """

    cache = load_cache(output)
    documents_rows, passage_rows = [], []
    grades = Counter()
    fingerprints = set()
    missing = []
    checkers: list[str] = []
    for query_id, document_id in targets:
        asked = context.asked(query_id, document_id)
        checker = (ruled or {}).get((query_id, asked))
        if checker:
            copy = context.documents[document_id]
            documents_rows.append(rule_row(query_id, copy, judgment_set_id, checker))
            grades[RULE["grade"]] += 1
            checkers.append(checker)
            continue
        document = context.shown(query_id, asked)
        entry = cache.get(context.key(query_id, asked))
        if entry is None:
            missing.append([query_id, document_id])
            continue
        judgment = parse_judgment(json.dumps(entry["judgment"]), context.queries[query_id], document)
        if asked != document_id:
            copy = context.documents[document_id]
            twins = twin_passages(context.documents[asked].passages, copy.passages)
            judgment = replace(judgment, passages=tuple(sorted((twins[pid], g) for pid, g in judgment.passages)))
            document = copy
        document_row, rows = qrel_rows(
            judgment, query_id, document, judgment_set_id, context.drafted_by, context.brief.sha256
        )
        documents_rows.append(document_row)
        passage_rows.extend(rows)
        grades[judgment.grade] += 1
        if entry.get("fingerprint"):
            fingerprints.add(entry["fingerprint"])
    if missing and add_only and not partial:
        path = output / "qrels.draft.documents.jsonl"
        written = {(row["query_id"], row["document_id"]) for row in documents_rows}
        lost = (load_judged(path) if path.exists() else set()) - written
        if lost:
            raise LostJudgments(
                f"{len(lost)} of the judgments in --output would be lost, because {len(missing)} of "
                f"{len(targets)} replies are missing; nothing was written. The replies that came are cached: "
                "run draft again, or pass --partial to write the judgments that there are"
            )
    elif missing and not partial:
        raise DraftError(
            f"{len(missing)} of {len(targets)} replies are missing from {RESPONSES}; nothing was written. "
            "A reply is cached for one brief, drafter, model, and document text. Run draft, "
            "or emit --partial to write the judgments that there are"
        )
    output.mkdir(parents=True, exist_ok=True)  # emit can run before any draft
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
    if ruled is not None:
        summary |= {"rule_judged_pairs": len(checkers), "checked_by": sorted(set(checkers))}
    (output / "draft-summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n"
    )
    return summary
