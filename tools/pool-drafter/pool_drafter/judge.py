"""Brief loading, per-pair prompts, and strict parsing of a drafted judgment.

The instruction is the committed, versioned brief (ADR-0028 decision 2); its
hash is every record's ``llm_prompt_sha256``. The model reply is candidate
data only and is validated against the SPEC-0004 qrel rules before it is
kept, so an emitted draft always passes the generator's schema checks.
"""

from __future__ import annotations

import hashlib
import json
import re
from dataclasses import dataclass
from pathlib import Path

from .replies import reply_objects

BRIEF_BEGIN = re.compile(r"<!-- BRIEF (v\d+) BEGIN -->\s*```text\n(.*?)\n```\s*<!-- BRIEF \1 END -->", re.DOTALL)
_SNAKE = re.compile(r"^[a-z0-9]+(?:_[a-z0-9]+)*$")
# The only formats whose files have no passage (SPEC-0004 R28).
FILES_WITHOUT_TEXT = ("picture", "empty-pdf")


class JudgmentError(ValueError):
    """The model reply is not a valid judgment; the message is the correction."""


@dataclass(frozen=True)
class Brief:
    version: str
    text: str
    sha256: str


def load_brief(path: Path) -> Brief:
    content = path.read_text(encoding="utf-8").replace("\r\n", "\n")
    matches = BRIEF_BEGIN.findall(content)
    if len(matches) != 1:
        raise ValueError(f"{path.name} must hold exactly one BRIEF block")
    version, text = matches[0]
    return Brief(version, text, hashlib.sha256(text.encode("utf-8")).hexdigest())


@dataclass(frozen=True)
class Document:
    document_id: str
    text_sha256: str
    title: str
    metadata: dict
    passages: tuple[tuple[str, str, str], ...]  # (passage_id, text_sha256, text)
    # Only parts of the file are in ``passages``.
    excerpt: bool = False

    def passage_ids(self) -> set[str]:
        return {passage_id for passage_id, _, _ in self.passages}


def twin_passages(source: tuple, copy: tuple) -> dict[str, str]:
    """Each passage ID of a file to that of its copy: the same passages in the same order."""

    return {ours[0]: theirs[0] for ours, theirs in zip(source, copy, strict=True)}


def user_message(query: dict, document: Document) -> str:
    meta = document.metadata
    payload = {
        "query": {
            "text": query["text"],
            "language": query["language"],
            "category": query["category"],
            "target_languages": query["target_languages"],
            "filters": query["filters"],
        },
        "document": {
            "id": document.document_id,
            "title": document.title,
            "relative_path": meta.get("relative_path"),
            "format": meta.get("format"),
            "languages": meta.get("languages"),
            "modified_at": meta.get("modified_at"),
            "byte_count": meta.get("byte_count"),
            "passages": [{"id": pid, "text": text} for pid, _, text in document.passages],
        },
    }
    if document.excerpt:
        # Only where it is true: the requests of whole files stay as they were.
        payload["document"]["excerpt"] = True
    return json.dumps(payload, ensure_ascii=False, sort_keys=True)


@dataclass(frozen=True)
class Judgment:
    grade: int
    passages: tuple[tuple[str, int], ...]  # sorted (passage_id, grade)
    subtopic_labels: tuple[str, ...]
    reason: str

    def as_dict(self) -> dict:
        return {
            "grade": self.grade,
            "passages": [{"passage_id": pid, "grade": grade} for pid, grade in self.passages],
            "subtopic_labels": list(self.subtopic_labels),
            "reason": self.reason,
        }


def _is_grade(value: object) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and 0 <= value <= 3


def parse_judgment(content: str, query: dict, document: Document) -> Judgment:
    """Parse and validate a reply; raise JudgmentError with a fix instruction."""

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
        raise JudgmentError("reply with one JSON object only")
    grade = data.get("grade")
    if not _is_grade(grade):
        raise JudgmentError("grade must be an integer from 0 to 3")
    if grade and not document.passages:
        raise JudgmentError("the document has no text: the grade is 0")
    raw_passages = data.get("passages", [])
    if not isinstance(raw_passages, list):
        raise JudgmentError("passages must be an array")
    known = document.passage_ids()
    passages: dict[str, int] = {}
    for item in raw_passages:
        if not isinstance(item, dict) or not isinstance(item.get("passage_id"), str):
            raise JudgmentError("each passage needs passage_id and grade")
        pid, pgrade = item["passage_id"], item.get("grade")
        if pid not in known:
            raise JudgmentError(f"passage id {pid!r} is not in the input; use only listed ids")
        if not _is_grade(pgrade):
            raise JudgmentError("each passage grade must be an integer from 0 to 3")
        if pid in passages:
            raise JudgmentError(f"passage {pid!r} is listed twice")
        passages[pid] = pgrade
    positive = [pid for pid, pgrade in passages.items() if pgrade >= 1]
    if grade >= 1 and not positive:
        raise JudgmentError("a grade 1, 2 or 3 needs at least one passage with passage grade 1 or higher")
    if grade == 0:
        if positive:
            raise JudgmentError("a grade 0 document cannot list a passage with a positive grade")
        if len(passages) > 1:
            raise JudgmentError("a grade 0 document lists at most one passage")
    labels = data.get("subtopic_labels", [])
    if not isinstance(labels, list) or not all(isinstance(label, str) for label in labels):
        raise JudgmentError("subtopic_labels must be an array of strings")
    if query["category"] == "exploratory" and grade >= 2:
        if not labels:
            raise JudgmentError("an exploratory grade 2 or 3 needs subtopic_labels")
        if not all(_SNAKE.match(label) for label in labels) or len(set(labels)) != len(labels):
            raise JudgmentError("subtopic_labels must be distinct ASCII snake_case")
    else:
        labels = []  # labels are valid only for exploratory grades 2/3
    reason = data.get("reason", "")
    return Judgment(
        grade=grade,
        passages=tuple(sorted(passages.items())),
        subtopic_labels=tuple(labels),
        reason=reason if isinstance(reason, str) else "",
    )


def qrel_rows(
    judgment: Judgment,
    query_id: str,
    document: Document,
    judgment_set_id: str,
    drafted_by: str,
    brief_sha256: str,
) -> tuple[dict, list[dict]]:
    """The draft document qrel and its passage qrels (SPEC-0004 4.6 schema)."""

    provenance = {
        "adjudicated_by": None,
        "drafted_by": drafted_by,
        "llm_prompt_sha256": brief_sha256,
        "state": "draft",
        "verified_by": [],
    }
    hashes = {pid: sha for pid, sha, _ in document.passages}
    evidence = [pid for pid, grade in judgment.passages if grade >= 1] if judgment.grade >= 1 else []
    document_row = {
        "document_id": document.document_id,
        "document_text_sha256": document.text_sha256,
        "evidence_passage_ids": evidence,
        "grade": judgment.grade,
        "judgment_set_id": judgment_set_id,
        "provenance": dict(provenance),
        "query_id": query_id,
        "subtopic_labels": list(judgment.subtopic_labels),
    }
    passage_rows = [
        {
            "document_id": document.document_id,
            "evidence_spans": [],
            "grade": grade,
            "judgment_set_id": judgment_set_id,
            "passage_id": pid,
            "passage_text_sha256": hashes[pid],
            "provenance": dict(provenance),
            "query_id": query_id,
        }
        for pid, grade in judgment.passages
    ]
    return document_row, passage_rows
