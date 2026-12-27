"""Apply a prompt-v1 review log to a draft judgment set (ADR-0026).

The reviewer's JSON Lines output (docs/benchmarks/judgment-review-prompt.md)
is turned into provenance changes, touching only records that are still
`state: draft`:

- accept: every draft record of the query becomes `verified` by the reviewer.
- reject: the query and its draft records become `rejected` (the query must
  still be a draft; a verified query is out of scope).
- fix_grades: the query and every unchanged draft record become `verified`;
  a record whose grade or evidence the reviewer changed, and every record the
  reviewer added, becomes the reviewer's own draft (it needs yet another
  reviewer). Changes to records that are not drafts are reported, not applied.
- fix_query and needs_adjudication: the query is reported; only a
  disagreement, below, changes anything.
- reject of a query that another reviewer verified: the two disagree, so it is
  reported as needs_adjudication (ADR-0026).

A disagreement stays in the draft (SPEC-0004 5.5): a second reviewer who says
reject, fix_query, or needs_adjudication about a verified query, or gives a
verified record another grade, is named in `disputed_by` of its provenance;
nothing else of the record changes. The generator freezes no set with such a
mark. A third reviewer, who has no verdict on any record of the query and
drafted none, closes it: `accept` and `fix_grades` leave the marked records
`adjudicated`, `reject` rejects the query, and the two other verdicts leave it
open.

A passage with the grade 0 is the evidence of no file (SPEC-0004 5.5): the
file record loses it and becomes the reviewer's own draft. A record of a file
that is verified stays as it is, so it is disputed and the passage keeps its
grade. A log that leaves a file of grade 2 or 3 without evidence contradicts
itself, and the whole log is refused.

A question without an answer (SPEC-0004 R32) has a row in a file of its own and
no judgments: accept verifies that row, reject rejects it.

A model never verifies its own draft: the whole log is refused, and nothing
is written, if any record it would verify was drafted by the reviewer.
"""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path

from .corpus import Corpus
from .jsonio import jsonl_bytes, load_json, read_jsonl, write_bytes

VERDICTS = ("accept", "fix_grades", "fix_query", "reject", "needs_adjudication")
_REVIEWER = re.compile(r"^(human:\S+|llm:[^@\s]+@\S+)$")


def prompt_sha256(prompt_path: Path) -> str:
    """SHA-256 of the text between the code fences of the PROMPT block (fences excluded)."""

    text = prompt_path.read_text(encoding="utf-8")
    found = re.search(r"<!-- PROMPT (v\d+) BEGIN -->(.*?)<!-- PROMPT \1 END -->", text, re.DOTALL)
    if found is None:
        raise ValueError(f"{prompt_path} has no PROMPT block")
    lines = found.group(2).strip("\n").split("\n")
    if len(lines) < 2 or not lines[0].startswith("```") or lines[-1] != "```":
        raise ValueError(f"{prompt_path}: the PROMPT block is not one fenced code block")
    return hashlib.sha256(("\n".join(lines[1:-1]) + "\n").encode("utf-8")).hexdigest()


def _verify(provenance: dict, reviewer: str) -> None:
    provenance["state"] = "verified"
    if reviewer not in provenance["verified_by"]:
        provenance["verified_by"].append(reviewer)


def _reject(provenance: dict, reviewer: str) -> None:
    provenance["state"] = "rejected"
    if reviewer not in provenance["verified_by"]:
        provenance["verified_by"].append(reviewer)


def _reviewers(rows: list[dict]) -> set[str]:
    """Everyone who drafted a record or already gave a verdict on one."""

    names: set[str] = set()
    for row in rows:
        provenance = row["provenance"]
        names.update([provenance["drafted_by"], *provenance["verified_by"], *provenance.get("disputed_by", [])])
    return names


def _dispute(provenance: dict, reviewer: str) -> None:
    """Mark a verified record; a reviewer does not disagree with their own verdict."""

    if provenance["state"] == "verified" and reviewer not in provenance["verified_by"]:
        provenance["disputed_by"] = [reviewer]


def _decide(provenance: dict, reviewer: str, state: str) -> None:
    """Close a disagreement with the verdict of the third reviewer."""

    for name in [*provenance.pop("disputed_by", []), reviewer]:
        if name not in provenance["verified_by"]:
            provenance["verified_by"].append(name)
    provenance["state"] = state
    provenance["adjudicated_by"] = reviewer if state == "adjudicated" else None


def _own_draft(reviewer: str, prompt_hash: str | None) -> dict:
    provenance = {
        "adjudicated_by": None,
        "drafted_by": reviewer,
        "state": "draft",
        "verified_by": [],
    }
    if reviewer.startswith("llm:"):
        if not prompt_hash:
            raise ValueError("a model reviewer's own drafts need the review prompt hash")
        provenance["llm_prompt_sha256"] = prompt_hash
    return provenance


def apply_review(
    corpus_root: Path,
    draft_dir: Path,
    review_path: Path,
    reviewer: str,
    prompt_hash: str | None = None,
) -> dict:
    if not _REVIEWER.match(reviewer):
        raise ValueError("reviewer must be human:<id> or llm:<model>@<revision>")
    manifest = load_json(draft_dir / "judgment-set.json")
    if manifest["state"] != "draft":
        raise ValueError("a review is applied only to a draft set")
    corpus = Corpus.load(Path(corpus_root))
    if corpus.corpus_hash not in manifest["compatible_corpus_hashes"]:
        raise ValueError("the corpus does not match the draft set")
    set_id = manifest["judgment_set_id"]
    queries = read_jsonl(draft_dir / "queries.draft.jsonl")
    documents = read_jsonl(draft_dir / "qrels.draft.documents.jsonl")
    passages = read_jsonl(draft_dir / "qrels.draft.passages.jsonl")
    # Without the count, a file of this name is not part of the set (SPEC-0004 4.7).
    negatives_path = draft_dir / "negative_queries.draft.jsonl"
    negatives = read_jsonl(negatives_path) if "negative_query_counts" in manifest else []
    query_by_id = {row["_id"]: row for row in queries}
    without_answer = {row["_id"] for row in negatives}
    both = sorted(without_answer & set(query_by_id))
    if both:
        raise ValueError(f"an ID is a query and a question without an answer: {both[:5]}")
    query_by_id |= {row["_id"]: row for row in negatives}
    docs_by_query: dict[str, dict[str, dict]] = {}
    for row in documents:
        docs_by_query.setdefault(row["query_id"], {})[row["document_id"]] = row
    passages_by_query: dict[str, dict[str, dict]] = {}
    for row in passages:
        passages_by_query.setdefault(row["query_id"], {})[row["passage_id"]] = row

    entries = []
    seen: set[str] = set()
    for number, line in enumerate(review_path.read_text(encoding="utf-8").splitlines(), start=1):
        if not line.strip():
            continue
        entry = json.loads(line)
        query_id = entry.get("query_id")
        if query_id not in query_by_id:
            raise ValueError(f"line {number}: unknown query {query_id!r}")
        if query_id in seen:
            raise ValueError(f"line {number}: query {query_id} is reviewed twice")
        if entry.get("verdict") not in VERDICTS:
            raise ValueError(f"line {number}: unknown verdict {entry.get('verdict')!r}")
        if query_id in without_answer and (entry.get("document_grades") or entry.get("passage_grades")):
            raise ValueError(f"line {number}: {query_id} has no answer, so it takes no judgments")
        seen.add(query_id)
        entries.append(entry)

    # ADR-0026: refuse the whole log before writing anything.
    for entry in entries:
        query_id = entry["query_id"]
        if entry["verdict"] not in ("accept", "fix_grades"):
            continue
        rows = [query_by_id[query_id], *docs_by_query.get(query_id, {}).values(), *passages_by_query.get(query_id, {}).values()]
        for row in rows:
            if row["provenance"]["state"] == "draft" and row["provenance"]["drafted_by"] == reviewer:
                raise ValueError(f"{query_id}: {reviewer} may not verify its own draft")

    summary = {
        "accept": 0, "fix_grades": 0, "reject": 0, "fix_query": [], "needs_adjudication": [],
        "verified_records": 0, "rejected_records": 0, "reviewer_drafts": 0, "out_of_scope": [],
        "adjudicated_records": 0,
    }
    added_documents: list[dict] = []
    added_passages: list[dict] = []
    for entry in entries:
        query_id, verdict = entry["query_id"], entry["verdict"]
        query = query_by_id[query_id]
        doc_rows = docs_by_query.get(query_id, {})
        passage_rows = passages_by_query.get(query_id, {})
        rows = [query, *doc_rows.values(), *passage_rows.values()]
        disputed = [row for row in rows if "disputed_by" in row["provenance"]]
        if disputed:
            if verdict != "fix_query" and reviewer in _reviewers(rows):
                verdict = "needs_adjudication"
            elif verdict == "reject":
                summary["reject"] += 1
                for row in rows:
                    if row["provenance"]["state"] != "rejected":
                        _decide(row["provenance"], reviewer, "rejected")
                        summary["rejected_records"] += 1
                continue
        elif query["provenance"]["state"] in ("verified", "adjudicated") and verdict in (
            "reject", "fix_query", "needs_adjudication",
        ):
            _dispute(query["provenance"], reviewer)
            if verdict == "reject":
                verdict = "needs_adjudication"
        closing = {id(row) for row in disputed}
        if verdict in ("fix_query", "needs_adjudication"):
            summary[verdict].append(query_id)
            continue
        summary[verdict] += 1
        if verdict == "reject":
            if query["provenance"]["state"] != "draft":
                raise ValueError(f"{query_id}: only a draft query can be rejected here")
            for row in [query, *doc_rows.values(), *passage_rows.values()]:
                if row["provenance"]["state"] == "draft":
                    _reject(row["provenance"], reviewer)
                    summary["rejected_records"] += 1
            continue

        changed_docs: set[str] = set()
        changed_passages: set[str] = set()
        held: set[str] = set()  # passages that stay as they are, unverified
        if verdict == "fix_grades":
            for item in entry.get("document_grades", []):
                doc_id = item["document_id"]
                row = doc_rows.get(doc_id)
                evidence = sorted(item.get("evidence_passage_ids") or [])
                labels = sorted(item.get("subtopic_labels") or [])
                if row is None:
                    document = corpus.documents.get(doc_id)
                    if document is None:
                        raise ValueError(f"{query_id}: {doc_id} is not in the corpus")
                    new = {
                        "document_id": doc_id, "document_text_sha256": document.text_sha256,
                        "evidence_passage_ids": evidence, "grade": item["grade"],
                        "judgment_set_id": set_id, "provenance": _own_draft(reviewer, prompt_hash),
                        "query_id": query_id, "subtopic_labels": labels,
                    }
                    added_documents.append(new)
                    doc_rows[doc_id] = new
                    changed_docs.add(doc_id)
                    continue
                same = item["grade"] == row["grade"] and (
                    "evidence_passage_ids" not in item or evidence == sorted(row["evidence_passage_ids"])
                ) and ("subtopic_labels" not in item or labels == sorted(row["subtopic_labels"]))
                if same:
                    continue
                if row["provenance"]["state"] != "draft" and id(row) not in closing:
                    if item["grade"] != row["grade"]:
                        _dispute(row["provenance"], reviewer)
                    summary["out_of_scope"].append(f"{query_id}/{doc_id}")
                    continue
                row["grade"] = item["grade"]
                if "evidence_passage_ids" in item:
                    row["evidence_passage_ids"] = evidence
                if "subtopic_labels" in item:
                    row["subtopic_labels"] = labels
                if row["grade"] == 0:
                    row["evidence_passage_ids"] = []
                if id(row) not in closing:
                    row["provenance"] = _own_draft(reviewer, prompt_hash)
                    changed_docs.add(doc_id)
            for item in entry.get("passage_grades", []):
                passage_id = item["passage_id"]
                row = passage_rows.get(passage_id)
                if row is None:
                    doc_id = passage_id.split(":p:", 1)[0]
                    match = next((p for p in corpus.passages(doc_id) if p.id == passage_id), None)
                    if match is None:
                        raise ValueError(f"{query_id}: {passage_id} is not in the corpus")
                    new = {
                        "document_id": doc_id, "evidence_spans": [], "grade": item["grade"],
                        "judgment_set_id": set_id, "passage_id": passage_id,
                        "passage_text_sha256": match.text_sha256,
                        "provenance": _own_draft(reviewer, prompt_hash), "query_id": query_id,
                    }
                    added_passages.append(new)
                    passage_rows[passage_id] = new
                    changed_passages.add(passage_id)
                    continue
                if item["grade"] == row["grade"]:
                    continue
                if row["provenance"]["state"] != "draft" and id(row) not in closing:
                    _dispute(row["provenance"], reviewer)
                    summary["out_of_scope"].append(f"{query_id}/{passage_id}")
                    continue
                cited = doc_rows.get(row["document_id"])
                if (
                    item["grade"] == 0
                    and cited is not None
                    and passage_id in cited["evidence_passage_ids"]
                    and cited["provenance"]["state"] != "draft"
                    and id(cited) not in closing
                ):
                    _dispute(cited["provenance"], reviewer)
                    summary["out_of_scope"].append(f"{query_id}/{passage_id}")
                    held.add(passage_id)
                    continue
                row["grade"] = item["grade"]
                if row["grade"] == 0:
                    row["evidence_spans"] = []
                if id(row) not in closing:
                    row["provenance"] = _own_draft(reviewer, prompt_hash)
                    changed_passages.add(passage_id)
            for doc_id, row in doc_rows.items():
                evidence = [
                    passage_id for passage_id in row["evidence_passage_ids"]
                    if passage_rows.get(passage_id, {}).get("grade") != 0
                ]
                if evidence == row["evidence_passage_ids"]:
                    continue
                if row["provenance"]["state"] != "draft" and id(row) not in closing:
                    continue
                if not evidence and row["grade"] >= 2:
                    raise ValueError(
                        f"{query_id}/{doc_id}: grade {row['grade']} needs evidence, "
                        "and the review gives each evidence passage the grade 0"
                    )
                row["evidence_passage_ids"] = evidence
                if id(row) not in closing:
                    row["provenance"] = _own_draft(reviewer, prompt_hash)
                    changed_docs.add(doc_id)
        for row in disputed:
            _decide(row["provenance"], reviewer, "adjudicated")
            summary["adjudicated_records"] += 1
        summary["reviewer_drafts"] += len(changed_docs) + len(changed_passages)
        if query["provenance"]["state"] == "draft":
            _verify(query["provenance"], reviewer)
            summary["verified_records"] += 1
        for doc_id, row in doc_rows.items():
            if doc_id not in changed_docs and row["provenance"]["state"] == "draft":
                _verify(row["provenance"], reviewer)
                summary["verified_records"] += 1
        for passage_id, row in passage_rows.items():
            if passage_id not in changed_passages | held and row["provenance"]["state"] == "draft":
                _verify(row["provenance"], reviewer)
                summary["verified_records"] += 1

    summary["open_disagreements"] = sorted(
        {
            row.get("query_id", row.get("_id"))
            for row in [*query_by_id.values(), *documents, *passages]
            if "disputed_by" in row["provenance"]
        }
    )
    documents = sorted([*documents, *added_documents], key=lambda row: (row["query_id"], row["document_id"]))
    passages = sorted(
        [*passages, *added_passages], key=lambda row: (row["query_id"], row["document_id"], row["passage_id"])
    )
    write_bytes(draft_dir / "queries.draft.jsonl", jsonl_bytes(queries))
    write_bytes(draft_dir / "qrels.draft.documents.jsonl", jsonl_bytes(documents))
    write_bytes(draft_dir / "qrels.draft.passages.jsonl", jsonl_bytes(passages))
    if negatives:
        write_bytes(negatives_path, jsonl_bytes(negatives))
    return summary
