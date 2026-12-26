"""Review the pooled draft judgments with the committed review prompt (ADR-0026).

The reviewer is a hosted model without file access, so every query is one
self-contained request: the prompt text as the system message, and one JSON
object holding the query, its draft grades, and the text and passages of
exactly the documents it drafted. Nothing outside that set is sent, no path is
sent, and the size is bounded by fixed character limits so the same input
always produces the same request.

The reply is validated against the prompt's OUTPUT schema and against the draft
itself before it is kept: the verdict enum, grades 0-3, ids from the query's
draft only, evidence for a grade 2 or 3, and a query-validity check that agrees
with an "accept". An invalid reply is retried with the specific correction up
to three times; a query that still fails stays missing (exit 3) and is retried
on the next run. Replies are cached in ``review-responses.jsonl`` so an
interrupted run resumes where it stopped.

This module never applies the log: ``qrels-drafter apply-review`` turns it into
provenance changes, and that tool refuses a model verifying its own draft.
"""

from __future__ import annotations

import hashlib
import json
import re
import threading
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from pathlib import Path

from .client import ChatClient, ClientError, FatalClientError
from .judge import FILES_WITHOUT_TEXT, twin_passages
from .lists import FILE_CHARS, excerpt
from .replies import reply_objects

PROMPT_VERSION = "v2"  # of the committed judgment review prompt
_PROMPT_BEGIN = re.compile(r"<!-- PROMPT (v\d+) BEGIN -->")
VERDICTS = ("accept", "fix_grades", "fix_query", "reject", "needs_adjudication")
QUERY_CHECK_KEYS = ("plausible", "category_fit", "language_fit", "answerable", "unique_target", "near_duplicate_of")
DOCUMENT_GRADE_KEYS = ("document_id", "draft_grade", "grade", "evidence_passage_ids", "subtopic_labels", "reason")
PASSAGE_GRADE_KEYS = ("passage_id", "draft_grade", "grade", "reason")
ROW_KEYS = (
    "query_id",
    "verdict",
    "query_checks",
    "document_grades",
    "passage_grades",
    "missing_documents",
    "proposed_query",
    "notes",
)
DECIDED_STATES = ("verified", "rejected")
CACHE = "review-responses.jsonl"
MAX_WORKERS = 16  # the same ceiling as the drafter: more requests only queue
KNOWN_FILTERS = ("extensions", "folder_prefix", "modified_after", "modified_before")
_LLM_ID = re.compile(r"^llm:[^@\s]+@\S+$")
_SNAKE = re.compile(r"^[a-z0-9]+(?:_[a-z0-9]+)*$")


class ReviewError(ValueError):
    """The input or the model reply is not a valid prompt-v1 review."""


@dataclass(frozen=True)
class ReviewPrompt:
    version: str
    text: str
    sha256: str


def load_review_prompt(path: Path) -> ReviewPrompt:
    """The text of a committed prompt, the version its markers name, and its hash.

    The hash is computed exactly like ``qrels-drafter apply-review --prompt``
    hashes it (the fenced lines joined with ``\\n`` plus one trailing newline),
    so the log can be tied to the text the reviewer saw.
    """

    content = path.read_text(encoding="utf-8").replace("\r\n", "\n")
    versions = _PROMPT_BEGIN.findall(content)
    if len(versions) != 1 or content.count(f"<!-- PROMPT {versions[0]} END -->") != 1:
        raise ReviewError(f"{path.name} must hold exactly one PROMPT block")
    version = versions[0]
    begin, end = f"<!-- PROMPT {version} BEGIN -->", f"<!-- PROMPT {version} END -->"
    block = content.split(begin, 1)[1].split(end, 1)[0].strip("\n").split("\n")
    if len(block) < 2 or not block[0].startswith("```") or block[-1] != "```":
        raise ReviewError(f"{path.name}: the PROMPT {version} block is not one fenced code block")
    text = "\n".join(block[1:-1])
    return ReviewPrompt(version, text, hashlib.sha256((text + "\n").encode("utf-8")).hexdigest())


@dataclass(frozen=True)
class ReviewDocument:
    document_id: str
    title: str
    text: str
    metadata: dict
    passages: tuple[tuple[str, str], ...]  # (passage_id, text), by offset


def load_review_documents(corpus_dir: Path, wanted: set[str]) -> tuple[dict[str, ReviewDocument], frozenset[str]]:
    """The wanted documents, and every corpus document id (for ``missing_documents``)."""

    meta: dict[str, dict] = {}
    all_ids: set[str] = set()
    try:
        with (corpus_dir / "corpus.jsonl").open(encoding="utf-8") as handle:
            for number, line in enumerate(handle, 1):
                if not line.strip():
                    continue
                try:
                    row = json.loads(line)
                except json.JSONDecodeError as exc:
                    raise ReviewError(f"corpus.jsonl:{number}: malformed JSON") from exc
                all_ids.add(row.get("_id"))
                if row.get("_id") in wanted:
                    meta[row["_id"]] = row
    except OSError as exc:
        raise ReviewError(f"cannot read {corpus_dir / 'corpus.jsonl'}: {exc}") from exc
    missing = sorted(wanted - set(meta))
    if missing:
        raise ReviewError(f"drafted documents absent from the corpus: {missing[:5]}")
    passages: dict[str, list[tuple[int, str, str]]] = {doc: [] for doc in wanted}
    try:
        with (corpus_dir / "passages.jsonl").open(encoding="utf-8") as handle:
            for line in handle:
                if not line.strip():
                    continue
                row = json.loads(line)
                doc = row.get("document_id")
                if doc in passages:
                    passages[doc].append((row["start_utf8"], row["_id"], row["text"]))
    except OSError as exc:
        raise ReviewError(f"cannot read {corpus_dir / 'passages.jsonl'}: {exc}") from exc
    documents = {}
    for doc, row in meta.items():
        ordered = tuple((pid, text) for _, pid, text in sorted(passages[doc]))
        if not ordered and row["metadata"].get("format") not in FILES_WITHOUT_TEXT:
            raise ReviewError(f"document {doc} has no canonical passages")
        documents[doc] = ReviewDocument(doc, row.get("title", ""), row.get("text", ""), row["metadata"], ordered)
    return documents, frozenset(all_ids)


@dataclass(frozen=True)
class DraftDocument:
    query_id: str
    document_id: str
    grade: int
    evidence: tuple[str, ...]
    subtopic_labels: tuple[str, ...]
    drafted_by: str


@dataclass(frozen=True)
class DraftPassage:
    query_id: str
    document_id: str
    passage_id: str
    grade: int


def provenance_state(row: dict, number: int, name: str) -> str:
    provenance = row.get("provenance")
    state = provenance.get("state") if isinstance(provenance, dict) else None
    if not isinstance(state, str):
        raise ReviewError(f"{name}:{number}: judgment without a provenance state")
    return state


def drafter_of(row: dict, number: int, name: str) -> str:
    provenance = row.get("provenance")
    drafted_by = provenance.get("drafted_by") if isinstance(provenance, dict) else None
    if not isinstance(drafted_by, str) or not drafted_by:
        raise ReviewError(f"{name}:{number}: judgment without drafted_by")
    return drafted_by


def _grade(value: object, where: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or not 0 <= value <= 3:
        raise ReviewError(f"{where} must be an integer grade from 0 to 3")
    return value


def load_draft_rows(pool_dir: Path) -> tuple[list[dict], list[dict]]:
    """The pool's document and passage draft rows (read-only)."""

    documents_path = pool_dir / "qrels.draft.documents.jsonl"
    passages_path = pool_dir / "qrels.draft.passages.jsonl"
    for path in (documents_path, passages_path):
        if not path.exists():
            raise ReviewError(f"{pool_dir} holds no {path.name}; draft the pool first")
    rows = []
    for path in (documents_path, passages_path):
        loaded = []
        try:
            with path.open(encoding="utf-8") as handle:
                for number, line in enumerate(handle, 1):
                    if not line.strip():
                        continue
                    try:
                        loaded.append(json.loads(line))
                    except json.JSONDecodeError as exc:
                        raise ReviewError(f"{path.name}:{number}: malformed JSON") from exc
        except OSError as exc:
            raise ReviewError(f"cannot read {path}: {exc}") from exc
        rows.append(loaded)
    return rows[0], rows[1]


@dataclass
class DraftQuery:
    query_id: str
    documents: tuple[DraftDocument, ...]  # sorted by document id
    passages: tuple[DraftPassage, ...]  # sorted by passage id


@dataclass
class ReviewPlan:
    queries: list[DraftQuery]
    decided_documents: int
    decided_passages: int
    drafted_by: tuple[str, ...]
    judgment_set_id: str | None


def plan_review(document_rows: list[dict], passage_rows: list[dict], queries: dict[str, dict]) -> ReviewPlan:
    """Only ``state: draft`` rows are review targets.

    A ``verified`` or ``rejected`` row is already decided and is skipped and
    counted, so a re-run after ``apply-review`` never re-reviews it. Any other
    state is refused: nothing may be reviewed under an unknown provenance.
    """

    documents: dict[str, list[DraftDocument]] = {}
    document_ids: dict[str, set[str]] = {}
    passages: dict[str, list[DraftPassage]] = {}
    decided_documents = decided_passages = 0
    drafted_by: set[str] = set()
    set_ids: set[str] = set()
    for number, row in enumerate(document_rows, 1):
        state = provenance_state(row, number, "qrels.draft.documents.jsonl")
        if state != "draft":
            if state not in DECIDED_STATES:
                raise ReviewError(f"qrels.draft.documents.jsonl:{number}: state {state!r} is not 'draft'")
            decided_documents += 1
            continue
        try:
            query_id, document_id = row["query_id"], row["document_id"]
            grade = _grade(row["grade"], f"{query_id}/{document_id}: grade")
            query_set_id = row["judgment_set_id"]
            evidence = tuple(row.get("evidence_passage_ids") or ())
            labels = tuple(row.get("subtopic_labels") or ())
        except KeyError as exc:
            raise ReviewError(f"qrels.draft.documents.jsonl:{number}: missing field {exc}") from exc
        if query_id not in queries:
            raise ReviewError(f"{query_id}: drafted query absent from the judgment set")
        owner = drafter_of(row, number, "qrels.draft.documents.jsonl")
        set_ids.add(query_set_id)
        drafted_by.add(owner)
        documents.setdefault(query_id, []).append(
            DraftDocument(query_id, document_id, grade, evidence, labels, owner)
        )
        document_ids.setdefault(query_id, set()).add(document_id)
    for number, row in enumerate(passage_rows, 1):
        state = provenance_state(row, number, "qrels.draft.passages.jsonl")
        if state != "draft":
            if state not in DECIDED_STATES:
                raise ReviewError(f"qrels.draft.passages.jsonl:{number}: state {state!r} is not 'draft'")
            decided_passages += 1
            continue
        try:
            query_id, passage_id = row["query_id"], row["passage_id"]
            grade = _grade(row["grade"], f"{query_id}/{passage_id}: grade")
            document_id = row["document_id"]
        except KeyError as exc:
            raise ReviewError(f"qrels.draft.passages.jsonl:{number}: missing field {exc}") from exc
        if query_id not in documents:
            # A passage draft without its document draft cannot be reviewed.
            raise ReviewError(f"{query_id}/{passage_id}: draft passage without a draft document")
        if document_id not in document_ids.get(query_id, set()):
            raise ReviewError(f"{query_id}/{passage_id}: draft passage of {document_id}, which has no draft judgment")
        drafted_by.add(drafter_of(row, number, "qrels.draft.passages.jsonl"))
        passages.setdefault(query_id, []).append(DraftPassage(query_id, document_id, passage_id, grade))
    if len(set_ids) > 1:
        raise ReviewError(f"the pool mixes judgment sets {sorted(set_ids)}")
    plan = [
        DraftQuery(
            query_id,
            tuple(sorted(rows, key=lambda item: item.document_id)),
            tuple(sorted(passages.get(query_id, ()), key=lambda item: item.passage_id)),
        )
        for query_id, rows in documents.items()
    ]
    plan.sort(key=lambda item: item.query_id)
    return ReviewPlan(plan, decided_documents, decided_passages, tuple(sorted(drafted_by)), set_ids.pop() if set_ids else None)


@dataclass(frozen=True)
class ReviewLimits:
    document_chars: int = 6000
    passage_chars: int = 1200
    evidence_chars: int = 160_000


def filter_facts(filters: dict | None, metadata: dict) -> dict:
    """The query's structured filters, evaluated for one document.

    Only the booleans are sent: the reviewer must be able to check a folder
    filter without ever seeing a path.
    """

    if not filters:
        return {}
    unknown = sorted(set(filters) - set(KNOWN_FILTERS))
    if unknown:
        raise ReviewError(f"unsupported query filter(s) {unknown}; refusing to review an unchecked filter")
    facts: dict[str, bool] = {}
    path = str(metadata.get("relative_path") or "")
    basename = path.rsplit("/", 1)[-1]
    if filters.get("extensions") is not None:
        suffix = basename.rsplit(".", 1)[-1].lower() if "." in basename else ""
        facts["extensions"] = suffix in {str(item).lower().lstrip(".") for item in filters["extensions"]}
    if filters.get("folder_prefix") is not None:
        facts["folder_prefix"] = path.startswith(str(filters["folder_prefix"]))
    modified_at = str(metadata.get("modified_at") or "")
    if filters.get("modified_after") is not None:
        facts["modified_after"] = modified_at >= str(filters["modified_after"])
    if filters.get("modified_before") is not None:
        facts["modified_before"] = modified_at < str(filters["modified_before"])
    return facts


@dataclass(frozen=True)
class QueryEvidence:
    query_id: str
    message: str  # the user message: one deterministic JSON object
    query: dict
    draft_documents: dict[str, int]
    draft_passages: dict[str, int]
    document_passages: dict[str, frozenset[str]]
    corpus_ids: frozenset[str]
    omitted_documents: tuple[str, ...]

    @property
    def truncated(self) -> bool:
        return bool(self.omitted_documents)


def _scope_note() -> list[str]:
    return [
        "Review exactly one query of the SDC draft judgment set. Everything you may use is in this message.",
        "You have no file access: the corpus text, the passages, and the draft grades below are the whole input.",
        "Documents not listed here are not available to you; do not judge or name them.",
        "Where the prompt asks for duplicate-cluster or version evidence, use the per-document cluster and version facts below.",
        "Because you cannot see the documents that were not pooled, leave missing_documents empty.",
        "Return one JSON object (not a JSON Lines list) and nothing else.",
    ]


def _document_entry(
    query: dict, document: ReviewDocument, text: str, passages: list[tuple[str, str]], passage_chars: int
) -> dict:
    meta = document.metadata
    facts = filter_facts(query.get("filters"), meta)
    return {
        "document_id": document.document_id,
        "title": document.title,
        "format": meta.get("format"),
        "languages": meta.get("languages"),
        "modified_at": meta.get("modified_at"),
        "byte_count": meta.get("byte_count"),
        "duplicate_cluster_ids": meta.get("duplicate_cluster_ids") or [],
        "version": {
            "version_group_id": meta.get("version_group_id"),
            "version_number": meta.get("version_number"),
            "is_latest": meta.get("is_latest"),
        },
        "filters": facts,
        "filters_match": all(facts.values()) if facts else None,
        "text": text,
        "text_truncated": len(text) < len(document.text),
        "passages": [{"passage_id": pid, "text": body[:passage_chars]} for pid, body in passages],
    }


def _pooled_entry(
    query: dict,
    document: ReviewDocument,
    limits: ReviewLimits,
    hits: list[tuple[int, str]],
    cited: tuple[str, ...],
    file_chars: int,
    share: int | None,
) -> dict:
    """A file of a pool: whole, or its cited and found parts; within ``share`` when given."""

    floor = max(1, len(cited))
    limit = file_chars if share is None else max(floor, min(file_chars, share))
    head = document.text[: limits.document_chars]
    while True:
        passage_chars = max(1, min(limits.passage_chars, limit // floor))
        chosen = excerpt(list(document.passages), hits, cited, limit, passage_chars)
        passages = [(pid, text) for pid, text in document.passages if chosen is None or pid in chosen]
        # The start of a long file is not the part that the search found.
        entry = _document_entry(query, document, head if chosen is None else "", passages, passage_chars)
        size = len(json.dumps(entry, ensure_ascii=False))
        if share is None or size <= share:
            return entry
        if chosen is None and head:
            head = ""  # it repeats the passages
        elif limit > floor:
            limit = max(floor, limit - (size - share))
        else:
            return entry  # better over the limit than a file left out


def build_evidence(
    *,
    query: dict,
    draft: DraftQuery,
    documents: dict[str, ReviewDocument],
    corpus_ids: frozenset[str],
    set_id: str,
    base_set_id: str,
    split: str,
    limits: ReviewLimits,
    rubric_note: tuple[str, ...] = (),
    hits: dict[str, list[tuple[int, str]]] | None = None,
    file_chars: int = FILE_CHARS,
    prompt_version: str = PROMPT_VERSION,
) -> QueryEvidence:
    """One self-contained request for one query (deterministic and bounded).

    Without ``hits``, a file that does not fit the request is left out and named.
    With ``hits`` (what the lists of a pool found in each file) no file is left
    out: one longer than ``file_chars`` is sent in part, and when the request
    would still be too long, each file gets an equal share of it.
    """

    for item in draft.documents:
        if item.document_id not in documents:
            raise ReviewError(f"draft document {item.document_id} is not in the corpus")
    omitted: list[str] = []
    if hits is None:
        payload_documents = []
        budget = limits.evidence_chars
        for item in draft.documents:
            document = documents[item.document_id]
            entry = _document_entry(
                query, document, document.text[: limits.document_chars], list(document.passages), limits.passage_chars
            )
            size = len(json.dumps(entry, ensure_ascii=False))
            if size > budget:
                omitted.append(document.document_id)
                continue
            budget -= size
            payload_documents.append(entry)
    else:

        def pooled(share: int | None) -> list[dict]:
            entries = []
            for item in draft.documents:
                cited = [*item.evidence]
                cited += [p.passage_id for p in draft.passages if p.document_id == item.document_id]
                entries.append(
                    _pooled_entry(
                        query,
                        documents[item.document_id],
                        limits,
                        hits.get(item.document_id, []),
                        tuple(dict.fromkeys(cited)),
                        file_chars,
                        share,
                    )
                )
            return entries

        payload_documents = pooled(None)
        if sum(len(json.dumps(entry, ensure_ascii=False)) for entry in payload_documents) > limits.evidence_chars:
            payload_documents = pooled(limits.evidence_chars // len(payload_documents))
    # A file that is left out keeps its passage ids: the reply may still name them.
    document_passages = {
        item.document_id: frozenset(pid for pid, _ in documents[item.document_id].passages) for item in draft.documents
    }
    for entry in payload_documents:
        document_passages[entry["document_id"]] = frozenset(p["passage_id"] for p in entry["passages"])
    payload = {
        "scope": _scope_note(),
        # A set-specific reading of the rubric (for example a maintainer
        # decision on how a facet of every query is graded); only with --rubric-note.
        **({"set_rubric": list(rubric_note)} if rubric_note else {}),
        "prompt_version": prompt_version,
        "judgment_set": {"id": set_id, "base_set_id": base_set_id, "split": split},
        "query": {
            "query_id": query["_id"],
            "text": query["text"],
            "language": query.get("language"),
            "language_slice": query.get("language_slice"),
            "category": query.get("category"),
            "configuration": query.get("configuration"),
            "target_languages": query.get("target_languages"),
            "filters": query.get("filters"),
        },
        "draft_document_grades": [
            {
                "document_id": item.document_id,
                "grade": item.grade,
                "evidence_passage_ids": list(item.evidence),
                "subtopic_labels": list(item.subtopic_labels),
            }
            for item in draft.documents
        ],
        "draft_passage_grades": [
            {"passage_id": item.passage_id, "document_id": item.document_id, "grade": item.grade}
            for item in draft.passages
        ],
        "documents": payload_documents,
        "documents_omitted_by_size": omitted,
        "output": {
            "one_json_object": True,
            "fields": list(ROW_KEYS),
            "query_checks_fields": list(QUERY_CHECK_KEYS),
            "document_grade_fields": list(DOCUMENT_GRADE_KEYS),
            "passage_grade_fields": list(PASSAGE_GRADE_KEYS),
            "grade_values": [0, 1, 2, 3],
            "may_grade_only": "the document and passage ids listed in this message",
            "missing_documents": "always empty: you cannot see the documents that were not pooled",
        },
    }
    return QueryEvidence(
        query_id=query["_id"],
        message=json.dumps(payload, ensure_ascii=False),
        query=query,
        draft_documents={item.document_id: item.grade for item in draft.documents},
        draft_passages={item.passage_id: item.grade for item in draft.passages},
        document_passages=document_passages,
        corpus_ids=corpus_ids,
        omitted_documents=tuple(omitted),
    )


def _check_query_checks(value: object, verdict: str) -> dict:
    if not isinstance(value, dict):
        raise ReviewError("query_checks must be an object")
    if set(value) != set(QUERY_CHECK_KEYS):
        raise ReviewError(f"query_checks must hold exactly {list(QUERY_CHECK_KEYS)}")
    for key in QUERY_CHECK_KEYS[:-1]:
        if not isinstance(value[key], bool):
            raise ReviewError(f"query_checks.{key} must be true or false")
    if value["near_duplicate_of"] is not None and not isinstance(value["near_duplicate_of"], str):
        raise ReviewError("query_checks.near_duplicate_of must be a query id or null")
    if verdict == "accept":
        if not all(value[key] for key in QUERY_CHECK_KEYS[:-1]) or value["near_duplicate_of"] is not None:
            raise ReviewError("an accept needs every query check true and no near duplicate")
    return {key: value[key] for key in QUERY_CHECK_KEYS}


def _reason(value: object, where: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ReviewError(f"{where}.reason must cite what you checked in one sentence")
    return value


def _labels(value: object, where: str, exploratory: bool, grade: int) -> list[str]:
    if value is None:
        value = []
    if not isinstance(value, list) or not all(isinstance(item, str) for item in value):
        raise ReviewError(f"{where}.subtopic_labels must be an array of strings")
    if exploratory and grade >= 2:
        if not value:
            raise ReviewError(f"{where}.subtopic_labels: an exploratory grade 2 or 3 needs subtopic labels")
        if not all(_SNAKE.match(item) for item in value) or len(set(value)) != len(value):
            raise ReviewError(f"{where}.subtopic_labels must be distinct ASCII snake_case")
        return value
    if value:
        raise ReviewError(f"{where}.subtopic_labels are valid only for an exploratory grade 2 or 3")
    return []


def _draft_grade(value: object, expected: int, where: str) -> int:
    if value is None:
        return expected
    if not isinstance(value, int) or isinstance(value, bool) or value != expected:
        raise ReviewError(f"{where}.draft_grade must repeat the draft's grade {expected}")
    return expected


def parse_review_reply(content: str, evidence: QueryEvidence) -> dict:
    """Parse and validate one reply; raise ReviewError with a correction.

    A reasoning endpoint sometimes wraps the answer in a think block, adds a
    sentence around it, or emits an example object before the answer. The scan
    reads the raw reply and the think-stripped reply, and takes the first
    outermost object that validates as this query's review; strict validation
    means an example or a stale object cannot be applied by accident.
    """

    return first_valid(content, lambda data: _validate_review(data, evidence))


def first_valid(content: str, validate) -> dict:
    """The first object of a reply that ``validate`` takes, else its first error."""

    if not (content or "").strip():
        raise ReviewError("the reply is empty; reply with one JSON object only")
    first_error: ReviewError | None = None
    for candidate in reply_objects(content):
        try:
            data = json.loads(candidate)
        except json.JSONDecodeError:
            if first_error is None:
                first_error = ReviewError(
                    "the reply is not valid JSON; reply with one JSON object only"
                )
            continue
        if not isinstance(data, dict):
            continue
        try:
            return validate(data)
        except ReviewError as exc:
            if first_error is None:
                first_error = exc
    if first_error is not None:
        raise first_error
    raise ReviewError("reply with one JSON object only")


def _validate_review(data: dict, evidence: QueryEvidence) -> dict:
    query_id = data.get("query_id")
    if query_id != evidence.query_id:
        raise ReviewError(f"query_id must be {evidence.query_id!r}")
    verdict = data.get("verdict")
    if verdict not in VERDICTS:
        raise ReviewError(f"verdict must be one of {list(VERDICTS)}")
    checks = _check_query_checks(data.get("query_checks"), verdict)
    exploratory = evidence.query.get("category") == "exploratory"

    raw_documents = data.get("document_grades", [])
    if not isinstance(raw_documents, list):
        raise ReviewError("document_grades must be an array")
    document_grades = []
    seen_documents: set[str] = set()
    for number, item in enumerate(raw_documents, 1):
        where = f"document_grades[{number}]"
        if not isinstance(item, dict):
            raise ReviewError(f"{where} must be an object")
        document_id = item.get("document_id")
        if document_id not in evidence.draft_documents:
            raise ReviewError(f"{where}.document_id is not in this query's draft; grade only listed ids")
        if document_id in seen_documents:
            raise ReviewError(f"{where}: {document_id} is listed twice")
        seen_documents.add(document_id)
        where = f"{where} ({document_id})"
        expected = evidence.draft_documents[document_id]
        draft_grade = _draft_grade(item.get("draft_grade"), expected, where)
        grade = _grade(item.get("grade"), f"{where}.grade")
        raw_evidence = item.get("evidence_passage_ids") or []
        if not isinstance(raw_evidence, list) or not all(isinstance(pid, str) for pid in raw_evidence):
            raise ReviewError(f"{where}.evidence_passage_ids must be an array of passage ids")
        unknown = [pid for pid in raw_evidence if pid not in evidence.document_passages.get(document_id, ())]
        if unknown:
            raise ReviewError(f"{where}.evidence_passage_ids: {unknown[0]!r} is not a passage of {document_id}")
        if grade >= 2 and not raw_evidence:
            raise ReviewError(f"{where}: a grade 2 or 3 needs at least one evidence passage of {document_id}")
        labels = _labels(item.get("subtopic_labels"), where, exploratory, grade)
        document_grades.append(
            {
                "document_id": document_id,
                "draft_grade": draft_grade,
                "grade": grade,
                "evidence_passage_ids": list(raw_evidence),
                "subtopic_labels": labels,
                "reason": _reason(item.get("reason"), where),
            }
        )

    raw_passages = data.get("passage_grades", [])
    if not isinstance(raw_passages, list):
        raise ReviewError("passage_grades must be an array")
    passage_grades = []
    seen_passages: set[str] = set()
    for number, item in enumerate(raw_passages, 1):
        where = f"passage_grades[{number}]"
        if not isinstance(item, dict):
            raise ReviewError(f"{where} must be an object")
        passage_id = item.get("passage_id")
        if passage_id not in evidence.draft_passages:
            raise ReviewError(f"{where}.passage_id is not in this query's draft; grade only listed ids")
        if passage_id in seen_passages:
            raise ReviewError(f"{where}: {passage_id} is listed twice")
        seen_passages.add(passage_id)
        where = f"{where} ({passage_id})"
        expected = evidence.draft_passages[passage_id]
        draft_grade = _draft_grade(item.get("draft_grade"), expected, where)
        passage_grades.append(
            {
                "passage_id": passage_id,
                "draft_grade": draft_grade,
                "grade": _grade(item.get("grade"), f"{where}.grade"),
                "reason": _reason(item.get("reason"), where),
            }
        )

    # A model that accepts often lists the grades that it confirms. When each of
    # them is the grade of the draft, the reply changes nothing.
    if verdict == "accept" and all(
        item["grade"] == item["draft_grade"] for item in (*document_grades, *passage_grades)
    ):
        document_grades, passage_grades = [], []

    # A grade 2 or 3 document needs one of its evidence passages graded positive
    # in the same reply (prompt v1, relevance rubric).
    positive = {item["passage_id"] for item in passage_grades if item["grade"] >= 1}
    for item in document_grades:
        if item["grade"] < 2:
            continue
        if item["evidence_passage_ids"] and not positive.intersection(item["evidence_passage_ids"]):
            raise ReviewError(
                f"{item['document_id']}: grade {item['grade']} needs one of its evidence passages graded 1 or higher"
            )

    raw_missing = data.get("missing_documents", [])
    if not isinstance(raw_missing, list) or not all(isinstance(item, str) for item in raw_missing):
        raise ReviewError("missing_documents must be an array of document ids")
    if len(set(raw_missing)) != len(raw_missing):
        raise ReviewError("missing_documents lists a document twice")
    for document_id in raw_missing:
        if document_id not in evidence.corpus_ids:
            raise ReviewError(f"missing_documents: {document_id!r} is not a corpus document")
        if document_id in evidence.draft_documents:
            raise ReviewError(f"missing_documents: {document_id} already has a draft grade; use document_grades")

    proposed = data.get("proposed_query")
    if proposed is not None:
        if not isinstance(proposed, dict) or not isinstance(proposed.get("text"), str) or not proposed["text"].strip():
            raise ReviewError("proposed_query must be null or an object with a non-empty text")
    notes = data.get("notes")
    if not isinstance(notes, str) or not notes.strip():
        raise ReviewError("notes must state what you checked and what you changed")

    if verdict == "accept":
        if document_grades or passage_grades or raw_missing or proposed is not None:
            raise ReviewError("accept means you changed nothing: leave every grade list and proposed_query empty")
    elif verdict == "fix_grades":
        if not document_grades and not passage_grades and not raw_missing:
            raise ReviewError("fix_grades needs at least one grade change, missing document, or evidence change")
        if proposed is not None:
            raise ReviewError("use fix_query for a rewritten query")
    elif verdict == "fix_query":
        if proposed is None:
            raise ReviewError("fix_query needs a proposed_query")
        # The prompt asks for the rewrite "and its full judgments": those are
        # the reviewer's drafts for the rewritten query, recorded but never
        # applied to the current one (apply-review changes nothing for a
        # fix_query). The pooled pairs are adjudicated instead (D-0121).
    else:  # reject, needs_adjudication
        if document_grades or passage_grades or raw_missing or proposed is not None:
            raise ReviewError(f"{verdict} carries no grades, missing documents, or rewrite")

    if document_grades and not passage_grades:
        # Every changed document needs its evidence graded, else apply-review
        # would keep the drafter's passage grades under a new grade.
        raise ReviewError("a document grade needs the passage grades behind it")

    return canonical_row(
        {
            "query_id": evidence.query_id,
            "verdict": verdict,
            "query_checks": checks,
            "document_grades": document_grades,
            "passage_grades": passage_grades,
            "missing_documents": list(raw_missing),
            "proposed_query": proposed,
            "notes": notes,
        }
    )


def _model_parts(identity: str) -> set[str]:
    model = identity.split(":", 1)[1].rsplit("@", 1)[0].lower()
    return {model, model.rsplit("/", 1)[-1]}


def check_reviewer(reviewed_by: str, model_alias: str) -> None:
    """ADR-0026: a pinned reviewer identity, never a moving alias."""

    if not _LLM_ID.match(reviewed_by):
        raise ReviewError("--reviewed-by must be llm:<model-id>@<YYYY-MM-DD> (or another pinned revision)")
    revision = reviewed_by.rsplit("@", 1)[1]
    if revision in {model_alias, "latest", "main", "default"}:
        raise ReviewError("--reviewed-by needs a pinned revision, not the endpoint alias")


def check_self_review(reviewed_by: str, drafted_by: tuple[str, ...]) -> None:
    """A model never verifies its own draft, nor one of its own family (ADR-0026)."""

    reviewer = _model_parts(reviewed_by)
    for identity in drafted_by:
        if not identity.startswith("llm:"):
            continue  # a tool draft has no model family
        if reviewer & _model_parts(identity):
            raise ReviewError(
                f"{reviewed_by} is the drafter's model family ({identity}); a different model family must review"
            )


@dataclass
class ReviewContext:
    prompt: ReviewPrompt
    client: ChatClient | None
    model: str
    reviewed_by: str
    # Not read by the workers or the log: a review of questions has none.
    set_id: str = ""
    base_set_id: str = ""
    split: str = ""
    max_attempts: int = 3


def cache_key(context: ReviewContext, evidence: QueryEvidence) -> str:
    material = {
        "prompt_version": context.prompt.version,
        "prompt_sha256": context.prompt.sha256,
        "reviewed_by": context.reviewed_by,
        "model": context.model,
        "query_id": evidence.query_id,
        "message_sha256": hashlib.sha256(evidence.message.encode("utf-8")).hexdigest(),
    }
    return hashlib.sha256(json.dumps(material, sort_keys=True).encode("utf-8")).hexdigest()


def load_cache(path: Path) -> dict[str, dict]:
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
            if "review" in row:
                cache[row["key"]] = row
    return cache


def review_query(context: ReviewContext, evidence: QueryEvidence, parse=parse_review_reply) -> dict:
    messages = [
        {"role": "system", "content": context.prompt.text},
        {"role": "user", "content": evidence.message},
    ]
    last_error = ""
    last_reply: dict = {}
    for attempt in range(1, context.max_attempts + 1):
        completion = context.client.complete(messages)
        # Content-free shape of the last reply: enough to tell a truncation from
        # an empty answer or a model that replied in prose (D-0114 neighbour).
        last_reply = {
            "content_chars": len(completion.content or ""),
            "finish_reason": completion.finish_reason,
            "completion_tokens": (completion.usage or {}).get("completion_tokens"),
            "prompt_tokens": (completion.usage or {}).get("prompt_tokens"),
        }
        try:
            row = parse(completion.content, evidence)
        except ReviewError as exc:
            last_error = str(exc)
            messages = [
                *messages,
                {"role": "assistant", "content": completion.content},
                {"role": "user", "content": f"Invalid reply: {exc}. Reply again with the corrected JSON object only."},
            ]
            continue
        return {
            "query_id": evidence.query_id,
            "review": row,
            "attempts": attempt,
            "fingerprint": completion.fingerprint,
            "usage": completion.usage,
            "finish_reason": completion.finish_reason,
        }
    return {
        "query_id": evidence.query_id,
        "error": last_error,
        "attempts": context.max_attempts,
        "reply": last_reply,
    }


def canonical_row(row: dict) -> dict:
    """The row in the prompt-v1 key order, whatever the cache round-trip did."""

    ordered = {key: row[key] for key in ROW_KEYS}
    ordered["query_checks"] = {key: row["query_checks"][key] for key in QUERY_CHECK_KEYS}
    ordered["document_grades"] = [
        {key: item[key] for key in DOCUMENT_GRADE_KEYS} for item in row["document_grades"]
    ]
    ordered["passage_grades"] = [
        {key: item[key] for key in PASSAGE_GRADE_KEYS} for item in row["passage_grades"]
    ]
    return ordered


def with_copies(row: dict, first: dict[tuple[str, str], str], documents: dict[str, ReviewDocument]) -> dict:
    """A log row of one copy of each file, with the same entries for the other copies."""

    copies: dict[str, list[tuple[str, dict[str, str]]]] = {}
    for (query_id, document_id), asked in sorted(first.items()):
        if query_id == row["query_id"] and document_id != asked:
            twins = twin_passages(documents[asked].passages, documents[document_id].passages)
            copies.setdefault(asked, []).append((document_id, twins))
    if not copies:
        return row
    document_grades = []
    for item in row["document_grades"]:
        document_grades.append(item)
        for document_id, twins in copies.get(item["document_id"], []):
            evidence = [twins[pid] for pid in item["evidence_passage_ids"]]
            document_grades.append(item | {"document_id": document_id, "evidence_passage_ids": evidence})
    every_copy = [twins for group in copies.values() for _, twins in group]
    passage_grades = []
    for item in row["passage_grades"]:
        pid = item["passage_id"]
        passage_grades.append(item)
        passage_grades.extend(item | {"passage_id": twins[pid]} for twins in every_copy if pid in twins)
    return row | {"document_grades": document_grades, "passage_grades": passage_grades}


def run_reviews(
    context: ReviewContext,
    evidences: list[QueryEvidence],
    cache_path: Path,
    workers: int = 1,
    progress=None,
    parse=parse_review_reply,
) -> dict:
    if not 1 <= workers <= MAX_WORKERS:
        raise ReviewError(f"workers must be in 1..{MAX_WORKERS}")
    cache_path.parent.mkdir(parents=True, exist_ok=True)
    cache = load_cache(cache_path)
    todo = []
    for evidence in evidences:
        key = cache_key(context, evidence)
        if key not in cache:
            todo.append((key, evidence))
    lock = threading.Lock()
    counts = Counter()

    def work(item):
        key, evidence = item
        try:
            result = review_query(context, evidence, parse)
        except FatalClientError:
            # The endpoint refused the run (auth or credits); every remaining
            # request would fail the same way. Record nothing and stop.
            raise
        except ClientError as exc:
            result = {"query_id": evidence.query_id, "error": str(exc), "attempts": 0}
        result["key"] = key
        with lock:
            with cache_path.open("a", encoding="utf-8", newline="\n") as sink:
                sink.write(json.dumps(result, ensure_ascii=False, sort_keys=True) + "\n")
                sink.flush()
        return result

    with ThreadPoolExecutor(max_workers=max(1, workers)) as pool:
        futures = [pool.submit(work, item) for item in todo]
        for done, future in enumerate(as_completed(futures), 1):
            try:
                result = future.result()
            except FatalClientError:
                pool.shutdown(wait=False, cancel_futures=True)
                raise
            counts["ok" if "review" in result else "failed"] += 1
            if progress is not None and (done % 10 == 0 or done == len(futures)):
                print(f"reviewed {done}/{len(futures)} (failed {counts['failed']})", file=progress, flush=True)
    return {"cached": len(evidences) - len(todo), "requested": len(todo), "ok": counts["ok"], "failed": counts["failed"]}


def write_rows(output: Path, rows: list[dict]) -> None:
    """A log that ``qrels-drafter apply-review`` reads."""

    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("w", encoding="utf-8", newline="\n") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")


def write_log(
    context: ReviewContext,
    evidences: list[QueryEvidence],
    cache_path: Path,
    output: Path,
    canonical=canonical_row,
) -> dict:
    """Write the prompt-v1 log rows from the cache (no model call)."""

    cache = load_cache(cache_path)
    rows, missing, fingerprints = [], [], set()
    verdicts = Counter()
    for evidence in sorted(evidences, key=lambda item: item.query_id):
        entry = cache.get(cache_key(context, evidence))
        if entry is None or "review" not in entry:
            missing.append(evidence.query_id)
            continue
        try:
            row = canonical(entry["review"])
        except (KeyError, TypeError) as exc:
            raise ReviewError(f"{cache_path.name}: malformed cached review for {evidence.query_id}") from exc
        rows.append(row)
        verdicts[row["verdict"]] += 1
        if entry.get("fingerprint"):
            fingerprints.add(entry["fingerprint"])
    write_rows(output, rows)
    return {
        "reviewed_queries": len(rows),
        "missing_queries": len(missing),
        "missing_sample": missing[:20],
        "verdict_counts": {verdict: verdicts[verdict] for verdict in VERDICTS},
        "complete": not missing,
        "reviewer": context.reviewed_by,
        "prompt_version": context.prompt.version,
        "prompt_sha256": context.prompt.sha256,
        "system_fingerprints": sorted(fingerprints),
    }
