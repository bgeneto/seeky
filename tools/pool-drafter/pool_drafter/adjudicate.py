"""Adjudicate the relevance disputes a prompt-v1 review leaves behind.

``qrels-drafter apply-review`` turns a reviewer's changed grade into the
reviewer's own draft and leaves a ``needs_adjudication`` query untouched, so
those records are still undecided and cannot be published (SPEC-0004 §5.5: a
disagreement entering a frozen set is adjudicated). This module asks a third
model, outside the drafter's and the reviewer's families, for the final grade
of exactly those records, one self-contained request per ``(query, document)``
pair:

- ``changed_grade``: a ``fix_grades`` row whose document grade differs from
  the draft's; the prompt carries the draft grade and reason, the reviewer's
  grade and reason, and the reviewer's query-level evidence.
- ``needs_adjudication``: every still-draft document of a query the reviewer
  declared undecidable; the prompt carries the draft grade and reason and the
  reviewer's statement of what is unclear.
- ``fix_query``: the reviewer found the query invalid or ambiguous and
  proposed a rewrite with its own drafts. Neither the rewrite nor its grades
  are applied to the current query, so its still-draft documents are
  adjudicated like a ``needs_adjudication`` query and the rewrite is carried
  in the prompt for context (D-0121).

The reply is either a final grade 0-3 or ``unjudgeable``; an unjudgeable pair
stays undecided and is never turned into a grade 0. Replies are cached in
``adjudication-responses.jsonl`` and validated before they are kept, so the run
resumes and an invalid reply is retried with a correction.

``apply-adjudication`` writes a **new** qrels directory from a pool directory:
the final grade, the adjudicator appended to ``verified_by``, the disputed
record's evidence and ``drafted_by`` preserved, and the still-draft passage
judgments behind a decided document verified too. It never edits the pool in
place. See the README for the provenance rule and its SPEC-0004 limit.
"""

from __future__ import annotations

import hashlib
import json
import re
import threading
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from datetime import date
from pathlib import Path

from .client import ChatClient, ClientError
from .draft import load_jsonl
from .review import DECIDED_STATES, ReviewDocument, ReviewLimits, filter_facts
from .replies import reply_objects

PROMPT_VERSION = "adjudication-v1"
DISPUTE_KINDS = ("changed_grade", "needs_adjudication")
ADJUDICATION_VERDICTS = ("adjudicated", "unjudgeable")
REVIEW_VERDICTS = ("accept", "fix_grades", "fix_query", "reject", "needs_adjudication")
ROW_KEYS = (
    "query_id",
    "document_id",
    "draft_grade",
    "review_grade",
    "adjudicated_grade",
    "verdict",
    "evidence_passage_ids",
    "notes",
)
CACHE = "adjudication-responses.jsonl"
MAX_WORKERS = 16  # the same ceiling as the drafter and the reviewer
PROVENANCE_STATES = ("draft", "verified", "adjudicated", "rejected")
# The two families that already spoke in the pool: the Thinking Machines drafter
# and a DeepSeek reviewer. The third decision must come from outside both.
BANNED_FAMILIES = ("thinkingmachines", "thinking-machines", "thinking machines", "inkling", "deepseek")
_ADJUDICATOR = re.compile(r"^llm:[^@\s]+@\d{4}-\d{2}-\d{2}$")
_REVIEWER = re.compile(r"^llm:[^@\s]+@\S+$")

ADJUDICATION_PROMPT = """ROLE
You are the third, independent relevance assessor for the Seeky Desktop Corpus
(SDC), the evaluation corpus of a local desktop search engine. Two other
models have already spoken on this one (query, document) pair: a drafter and a
reviewer, and they disagree or the reviewer could not decide. Your decision is
the final grade for that pair, and model choices for the product are made on
the ground truth it becomes. A wrong grade is costly: judge only from the text
you are given.

GROUND RULES
1. The two grades in this message are hypotheses, not evidence. Re-derive the
   grade from the document text and passages here. Never keep a grade because a
   model chose it.
2. Judge intent, not term overlap. A document that shares words with the query
   but does not satisfy what the user wants is not relevant; a document that
   satisfies it with different words is.
3. Work only from this message. Do not use outside knowledge about the
   fictional organisations, and do not reason about which retrieval system
   would find the document.
4. Unjudged means "absent", not "grade 0". A 0 is an explicit claim that you
   checked this document and it does not satisfy the intent.
5. If the text here does not let you decide, answer "unjudgeable" and state
   exactly what is missing. Never guess, and never answer 0 for a pair you
   cannot see.
6. The document's title or file name alone is not evidence; the body is.
7. Do not include chain-of-thought beyond the output fields.

RELEVANCE RUBRIC (SPEC-0004 section 5.5)
Document grades
  3  Directly satisfies the intent. For known_item: the intended item, or an
     explicitly relevant copy or version of it.
  2  Relevant and useful, but incomplete, superseded where recency matters, or
     only partly satisfies the intent.
  1  Topically related or marginally useful; does not satisfy the main intent.
  0  Checked and does not satisfy the intent, including any violation of the
     query's structured filters.
A document graded 2 or 3 needs at least one content-bearing evidence passage
from that document with its own positive passage grade. A heading, a boilerplate
line, or a bare reference number is not evidence unless the query is about
exactly that text. For exploratory queries, grade 2 and 3 documents carry
query-local snake_case subtopic labels.

WHAT YOU RECEIVE
- dispute.kind: "changed_grade" (the reviewer changed the draft grade) or
  "needs_adjudication" (the reviewer could not decide, so the draft stands;
  a fix_query query is adjudicated the same way, with its rewrite in
  review.proposed_query).
- query: the intent, its category, language, and its structured filters.
- document: the only document you may judge, with its canonical passages and
  the current passage grades.
- draft: the original draft grade and, when recorded, its reason.
- review: the reviewer's verdict, query checks, notes, and, for
  changed_grade, the grade and reason it proposes. A false check or an unclear
  note is information, not a verdict to confirm.
- filters and filters_match: the query's structured filters as booleans for
  this document; a false filters_match is a grade 0.
No file path and no other document are available; do not name them.

OUTPUT
Return one JSON object and nothing else:
{"query_id": "...", "document_id": "...",
 "verdict": "adjudicated | unjudgeable",
 "grade": 0, "reason": "one sentence citing the text you checked"}
- "adjudicated": grade is an integer from 0 to 3, the final grade for the pair.
- "unjudgeable": grade is null, and the reason states exactly what is unclear.
"""


class AdjudicationError(ValueError):
    """The input, the pool, or the model reply is not a valid adjudication."""


@dataclass(frozen=True)
class AdjudicationPrompt:
    version: str
    text: str
    sha256: str


def load_adjudication_prompt() -> AdjudicationPrompt:
    """The versioned adjudication instruction and its hash."""

    return AdjudicationPrompt(
        PROMPT_VERSION,
        ADJUDICATION_PROMPT,
        hashlib.sha256((ADJUDICATION_PROMPT + "\n").encode("utf-8")).hexdigest(),
    )


def _model_parts(identity: str) -> set[str]:
    model = identity.split(":", 1)[1].rsplit("@", 1)[0].lower()
    return {model, model.rsplit("/", 1)[-1]}


def check_adjudicator(adjudicated_by: str, model_alias: str | None = None) -> None:
    """A pinned date revision, outside the Thinking Machines and DeepSeek families.

    ADR-0026 forbids a model from deciding a record its own family already
    handled. The drafter is 'thinkingmachines/Inkling-2-Mini' and the review
    that left these disputes ran on a DeepSeek model, so neither family may
    adjudicate them.
    """

    if not _ADJUDICATOR.match(adjudicated_by):
        raise AdjudicationError("--adjudicated-by must be llm:<model-id>@<YYYY-MM-DD>")
    revision = adjudicated_by.rsplit("@", 1)[1]
    if revision in {"latest", "main", "default"} or (model_alias and revision == model_alias):
        raise AdjudicationError("--adjudicated-by needs a pinned date, not the endpoint alias")
    try:
        date.fromisoformat(revision)
    except ValueError as exc:
        raise AdjudicationError("--adjudicated-by must end in a real YYYY-MM-DD date") from exc
    for part in _model_parts(adjudicated_by):
        for family in BANNED_FAMILIES:
            if part == family or part.startswith(family):
                raise AdjudicationError(
                    f"{adjudicated_by} is in the {family!r} family, which already spoke on this pool; "
                    "a model outside the Thinking Machines and DeepSeek families must adjudicate"
                )


def check_reviewed_by(reviewed_by: str) -> None:
    """The v1 reviewer identity recorded as a participant, when one is given."""

    if not _REVIEWER.match(reviewed_by):
        raise AdjudicationError("--reviewed-by must be llm:<model-id>@<revision>")


def _grade(value: object, where: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or not 0 <= value <= 3:
        raise AdjudicationError(f"{where} must be an integer grade from 0 to 3")
    return value


@dataclass(frozen=True)
class Dispute:
    query_id: str
    document_id: str
    kind: str
    draft_grade: int
    review_grade: int | None
    draft_reason: str
    review: dict | None  # the prompt-v1 document_grades entry, for changed_grade
    review_row: dict  # the whole prompt-v1 log row
    from_reject: bool = False  # the row came from the reject log (D-0118)


@dataclass
class AdjudicationPlan:
    disputes: list[Dispute]
    set_id: str | None
    drafted_by: tuple[str, ...]
    skipped_verdicts: dict[str, int]
    decided_documents: int


def load_draft_reasons(pool_dir: Path) -> dict[tuple[str, str], str]:
    """The drafter's one-line reasons from the pool response cache, if kept.

    A qrel row has no reason field (SPEC-0004 §4.6), so the original reason is
    read from ``responses.jsonl`` when the pool directory still holds it. A
    missing cache is not an error: the prompt then says the reason was not
    recorded.
    """

    path = pool_dir / "responses.jsonl"
    reasons: dict[tuple[str, str], str] = {}
    if not path.exists():
        return reasons
    try:
        with path.open(encoding="utf-8") as handle:
            for line in handle:
                if not line.strip():
                    continue
                try:
                    row = json.loads(line)
                except json.JSONDecodeError:
                    continue  # a torn last line from an interrupted run
                judgment = row.get("judgment")
                query_id, document_id = row.get("query_id"), row.get("document_id")
                if isinstance(judgment, dict) and isinstance(query_id, str) and isinstance(document_id, str):
                    reason = judgment.get("reason")
                    reasons[(query_id, document_id)] = reason if isinstance(reason, str) else ""
    except OSError as exc:
        raise AdjudicationError(f"cannot read {path}: {exc}") from exc
    return reasons


def _pool_state(row: dict, where: str) -> str:
    provenance = row.get("provenance")
    state = provenance.get("state") if isinstance(provenance, dict) else None
    if state not in PROVENANCE_STATES:
        raise AdjudicationError(f"{where}: judgment without a known provenance state")
    drafted_by = provenance.get("drafted_by")
    if not isinstance(drafted_by, str) or not drafted_by:
        raise AdjudicationError(f"{where}: judgment without drafted_by")
    return state


def index_pool_rows(
    document_rows: list[dict], passage_rows: list[dict]
) -> tuple[dict[tuple[str, str], dict], dict[tuple[str, str], list[dict]]]:
    """Validate the pool's draft rows and index them by pair and document."""

    documents: dict[tuple[str, str], dict] = {}
    for number, row in enumerate(document_rows, 1):
        where = f"qrels.draft.documents.jsonl:{number}"
        if not isinstance(row, dict):
            raise AdjudicationError(f"{where}: row must be an object")
        query_id, document_id = row.get("query_id"), row.get("document_id")
        if not isinstance(query_id, str) or not isinstance(document_id, str):
            raise AdjudicationError(f"{where}: query_id and document_id must be strings")
        _grade(row.get("grade"), f"{where} ({query_id}/{document_id})")
        _pool_state(row, where)
        key = (query_id, document_id)
        if key in documents:
            raise AdjudicationError(f"{where}: {query_id}/{document_id} is listed twice")
        documents[key] = row
    passages: dict[tuple[str, str], list[dict]] = {}
    for number, row in enumerate(passage_rows, 1):
        where = f"qrels.draft.passages.jsonl:{number}"
        if not isinstance(row, dict):
            raise AdjudicationError(f"{where}: row must be an object")
        query_id, document_id, passage_id = row.get("query_id"), row.get("document_id"), row.get("passage_id")
        if not all(isinstance(item, str) for item in (query_id, document_id, passage_id)):
            raise AdjudicationError(f"{where}: query_id, document_id, and passage_id must be strings")
        _grade(row.get("grade"), f"{where} ({query_id}/{passage_id})")
        _pool_state(row, where)
        passages.setdefault((query_id, document_id), []).append(row)
    return documents, passages


def plan_adjudication(
    document_rows: list[dict],
    passage_rows: list[dict],
    review_rows: list[dict],
    queries: dict[str, dict],
    reasons: dict[tuple[str, str], str],
    reject_rows: tuple[dict, ...] | list[dict] = (),
) -> AdjudicationPlan:
    """Select exactly the disputed records of an applied prompt-v1 review.

    A ``fix_grades`` entry contributes each document whose ``grade`` differs
    from its ``draft_grade``; a ``needs_adjudication`` query contributes every
    document it still has in ``state: draft``. A selected record that is no
    longer a draft, or a log that disagrees with the pool, is refused: the
    tool adjudicates disputes, never decided or unknown records.

    ``reject_rows`` (the log `sdc_v2 filter-review` kept out of apply-review,
    D-0116/D-0118) contribute every pooled document the reviewer graded
    implicitly by rejecting the query: review_grade 0 for each draft document
    whose draft grade is above 0. The third family decides that grade, so a
    rejected query never loses its carried judgments and every pooled pair
    still gets an explicit judgment before publication.
    """

    documents, _ = index_pool_rows(document_rows, passage_rows)
    entries: list[dict] = []
    seen: set[str] = set()
    for number, row in enumerate(review_rows, 1):
        where = f"review-log:{number}"
        if not isinstance(row, dict):
            raise AdjudicationError(f"{where}: row must be an object")
        query_id = row.get("query_id")
        if query_id not in queries:
            raise AdjudicationError(f"{where}: {query_id!r} is not a query of this judgment set")
        if query_id in seen:
            raise AdjudicationError(f"{where}: query {query_id} is reviewed twice")
        verdict = row.get("verdict")
        if verdict not in REVIEW_VERDICTS:
            raise AdjudicationError(f"{where}: unknown verdict {verdict!r}")
        if not isinstance(row.get("query_checks"), dict):
            raise AdjudicationError(f"{where}: query_checks must be an object")
        if not isinstance(row.get("notes"), str) or not row["notes"].strip():
            raise AdjudicationError(f"{where}: notes must state what the reviewer checked")
        if not isinstance(row.get("document_grades", []), list):
            raise AdjudicationError(f"{where}: document_grades must be a list")
        if verdict == "needs_adjudication" and row.get("document_grades"):
            raise AdjudicationError(f"{where}: needs_adjudication carries no grades")
        seen.add(query_id)
        entries.append(row)

    disputes: list[Dispute] = []
    drafted_by: set[str] = set()
    keys: set[tuple[str, str]] = set()
    skipped = Counter()
    decided_documents = sum(1 for row in documents.values() if row["provenance"]["state"] in DECIDED_STATES)
    for entry in sorted(entries, key=lambda item: item["query_id"]):
        query_id, verdict = entry["query_id"], entry["verdict"]
        if verdict not in ("fix_grades", "needs_adjudication", "fix_query"):
            skipped[verdict] += 1
            continue
        row_ids = sorted(key for key in documents if key[0] == query_id)
        if verdict in ("needs_adjudication", "fix_query"):
            draft_ids = [key for key in row_ids if documents[key]["provenance"]["state"] == "draft"]
            if verdict == "fix_query":
                # Nothing of the query is still draft: its pairs are already
                # decided, so the rewrite has nothing to dispute (D-0121).
                if not draft_ids:
                    skipped["fix_query_without_draft"] += 1
                    continue
                row_ids = draft_ids
            elif not row_ids:
                raise AdjudicationError(
                    f"{query_id}: {verdict} has no draft document left; the log is stale or already applied"
                )
            for key in row_ids:
                row = documents[key]
                state = row["provenance"]["state"]
                if state != "draft":
                    raise AdjudicationError(
                        f"{query_id}/{key[1]}: state {state!r} is not a dispute; only draft records are adjudicated"
                    )
                drafted_by.add(row["provenance"]["drafted_by"])
                disputes.append(
                    Dispute(
                        query_id=query_id,
                        document_id=key[1],
                        kind="needs_adjudication",
                        draft_grade=row["grade"],
                        review_grade=None,
                        draft_reason=reasons.get(key, ""),
                        review=None,
                        review_row=entry,
                    )
                )
            continue
        changed = 0
        for item in entry.get("document_grades", []):
            where = f"{query_id}: document_grades entry"
            if not isinstance(item, dict):
                raise AdjudicationError(f"{where} must be an object")
            document_id = item.get("document_id")
            if not isinstance(document_id, str):
                raise AdjudicationError(f"{where}: document_id must be a string")
            draft_grade = _grade(item.get("draft_grade"), f"{where} ({document_id}).draft_grade")
            review_grade = _grade(item.get("grade"), f"{where} ({document_id}).grade")
            if review_grade == draft_grade:
                continue  # an evidence-only change is not a grade dispute
            key = (query_id, document_id)
            if key in keys:
                raise AdjudicationError(f"{where}: {query_id}/{document_id} is changed twice")
            row = documents.get(key)
            if row is None:
                raise AdjudicationError(
                    f"{query_id}/{document_id}: the review log changes a pair the pool does not hold"
                )
            state = row["provenance"]["state"]
            if state != "draft":
                raise AdjudicationError(
                    f"{query_id}/{document_id}: state {state!r} is not a dispute; only draft records are adjudicated"
                )
            if row["grade"] not in (draft_grade, review_grade):
                raise AdjudicationError(
                    f"{query_id}/{document_id}: the pool grade {row['grade']} is neither the draft's {draft_grade} "
                    f"nor the reviewer's {review_grade}; apply the review to this pool first"
                )
            reason = item.get("reason")
            if not isinstance(reason, str) or not reason.strip():
                raise AdjudicationError(f"{query_id}/{document_id}: the review log entry needs a reason")
            keys.add(key)
            drafted_by.add(row["provenance"]["drafted_by"])
            disputes.append(
                Dispute(
                    query_id=query_id,
                    document_id=document_id,
                    kind="changed_grade",
                    draft_grade=draft_grade,
                    review_grade=review_grade,
                    draft_reason=reasons.get(key, ""),
                    review=item,
                    review_row=entry,
                )
            )
            changed += 1
        if not changed:
            skipped["fix_grades_without_grade_change"] += 1
    # D-0118: a filtered reject still needs a final grade for every pooled
    # document. The reviewer's implicit grade for a rejected query is 0 (none of
    # the listed documents answers it); the third family decides it, because a
    # reviewer cannot remove a query on pooled-only evidence and publication
    # refuses an unjudged pooled pair.
    rejected: dict[str, dict] = {}
    for number, row in enumerate(reject_rows, 1):
        where = f"rejects:{number}"
        if not isinstance(row, dict):
            raise AdjudicationError(f"{where}: row must be an object")
        query_id = row.get("query_id")
        if query_id not in queries:
            raise AdjudicationError(f"{where}: {query_id!r} is not a query of this judgment set")
        if row.get("verdict") != "reject":
            raise AdjudicationError(f"{where}: only reject rows belong in the reject log")
        if query_id in seen:
            raise AdjudicationError(f"{where}: {query_id} is also in the applied log")
        if query_id in rejected:
            raise AdjudicationError(f"{where}: {query_id} is rejected twice")
        if not isinstance(row.get("query_checks"), dict):
            raise AdjudicationError(f"{where}: query_checks must be an object")
        if not isinstance(row.get("notes"), str) or not row["notes"].strip():
            raise AdjudicationError(f"{where}: notes must state what the reviewer checked")
        rejected[query_id] = row
    for query_id in sorted(rejected):
        entry = rejected[query_id]
        row_ids = sorted(key for key in documents if key[0] == query_id)
        if not row_ids:
            skipped["reject_without_draft_document"] += 1
            continue
        for key in row_ids:
            row = documents[key]
            state = row["provenance"]["state"]
            if state != "draft":
                raise AdjudicationError(
                    f"{query_id}/{key[1]}: state {state!r} is not a dispute; only draft records are adjudicated"
                )
            if row["grade"] == 0:
                skipped["reject_grade_already_zero"] += 1
                continue
            drafted_by.add(row["provenance"]["drafted_by"])
            disputes.append(
                Dispute(
                    query_id=query_id,
                    document_id=key[1],
                    kind="changed_grade",
                    draft_grade=row["grade"],
                    review_grade=0,
                    draft_reason=reasons.get(key, ""),
                    review={
                        "document_id": key[1],
                        "draft_grade": row["grade"],
                        "grade": 0,
                        "evidence_passage_ids": [],
                        "subtopic_labels": [],
                        "reason": entry["notes"],
                    },
                    review_row=entry,
                    from_reject=True,
                )
            )
    disputes.sort(key=lambda item: (item.query_id, item.document_id))
    return AdjudicationPlan(
        disputes=disputes,
        set_id=_pool_set_id(document_rows),
        drafted_by=tuple(sorted(drafted_by)),
        skipped_verdicts=dict(sorted(skipped.items())),
        decided_documents=decided_documents,
    )


def _pool_set_id(document_rows: list[dict]) -> str | None:
    set_ids = {row.get("judgment_set_id") for row in document_rows if isinstance(row.get("judgment_set_id"), str)}
    if len(set_ids) > 1:
        raise AdjudicationError(f"the pool mixes judgment sets {sorted(set_ids)}")
    return set_ids.pop() if set_ids else None


@dataclass(frozen=True)
class DisputeEvidence:
    dispute: Dispute
    message: str  # the user message: one deterministic JSON object
    document_passages: frozenset[str]
    require_evidence: bool = False


def _scope_note() -> list[str]:
    return [
        "Adjudicate exactly one (query, document) pair of the SDC judgment set. Everything you may use is in this message.",
        "You have no file access: the document text, the passages, the draft grade, and the reviewer's row below are the whole input.",
        "Documents not listed here are not available to you; do not judge or name them.",
        "Return one JSON object (not a JSON Lines list) and nothing else.",
    ]


def build_evidence(
    *,
    dispute: Dispute,
    query: dict,
    document: ReviewDocument,
    passage_rows: list[dict],
    set_id: str,
    base_set_id: str,
    split: str,
    limits: ReviewLimits,
    include_filename: bool = False,
    require_evidence: bool = False,
    rubric_note: tuple[str, ...] = (),
) -> DisputeEvidence:
    """One self-contained request for one disputed pair (deterministic and bounded)."""

    meta = document.metadata
    facts = filter_facts(query.get("filters"), meta)
    grades = {row["passage_id"]: row["grade"] for row in passage_rows if row["document_id"] == document.document_id}
    review = None
    if dispute.review is not None:
        review = {
            "draft_grade": dispute.review["draft_grade"],
            "grade": dispute.review["grade"],
            "evidence_passage_ids": list(dispute.review.get("evidence_passage_ids") or []),
            "subtopic_labels": list(dispute.review.get("subtopic_labels") or []),
            "reason": dispute.review["reason"],
        }
    payload = {
        "scope": _scope_note(),
        **({"set_rubric": list(rubric_note)} if rubric_note else {}),
        "prompt_version": PROMPT_VERSION,
        "judgment_set": {"id": set_id, "base_set_id": base_set_id, "split": split},
        "dispute": {"kind": dispute.kind, "query_id": dispute.query_id, "document_id": dispute.document_id},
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
        "document": {
            "document_id": document.document_id,
            "title": document.title,
            # A filename_partial query names the file; without its relative
            # path a third family cannot tell a same-titled sibling from the
            # requested copy (D-0122). Only the unjudgeable retry asks for it.
            **(
                {"filename": meta.get("relative_path")}
                if include_filename and meta.get("relative_path")
                else {}
            ),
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
            "text": document.text[: limits.document_chars],
            "text_truncated": len(document.text) > limits.document_chars,
            "passages": [
                {"passage_id": pid, "grade": grades.get(pid), "text": text[: limits.passage_chars]}
                for pid, text in document.passages
            ],
        },
        "draft": {
            "grade": dispute.draft_grade,
            "reason": dispute.draft_reason,
            "reason_recorded": bool(dispute.draft_reason),
        },
        "review": {
            "verdict": dispute.review_row["verdict"],
            "query_checks": dispute.review_row["query_checks"],
            "notes": dispute.review_row["notes"],
            "document": review,
            **(
                {"proposed_query": dispute.review_row["proposed_query"]}
                if dispute.review_row.get("proposed_query") is not None
                else {}
            ),
        },
        "output": {
            "one_json_object": True,
            "fields": ["query_id", "document_id", "verdict", "grade"]
            + (["evidence_passage_ids"] if require_evidence else [])
            + ["reason"],
            "verdict_values": list(ADJUDICATION_VERDICTS),
            "grade_values": [0, 1, 2, 3],
            "grade_is_null_for": "unjudgeable",
            **(
                {
                    "evidence_passage_ids": "required for a grade 2 or 3: the passage ids of this document that carry the answer"
                }
                if require_evidence
                else {}
            ),
        },
    }
    return DisputeEvidence(
        dispute=dispute,
        message=json.dumps(payload, ensure_ascii=False),
        document_passages=frozenset(pid for pid, _ in document.passages),
        require_evidence=require_evidence,
    )


def parse_adjudication_reply(content: str, evidence: DisputeEvidence) -> dict:
    """Parse and validate one reply; raise AdjudicationError with a correction."""

    dispute = evidence.dispute
    data = None
    for candidate in reply_objects(content):
        try:
            parsed = json.loads(candidate)
        except json.JSONDecodeError:
            continue
        if isinstance(parsed, dict):
            data = parsed
            break
    if data is None:
        raise AdjudicationError("reply with one JSON object only")
    if data.get("query_id") != dispute.query_id:
        raise AdjudicationError(f"query_id must be {dispute.query_id!r}")
    if data.get("document_id") != dispute.document_id:
        raise AdjudicationError(f"document_id must be {dispute.document_id!r}")
    verdict = data.get("verdict")
    if verdict not in ADJUDICATION_VERDICTS:
        raise AdjudicationError(f"verdict must be one of {list(ADJUDICATION_VERDICTS)}")
    grade = data.get("grade")
    if verdict == "adjudicated":
        _grade(grade, "grade")
    elif grade is not None:
        raise AdjudicationError("unjudgeable must not carry a grade; a pair you cannot judge is not a 0")
    reason = data.get("reason")
    if not isinstance(reason, str) or not reason.strip():
        raise AdjudicationError("reason must cite what you checked in one sentence")
    evidence_ids = data.get("evidence_passage_ids", [])
    if not isinstance(evidence_ids, list) or not all(isinstance(item, str) for item in evidence_ids):
        raise AdjudicationError("evidence_passage_ids must be an array of passage ids")
    unknown = [item for item in evidence_ids if item not in evidence.document_passages]
    if unknown:
        raise AdjudicationError(
            f"evidence_passage_ids: {unknown[0]!r} is not a passage of this document"
        )
    if verdict == "adjudicated" and grade >= 2 and evidence.require_evidence and not evidence_ids:
        raise AdjudicationError(
            "a grade 2 or 3 must cite at least one evidence_passage_ids entry from this document"
        )
    return canonical_row(
        {
            "query_id": dispute.query_id,
            "document_id": dispute.document_id,
            "draft_grade": dispute.draft_grade,
            "review_grade": dispute.review_grade,
            "adjudicated_grade": grade if verdict == "adjudicated" else None,
            "verdict": verdict,
            "evidence_passage_ids": evidence_ids,
            "notes": reason,
        }
    )


def canonical_row(row: dict) -> dict:
    """The adjudication row in its fixed key order."""

    ordered = {key: row[key] for key in ROW_KEYS if key in row}
    ordered.setdefault("evidence_passage_ids", [])
    return {key: ordered[key] for key in ROW_KEYS}


def check_self_adjudication(adjudicated_by: str, participants: tuple[str, ...]) -> None:
    """The adjudicator never decides a record it drafted or already verified."""

    adjudicator = _model_parts(adjudicated_by)
    for identity in participants:
        if not identity.startswith("llm:"):
            continue
        if adjudicator & _model_parts(identity):
            raise AdjudicationError(
                f"{adjudicated_by} already drafted the disputed record ({identity}); another model must adjudicate"
            )


@dataclass
class AdjudicationContext:
    prompt: AdjudicationPrompt
    client: ChatClient | None
    model: str
    adjudicated_by: str
    set_id: str
    base_set_id: str
    split: str
    max_attempts: int = 3


def cache_key(context: AdjudicationContext, evidence: DisputeEvidence) -> str:
    material = {
        "prompt_version": context.prompt.version,
        "prompt_sha256": context.prompt.sha256,
        "adjudicated_by": context.adjudicated_by,
        "model": context.model,
        "query_id": evidence.dispute.query_id,
        "document_id": evidence.dispute.document_id,
        "kind": evidence.dispute.kind,
        "draft_grade": evidence.dispute.draft_grade,
        "review_grade": evidence.dispute.review_grade,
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
            if "adjudication" in row:
                cache[row["key"]] = row
    return cache


def adjudicate_pair(context: AdjudicationContext, evidence: DisputeEvidence) -> dict:
    messages = [
        {"role": "system", "content": context.prompt.text},
        {"role": "user", "content": evidence.message},
    ]
    last_error = ""
    last_reply: dict = {}
    for attempt in range(1, context.max_attempts + 1):
        completion = context.client.complete(messages)
        # Content-free shape of the last reply: enough to tell a truncation
        # from an empty answer or a model that replied in prose.
        last_reply = {
            "content_chars": len(completion.content or ""),
            "finish_reason": completion.finish_reason,
            "completion_tokens": (completion.usage or {}).get("completion_tokens"),
            "prompt_tokens": (completion.usage or {}).get("prompt_tokens"),
        }
        try:
            row = parse_adjudication_reply(completion.content, evidence)
        except AdjudicationError as exc:
            last_error = str(exc)
            messages = [
                *messages,
                {"role": "assistant", "content": completion.content},
                {"role": "user", "content": f"Invalid reply: {exc}. Reply again with the corrected JSON object only."},
            ]
            continue
        return {
            "query_id": evidence.dispute.query_id,
            "document_id": evidence.dispute.document_id,
            "adjudication": row,
            "attempts": attempt,
            "fingerprint": completion.fingerprint,
            "usage": completion.usage,
        }
    return {
        "query_id": evidence.dispute.query_id,
        "document_id": evidence.dispute.document_id,
        "error": last_error,
        "attempts": context.max_attempts,
        "reply": last_reply,
    }


def run_adjudications(
    context: AdjudicationContext,
    evidences: list[DisputeEvidence],
    cache_path: Path,
    workers: int = 1,
    progress=None,
) -> dict:
    if not 1 <= workers <= MAX_WORKERS:
        raise AdjudicationError(f"workers must be in 1..{MAX_WORKERS}")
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
            result = adjudicate_pair(context, evidence)
        except FatalClientError:
            # Auth or credits: every remaining dispute would fail identically.
            raise
        except ClientError as exc:
            result = {
                "query_id": evidence.dispute.query_id,
                "document_id": evidence.dispute.document_id,
                "error": str(exc),
                "attempts": 0,
            }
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
            counts["ok" if "adjudication" in result else "failed"] += 1
            if progress is not None and (done % 10 == 0 or done == len(futures)):
                print(f"adjudicated {done}/{len(futures)} (failed {counts['failed']})", file=progress, flush=True)
    return {"cached": len(evidences) - len(todo), "requested": len(todo), "ok": counts["ok"], "failed": counts["failed"]}


def merge_log_rows(log_path: Path, decisions: dict[tuple[str, str], dict]) -> dict:
    """Replace the re-adjudicated pairs' rows and rewrite the log in pair order."""

    rows = load_adjudication_rows(log_path)
    merged = []
    replaced = 0
    for row in rows:
        key = (row["query_id"], row["document_id"])
        if key in decisions:
            merged.append(canonical_row(decisions[key]))
            replaced += 1
        else:
            merged.append(row)
    merged.sort(key=lambda row: (row["query_id"], row["document_id"]))
    text = "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in merged)
    temporary = log_path.with_name(log_path.name + ".tmp")
    temporary.write_text(text, encoding="utf-8", newline="\n")
    temporary.replace(log_path)
    return {
        "replaced": replaced,
        "unjudgeable": sum(1 for row in merged if row["verdict"] == "unjudgeable"),
    }


def write_log(
    context: AdjudicationContext, evidences: list[DisputeEvidence], cache_path: Path, output: Path
) -> dict:
    """Write the adjudication log rows from the cache (no model call)."""

    cache = load_cache(cache_path)
    rows, missing, fingerprints = [], [], set()
    verdicts = Counter()
    for evidence in sorted(evidences, key=lambda item: (item.dispute.query_id, item.dispute.document_id)):
        entry = cache.get(cache_key(context, evidence))
        if entry is None or "adjudication" not in entry:
            missing.append([evidence.dispute.query_id, evidence.dispute.document_id])
            continue
        try:
            row = canonical_row(entry["adjudication"])
        except (KeyError, TypeError) as exc:
            raise AdjudicationError(
                f"{cache_path.name}: malformed cached adjudication for "
                f"{evidence.dispute.query_id}/{evidence.dispute.document_id}"
            ) from exc
        rows.append(row)
        verdicts[row["verdict"]] += 1
        if entry.get("fingerprint"):
            fingerprints.add(entry["fingerprint"])
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("w", encoding="utf-8", newline="\n") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")
    unjudgeable = [row["query_id"] + "/" + row["document_id"] for row in rows if row["verdict"] == "unjudgeable"]
    return {
        "adjudicated_pairs": len(rows),
        "missing_pairs": len(missing),
        "missing_sample": missing[:20],
        "unjudgeable_pairs": unjudgeable,
        "verdict_counts": {verdict: verdicts[verdict] for verdict in ADJUDICATION_VERDICTS},
        "complete": not missing and not unjudgeable,
        "adjudicator": context.adjudicated_by,
        "prompt_version": context.prompt.version,
        "prompt_sha256": context.prompt.sha256,
        "system_fingerprints": sorted(fingerprints),
    }


# --- apply -----------------------------------------------------------------


def load_adjudication_rows(path: Path) -> list[dict]:
    """The adjudication log rows, validated against the fixed schema."""

    try:
        rows = load_jsonl(path)
    except OSError as exc:
        raise AdjudicationError(f"cannot read {path}: {exc}") from exc
    seen: set[tuple[str, str]] = set()
    for number, row in enumerate(rows, 1):
        where = f"{path.name}:{number}"
        if not isinstance(row, dict):
            raise AdjudicationError(f"{where}: row must be an object")
        missing = [key for key in ROW_KEYS if key not in row and key != "evidence_passage_ids"]
        if missing:
            raise AdjudicationError(f"{where}: missing field(s) {missing}")
        row.setdefault("evidence_passage_ids", [])
        extra = sorted(set(row) - set(ROW_KEYS))
        if extra:
            raise AdjudicationError(f"{where}: unexpected field(s) {extra}")
        query_id, document_id = row["query_id"], row["document_id"]
        if not isinstance(query_id, str) or not isinstance(document_id, str):
            raise AdjudicationError(f"{where}: query_id and document_id must be strings")
        key = (query_id, document_id)
        if key in seen:
            raise AdjudicationError(f"{where}: {query_id}/{document_id} is adjudicated twice")
        seen.add(key)
        _grade(row["draft_grade"], f"{where}.draft_grade")
        if row["review_grade"] is not None:
            _grade(row["review_grade"], f"{where}.review_grade")
        if row["verdict"] not in ADJUDICATION_VERDICTS:
            raise AdjudicationError(f"{where}: verdict must be one of {list(ADJUDICATION_VERDICTS)}")
        if row["verdict"] == "adjudicated":
            _grade(row["adjudicated_grade"], f"{where}.adjudicated_grade")
        elif row["adjudicated_grade"] is not None:
            raise AdjudicationError(f"{where}: an unjudgeable row must not carry an adjudicated grade")
        if not isinstance(row["notes"], str) or not row["notes"].strip():
            raise AdjudicationError(f"{where}: notes must state what the adjudicator checked")
    return rows


def _write_jsonl(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="\n") as handle:
        for row in rows:
            handle.write(json.dumps(row, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n")


def _decide_provenance(provenance: dict, adjudicator: str, reviewed_by: str | None) -> str:
    """Mark one record adjudicated (when the schema allows it) or verified.

    SPEC-0004 §4.6 allows `adjudicated_by` only with `state: adjudicated`, and
    that state needs two distinct reviewers, neither of which is `drafted_by`.
    A `fix_grades` change is the reviewer's own draft after `apply-review`, so
    the reviewer cannot also verify it and only one participant remains: the
    record is then `verified` by the adjudicator and the two grades live in the
    adjudication log. With the v1 reviewer known (`--reviewed-by`) and not the
    row's drafter, both participants are recorded and the state is
    `adjudicated`.
    """

    drafted_by = provenance["drafted_by"]
    if drafted_by == adjudicator:
        raise AdjudicationError(f"{adjudicator} cannot adjudicate a record it drafted")
    verified = [item for item in provenance.get("verified_by") or [] if item != adjudicator]
    if reviewed_by and reviewed_by != drafted_by and reviewed_by not in verified:
        verified.append(reviewed_by)
    verified.append(adjudicator)
    if len(set(verified)) >= 2 and drafted_by not in verified:
        provenance["state"] = "adjudicated"
        provenance["adjudicated_by"] = adjudicator
    else:
        provenance["state"] = "verified"
        provenance["adjudicated_by"] = None
    provenance["verified_by"] = verified
    return provenance["state"]


def _evidence_for(row: dict, passage_rows: list[dict]) -> list[str]:
    if row["grade"] == 0:
        return []
    positive = sorted(item["passage_id"] for item in passage_rows if item["grade"] >= 1)
    return positive


def _apply_one(
    row: dict,
    entry: dict,
    passage_rows: list[dict],
    category: str | None,
    query_state: str | None,
    adjudicator: str,
    reviewed_by: str | None,
) -> None:
    key = (entry["query_id"], entry["document_id"])
    if entry["verdict"] != "adjudicated":
        return  # unjudgeable: the pair stays a draft, never a grade 0
    if row["grade"] != entry["draft_grade"] and row["grade"] != entry["review_grade"]:
        raise AdjudicationError(
            f"{key[0]}/{key[1]}: the pool grade {row['grade']} changed since adjudication "
            f"(draft {entry['draft_grade']}, review {entry['review_grade']}); re-run adjudicate"
        )
    row["grade"] = entry["adjudicated_grade"]
    if row["grade"] == 0:
        row["evidence_passage_ids"] = []
    elif row["grade"] >= 2:
        # The adjudicator may cite this document's passages directly; each one
        # then carries the answer, so a zero passage becomes positive (D-0133).
        # With no citation, keep the positive pool passages and fall back to
        # the document's own positive passages (which are decided below).
        passage_by_id = {item["passage_id"]: item for item in passage_rows}
        cited = [
            pid for pid in (entry.get("evidence_passage_ids") or [])
            if pid in passage_by_id
        ]
        if cited:
            for pid in cited:
                if passage_by_id[pid]["grade"] < 1:
                    passage_by_id[pid]["grade"] = 1
            row["evidence_passage_ids"] = cited
        else:
            positive = {item["passage_id"] for item in passage_rows if item["grade"] >= 1}
            kept = [pid for pid in (row.get("evidence_passage_ids") or []) if pid in positive]
            row["evidence_passage_ids"] = kept or _evidence_for(row, passage_rows)
        if not row["evidence_passage_ids"]:
            raise AdjudicationError(
                f"{key[0]}/{key[1]}: adjudicated grade {row['grade']} needs an evidence passage, "
                "and the document has no positive passage judgment to cite"
            )
    if category == "exploratory" and row["grade"] >= 2 and not row.get("subtopic_labels"):
        raise AdjudicationError(
            f"{key[0]}/{key[1]}: exploratory grade {row['grade']} needs subtopic labels, "
            "which an adjudication row cannot carry"
        )
    if query_state == "rejected":
        row["provenance"]["state"] = "rejected"
        row["provenance"]["adjudicated_by"] = None
        return
    _decide_provenance(row["provenance"], adjudicator, reviewed_by)
    for passage in passage_rows:
        if passage["provenance"]["state"] == "draft":
            _decide_provenance(passage["provenance"], adjudicator, reviewed_by)


def apply_adjudication(
    pool_dir: Path,
    adjudication_path: Path,
    output_dir: Path,
    adjudicated_by: str,
    reviewed_by: str | None = None,
    exclude_queries: Path | None = None,
) -> dict:
    """Write a new qrels directory with the adjudicated grades; never touch the pool."""

    check_adjudicator(adjudicated_by)
    if reviewed_by:
        check_reviewed_by(reviewed_by)
    pool_dir, output_dir = Path(pool_dir).resolve(), Path(output_dir).resolve()
    if pool_dir == output_dir:
        raise AdjudicationError("apply writes a new directory; the pool is never edited in place")
    documents_path = pool_dir / "qrels.draft.documents.jsonl"
    passages_path = pool_dir / "qrels.draft.passages.jsonl"
    for path in (documents_path, passages_path):
        if not path.exists():
            raise AdjudicationError(f"{pool_dir} holds no {path.name}")
    if output_dir.exists() and any(output_dir.iterdir()):
        raise AdjudicationError(f"{output_dir} is not empty; apply writes a fresh directory")
    document_rows = load_jsonl(documents_path)
    passage_rows = load_jsonl(passages_path)
    documents, passages = index_pool_rows(document_rows, passage_rows)
    entries = load_adjudication_rows(adjudication_path)
    by_key = {(row["query_id"], row["document_id"]): row for row in entries}
    unknown = sorted(set(by_key) - set(documents))
    excluded_queries: set[str] = set()
    if exclude_queries is not None:
        try:
            excluded_rows = [
                json.loads(line)
                for line in exclude_queries.read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
        except OSError as exc:
            raise AdjudicationError(f"cannot read {exclude_queries}: {exc}") from exc
        excluded_queries = {row["query_id"] for row in excluded_rows if isinstance(row, dict)}
        unknown = [pair for pair in unknown if pair[0] not in excluded_queries]
    if unknown:
        sample = [f"{query}/{document}" for query, document in unknown[:5]]
        raise AdjudicationError(f"the adjudication log names pairs the pool does not hold: {sample}")

    queries_path = pool_dir / "queries.draft.jsonl"
    query_rows = load_jsonl(queries_path) if queries_path.exists() else []
    query_by_id = {row.get("_id"): row for row in query_rows}
    categories: dict[str, str] = {}
    for row in document_rows:
        query = query_by_id.get(row["query_id"])
        if query is not None and isinstance(query.get("category"), str):
            categories[row["query_id"]] = query["category"]

    unresolved = []
    unresolved_queries: set[str] = set()
    applied = 0
    states = Counter()
    for key in sorted(documents):
        row = documents[key]
        entry = by_key.get(key)
        if row["provenance"]["state"] != "draft":
            if entry is not None:
                raise AdjudicationError(
                    f"{key[0]}/{key[1]}: state {row['provenance']['state']!r} is not a dispute; "
                    "only draft records are adjudicated"
                )
            continue
        if entry is None:
            unresolved.append(f"{key[0]}/{key[1]}: still draft, no adjudication row")
            unresolved_queries.add(key[0])
            continue
        if entry["verdict"] != "adjudicated":
            unresolved.append(f"{key[0]}/{key[1]}: unjudgeable")
            unresolved_queries.add(key[0])
            continue
        category = categories.get(key[0])
        query = query_by_id.get(key[0])
        query_state = query["provenance"]["state"] if query is not None else None
        _apply_one(row, entry, passages.get(key, []), category, query_state, adjudicated_by, reviewed_by)
        states[row["provenance"]["state"]] += 1
        applied += 1

    # A needs_adjudication query becomes decided only when every disputed
    # document of it was adjudicated; a fix_grades query is already decided.
    disputed_queries: dict[str, list[dict]] = {}
    for entry in entries:
        disputed_queries.setdefault(entry["query_id"], []).append(entry)
    for query_id, query in query_by_id.items():
        if query["provenance"]["state"] != "draft" or query_id in unresolved_queries:
            continue
        group = disputed_queries.get(query_id)
        if not group:
            continue
        if all(entry["verdict"] == "adjudicated" for entry in group):
            _decide_provenance(query["provenance"], adjudicated_by, reviewed_by)
            states[f"query:{query['provenance']['state']}"] += 1

    output_dir.mkdir(parents=True, exist_ok=True)
    for name in ("judgment-set.json",):
        source = pool_dir / name
        if source.exists():
            (output_dir / name).write_text(source.read_text(encoding="utf-8"), encoding="utf-8")
    _write_jsonl(output_dir / "qrels.draft.documents.jsonl", document_rows)
    _write_jsonl(output_dir / "qrels.draft.passages.jsonl", passage_rows)
    if query_rows:
        _write_jsonl(output_dir / "queries.draft.jsonl", query_rows)
    if (pool_dir / "pools.draft.jsonl").exists():
        (output_dir / "pools.draft.jsonl").write_bytes((pool_dir / "pools.draft.jsonl").read_bytes())
    summary = {
        "schema_version": 1,
        "adjudicator": adjudicated_by,
        "reviewed_by": reviewed_by,
        "source_pool": pool_dir.name,
        "adjudication_log": adjudication_path.name,
        "applied_pairs": applied,
        "unresolved": unresolved,
        "state_counts": {key: states[key] for key in sorted(states)},
        "complete": not unresolved,
    }
    (output_dir / "adjudication-summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n"
    )
    return summary
