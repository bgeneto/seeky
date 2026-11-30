"""Schema constants and row checks for the SPEC-0004 4.6 records.

The assembler repeats the structural rules it must not get wrong -- exact key
sets, grade bounds, evidence/grade coupling, provenance completeness, pool
uniqueness -- so that a corrupt input fails here with a precise line instead of
half-way through writing a set. ``sdc_generator judgments validate`` remains
the authority; :mod:`sdc_v2.check` runs it.
"""

from __future__ import annotations

import re
from typing import Any

from .errors import DUPLICATE, POOL_INVALID, PROVENANCE_INCOMPLETE, SCHEMA_INVALID, fail

SPLITS = ("dev", "test")
RECORD_STATES = ("draft", "verified", "adjudicated", "rejected")
ELIGIBLE_STATES = ("verified", "adjudicated")
ORIGINS = ("run", "known_target", "manual")
CATEGORIES = (
    "known_item",
    "conceptual",
    "exact_identifier",
    "cross_language",
    "needle_in_haystack",
    "exploratory",
    "mixed_semantic_metadata",
    "code_search",
    "filename_partial",
)

QUERY_KEYS = {
    "_id",
    "text",
    "language",
    "target_languages",
    "language_slice",
    "category",
    "configuration",
    "split",
    "filters",
    "provenance",
}
DOCUMENT_QREL_KEYS = {
    "judgment_set_id",
    "query_id",
    "document_id",
    "document_text_sha256",
    "grade",
    "evidence_passage_ids",
    "subtopic_labels",
    "provenance",
}
PASSAGE_QREL_KEYS = {
    "judgment_set_id",
    "query_id",
    "document_id",
    "passage_id",
    "passage_text_sha256",
    "grade",
    "evidence_spans",
    "provenance",
}
POOL_KEYS = {
    "query_id",
    "document_id",
    "passage_id",
    "origin",
    "run_id",
    "system_id",
    "rank",
    "corpus_hash",
}
PROVENANCE_KEYS = {"drafted_by", "verified_by", "state", "adjudicated_by"}
LLM_PROVENANCE_KEY = "llm_prompt_sha256"
TOOL_PROVENANCE_KEY = "tool_config_sha256"

_HEX = re.compile(r"^[0-9a-f]{64}$")
_HUMAN = re.compile(r"^human:\S+$")
_LLM = re.compile(r"^llm:[^@\s]+@\S+$")
_TOOL = re.compile(r"^tool:[^@\s]+@\S+$")
_LABEL = re.compile(r"^[a-z0-9]+(?:_[a-z0-9]+)*$")


def is_hex(value: Any) -> bool:
    return isinstance(value, str) and bool(_HEX.match(value))


def is_int(value: Any) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def is_reviewer(value: Any) -> bool:
    return isinstance(value, str) and bool(_HUMAN.match(value) or _LLM.match(value))


def check_keys(
    value: dict[str, Any],
    required: set[str],
    *,
    file: str,
    line: int | None = None,
) -> None:
    if set(value) != required:
        raise fail(
            SCHEMA_INVALID,
            f"field mismatch: missing={sorted(required - set(value))} "
            f"unknown={sorted(set(value) - required)}",
            file=file,
            line=line,
        )


def _require_str(value: Any, field: str, *, file: str, line: int | None = None) -> str:
    if not isinstance(value, str) or not value:
        raise fail(SCHEMA_INVALID, f"{field} must be a nonempty string", file=file, line=line, field=field)
    return value


def check_provenance(value: Any, *, file: str, line: int | None = None) -> dict[str, Any]:
    """SPEC-0004 4.6 provenance rules (R20, ADR-0026)."""

    if not isinstance(value, dict):
        raise fail(PROVENANCE_INCOMPLETE, "provenance must be an object", file=file, line=line, field="provenance")
    unknown = set(value) - PROVENANCE_KEYS - {LLM_PROVENANCE_KEY, TOOL_PROVENANCE_KEY}
    if unknown:
        raise fail(
            SCHEMA_INVALID,
            f"unknown provenance field(s): {sorted(unknown)}",
            file=file,
            line=line,
            field="provenance",
        )
    missing = PROVENANCE_KEYS - set(value)
    if missing:
        raise fail(
            PROVENANCE_INCOMPLETE,
            f"provenance is missing {sorted(missing)}",
            file=file,
            line=line,
            field="provenance",
        )
    drafted_by = value["drafted_by"]
    llm_draft = isinstance(drafted_by, str) and drafted_by.startswith("llm:")
    tool_draft = isinstance(drafted_by, str) and drafted_by.startswith("tool:")
    if not is_reviewer(drafted_by) and not (
        isinstance(drafted_by, str) and _TOOL.match(drafted_by)
    ):
        raise fail(
            PROVENANCE_INCOMPLETE,
            "drafted_by must be human:<id>, llm:<model>@<revision>, or tool:<id>@<version>",
            file=file,
            line=line,
            field="drafted_by",
        )
    if llm_draft:
        if not is_hex(value.get(LLM_PROVENANCE_KEY)):
            raise fail(
                PROVENANCE_INCOMPLETE,
                "an LLM draft needs a lowercase SHA-256 llm_prompt_sha256",
                file=file,
                line=line,
                field=LLM_PROVENANCE_KEY,
            )
    elif LLM_PROVENANCE_KEY in value:
        raise fail(
            SCHEMA_INVALID,
            "llm_prompt_sha256 is valid only for an LLM draft",
            file=file,
            line=line,
            field=LLM_PROVENANCE_KEY,
        )
    if tool_draft:
        if not is_hex(value.get(TOOL_PROVENANCE_KEY)):
            raise fail(
                PROVENANCE_INCOMPLETE,
                "a tool draft needs a lowercase SHA-256 tool_config_sha256",
                file=file,
                line=line,
                field=TOOL_PROVENANCE_KEY,
            )
    elif TOOL_PROVENANCE_KEY in value:
        raise fail(
            SCHEMA_INVALID,
            "tool_config_sha256 is valid only for a tool draft",
            file=file,
            line=line,
            field=TOOL_PROVENANCE_KEY,
        )
    verified_by = value["verified_by"]
    if not isinstance(verified_by, list) or not all(is_reviewer(item) for item in verified_by):
        raise fail(
            PROVENANCE_INCOMPLETE,
            "verified_by must be an array of human:<id> or llm:<model>@<revision> values",
            file=file,
            line=line,
            field="verified_by",
        )
    if len(set(verified_by)) != len(verified_by):
        raise fail(PROVENANCE_INCOMPLETE, "verified_by must be distinct", file=file, line=line, field="verified_by")
    state = value["state"]
    if state not in RECORD_STATES:
        raise fail(SCHEMA_INVALID, "unknown provenance state", file=file, line=line, field="state")
    if state in ELIGIBLE_STATES and not verified_by:
        raise fail(
            PROVENANCE_INCOMPLETE,
            "a verified or adjudicated record needs verified_by",
            file=file,
            line=line,
            field="verified_by",
        )
    adjudicated_by = value["adjudicated_by"]
    if state == "adjudicated":
        if not is_reviewer(adjudicated_by):
            raise fail(
                PROVENANCE_INCOMPLETE,
                "adjudicated_by must name a reviewer",
                file=file,
                line=line,
                field="adjudicated_by",
            )
        if adjudicated_by not in verified_by:
            raise fail(
                PROVENANCE_INCOMPLETE,
                "adjudicated_by must appear in verified_by",
                file=file,
                line=line,
                field="adjudicated_by",
            )
        if len(set(verified_by)) < 2:
            raise fail(
                PROVENANCE_INCOMPLETE,
                "adjudication needs two distinct reviewers",
                file=file,
                line=line,
                field="verified_by",
            )
    elif adjudicated_by is not None:
        raise fail(
            PROVENANCE_INCOMPLETE,
            "adjudicated_by must be null unless state is adjudicated",
            file=file,
            line=line,
            field="adjudicated_by",
        )
    return value


def check_document_row(
    row: dict[str, Any],
    *,
    set_id: str,
    file: str,
    line: int,
    categories: dict[str, str],
    query_ids: set[str] | None = None,
    document_hashes: dict[str, str] | None = None,
) -> None:
    """One ``qrels.<split>.documents.jsonl`` row (SPEC-0004 4.6, R18/R20/R25)."""

    check_keys(row, DOCUMENT_QREL_KEYS, file=file, line=line)
    if row["judgment_set_id"] != set_id:
        raise fail(
            SCHEMA_INVALID,
            f"judgment_set_id must be {set_id!r}, not {row['judgment_set_id']!r}",
            file=file,
            line=line,
            field="judgment_set_id",
        )
    query_id = _require_str(row["query_id"], "query_id", file=file, line=line)
    if query_ids is not None and query_id not in query_ids:
        raise fail(
            SCHEMA_INVALID,
            f"judgment references an unknown query_id {query_id!r}",
            file=file,
            line=line,
            field="query_id",
        )
    document_id = _require_str(row["document_id"], "document_id", file=file, line=line)
    if not is_hex(row["document_text_sha256"]):
        raise fail(
            SCHEMA_INVALID,
            "document_text_sha256 must be lowercase SHA-256",
            file=file,
            line=line,
            field="document_text_sha256",
        )
    if document_hashes is not None and document_id in document_hashes:
        if document_hashes[document_id] != row["document_text_sha256"]:
            raise fail(
                STALE_TARGET,
                "document_text_sha256 does not match the corpus",
                file=file,
                line=line,
                field="document_text_sha256",
            )
    grade = row["grade"]
    if not is_int(grade) or not 0 <= grade <= 3:
        raise fail(SCHEMA_INVALID, "grade must be an integer in 0..=3", file=file, line=line, field="grade")
    evidence = row["evidence_passage_ids"]
    if not isinstance(evidence, list) or not all(isinstance(item, str) and item for item in evidence):
        raise fail(
            SCHEMA_INVALID,
            "evidence_passage_ids must be a string array",
            file=file,
            line=line,
            field="evidence_passage_ids",
        )
    if len(set(evidence)) != len(evidence):
        raise fail(
            SCHEMA_INVALID,
            "evidence_passage_ids must be distinct",
            file=file,
            line=line,
            field="evidence_passage_ids",
        )
    if grade == 0 and evidence:
        raise fail(
            SCHEMA_INVALID,
            "grade 0 must not carry evidence passages",
            file=file,
            line=line,
            field="evidence_passage_ids",
        )
    if grade in (2, 3) and not evidence:
        raise fail(
            SCHEMA_INVALID,
            "grades 2 and 3 need at least one evidence passage",
            file=file,
            line=line,
            field="evidence_passage_ids",
        )
    labels = row["subtopic_labels"]
    if not isinstance(labels, list) or not all(
        isinstance(label, str) and _LABEL.match(label) for label in labels
    ):
        raise fail(
            SCHEMA_INVALID,
            "subtopic_labels must be ASCII snake_case strings",
            file=file,
            line=line,
            field="subtopic_labels",
        )
    if len(set(labels)) != len(labels):
        raise fail(
            SCHEMA_INVALID,
            "subtopic_labels must be distinct",
            file=file,
            line=line,
            field="subtopic_labels",
        )
    category = categories.get(query_id)
    if category is not None and category != "exploratory" and labels:
        raise fail(
            SCHEMA_INVALID,
            "subtopic_labels are valid only for exploratory queries",
            file=file,
            line=line,
            field="subtopic_labels",
        )
    if category == "exploratory" and grade >= 2 and not labels:
        raise fail(
            SCHEMA_INVALID,
            "exploratory grades 2 and 3 need subtopic_labels",
            file=file,
            line=line,
            field="subtopic_labels",
        )
    check_provenance(row["provenance"], file=file, line=line)


def check_passage_row(
    row: dict[str, Any],
    *,
    set_id: str,
    file: str,
    line: int,
    query_ids: set[str] | None = None,
    passage_hashes: dict[str, str] | None = None,
) -> None:
    """One ``qrels.<split>.passages.jsonl`` row (SPEC-0004 4.6, R19/R20/R25)."""

    check_keys(row, PASSAGE_QREL_KEYS, file=file, line=line)
    if row["judgment_set_id"] != set_id:
        raise fail(
            SCHEMA_INVALID,
            f"judgment_set_id must be {set_id!r}, not {row['judgment_set_id']!r}",
            file=file,
            line=line,
            field="judgment_set_id",
        )
    query_id = _require_str(row["query_id"], "query_id", file=file, line=line)
    if query_ids is not None and query_id not in query_ids:
        raise fail(
            SCHEMA_INVALID,
            f"judgment references an unknown query_id {query_id!r}",
            file=file,
            line=line,
            field="query_id",
        )
    document_id = _require_str(row["document_id"], "document_id", file=file, line=line)
    passage_id = _require_str(row["passage_id"], "passage_id", file=file, line=line)
    if not passage_id.startswith(document_id + ":p:"):
        raise fail(
            SCHEMA_INVALID,
            "passage_id does not belong to document_id",
            file=file,
            line=line,
            field="passage_id",
        )
    if not is_hex(row["passage_text_sha256"]):
        raise fail(
            SCHEMA_INVALID,
            "passage_text_sha256 must be lowercase SHA-256",
            file=file,
            line=line,
            field="passage_text_sha256",
        )
    if passage_hashes is not None:
        expected = passage_hashes.get(passage_id)
        if expected is not None and expected != row["passage_text_sha256"]:
            raise fail(
                STALE_TARGET,
                "passage_text_sha256 does not match the corpus",
                file=file,
                line=line,
                field="passage_text_sha256",
            )
    grade = row["grade"]
    if not is_int(grade) or not 0 <= grade <= 3:
        raise fail(SCHEMA_INVALID, "grade must be an integer in 0..=3", file=file, line=line, field="grade")
    spans = row["evidence_spans"]
    if not isinstance(spans, list):
        raise fail(SCHEMA_INVALID, "evidence_spans must be an array", file=file, line=line, field="evidence_spans")
    previous_end = -1
    for span in spans:
        if not isinstance(span, dict) or set(span) != {"start_utf8", "end_utf8"}:
            raise fail(
                SCHEMA_INVALID,
                "evidence span needs start_utf8 and end_utf8",
                file=file,
                line=line,
                field="evidence_spans",
            )
        start, end = span["start_utf8"], span["end_utf8"]
        if not is_int(start) or not is_int(end) or start < 0 or start >= end:
            raise fail(
                SCHEMA_INVALID,
                "evidence spans need ordered nonzero UTF-8 offsets",
                file=file,
                line=line,
                field="evidence_spans",
            )
        if start < previous_end:
            raise fail(
                SCHEMA_INVALID,
                "evidence spans must be ordered and nonoverlapping",
                file=file,
                line=line,
                field="evidence_spans",
            )
        previous_end = end
    check_provenance(row["provenance"], file=file, line=line)


def check_pool_row(
    row: dict[str, Any],
    *,
    file: str,
    line: int,
    query_ids: set[str],
    corpus_hashes: set[str],
    depth: int,
) -> None:
    """One ``pools.<split>.jsonl`` row (SPEC-0004 4.6, R24)."""

    check_keys(row, POOL_KEYS, file=file, line=line)
    query_id = _require_str(row["query_id"], "query_id", file=file, line=line)
    if query_id not in query_ids:
        raise fail(
            POOL_INVALID,
            f"pool row references a query outside the carried set: {query_id!r}",
            file=file,
            line=line,
            field="query_id",
        )
    document_id = _require_str(row["document_id"], "document_id", file=file, line=line)
    passage_id = row["passage_id"]
    if passage_id is not None:
        _require_str(passage_id, "passage_id", file=file, line=line)
        if not passage_id.startswith(document_id + ":p:"):
            raise fail(
                POOL_INVALID,
                "passage_id does not belong to document_id",
                file=file,
                line=line,
                field="passage_id",
            )
    origin = row["origin"]
    if origin not in ORIGINS:
        raise fail(POOL_INVALID, "unknown pool origin", file=file, line=line, field="origin")
    if origin == "run":
        _require_str(row["run_id"], "run_id", file=file, line=line)
        _require_str(row["system_id"], "system_id", file=file, line=line)
        rank = row["rank"]
        if not is_int(rank) or not 1 <= rank <= depth:
            raise fail(
                POOL_INVALID,
                f"a run pool row needs rank 1..={depth}",
                file=file,
                line=line,
                field="rank",
            )
    elif any(row[key] is not None for key in ("run_id", "system_id", "rank")):
        raise fail(
            POOL_INVALID,
            "non-run pool rows need null run_id, system_id, and rank",
            file=file,
            line=line,
        )
    if not is_hex(row["corpus_hash"]):
        raise fail(
            POOL_INVALID, "pool corpus_hash must be lowercase SHA-256", file=file, line=line, field="corpus_hash"
        )
    if row["corpus_hash"] not in corpus_hashes:
        raise fail(
            POOL_INVALID,
            "pool corpus_hash is not compatible with the set",
            file=file,
            line=line,
            field="corpus_hash",
        )


def pool_key(row: dict[str, Any]) -> tuple[str, str, str, str, str]:
    """The SPEC-0004 4.6 uniqueness key, with null encoded as an empty string."""

    passage_id = row.get("passage_id") or ""
    run_id = row.get("run_id") or ""
    return (
        str(row.get("query_id")),
        str(row.get("document_id")),
        str(passage_id),
        str(row.get("origin")),
        str(run_id),
    )


def refuse_duplicates(
    keys: list[tuple[Any, ...]],
    *,
    what: str,
    file: str,
    line_of: list[int] | None = None,
) -> None:
    seen: dict[tuple[Any, ...], int] = {}
    for index, key in enumerate(keys):
        if key in seen:
            line = line_of[index] if line_of is not None else None
            first = line_of[seen[key]] if line_of is not None else None
            raise fail(
                DUPLICATE,
                f"duplicate {what}: {key} (first at line {first})",
                file=file,
                line=line,
            )
        seen[key] = index
