"""A model checks the questions of a desk draft (SPEC-0004 R31, R32; ADR-0026).

A rule made each question from one known file, or wrote a question that no
file answers. There is no pool to grade: the model checks the question itself,
with the committed desk prompt, and each question is one request. The reply
becomes a row of the log that ``qrels-drafter apply-review`` reads.

A hosted model may read synthetic files only (ADR-0028, SPEC-0004 §5.5), so
without ``--all-sources`` a question is sent only when every file it shows
comes from a synthetic source. ``desk-public-v1`` and ``desk-repository-v1``
are not synthetic.
"""

from __future__ import annotations

import argparse
import bisect
import json
import re
import sys
from collections import Counter
from dataclasses import dataclass
from pathlib import Path

from .client import ChatClient
from .draft import corpus_hash, load_jsonl, stream_jsonl
from .review import (
    DECIDED_STATES,
    MAX_WORKERS,
    ROW_KEYS,
    ReviewContext,
    ReviewError,
    check_reviewer,
    check_self_review,
    drafter_of,
    first_valid,
    load_draft_rows,
    load_review_prompt,
    provenance_state,
    run_reviews,
    write_log,
)

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_PROMPT = REPO_ROOT / "docs" / "benchmarks" / "desk-question-review-prompt.md"
SOURCE_SETS = REPO_ROOT / "bench" / "corpora" / "sdc" / "sources"

# The column "A question of this kind" of SPEC-0004 §4.5. A model sees one
# question, so where the table says "the same" the words are written out.
KIND_MEANS = {
    "name": "one to three words of the file name; one alone when it finds the file",
    "no_text": "words of the name of a file without text",
    "name_and_detail": "the name, and a word of the text",
    "title": "words of the title",
    "title_and_detail": "the title, and a word of the text",
    "folder": "the name of a folder, and words of a file in it",
    "copies": "words that only the name or the folder of one copy has",
    "scan": "words of a scanned page",
    "data": "words and values of a data file",
    "quotes_and_minus": "a phrase in quotes, or a word with a minus",
    "other_languages": "words of a file in Spanish, French, or German",
    "content": "three to five words of one sentence",
    "number_swapped": "three to five words of one sentence, singular and plural swapped",
    "function_words": "three to five words of one sentence, with prepositions and articles",
    "code_number": "the number of an invoice, a process, a part, also in lower case",
    "typed_filter": "words with a filter typed by the user (ext:pdf)",
    "conceptual": "an idea, in words that the file does not use",
    "two_languages": "a question in one language, the file in another",
    "code": "what a piece of source code does",
    "no_answer": "something that no file has",
}
REASON_MEANS = {
    "subject_missing": "no file is about it",
    "value_changed": "a file is about it, with another number or name",
}
# For these kinds every file with the name is a target (SPEC-0004 §4.5).
NAME_KINDS = ("name", "no_text")
CHECKS = ("plausible", "kind", "target", "language")
NEAREST_FILES = 8
# A file may have thousands of passages; a request has its beginning only.
TEXT_CHARS = 2000
EVIDENCE_CHARS = 1500
_SOURCE_SET_ID = re.compile(r"^[a-z0-9][a-z0-9-]*$")


@dataclass(frozen=True)
class Draft:
    judgment_set_id: str
    questions: list[dict]  # the rows still in the state draft, sorted by ID
    decided: int
    targets: dict[str, list[str]]  # query id -> documents with a positive grade
    # (query id, document id) -> the passage that has the words of the question
    evidence: dict[tuple[str, str], str]
    drafted_by: tuple[str, ...]


@dataclass(frozen=True)
class CorpusFiles:
    documents: dict[str, tuple[str, dict]]  # id -> (title, metadata)
    by_path: dict[str, str]
    copies: Counter  # content_sha256 -> number of files with these bytes
    texts: dict[str, str]  # the beginning of the text of each wanted file
    passages: dict[str, str]  # the wanted evidence passages


@dataclass(frozen=True)
class QuestionEvidence:
    query_id: str
    kind: str
    message: str  # the user message: one deterministic JSON object


def load_draft(draft_dir: Path, corpus_dir: Path) -> Draft:
    manifest = json.loads((draft_dir / "judgment-set.json").read_text(encoding="utf-8"))
    if manifest["state"] != "draft":
        raise ReviewError("only a set in the state draft is checked")
    if manifest.get("split_by") != "family":
        raise ReviewError("only a set split by family has questions of this sort")
    if corpus_hash(corpus_dir) not in manifest["compatible_corpus_hashes"]:
        raise ReviewError("the corpus hash does not fit the draft set")

    rows = load_jsonl(draft_dir / "queries.draft.jsonl")
    if "negative_query_counts" in manifest:
        rows += load_jsonl(draft_dir / "negative_queries.draft.jsonl")
    questions, seen, drafted_by = [], set(), set()
    decided = 0
    for number, row in enumerate(rows, 1):
        query_id = row["_id"]
        if query_id in seen:
            raise ReviewError(f"{query_id} is in the draft twice")
        seen.add(query_id)
        if row["kind"] not in KIND_MEANS:
            raise ReviewError(f"{query_id}: unknown kind")
        state = provenance_state(row, number, "queries")
        if state == "draft":
            drafted_by.add(drafter_of(row, number, "queries"))
            questions.append(row)
        elif state in (*DECIDED_STATES, "adjudicated"):
            decided += 1
        else:
            raise ReviewError(f"{query_id}: unknown provenance state")

    pending = {row["_id"] for row in questions}
    document_rows, passage_rows = load_draft_rows(draft_dir)
    for name, judgments in (("qrels.draft.documents", document_rows), ("qrels.draft.passages", passage_rows)):
        for number, row in enumerate(judgments, 1):
            if row["query_id"] in pending and provenance_state(row, number, name) == "draft":
                drafted_by.add(drafter_of(row, number, name))
    # A lower grade is the text of a file whose name or title answers.
    answering = {(row["query_id"], row["passage_id"]) for row in passage_rows if row["grade"] >= 2}
    targets: dict[str, list[str]] = {}
    evidence: dict[tuple[str, str], str] = {}
    for row in sorted(document_rows, key=lambda item: (item["query_id"], item["document_id"])):
        if row["query_id"] not in pending or row["grade"] < 1:
            continue
        targets.setdefault(row["query_id"], []).append(row["document_id"])
        for passage_id in row["evidence_passage_ids"]:
            if (row["query_id"], passage_id) in answering:
                evidence.setdefault((row["query_id"], row["document_id"]), passage_id)
    for row in questions:
        if row["kind"] != "no_answer" and row["_id"] not in targets:
            raise ReviewError(f"{row['_id']}: no file has a positive grade for this question")
    questions.sort(key=lambda row: row["_id"])
    return Draft(manifest["judgment_set_id"], questions, decided, targets, evidence, tuple(sorted(drafted_by)))


def load_corpus_files(corpus_dir: Path, draft: Draft) -> CorpusFiles:
    documents: dict[str, tuple[str, dict]] = {}
    by_path: dict[str, str] = {}
    copies: Counter = Counter()
    for row in stream_jsonl(corpus_dir / "corpus.jsonl"):
        metadata = row["metadata"]
        documents[row["_id"]] = (row["title"], metadata)
        by_path[metadata["relative_path"]] = row["_id"]
        copies[metadata["content_sha256"]] += 1
    shown = {found[0] for found in draft.targets.values()}
    wanted = {draft.evidence.get((query_id, found[0])) for query_id, found in draft.targets.items()}
    unknown = sorted({doc for found in draft.targets.values() for doc in found} - set(documents))
    if unknown:
        raise ReviewError(f"judged documents absent from the corpus: {unknown[:5]}")

    # The first passages of each shown file, by offset, and no more than a
    # request can take.
    heads: dict[str, list[tuple[int, str, str]]] = {document_id: [] for document_id in shown}
    passages: dict[str, str] = {}
    for row in stream_jsonl(corpus_dir / "passages.jsonl"):
        if row["_id"] in wanted:
            passages[row["_id"]] = row["text"][:EVIDENCE_CHARS]
        head = heads.get(row["document_id"])
        if head is None:
            continue
        bisect.insort(head, (row["start_utf8"], row["_id"], row["text"][:TEXT_CHARS]))
        while sum(len(text) for _, _, text in head[:-1]) >= TEXT_CHARS:
            head.pop()
    missing = sorted(wanted - set(passages) - {None})
    if missing:
        raise ReviewError(f"evidence passages absent from the corpus: {missing[:5]}")
    texts = {
        document_id: "\n\n".join(text for _, _, text in head)[:TEXT_CHARS]
        for document_id, head in heads.items()
    }
    return CorpusFiles(documents, by_path, copies, texts, passages)


def load_lists(path: Path) -> dict[tuple[str, str], list[dict]]:
    """The files of each list of ``seeky-bench blind``, by query ID and text."""

    lists = json.loads(path.read_text(encoding="utf-8"))
    if lists["kind"] != "blind_lists":
        raise ReviewError("--lists takes a lists file of seeky-bench blind")
    return {(query["id"], query["text"]): query["files"] for query in lists["queries"]}


def _place(metadata: dict) -> tuple[str, list[str]]:
    """The name of a file, and its folders below ``files/``."""

    parts = metadata["relative_path"].split("/")
    return parts[-1], parts[1:-1]


def _listed_document(entry: dict, files: CorpusFiles) -> str | None:
    """The corpus file of a list entry: an indexed folder and a path below it."""

    parts = f"{entry['folder']}/{entry['path']}".replace("\\", "/").split("/")
    for start in range(len(parts)):
        found = files.by_path.get("/".join(parts[start:]))
        if found is not None:
            return found
    return None


def _nearest(query_id: str, entries: list[dict], files: CorpusFiles) -> tuple[list[str], list[dict]]:
    """The documents of the first files of a list, and what a request shows of them."""

    documents, shown = [], []
    for entry in entries[:NEAREST_FILES]:
        document_id = _listed_document(entry, files)
        if document_id is None:
            # A list of another index could name files of a person.
            raise ReviewError(f"{query_id}: its list has a file that is not in the corpus")
        documents.append(document_id)
        name, folders = _place(files.documents[document_id][1])
        snippet = entry["hits"][0]["snippet"] if entry["hits"] else ""
        shown.append(
            {"name": name, "folders": folders, "title": entry["title"], "text": snippet[:EVIDENCE_CHARS]}
        )
    return documents, shown


def synthetic_set(source_set_id: object, sources_dir: Path) -> bool:
    """Whether every item of a source set is synthetic; an unknown set is refused."""

    path = sources_dir / f"{source_set_id}.json"
    if not (isinstance(source_set_id, str) and _SOURCE_SET_ID.match(source_set_id) and path.is_file()):
        raise ReviewError(f"unknown source set {source_set_id!r}")
    items = json.loads(path.read_text(encoding="utf-8"))["items"]
    return bool(items) and all(item["origin"] == "synthetic" for item in items)


def build_request(
    row: dict, draft: Draft, files: CorpusFiles, lists: dict[tuple[str, str], list[dict]]
) -> tuple[list[str], dict] | None:
    """The documents that a request shows, and its JSON object; none without a list."""

    query_id, kind = row["_id"], row["kind"]
    question = {"text": row["text"], "language": row["language"], "kind": kind, "kind_means": KIND_MEANS[kind]}
    if kind == "no_answer":
        entries = lists.get((query_id, row["text"]))
        if entries is None:
            return None
        documents, nearest = _nearest(query_id, entries, files)
        return documents, {"question": question, "reason": REASON_MEANS[row["reason"]], "nearest": nearest}

    targets = draft.targets[query_id]
    first = targets[0]
    title, metadata = files.documents[first]
    name, folders = _place(metadata)
    text = files.texts[first]
    payload = {
        "question": question,
        "file": {
            "name": name,
            "folders": folders,
            "format": metadata["format"],
            "title": title,
            "languages": metadata["languages"],
            "copies": files.copies[metadata["content_sha256"]] - 1,
            "has_text": bool(text.strip()),
            "text": text,
        },
    }
    passage = draft.evidence.get((query_id, first))
    if passage is not None:
        payload["evidence"] = files.passages[passage]
    if kind in NAME_KINDS:
        payload["same_name"] = sum(
            1
            for other in targets
            if files.documents[other][1]["content_sha256"] != metadata["content_sha256"]
        )
    return [first], payload


def build_evidences(
    draft: Draft,
    files: CorpusFiles,
    lists: dict[tuple[str, str], list[dict]],
    all_sources: bool,
    sources_dir: Path = SOURCE_SETS,
) -> tuple[list[QuestionEvidence], Counter]:
    """One request for each question that may be sent, and why the others are not."""

    evidences: list[QuestionEvidence] = []
    left_out: Counter = Counter()
    synthetic: dict[object, bool] = {}
    for row in draft.questions:
        request = build_request(row, draft, files, lists)
        if request is None:
            left_out["no_list"] += 1
            continue
        documents, payload = request
        if not all_sources:
            source_sets = [files.documents[document][1]["source_set_id"] for document in documents]
            for source_set in source_sets:
                if source_set not in synthetic:
                    synthetic[source_set] = synthetic_set(source_set, sources_dir)
            if not all(synthetic[source_set] for source_set in source_sets):
                left_out["not_synthetic"] += 1
                continue
        evidences.append(QuestionEvidence(row["_id"], row["kind"], json.dumps(payload, ensure_ascii=False)))
    return evidences, left_out


def parse_question_reply(content: str, evidence: QuestionEvidence) -> dict:
    """The log row of one reply; raise ReviewError with the correction."""

    def validate(data: dict) -> dict:
        for key in CHECKS:
            if not isinstance(data.get(key), bool):
                raise ReviewError(f"{key} must be true or false")
        verdict = "accept" if all(data[key] for key in CHECKS) else "reject"
        if data.get("verdict") != verdict:
            raise ReviewError('verdict must be "accept" when the four checks are true, and "reject" otherwise')
        reason = data.get("reason")
        if not isinstance(reason, str) or not reason.strip():
            raise ReviewError("reason must be one short sentence")
        return canonical_question_row(
            {
                "query_id": evidence.query_id,
                "verdict": verdict,
                "query_checks": {key: data[key] for key in CHECKS},
                "document_grades": [],
                "passage_grades": [],
                "missing_documents": [],
                "proposed_query": None,
                "notes": reason,
            }
        )

    return first_valid(content, validate)


def canonical_question_row(row: dict) -> dict:
    """The row in the key order of the log, whatever the cache round-trip did."""

    ordered = {key: row[key] for key in ROW_KEYS}
    ordered["query_checks"] = {key: row["query_checks"][key] for key in CHECKS}
    return ordered


def add_arguments(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--draft", required=True, type=Path, help="draft set split by family, e.g. bench/qrels/sdc/drafts/sdc-desk-v1")
    parser.add_argument("--corpus", required=True, type=Path, help="generated SDC tree with manifest.json, corpus.jsonl, passages.jsonl")
    parser.add_argument("--output", required=True, type=Path, help="log for qrels-drafter apply-review")
    parser.add_argument("--model", required=True, help="model name the endpoint expects (may be an alias)")
    parser.add_argument("--reviewed-by", required=True, help="llm:<model-id>@<YYYY-MM-DD>; must differ from the drafter's family")
    parser.add_argument("--base-url", help="OpenAI-compatible base URL ending in /v1 (or SEEKY_DRAFT_BASE_URL)")
    parser.add_argument(
        "--workers",
        type=int,
        default=1,
        choices=range(1, MAX_WORKERS + 1),
        metavar=f"1..{MAX_WORKERS}",
        help="concurrent requests; the default is one question at a time",
    )
    parser.add_argument("--limit", type=int, help="check only the first N questions (trial run)")
    parser.add_argument("--cache", type=Path, help="resumable reply cache (default: <output>.responses.jsonl, without the suffix of the log)")
    parser.add_argument("--lists", type=Path, help="lists file of seeky-bench blind for the questions without an answer")
    parser.add_argument(
        "--all-sources",
        action="store_true",
        help="also send files that are not synthetic. Only for a model on this computer, "
        "or after a decision of the maintainer: a hosted model reads synthetic files only",
    )
    parser.add_argument(
        "--disable-reasoning",
        action="store_true",
        help='send reasoning_effort "none"; by default no reasoning parameter is sent',
    )
    parser.add_argument("--max-tokens", type=int, default=8192)
    parser.add_argument("--timeout", type=float, default=300.0)


def command(args: argparse.Namespace, key: str | None, url: str | None, client_class: type[ChatClient]) -> int:
    check_reviewer(args.reviewed_by, args.model)
    if args.limit is not None and args.limit < 1:
        raise ReviewError("--limit must be 1 or higher")
    try:
        draft = load_draft(args.draft, args.corpus)
        # ADR-0026: a model never checks what its family wrote.
        check_self_review(args.reviewed_by, draft.drafted_by)
        files = load_corpus_files(args.corpus, draft)
        lists = load_lists(args.lists) if args.lists is not None else {}
        evidences, left_out = build_evidences(draft, files, lists, args.all_sources)
    except (KeyError, TypeError, AttributeError, IndexError) as exc:
        raise ReviewError(f"an input has a missing or wrong field ({type(exc).__name__}: {exc})") from exc
    if args.limit is not None and len(evidences) > args.limit:
        left_out["limit"] = len(evidences) - args.limit
        evidences = evidences[: args.limit]

    kinds = {evidence.query_id: evidence.kind for evidence in evidences}
    verdicts: dict[str, dict[str, int]] = {}
    missing = 0
    # Without a question to send, a log of an earlier run stays as it is.
    if evidences:
        if not key or not url:
            raise ReviewError("set SEEKY_DRAFT_API_KEY and --base-url (or SEEKY_DRAFT_BASE_URL); the key is never read from the command line")
        client = client_class(
            url, args.model, key, max_tokens=args.max_tokens, timeout=args.timeout, disable_reasoning=args.disable_reasoning
        )
        context = ReviewContext(load_review_prompt(DEFAULT_PROMPT), client, args.model, args.reviewed_by)
        # Not in the draft directory: the generator refuses a file it does not know.
        cache = args.cache or args.output.with_name(args.output.stem + ".responses.jsonl")
        stats = run_reviews(
            context, evidences, cache, workers=args.workers, progress=sys.stderr, parse=parse_question_reply
        )
        print(json.dumps(stats, sort_keys=True), file=sys.stderr)
        written = write_log(context, evidences, cache, args.output, canonical=canonical_question_row)
        missing = written["missing_queries"]
        for row in load_jsonl(args.output):
            counts = verdicts.setdefault(kinds[row["query_id"]], {"accept": 0, "reject": 0})
            counts[row["verdict"]] += 1
    print(
        json.dumps(
            {
                "judgment_set_id": draft.judgment_set_id,
                "verdicts": verdicts,
                "left_out": dict(left_out),
                "already_decided": draft.decided,
                "missing": missing,
                "complete": not missing,
            },
            sort_keys=True,
        )
    )
    return 0 if not missing else 3
