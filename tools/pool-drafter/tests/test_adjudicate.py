"""Hermetic tests for the third-family adjudication: no network, temporary fixtures."""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

TOOL_ROOT = Path(__file__).resolve().parents[1]
REPO_ROOT = TOOL_ROOT.parents[1]
sys.path.insert(0, str(TOOL_ROOT))
sys.path.insert(0, str(REPO_ROOT / "tools" / "sdc-generator"))

from pool_drafter import cli  # noqa: E402
from pool_drafter.adjudicate import (  # noqa: E402
    ADJUDICATION_PROMPT,
    CACHE,
    DISPUTE_KINDS,
    ROW_KEYS,
    AdjudicationContext,
    AdjudicationError,
    apply_adjudication,
    build_evidence,
    check_adjudicator,
    check_reviewed_by,
    check_self_adjudication,
    index_pool_rows,
    load_adjudication_prompt,
    load_adjudication_rows,
    load_draft_reasons,
    merge_log_rows,
    parse_adjudication_reply,
    plan_adjudication,
    run_adjudications,
    write_log,
)
from pool_drafter.client import Completion  # noqa: E402
from pool_drafter.review import ReviewLimits, load_review_documents  # noqa: E402
from sdc_generator import judgments as generator  # noqa: E402

HASH = "a" * 64
DRAFTER = "llm:thinkingmachines/Inkling-2-Mini@c9d028302cd0f035fdf8e7e91f089a4ce94d2195"
REVIEWER = "llm:deepseek-flash@2026-11-29"
ADJUDICATOR = "llm:gemini-4-neon@2026-11-29"

DOCS = {
    "doc-a": ("Faraday notes", "Faraday induction.\n\nCoils and flux.", ["Faraday induction.", "Coils and flux."]),
    "doc-b": ("Invoice", "Invoice 42.", ["Invoice 42."]),
    "doc-c": ("Service agreement", "Service agreement.\n\nTermination clause.", ["Service agreement.", "Termination clause."]),
    "doc-d": ("Maintenance plan", "Maintenance plan.", ["Maintenance plan."]),
    "doc-e": ("Maintenance plan two", "Maintenance plan, revised.", ["Maintenance plan, revised."]),
    "doc-f": ("Field theory", "Field theory notes.", ["Field theory notes."]),
}

QUERIES = {
    "q1": {"_id": "q1", "text": "electromagnetic induction", "language": "en", "language_slice": "en",
           "category": "conceptual", "configuration": "default", "target_languages": ["en"], "filters": None},
    "q2": {"_id": "q2", "text": "service agreement termination", "language": "en", "language_slice": "en",
           "category": "exploratory", "configuration": "default", "target_languages": ["en"], "filters": None},
    "q3": {"_id": "q3", "text": "coils and magnetic flux", "language": "en", "language_slice": "en",
           "category": "conceptual", "configuration": "default", "target_languages": ["en"], "filters": None},
    "q4": {"_id": "q4", "text": "maintenance plan", "language": "en", "language_slice": "en",
           "category": "conceptual", "configuration": "default", "target_languages": ["en"], "filters": None},
    "q5": {"_id": "q5", "text": "field theory", "language": "en", "language_slice": "en",
           "category": "conceptual", "configuration": "default", "target_languages": ["en"], "filters": None},
}

# The pool after `qrels-drafter apply-review`: q1 accepted, q2 left undecided,
# q3's doc-a changed by the reviewer (its own draft), doc-b unchanged.
DRAFTS = {
    "q1": [("doc-a", 2, ["doc-a:p:b-0001"], "verified", DRAFTER)],
    "q2": [("doc-c", 2, ["doc-c:p:b-0001"], "draft", DRAFTER), ("doc-d", 0, [], "draft", DRAFTER)],
    "q3": [("doc-a", 3, ["doc-a:p:b-0001", "doc-a:p:b-0002"], "draft", REVIEWER),
           ("doc-b", 3, ["doc-b:p:b-0001"], "verified", DRAFTER)],
    "q4": [("doc-e", 2, ["doc-e:p:b-0001"], "verified", DRAFTER)],
    "q5": [("doc-f", 2, ["doc-f:p:b-0001"], "verified", DRAFTER)],
}
PASSAGES = {
    "q1": [("doc-a:p:b-0001", 2, "verified", DRAFTER)],
    "q2": [("doc-c:p:b-0001", 2, "draft", DRAFTER), ("doc-d:p:b-0001", 0, "draft", DRAFTER)],
    "q3": [("doc-a:p:b-0001", 3, "draft", REVIEWER), ("doc-a:p:b-0002", 1, "draft", REVIEWER),
           ("doc-b:p:b-0001", 3, "verified", DRAFTER)],
    "q4": [("doc-e:p:b-0001", 2, "verified", DRAFTER)],
    "q5": [("doc-f:p:b-0001", 2, "verified", DRAFTER)],
}


def sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


def checks(**overrides) -> dict:
    values = {"plausible": True, "category_fit": True, "language_fit": True, "answerable": True,
              "unique_target": True, "near_duplicate_of": None}
    values.update(overrides)
    return values


def review_row(query_id: str, verdict: str, **overrides) -> dict:
    row = {
        "query_id": query_id,
        "verdict": verdict,
        "query_checks": checks(),
        "document_grades": [],
        "passage_grades": [],
        "missing_documents": [],
        "proposed_query": None,
        "notes": "checked the text; no change",
    }
    row.update(overrides)
    return row


def reply(query_id: str, document_id: str, verdict: str = "adjudicated", grade: object = 2,
          reason: str = "the passage states the answer") -> str:
    return json.dumps({"query_id": query_id, "document_id": document_id, "verdict": verdict,
                       "grade": grade, "reason": reason})


def adj_row(query_id: str, document_id: str, draft_grade: int, review_grade: int | None,
            adjudicated_grade: int | None, verdict: str = "adjudicated", notes: str = "checked") -> dict:
    return {
        "query_id": query_id,
        "document_id": document_id,
        "draft_grade": draft_grade,
        "review_grade": review_grade,
        "adjudicated_grade": adjudicated_grade,
        "verdict": verdict,
        "notes": notes,
    }


class FakeClient:
    """Answers by (query, document), records calls, and never opens a socket."""

    def __init__(self, replies: dict[str, list[str]] | None = None, default_grade: int = 2):
        self.replies = {key: list(value) for key, value in (replies or {}).items()}
        self.default_grade = default_grade
        self.calls: list[str] = []
        self.messages: list[list[dict]] = []
        self.threads: set[str] = set()
        self._lock = threading.Lock()

    def complete(self, messages):
        payload = json.loads(messages[1]["content"])
        dispute = payload["dispute"]
        key = f"{dispute['query_id']}/{dispute['document_id']}"
        with self._lock:
            self.calls.append(key)
            self.messages.append(messages)
            self.threads.add(threading.current_thread().name)
            queue = self.replies.get(key) or []
            content = queue.pop(0) if queue else reply(
                dispute["query_id"], dispute["document_id"], grade=self.default_grade
            )
        return Completion(content, "fp-test", {})


def make_fixture(root: Path) -> dict:
    corpus = root / "corpus"
    corpus.mkdir()
    (corpus / "manifest.json").write_text(json.dumps({"corpus_hash": HASH}), encoding="utf-8")
    document_rows, passage_rows = [], []
    for doc, (title, text, passages) in DOCS.items():
        document_rows.append(
            {
                "_id": doc,
                "title": title,
                "text": text,
                "metadata": {
                    "relative_path": f"files/documents/secret/{doc}.txt",
                    "source_set_id": "synthetic-office-v1",
                    "format": "txt",
                    "languages": ["en"],
                    "text_sha256": sha(text),
                    "byte_count": len(text.encode("utf-8")),
                    "modified_at": "2019-05-01T12:00:00Z",
                    "duplicate_cluster_ids": [],
                    "version_group_id": None,
                    "version_number": None,
                    "is_latest": True,
                },
            }
        )
        offset = 0
        for index, passage in enumerate(passages, 1):
            passage_rows.append(
                {
                    "_id": f"{doc}:p:b-{index:04d}",
                    "document_id": doc,
                    "start_utf8": offset,
                    "text": passage,
                    "text_sha256": sha(passage),
                }
            )
            offset += len(passage.encode("utf-8")) + 2
    write_jsonl(corpus / "corpus.jsonl", document_rows)
    write_jsonl(corpus / "passages.jsonl", passage_rows)

    judgment_set = root / "sdc-v1"
    judgment_set.mkdir()
    (judgment_set / "judgment-set.json").write_text(
        json.dumps({"judgment_set_id": "sdc-v1", "compatible_corpus_hashes": [HASH], "state": "frozen"}),
        encoding="utf-8",
    )
    write_jsonl(judgment_set / "queries.dev.jsonl", list(QUERIES.values()))

    def provenance(drafted_by: str, state: str) -> dict:
        return {"adjudicated_by": None, "drafted_by": drafted_by, "llm_prompt_sha256": HASH,
                "state": state, "verified_by": [] if state == "draft" else [REVIEWER]}

    pool = root / "pool"
    pool.mkdir()
    drafts, passages = [], []
    for query_id, items in DRAFTS.items():
        for document_id, grade, evidence, state, drafted_by in items:
            drafts.append(
                {
                    "document_id": document_id,
                    "document_text_sha256": sha(DOCS[document_id][1]),
                    "evidence_passage_ids": evidence,
                    "grade": grade,
                    "judgment_set_id": "sdc-v2",
                    "provenance": provenance(drafted_by, state),
                    "query_id": query_id,
                    "subtopic_labels": ["termination"] if query_id == "q2" and document_id == "doc-c" else [],
                }
            )
        for passage_id, grade, state, drafted_by in PASSAGES[query_id]:
            passages.append(
                {
                    "document_id": passage_id.split(":p:", 1)[0],
                    "evidence_spans": [],
                    "grade": grade,
                    "judgment_set_id": "sdc-v2",
                    "passage_id": passage_id,
                    "passage_text_sha256": HASH,
                    "provenance": provenance(drafted_by, state),
                    "query_id": query_id,
                }
            )
    write_jsonl(pool / "qrels.draft.documents.jsonl", drafts)
    write_jsonl(pool / "qrels.draft.passages.jsonl", passages)
    (pool / "judgment-set.json").write_text(
        json.dumps({"judgment_set_id": "sdc-v2", "state": "draft", "supersedes": "sdc-v1"}),
        encoding="utf-8",
    )
    write_jsonl(pool / "queries.draft.jsonl", [
        {"_id": query_id, "text": query["text"], "category": query["category"],
         "provenance": {"adjudicated_by": None, "drafted_by": DRAFTER, "llm_prompt_sha256": HASH,
                        "state": "draft" if query_id == "q2" else "verified",
                        "verified_by": [] if query_id == "q2" else [REVIEWER]}}
        for query_id, query in QUERIES.items()
    ])
    write_jsonl(pool / "responses.jsonl", [
        {"query_id": "q3", "document_id": "doc-a",
         "judgment": {"grade": 1, "passages": [], "subtopic_labels": [], "reason": "mentions flux once"}},
        {"query_id": "q2", "document_id": "doc-c",
         "judgment": {"grade": 2, "passages": [], "subtopic_labels": ["termination"],
                      "reason": "the clause ends the agreement"}},
    ])

    review_log = root / "sdc-v2.deepseek-flash.prompt-v1.jsonl"
    write_jsonl(review_log, [
        review_row("q1", "accept"),
        review_row("q2", "needs_adjudication", query_checks=checks(unique_target=False),
                   notes="two documents fit the intent equally; I cannot choose"),
        review_row(
            "q3",
            "fix_grades",
            document_grades=[
                {"document_id": "doc-a", "draft_grade": 1, "grade": 3,
                 "evidence_passage_ids": ["doc-a:p:b-0001", "doc-a:p:b-0002"],
                 "subtopic_labels": [], "reason": "the second passage states the flux directly"},
                {"document_id": "doc-b", "draft_grade": 3, "grade": 3,
                 "evidence_passage_ids": ["doc-b:p:b-0001"], "subtopic_labels": [],
                 "reason": "unchanged"},
            ],
            passage_grades=[{"passage_id": "doc-a:p:b-0001", "draft_grade": 1, "grade": 3,
                             "reason": "the answer"},
                            {"passage_id": "doc-a:p:b-0002", "draft_grade": 1, "grade": 1,
                             "reason": "background"}],
            notes="raised doc-a to 3",
        ),
        review_row(
            "q4",
            "fix_grades",
            document_grades=[{"document_id": "doc-e", "draft_grade": 2, "grade": 2,
                              "evidence_passage_ids": ["doc-e:p:b-0001"], "subtopic_labels": [],
                              "reason": "evidence reset, same grade"}],
            notes="changed the evidence only",
        ),
        review_row("q5", "fix_query", query_checks=checks(unique_target=False),
                   proposed_query={"text": "field theory notes"}, notes="rewrite proposed"),
    ])
    return {"corpus": corpus, "judgment_set": judgment_set, "pool": pool, "review": review_log}


class AdjudicationFixture(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.paths = make_fixture(self.root)
        self.documents, _ = load_review_documents(self.paths["corpus"], set(DOCS))
        self.prompt = load_adjudication_prompt()

    def rows(self, name: str = "qrels.draft.documents.jsonl") -> list[dict]:
        return [json.loads(line) for line in (self.paths["pool"] / name).read_text(encoding="utf-8").splitlines()]

    def review_rows(self) -> list[dict]:
        return [json.loads(line) for line in self.paths["review"].read_text(encoding="utf-8").splitlines()]

    def plan(self, document_rows=None, review_rows=None, reject_rows=None):
        return plan_adjudication(
            document_rows if document_rows is not None else self.rows(),
            self.rows("qrels.draft.passages.jsonl"),
            review_rows if review_rows is not None else self.review_rows(),
            QUERIES,
            load_draft_reasons(self.paths["pool"]),
            tuple(reject_rows or ()),
        )

    def evidence(self, query_id: str, document_id: str, limits: ReviewLimits | None = None):
        dispute = next(
            item for item in self.plan().disputes
            if item.query_id == query_id and item.document_id == document_id
        )
        return build_evidence(
            dispute=dispute,
            query=QUERIES[query_id],
            document=self.documents[document_id],
            passage_rows=[row for row in self.rows("qrels.draft.passages.jsonl")
                          if row["query_id"] == query_id and row["document_id"] == document_id],
            set_id="sdc-v2",
            base_set_id="sdc-v1",
            split="dev",
            limits=limits or ReviewLimits(),
        )

    def context(self, client=None) -> AdjudicationContext:
        return AdjudicationContext(self.prompt, client or FakeClient(), "google_ai/gemini-4-neon",
                                   ADJUDICATOR, "sdc-v2", "sdc-v1", "dev")

    def cache_path(self) -> Path:
        return self.root / CACHE


class PromptTests(AdjudicationFixture):
    def test_prompt_is_versioned_and_hashed(self):
        self.assertEqual(self.prompt.version, "adjudication-v1")
        self.assertEqual(self.prompt.text, ADJUDICATION_PROMPT)
        self.assertEqual(self.prompt.sha256, hashlib.sha256((ADJUDICATION_PROMPT + "\n").encode("utf-8")).hexdigest())
        self.assertIn("SPEC-0004", self.prompt.text)
        self.assertIn("unjudgeable", self.prompt.text)

    def test_rubric_note_is_sent_only_when_given(self):
        self.assertNotIn("set_rubric", json.loads(self.evidence("q3", "doc-a").message))
        dispute = next(item for item in self.plan().disputes
                       if item.query_id == "q3" and item.document_id == "doc-a")
        noted = build_evidence(
            dispute=dispute, query=QUERIES["q3"], document=self.documents["doc-a"],
            passage_rows=[], set_id="sdc-v2", base_set_id="sdc-v1", split="dev",
            limits=ReviewLimits(), rubric_note=("A fact without the city is 1.",),
        )
        self.assertEqual(json.loads(noted.message)["set_rubric"], ["A fact without the city is 1."])

    def test_changed_grade_prompt_carries_both_grades_and_the_review_evidence(self):
        # SPEC-0004 §5.5: the adjudicator decides between the draft and the review.
        payload = json.loads(self.evidence("q3", "doc-a").message)
        self.assertEqual(payload["dispute"], {"kind": "changed_grade", "query_id": "q3", "document_id": "doc-a"})
        self.assertEqual(payload["draft"]["grade"], 1)
        self.assertEqual(payload["draft"]["reason"], "mentions flux once")
        self.assertEqual(payload["review"]["document"]["grade"], 3)
        self.assertEqual(payload["review"]["document"]["draft_grade"], 1)
        self.assertIn("second passage states the flux", payload["review"]["document"]["reason"])
        self.assertEqual(payload["review"]["verdict"], "fix_grades")
        self.assertIn("query_checks", payload["review"])
        self.assertEqual(payload["document"]["text"], DOCS["doc-a"][1])
        self.assertEqual([p["passage_id"] for p in payload["document"]["passages"]],
                         ["doc-a:p:b-0001", "doc-a:p:b-0002"])
        self.assertEqual([p["grade"] for p in payload["document"]["passages"]], [3, 1])
        self.assertEqual(payload["query"]["text"], "coils and magnetic flux")

    def test_needs_adjudication_prompt_has_no_review_grade(self):
        payload = json.loads(self.evidence("q2", "doc-d").message)
        self.assertEqual(payload["dispute"]["kind"], "needs_adjudication")
        self.assertIsNone(payload["review"]["document"])
        self.assertEqual(payload["draft"]["grade"], 0)
        self.assertIn("cannot choose", payload["review"]["notes"])
        self.assertFalse(payload["review"]["query_checks"]["unique_target"])

    def test_retry_evidence_carries_the_filename_only_when_asked(self):
        # D-0122: a filename_partial query needs the document's relative path,
        # which the normal evidence deliberately omits.
        dispute = self.plan().disputes[2]
        kwargs = dict(
            dispute=dispute, query=QUERIES["q3"], document=self.documents["doc-a"],
            passage_rows=[row for row in self.rows("qrels.draft.passages.jsonl")
                          if row["query_id"] == "q3" and row["document_id"] == "doc-a"],
            set_id="sdc-v2", base_set_id="sdc-v1", split="dev", limits=ReviewLimits(),
        )
        self.assertNotIn("filename", json.loads(build_evidence(**kwargs).message)["document"])
        payload = json.loads(build_evidence(**kwargs, include_filename=True).message)
        self.assertEqual(payload["document"]["filename"], "files/documents/secret/doc-a.txt")

    def test_merging_a_retry_replaces_the_unjudgeable_row(self):
        path = self.root / "merged-adjudication.jsonl"

        def row(document_id, verdict, grade):
            return {"query_id": "q2", "document_id": document_id, "draft_grade": 1,
                    "review_grade": None, "adjudicated_grade": grade, "verdict": verdict,
                    "notes": "decided"}

        write_jsonl(path, [row("doc-c", "unjudgeable", None), row("doc-d", "adjudicated", 0)])
        result = merge_log_rows(path, {("q2", "doc-c"): row("doc-c", "adjudicated", 2)})
        self.assertEqual(result, {"replaced": 1, "unjudgeable": 0})
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        self.assertEqual([row["adjudicated_grade"] for row in rows], [2, 0])

    def test_prompt_sends_no_path_and_is_deterministic(self):
        first, second = self.evidence("q3", "doc-a"), self.evidence("q3", "doc-a")
        self.assertEqual(first.message, second.message)
        self.assertNotIn("files/documents/secret", first.message)
        self.assertNotIn("relative_path", first.message)
        self.assertNotIn(self.paths["corpus"].as_posix(), first.message)
        self.assertNotIn(REVIEWER, first.message)  # no identity leaks into the evidence

    def test_prompt_is_bounded_by_the_document_limits(self):
        payload = json.loads(
            self.evidence("q3", "doc-a", ReviewLimits(document_chars=8, passage_chars=4)).message
        )
        self.assertLessEqual(len(payload["document"]["text"]), 8)
        self.assertTrue(payload["document"]["text_truncated"])
        self.assertTrue(all(len(p["text"]) <= 4 for p in payload["document"]["passages"]))


class SelectionTests(AdjudicationFixture):
    def test_selects_only_changed_grades_and_needs_adjudication(self):
        # SPEC-0004 §5.5: only a disagreement or an undecided query is adjudicated.
        plan = self.plan()
        self.assertEqual(
            [(d.query_id, d.document_id, d.kind) for d in plan.disputes],
            [("q2", "doc-c", "needs_adjudication"),
             ("q2", "doc-d", "needs_adjudication"),
             ("q3", "doc-a", "changed_grade")],
        )
        self.assertEqual(plan.disputes[2].draft_grade, 1)
        self.assertEqual(plan.disputes[2].review_grade, 3)
        self.assertIsNone(plan.disputes[0].review_grade)
        self.assertEqual(plan.skipped_verdicts,
                         {"accept": 1, "fix_grades_without_grade_change": 1, "fix_query_without_draft": 1})
        self.assertEqual(plan.set_id, "sdc-v2")
        self.assertIn(REVIEWER, plan.drafted_by)
        self.assertIn(DRAFTER, plan.drafted_by)

    def test_a_fix_query_with_draft_documents_is_adjudicated(self):
        # A fix_query row can carry the rewrite's own drafts, but nothing is
        # applied to the current query: its still-draft documents are decided
        # by the third family and the rewrite rides along as context (D-0121).
        rows = self.rows()
        target = next(row for row in rows if row["query_id"] == "q5")
        target["provenance"]["state"] = "draft"
        review = review_row(
            "q5", "fix_query", query_checks=checks(unique_target=False),
            proposed_query={"text": "field theory notes"}, notes="rewrite proposed",
        )
        plan = self.plan(document_rows=rows, review_rows=[review])
        self.assertEqual(
            [(item.query_id, item.document_id, item.kind) for item in plan.disputes],
            [("q5", "doc-f", "needs_adjudication")],
        )
        evidence = build_evidence(
            dispute=plan.disputes[0],
            query=QUERIES["q5"],
            document=self.documents["doc-f"],
            passage_rows=[row for row in self.rows("qrels.draft.passages.jsonl")
                          if row["query_id"] == "q5"],
            set_id="sdc-v2",
            base_set_id="sdc-v1",
            split="dev",
            limits=ReviewLimits(),
        )
        payload = json.loads(evidence.message)
        self.assertEqual(payload["review"]["verdict"], "fix_query")
        self.assertEqual(payload["review"]["proposed_query"], {"text": "field theory notes"})
        self.assertIsNone(payload["review"]["document"])

    def test_a_reject_grades_each_positive_draft_zero_and_skips_zeros(self):
        reject = review_row("q2", "reject", notes="searched every listed document; none answers")
        plan = self.plan(review_rows=[], reject_rows=[reject])
        pairs = [(item.document_id, item.draft_grade, item.review_grade, item.from_reject)
                 for item in plan.disputes]
        self.assertEqual(pairs, [("doc-c", 2, 0, True)])
        self.assertEqual(plan.skipped_verdicts.get("reject_grade_already_zero"), 1)

    def test_a_reject_of_an_already_decided_query_is_refused(self):
        reject = review_row("q1", "reject", notes="searched every listed document; none answers")
        with self.assertRaises(AdjudicationError):
            self.plan(review_rows=[], reject_rows=[reject])

    def test_a_reject_in_both_logs_is_refused(self):
        reject = review_row("q2", "reject", notes="searched every listed document; none answers")
        with self.assertRaises(AdjudicationError):
            self.plan(reject_rows=[reject])

    def test_a_non_reject_row_in_the_reject_log_is_refused(self):
        accept = review_row("q2", "accept")
        with self.assertRaises(AdjudicationError):
            self.plan(review_rows=[], reject_rows=[accept])

    def test_a_decided_pool_row_is_refused(self):
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        next(row for row in rows if row["query_id"] == "q3" and row["document_id"] == "doc-a")[
            "provenance"]["state"] = "verified"
        with self.assertRaises(AdjudicationError):
            self.plan(document_rows=rows)

    def test_a_stale_needs_adjudication_query_is_refused(self):
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        for row in rows:
            if row["query_id"] == "q2":
                row["provenance"]["state"] = "verified"
        with self.assertRaises(AdjudicationError):
            self.plan(document_rows=rows)

    def test_a_pair_the_pool_does_not_hold_is_refused(self):
        rows = [row for row in self.rows() if not (row["query_id"] == "q3" and row["document_id"] == "doc-a")]
        with self.assertRaises(AdjudicationError):
            self.plan(document_rows=rows)

    def test_a_pool_grade_that_matches_neither_side_is_refused(self):
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        next(row for row in rows if row["query_id"] == "q3" and row["document_id"] == "doc-a")["grade"] = 0
        with self.assertRaises(AdjudicationError):
            self.plan(document_rows=rows)

    def test_a_needs_adjudication_row_with_grades_is_refused(self):
        review = [json.loads(json.dumps(row)) for row in self.review_rows()]
        entry = next(row for row in review if row["query_id"] == "q2")
        entry["document_grades"] = [{"document_id": "doc-c", "draft_grade": 2, "grade": 3, "reason": "x"}]
        with self.assertRaises(AdjudicationError):
            self.plan(review_rows=review)

    def test_an_unknown_review_verdict_is_refused(self):
        review = [json.loads(json.dumps(row)) for row in self.review_rows()]
        review[0]["verdict"] = "maybe"
        with self.assertRaises(AdjudicationError):
            self.plan(review_rows=review)

    def test_malformed_pool_rows_are_refused_without_a_crash(self):
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        del rows[0]["grade"]
        with self.assertRaises(AdjudicationError):
            index_pool_rows(rows, self.rows("qrels.draft.passages.jsonl"))
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        rows[0]["provenance"] = {}
        with self.assertRaises(AdjudicationError):
            index_pool_rows(rows, self.rows("qrels.draft.passages.jsonl"))
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        rows.append(json.loads(json.dumps(rows[0])))
        with self.assertRaises(AdjudicationError):
            index_pool_rows(rows, self.rows("qrels.draft.passages.jsonl"))

    def test_draft_reasons_come_from_the_response_cache(self):
        # SPEC-0004 §4.6 carries no reason field; the drafter's cache does.
        reasons = load_draft_reasons(self.paths["pool"])
        self.assertEqual(reasons[("q3", "doc-a")], "mentions flux once")
        self.assertEqual(reasons[("q2", "doc-c")], "the clause ends the agreement")
        self.assertNotIn(("q1", "doc-a"), reasons)

    def test_a_missing_response_cache_is_not_an_error(self):
        (self.paths["pool"] / "responses.jsonl").unlink()
        self.assertEqual(load_draft_reasons(self.paths["pool"]), {})
        payload = json.loads(self.evidence("q3", "doc-a").message)
        self.assertEqual(payload["draft"]["reason"], "")
        self.assertFalse(payload["draft"]["reason_recorded"])


class RejectEvidenceTests(AdjudicationFixture):
    def test_a_reject_dispute_evidence_states_the_reject_and_a_zero(self):
        # The third family must see the reviewer's reject and notes, plus the
        # implicit per-document grade 0 it is asked to decide (D-0118).
        reject = review_row("q2", "reject", notes="searched every listed document; none answers")
        dispute = self.plan(review_rows=[], reject_rows=[reject]).disputes[0]
        evidence = build_evidence(
            dispute=dispute,
            query=QUERIES["q2"],
            document=self.documents["doc-c"],
            passage_rows=[row for row in self.rows("qrels.draft.passages.jsonl")
                          if row["query_id"] == "q2" and row["document_id"] == "doc-c"],
            set_id="sdc-v2",
            base_set_id="sdc-v1",
            split="dev",
            limits=ReviewLimits(),
        )
        payload = json.loads(evidence.message)
        self.assertEqual(payload["dispute"]["kind"], "changed_grade")
        self.assertEqual(payload["review"]["verdict"], "reject")
        self.assertEqual(payload["review"]["document"]["grade"], 0)
        self.assertEqual(payload["dispute"]["document_id"], "doc-c")
        self.assertIn("none answers", payload["review"]["notes"])


class ReplyTests(AdjudicationFixture):
    def test_a_valid_reply_becomes_the_fixed_row_shape(self):
        row = parse_adjudication_reply(reply("q3", "doc-a", grade=3), self.evidence("q3", "doc-a"))
        self.assertEqual(list(row), list(ROW_KEYS))
        self.assertEqual(row["adjudicated_grade"], 3)
        self.assertEqual(row["verdict"], "adjudicated")
        self.assertEqual((row["draft_grade"], row["review_grade"]), (1, 3))
        self.assertEqual(row, json.loads(json.dumps(row)))

    def test_unjudgeable_stays_unjudged_and_is_never_zero(self):
        # SPEC-0004 §5.5: unjudged means absent, not grade 0.
        row = parse_adjudication_reply(
            reply("q2", "doc-d", verdict="unjudgeable", grade=None, reason="the passage is illegible"),
            self.evidence("q2", "doc-d"),
        )
        self.assertEqual(row["verdict"], "unjudgeable")
        self.assertIsNone(row["adjudicated_grade"])
        self.assertNotEqual(row["adjudicated_grade"], 0)

    def test_thinking_and_prose_are_tolerated(self):
        content = " thinkingweighing both</think>Here it is: " + reply("q3", "doc-a", grade=3)
        self.assertEqual(
            parse_adjudication_reply(content, self.evidence("q3", "doc-a"))["adjudicated_grade"], 3
        )

    def test_json_inside_a_think_block_is_parsed(self):
        content = " thinkingweighing both\n" + reply("q3", "doc-a", grade=3) + "\n</think>"
        self.assertEqual(
            parse_adjudication_reply(content, self.evidence("q3", "doc-a"))["adjudicated_grade"], 3
        )

    def test_invalid_replies_raise_a_specific_correction(self):
        good = {"query_id": "q3", "document_id": "doc-a", "verdict": "adjudicated", "grade": 3,
                "reason": "the passage states it"}
        cases = {
            "not json": "nothing here",
            "wrong query": {**good, "query_id": "q2"},
            "wrong document": {**good, "document_id": "doc-b"},
            "unknown verdict": {**good, "verdict": "maybe"},
            "grade range": {**good, "grade": 4},
            "negative grade": {**good, "grade": -1},
            "bool grade": {**good, "grade": True},
            "float grade": {**good, "grade": 3.0},
            "no grade": {key: value for key, value in good.items() if key != "grade"},
            "unjudgeable with grade": {**good, "verdict": "unjudgeable"},
            "unjudgeable with zero": {**good, "verdict": "unjudgeable", "grade": 0},
            "empty reason": {**good, "reason": "  "},
            "reason not text": {**good, "reason": 7},
            "no reason": {key: value for key, value in good.items() if key != "reason"},
        }
        evidence = self.evidence("q3", "doc-a")
        for name, payload in cases.items():
            with self.subTest(name):
                with self.assertRaises(AdjudicationError):
                    parse_adjudication_reply(
                        payload if isinstance(payload, str) else json.dumps(payload), evidence
                    )


class FamilyTests(unittest.TestCase):
    def test_the_adjudicator_must_be_pinned_by_date(self):
        check_adjudicator(ADJUDICATOR, "google_ai/gemini-4-neon")
        check_adjudicator("llm:google/gemini-4-neon@2026-11-29")
        for bad in ["gemini", "llm:gemini-4-neon", "llm:gemini-4-neon@latest",
                    "llm:gemini-4-neon@google_ai/gemini-4-neon", "llm:gemini@2026-13-99"]:
            with self.subTest(bad=bad):
                with self.assertRaises(AdjudicationError):
                    check_adjudicator(bad, "google_ai/gemini-4-neon")

    def test_the_drafter_and_reviewer_families_are_refused(self):
        # ADR-0026: a model never decides a record its own family already handled.
        for bad in ["llm:thinkingmachines/Inkling-2-Mini@2026-11-29",
                    "llm:Inkling-2-Mini@2026-11-29",
                    "llm:THINKINGMACHINES/inkling@2026-11-29",
                    "llm:deepseek-flash@2026-11-29",
                    "llm:deepseek/deepseek-v3@2026-11-29",
                    "llm:DeepSeek-R1@2026-11-29"]:
            with self.subTest(bad=bad):
                with self.assertRaises(AdjudicationError):
                    check_adjudicator(bad)

    def test_self_adjudication_is_refused(self):
        check_self_adjudication(ADJUDICATOR, (DRAFTER, REVIEWER))
        with self.assertRaises(AdjudicationError):
            check_self_adjudication("llm:thinkingmachines/Inkling-2-Mini@2026-11-29", (DRAFTER,))
        with self.assertRaises(AdjudicationError):
            check_self_adjudication("llm:deepseek-flash@2026-11-29", (REVIEWER,))
        check_self_adjudication(ADJUDICATOR, ("tool:qrels-drafter@0.1.0",))

    def test_the_participant_identity_must_be_pinned(self):
        check_reviewed_by(REVIEWER)
        with self.assertRaises(AdjudicationError):
            check_reviewed_by("deepseek-flash")


class RunTests(AdjudicationFixture):
    def evidences(self):
        return [self.evidence(d.query_id, d.document_id) for d in self.plan().disputes]

    def test_log_is_written_from_the_cache_in_deterministic_order(self):
        evidences = self.evidences()
        stats = run_adjudications(self.context(), evidences, self.cache_path(), workers=1)
        self.assertEqual((stats["ok"], stats["failed"], stats["cached"]), (3, 0, 0))
        output = self.root / "reviews" / "sdc-v2.adjudication-v1.jsonl"
        summary = write_log(self.context(), evidences, self.cache_path(), output)
        self.assertTrue(summary["complete"])
        self.assertEqual(summary["verdict_counts"], {"adjudicated": 3, "unjudgeable": 0})
        rows = [json.loads(line) for line in output.read_text(encoding="utf-8").splitlines()]
        self.assertEqual([(row["query_id"], row["document_id"]) for row in rows],
                         [("q2", "doc-c"), ("q2", "doc-d"), ("q3", "doc-a")])
        for row in rows:
            self.assertEqual(list(row), list(ROW_KEYS))
        self.assertEqual(summary["prompt_sha256"], self.prompt.sha256)

    def test_an_invalid_reply_is_retried_with_the_correction(self):
        client = FakeClient({"q3/doc-a": ["not json", reply("q3", "doc-a", grade=3)]})
        evidences = self.evidences()
        stats = run_adjudications(self.context(client), evidences, self.cache_path(), workers=1)
        self.assertEqual((stats["ok"], stats["failed"]), (3, 0))
        summary = write_log(self.context(client), evidences, self.cache_path(), self.root / "log.jsonl")
        self.assertTrue(summary["complete"])
        attempts = [
            message["content"]
            for messages in client.messages
            for message in messages
            if message["content"].startswith("Invalid reply:")
        ]
        self.assertEqual(len(attempts), 1)
        row = next(json.loads(line) for line in (self.root / "log.jsonl").read_text(encoding="utf-8").splitlines()
                   if json.loads(line)["document_id"] == "doc-a")
        self.assertEqual(row["adjudicated_grade"], 3)

    def test_a_permanently_invalid_reply_stays_missing(self):
        client = FakeClient({"q3/doc-a": ["bad"] * 3})
        evidences = self.evidences()
        stats = run_adjudications(self.context(client), evidences, self.cache_path(), workers=1)
        self.assertEqual((stats["ok"], stats["failed"]), (2, 1))
        summary = write_log(self.context(client), evidences, self.cache_path(), self.root / "log.jsonl")
        self.assertFalse(summary["complete"])
        self.assertEqual(summary["missing_sample"], [["q3", "doc-a"]])
        self.assertEqual(client.calls.count("q3/doc-a"), 3)

    def test_a_failed_reply_keeps_a_content_free_shape(self):
        # A truncation (finish_reason length, empty content) must be
        # distinguishable from prose or a schema rejection after the fact.
        class TruncatedClient:
            def complete(self, messages):
                return Completion("", "fp", {"completion_tokens": 8192}, "length")

        evidences = self.evidences()
        run_adjudications(self.context(TruncatedClient()), evidences, self.cache_path(), workers=1)
        rows = [json.loads(line) for line in self.cache_path().read_text(encoding="utf-8").splitlines()]
        failed = [row for row in rows if "error" in row]
        self.assertTrue(failed)
        self.assertEqual(failed[0]["reply"]["finish_reason"], "length")
        self.assertEqual(failed[0]["reply"]["content_chars"], 0)
        self.assertEqual(failed[0]["reply"]["completion_tokens"], 8192)

    def test_an_unjudgeable_reply_is_decided_but_never_complete(self):
        client = FakeClient({"q2/doc-d": [reply("q2", "doc-d", verdict="unjudgeable", grade=None,
                                                reason="the text is illegible")]})
        evidences = self.evidences()
        run_adjudications(self.context(client), evidences, self.cache_path(), workers=1)
        summary = write_log(self.context(client), evidences, self.cache_path(), self.root / "log.jsonl")
        self.assertFalse(summary["complete"])
        self.assertEqual(summary["unjudgeable_pairs"], ["q2/doc-d"])
        rows = [json.loads(line) for line in (self.root / "log.jsonl").read_text(encoding="utf-8").splitlines()]
        row = next(row for row in rows if row["document_id"] == "doc-d")
        self.assertIsNone(row["adjudicated_grade"])
        self.assertNotEqual(row["adjudicated_grade"], 0)

    def test_resume_skips_cached_pairs(self):
        first = FakeClient()
        run_adjudications(self.context(first), [self.evidence("q3", "doc-a")], self.cache_path(), workers=1)
        second = FakeClient()
        stats = run_adjudications(self.context(second), self.evidences(), self.cache_path(), workers=1)
        self.assertEqual((stats["cached"], stats["requested"]), (1, 2))
        self.assertNotIn("q3/doc-a", second.calls)

    def test_a_changed_pool_grade_invalidates_the_cache(self):
        run_adjudications(self.context(), [self.evidence("q3", "doc-a")], self.cache_path(), workers=1)
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        next(row for row in rows if row["query_id"] == "q3" and row["document_id"] == "doc-a")["grade"] = 1
        plan = self.plan(document_rows=rows)
        dispute = next(item for item in plan.disputes if item.document_id == "doc-a")
        evidence = build_evidence(
            dispute=dispute, query=QUERIES["q3"], document=self.documents["doc-a"],
            passage_rows=self.rows("qrels.draft.passages.jsonl")[2:4],
            set_id="sdc-v2", base_set_id="sdc-v1", split="dev", limits=ReviewLimits(),
        )
        stats = run_adjudications(self.context(), [evidence], self.cache_path(), workers=1)
        self.assertEqual((stats["cached"], stats["requested"]), (0, 1))

    def test_workers_above_the_cap_are_refused(self):
        for workers in (0, 17):
            with self.subTest(workers=workers):
                with self.assertRaises(AdjudicationError):
                    run_adjudications(self.context(), self.evidences(), self.cache_path(), workers=workers)

    def test_concurrency_stays_within_the_worker_count(self):
        client = FakeClient()
        run_adjudications(self.context(client), self.evidences(), self.cache_path(), workers=2)
        self.assertLessEqual(len(client.threads), 2)
        self.assertEqual(len(client.calls), 3)

    def test_cache_rows_hold_no_credential(self):
        run_adjudications(self.context(), self.evidences(), self.cache_path(), workers=1)
        self.assertNotIn("Bearer", self.cache_path().read_text(encoding="utf-8"))


class ApplyTests(AdjudicationFixture):
    def log(self, rows: list[dict] | None = None) -> Path:
        path = self.root / "adjudication.jsonl"
        write_jsonl(path, rows or [
            adj_row("q2", "doc-c", 2, None, 2, notes="the clause ends the agreement"),
            adj_row("q2", "doc-d", 0, None, 0, notes="maintenance is not termination"),
            adj_row("q3", "doc-a", 1, 3, 3, notes="the second passage states the flux"),
        ])
        return path

    def apply(self, **overrides):
        adjudication = overrides.pop("adjudication_path", None)
        values = {
            "pool_dir": self.paths["pool"],
            "adjudication_path": adjudication or self.log(),
            "output_dir": self.root / "applied",
            "adjudicated_by": ADJUDICATOR,
            "reviewed_by": None,
        }
        values.update(overrides)
        return apply_adjudication(**values)

    def applied(self, name: str = "qrels.draft.documents.jsonl") -> list[dict]:
        return [json.loads(line) for line in
                (self.root / "applied" / name).read_text(encoding="utf-8").splitlines()]

    def test_a_high_adjudicated_grade_drops_zero_graded_evidence(self):
        # The drafter may cite a passage it graded 0; assembly refuses a grade
        # 2/3 without a positive, decided passage, so apply must replace it.
        pool = self.root / "pool-zero-evidence"
        pool.mkdir()
        documents = [
            json.loads(line)
            for line in (self.paths["pool"] / "qrels.draft.documents.jsonl").read_text(encoding="utf-8").splitlines()
        ]
        doc = next(row for row in documents if row["document_id"] == "doc-c")
        doc["evidence_passage_ids"] = ["doc-c:p:b-0002"]
        write_jsonl(pool / "qrels.draft.documents.jsonl", documents)
        passages = [
            json.loads(line)
            for line in (self.paths["pool"] / "qrels.draft.passages.jsonl").read_text(encoding="utf-8").splitlines()
        ]
        zero = json.loads(json.dumps(next(row for row in passages if row["passage_id"] == "doc-c:p:b-0001")))
        zero["passage_id"], zero["grade"] = "doc-c:p:b-0002", 0
        passages.append(zero)
        write_jsonl(pool / "qrels.draft.passages.jsonl", passages)

        self.apply(pool_dir=pool, adjudication_path=self.log())
        row = next(item for item in self.applied() if item["document_id"] == "doc-c")
        self.assertEqual(row["evidence_passage_ids"], ["doc-c:p:b-0001"])

    def test_a_high_adjudicated_grade_without_positive_evidence_is_refused(self):
        pool = self.root / "pool-no-evidence"
        pool.mkdir()
        documents = [
            json.loads(line)
            for line in (self.paths["pool"] / "qrels.draft.documents.jsonl").read_text(encoding="utf-8").splitlines()
        ]
        doc = next(row for row in documents if row["document_id"] == "doc-c")
        doc["evidence_passage_ids"] = ["doc-c:p:b-0002"]
        write_jsonl(pool / "qrels.draft.documents.jsonl", documents)
        passages = [
            json.loads(line)
            for line in (self.paths["pool"] / "qrels.draft.passages.jsonl").read_text(encoding="utf-8").splitlines()
        ]
        passages = [row for row in passages if row["passage_id"] != "doc-c:p:b-0001"]
        zero = json.loads(json.dumps(passages[0]))
        zero["passage_id"], zero["document_id"], zero["grade"] = "doc-c:p:b-0002", "doc-c", 0
        passages.append(zero)
        write_jsonl(pool / "qrels.draft.passages.jsonl", passages)

        with self.assertRaises(AdjudicationError):
            self.apply(pool_dir=pool, adjudication_path=self.log())

    def test_apply_writes_a_new_directory_and_never_touches_the_pool(self):
        # SPEC-0004 §4.7: drafts are mutable only through a new artifact.
        before = {path.name: path.read_bytes() for path in self.paths["pool"].iterdir()}
        summary = self.apply()
        self.assertTrue(summary["complete"])
        self.assertEqual(summary["applied_pairs"], 3)
        after = {path.name: path.read_bytes() for path in self.paths["pool"].iterdir()}
        self.assertEqual(before, after)
        self.assertTrue((self.root / "applied" / "qrels.draft.documents.jsonl").exists())
        self.assertTrue((self.root / "applied" / "queries.draft.jsonl").exists())
        self.assertTrue((self.root / "applied" / "judgment-set.json").exists())

    def test_a_grade_two_or_three_cites_evidence_when_required(self):
        dispute = self.plan().disputes[2]
        evidence = build_evidence(
            dispute=dispute,
            query=QUERIES["q3"],
            document=self.documents["doc-a"],
            passage_rows=[row for row in self.rows("qrels.draft.passages.jsonl")
                          if row["query_id"] == "q3" and row["document_id"] == "doc-a"],
            set_id="sdc-v2",
            base_set_id="sdc-v1",
            split="dev",
            limits=ReviewLimits(),
            require_evidence=True,
        )
        payload = json.loads(reply("q3", "doc-a", grade=3))
        with self.assertRaises(AdjudicationError):
            parse_adjudication_reply(json.dumps(payload), evidence)
        payload["evidence_passage_ids"] = ["doc-a:p:b-0001"]
        row = parse_adjudication_reply(json.dumps(payload), evidence)
        self.assertEqual(row["evidence_passage_ids"], ["doc-a:p:b-0001"])

    def test_a_grade_two_or_three_rejects_a_foreign_passage(self):
        evidence = self.evidence("q3", "doc-a")
        payload = json.loads(reply("q3", "doc-a", grade=3))
        payload["evidence_passage_ids"] = ["doc-b:p:b-0001"]
        with self.assertRaises(AdjudicationError):
            parse_adjudication_reply(json.dumps(payload), evidence)

    def test_a_cited_evidence_passage_is_accepted_and_graded_positive(self):
        rows = [
            adj_row("q2", "doc-c", 2, None, 2, notes="the clause ends the agreement"),
            adj_row("q2", "doc-d", 0, None, 0, notes="not termination"),
            adj_row("q3", "doc-a", 1, 3, 3, notes="the passage states the flux"),
        ]
        rows[2]["evidence_passage_ids"] = ["doc-a:p:b-0001"]
        self.apply(adjudication_path=self.log(rows))
        document = next(row for row in self.applied() if row["document_id"] == "doc-a")
        self.assertEqual(document["evidence_passage_ids"], ["doc-a:p:b-0001"])
        passage = next(
            row for row in self.applied("qrels.draft.passages.jsonl")
            if row["passage_id"] == "doc-a:p:b-0001"
        )
        self.assertGreaterEqual(passage["grade"], 1)

    def test_provenance_keeps_the_drafter_evidence_and_records_the_adjudicator(self):
        # SPEC-0004 §4.6 / R20: a verifier never authors the grade it verifies.
        self.apply()
        row = next(row for row in self.applied()
                   if row["query_id"] == "q3" and row["document_id"] == "doc-a")
        self.assertEqual(row["grade"], 3)
        provenance = row["provenance"]
        self.assertEqual(provenance["drafted_by"], REVIEWER)
        self.assertEqual(provenance["llm_prompt_sha256"], HASH)
        self.assertEqual(row["evidence_passage_ids"], ["doc-a:p:b-0001", "doc-a:p:b-0002"])
        self.assertEqual(provenance["state"], "verified")
        self.assertEqual(provenance["verified_by"], [ADJUDICATOR])
        self.assertIsNone(provenance["adjudicated_by"])

    def test_passage_judgments_behind_a_decided_document_are_verified_too(self):
        self.apply()
        passages = self.applied("qrels.draft.passages.jsonl")
        for passage in passages:
            if passage["query_id"] in ("q2", "q3") and passage["document_id"] != "doc-b":
                self.assertEqual(passage["provenance"]["state"], "verified")
                self.assertIn(ADJUDICATOR, passage["provenance"]["verified_by"])
        untouched = next(p for p in passages if p["document_id"] == "doc-b")
        self.assertEqual(untouched["provenance"]["verified_by"], [REVIEWER])

    def test_reviewed_by_turns_a_two_participant_record_into_adjudicated(self):
        self.apply(reviewed_by=REVIEWER)
        rows = self.applied()
        needs = next(row for row in rows if row["query_id"] == "q2" and row["document_id"] == "doc-c")
        self.assertEqual(needs["provenance"]["state"], "adjudicated")
        self.assertEqual(needs["provenance"]["adjudicated_by"], ADJUDICATOR)
        self.assertEqual(set(needs["provenance"]["verified_by"]), {REVIEWER, ADJUDICATOR})
        self.assertEqual(needs["grade"], 2)
        # The changed grade is the reviewer's own draft: only the adjudicator
        # can verify it, so it stays schema-valid as `verified`.
        changed = next(row for row in rows if row["query_id"] == "q3" and row["document_id"] == "doc-a")
        self.assertEqual(changed["provenance"]["state"], "verified")
        self.assertIsNone(changed["provenance"]["adjudicated_by"])

    def test_applied_provenance_passes_the_generator_validator(self):
        self.apply(reviewed_by=REVIEWER)
        for name in ("qrels.draft.documents.jsonl", "qrels.draft.passages.jsonl"):
            for row in self.applied(name):
                with self.subTest(name=name, query=row["query_id"], document=row["document_id"]):
                    generator._validate_provenance(row["provenance"], file=name)

    def test_unjudgeable_is_applied_as_unjudged_not_as_zero(self):
        rows = [
            adj_row("q2", "doc-c", 2, None, 2),
            adj_row("q2", "doc-d", 0, None, None, verdict="unjudgeable", notes="the text is illegible"),
            adj_row("q3", "doc-a", 1, 3, 3),
        ]
        summary = self.apply(adjudication_path=self.log(rows))
        self.assertFalse(summary["complete"])
        self.assertEqual(summary["unresolved"], ["q2/doc-d: unjudgeable"])
        row = next(row for row in self.applied() if row["document_id"] == "doc-d")
        self.assertEqual(row["grade"], 0)  # the old draft grade, not an adjudicated 0
        self.assertEqual(row["provenance"]["state"], "draft")
        self.assertEqual(row["provenance"]["verified_by"], [])
        # One undecided document keeps the whole needs_adjudication query a draft.
        query = next(q for q in self.applied("queries.draft.jsonl") if q["_id"] == "q2")
        self.assertEqual(query["provenance"]["state"], "draft")

    def test_a_missing_row_leaves_the_query_undecided(self):
        summary = self.apply(adjudication_path=self.log([
            adj_row("q2", "doc-c", 2, None, 2),
            adj_row("q3", "doc-a", 1, 3, 3),
        ]))
        self.assertFalse(summary["complete"])
        self.assertIn("q2/doc-d: still draft, no adjudication row", summary["unresolved"])

    def test_a_rejected_query_makes_its_adjudicated_rows_rejected(self):
        queries = [json.loads(line) for line in
                   (self.paths["pool"] / "queries.draft.jsonl").read_text(encoding="utf-8").splitlines()]
        next(q for q in queries if q["_id"] == "q3")["provenance"]["state"] = "rejected"
        write_jsonl(self.paths["pool"] / "queries.draft.jsonl", queries)
        self.apply()
        row = next(row for row in self.applied()
                   if row["query_id"] == "q3" and row["document_id"] == "doc-a")
        self.assertEqual(row["grade"], 3)
        self.assertEqual(row["provenance"]["state"], "rejected")
        self.assertIsNone(row["provenance"]["adjudicated_by"])
        self.assertNotIn(ADJUDICATOR, row["provenance"]["verified_by"])

    def test_a_needs_adjudication_query_row_is_decided(self):
        self.apply()
        query = next(q for q in self.applied("queries.draft.jsonl") if q["_id"] == "q2")
        self.assertEqual(query["provenance"]["state"], "verified")
        self.assertIn(ADJUDICATOR, query["provenance"]["verified_by"])

    def test_a_grade_zero_clears_the_evidence_and_keeps_the_provenance(self):
        self.apply(adjudication_path=self.log([
            adj_row("q2", "doc-c", 2, None, 2),
            adj_row("q2", "doc-d", 0, None, 0),
            adj_row("q3", "doc-a", 1, 3, 0, notes="the passage does not answer the intent"),
        ]))
        row = next(row for row in self.applied()
                   if row["query_id"] == "q3" and row["document_id"] == "doc-a")
        self.assertEqual(row["grade"], 0)
        self.assertEqual(row["evidence_passage_ids"], [])
        self.assertEqual(row["provenance"]["drafted_by"], REVIEWER)
        self.assertEqual(row["provenance"]["llm_prompt_sha256"], HASH)

    def test_a_grade_two_without_evidence_falls_back_to_the_positive_passages(self):
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        for row in rows:
            if row["query_id"] == "q3" and row["document_id"] == "doc-a":
                row["grade"] = 1
                row["evidence_passage_ids"] = []
        write_jsonl(self.paths["pool"] / "qrels.draft.documents.jsonl", rows)
        self.apply(adjudication_path=self.log([
            adj_row("q2", "doc-c", 2, None, 2),
            adj_row("q2", "doc-d", 0, None, 0),
            adj_row("q3", "doc-a", 1, 3, 2, notes="relevant but incomplete"),
        ]))
        row = next(row for row in self.applied()
                   if row["query_id"] == "q3" and row["document_id"] == "doc-a")
        self.assertEqual(row["grade"], 2)
        self.assertEqual(row["evidence_passage_ids"], ["doc-a:p:b-0001", "doc-a:p:b-0002"])

    def test_apply_refuses_a_log_pair_the_pool_does_not_hold(self):
        with self.assertRaises(AdjudicationError):
            self.apply(adjudication_path=self.log([
                adj_row("q2", "doc-c", 2, None, 2),
                adj_row("q2", "doc-d", 0, None, 0),
                adj_row("q3", "doc-a", 1, 3, 3),
                adj_row("q9", "doc-a", 1, 3, 3),
            ]))

    def test_apply_refuses_a_row_that_is_no_longer_a_dispute(self):
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        next(row for row in rows if row["query_id"] == "q3" and row["document_id"] == "doc-a")[
            "provenance"]["state"] = "verified"
        write_jsonl(self.paths["pool"] / "qrels.draft.documents.jsonl", rows)
        with self.assertRaises(AdjudicationError):
            self.apply()

    def test_apply_refuses_writing_in_place_or_over_a_nonempty_directory(self):
        with self.assertRaises(AdjudicationError):
            self.apply(output_dir=self.paths["pool"])
        (self.root / "applied").mkdir()
        (self.root / "applied" / "keep.txt").write_text("x", encoding="utf-8")
        with self.assertRaises(AdjudicationError):
            self.apply()

    def test_apply_refuses_a_grade_that_changed_since_adjudication(self):
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        next(row for row in rows if row["query_id"] == "q3" and row["document_id"] == "doc-a")["grade"] = 2
        write_jsonl(self.paths["pool"] / "qrels.draft.documents.jsonl", rows)
        with self.assertRaises(AdjudicationError):
            self.apply()

    def test_apply_refuses_a_grade_two_without_any_positive_passage(self):
        rows = [json.loads(json.dumps(row)) for row in self.rows()]
        for row in rows:
            if row["query_id"] == "q2" and row["document_id"] == "doc-d":
                row["evidence_passage_ids"] = []
        write_jsonl(self.paths["pool"] / "qrels.draft.documents.jsonl", rows)
        with self.assertRaises(AdjudicationError):
            self.apply(adjudication_path=self.log([
                adj_row("q2", "doc-c", 2, None, 2),
                adj_row("q2", "doc-d", 0, None, 2, notes="it fits after all"),
                adj_row("q3", "doc-a", 1, 3, 3),
            ]))

    def test_apply_is_deterministic(self):
        self.apply()
        first = (self.root / "applied" / "qrels.draft.documents.jsonl").read_bytes()
        second_dir = self.root / "applied-2"
        self.apply(output_dir=second_dir)
        self.assertEqual(first, (second_dir / "qrels.draft.documents.jsonl").read_bytes())

    def test_apply_refuses_malformed_adjudication_rows(self):
        good = adj_row("q3", "doc-a", 1, 3, 3)
        cases = {
            "missing key": {key: value for key, value in good.items() if key != "verdict"},
            "extra key": {**good, "confidence": 0.9},
            "unknown verdict": {**good, "verdict": "maybe"},
            "unjudgeable with grade": {**good, "verdict": "unjudgeable"},
            "adjudicated without grade": {**good, "adjudicated_grade": None},
            "bad draft grade": {**good, "draft_grade": 4},
            "empty notes": {**good, "notes": ""},
        }
        for name, row in cases.items():
            with self.subTest(name):
                path = self.root / f"bad-{name.replace(' ', '-')}.jsonl"
                write_jsonl(path, [row])
                with self.assertRaises(AdjudicationError):
                    load_adjudication_rows(path)
        path = self.root / "twice.jsonl"
        write_jsonl(path, [good, good])
        with self.assertRaises(AdjudicationError):
            load_adjudication_rows(path)
        self.assertEqual(DISPUTE_KINDS, ("changed_grade", "needs_adjudication"))


class CliTests(AdjudicationFixture):
    def args(self, **overrides) -> list[str]:
        values = {
            "--judgment-set": str(self.paths["judgment_set"]),
            "--split": "dev",
            "--pool": str(self.paths["pool"]),
            "--review-log": str(self.paths["review"]),
            "--corpus": str(self.paths["corpus"]),
            "--output": str(self.root / "reviews" / "sdc-v2.adjudication-v1.jsonl"),
            "--model": "google_ai/gemini-4-neon",
            "--adjudicated-by": ADJUDICATOR,
            "--base-url": "http://127.0.0.1:9/v1",
            "--cache": str(self.root / "cache.jsonl"),
        }
        values.update(overrides)
        argv = ["adjudicate"]
        for key, value in values.items():
            argv.extend([key, value])
        return argv

    def output_path(self) -> Path:
        return self.root / "reviews" / "sdc-v2.adjudication-v1.jsonl"

    def run_cli(self, argv: list[str], client) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.dict(os.environ, {"SEEKY_DRAFT_API_KEY": "sk-test-SECRET-123"}), \
                mock.patch.object(cli, "OpenAICompatibleClient", lambda *a, **k: client), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(argv)
        self.assertNotIn("sk-test-SECRET-123", out.getvalue() + err.getvalue())
        return code, out.getvalue(), err.getvalue()

    def test_cli_writes_the_log_and_exits_zero(self):
        client = FakeClient()
        code, out, _ = self.run_cli(self.args(), client)
        self.assertEqual(code, 0)
        summary = json.loads(out)
        self.assertEqual(summary["adjudicated_pairs"], 3)
        self.assertTrue(summary["complete"])
        self.assertEqual(summary["changed_grade_pairs"], 1)
        self.assertEqual(summary["needs_adjudication_pairs"], 2)
        self.assertEqual(summary["prompt_version"], "adjudication-v1")
        self.assertEqual(summary["prompt_sha256"], self.prompt.sha256)
        rows = [json.loads(line) for line in self.output_path().read_text(encoding="utf-8").splitlines()]
        self.assertEqual([(r["query_id"], r["document_id"]) for r in rows],
                         [("q2", "doc-c"), ("q2", "doc-d"), ("q3", "doc-a")])
        self.assertNotIn("sk-test-SECRET-123", self.output_path().read_text(encoding="utf-8"))

    def test_cli_no_json_mode_builds_the_client_without_json_mode(self):
        for extra, expected in (([], True), (["--no-json-mode"], False)):
            with self.subTest(extra=extra):
                seen = {}

                def build(*a, **k):
                    seen.update(k)
                    return FakeClient()

                out, err = io.StringIO(), io.StringIO()
                with mock.patch.dict(os.environ, {"SEEKY_DRAFT_API_KEY": "sk-test"}), \
                        mock.patch.object(cli, "OpenAICompatibleClient", build), \
                        contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                    code = cli.main(self.args(**{"--cache": str(self.root / f"cache-{expected}.jsonl")}) + extra)
                self.assertEqual(code, 0)
                self.assertIs(seen["json_mode"], expected)

    def test_cli_exits_three_while_a_dispute_is_missing(self):
        client = FakeClient({"q3/doc-a": ["bad"] * 3})
        code, out, _ = self.run_cli(self.args(), client)
        self.assertEqual(code, 3)
        self.assertEqual(json.loads(out)["missing_pairs"], 1)

    def test_cli_exits_three_for_an_unjudgeable_pair(self):
        client = FakeClient({"q2/doc-d": [reply("q2", "doc-d", verdict="unjudgeable", grade=None,
                                                reason="the text is illegible")]})
        code, out, _ = self.run_cli(self.args(), client)
        self.assertEqual(code, 3)
        self.assertEqual(json.loads(out)["verdict_counts"]["unjudgeable"], 1)

    def test_cli_exits_two_without_a_key(self):
        with mock.patch.dict(os.environ, {}, clear=True):
            with contextlib.redirect_stderr(io.StringIO()) as err:
                code = cli.main(self.args())
        self.assertEqual(code, 2)
        self.assertIn("SEEKY_DRAFT_API_KEY", err.getvalue())

    def test_cli_refuses_a_drafter_or_reviewer_family(self):
        for identity in ["llm:Inkling-2-Mini@2026-11-29", "llm:deepseek-flash@2026-11-29"]:
            with self.subTest(identity=identity):
                client = FakeClient()
                code, _, err = self.run_cli(self.args(**{"--adjudicated-by": identity}), client)
                self.assertEqual(code, 2)
                self.assertIn("family", err)
                self.assertEqual(client.calls, [])

    def test_cli_refuses_an_incompatible_corpus(self):
        manifest_path = self.paths["judgment_set"] / "judgment-set.json"
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["compatible_corpus_hashes"] = ["b" * 64]
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        code, _, err = self.run_cli(self.args(), FakeClient())
        self.assertEqual(code, 2)
        self.assertIn("not compatible", err)

    def test_cli_limit_adjudicates_only_the_first_pairs(self):
        client = FakeClient()
        code, out, _ = self.run_cli(self.args(**{"--limit": "1"}), client)
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out)["adjudicated_pairs"], 1)
        self.assertEqual(client.calls, ["q2/doc-c"])

    def test_cli_refuses_a_negative_limit(self):
        code, _, err = self.run_cli(self.args(**{"--limit": "-1"}), FakeClient())
        self.assertEqual(code, 2)
        self.assertIn("--limit", err)

    def test_cli_rejects_workers_outside_the_cap(self):
        for workers in ("0", "17"):
            with self.subTest(workers=workers):
                with self.assertRaises(SystemExit):
                    with contextlib.redirect_stderr(io.StringIO()):
                        cli.main(self.args(**{"--workers": workers}))

    def test_apply_cli_writes_the_new_directory(self):
        adjudication = self.root / "adjudication.jsonl"
        write_jsonl(adjudication, [
            adj_row("q2", "doc-c", 2, None, 2),
            adj_row("q2", "doc-d", 0, None, 0),
            adj_row("q3", "doc-a", 1, 3, 3),
        ])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cli.main([
                "apply-adjudication",
                "--pool", str(self.paths["pool"]),
                "--adjudication", str(adjudication),
                "--output", str(self.root / "applied"),
                "--adjudicated-by", ADJUDICATOR,
                "--reviewed-by", REVIEWER,
            ])
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out.getvalue())["applied_pairs"], 3)
        self.assertTrue((self.root / "applied" / "qrels.draft.documents.jsonl").exists())

    def test_apply_cli_exits_three_when_a_pair_stays_unjudged(self):
        adjudication = self.root / "adjudication.jsonl"
        write_jsonl(adjudication, [
            adj_row("q2", "doc-c", 2, None, 2),
            adj_row("q2", "doc-d", 0, None, None, verdict="unjudgeable"),
            adj_row("q3", "doc-a", 1, 3, 3),
        ])
        with contextlib.redirect_stdout(io.StringIO()):
            code = cli.main([
                "apply-adjudication",
                "--pool", str(self.paths["pool"]),
                "--adjudication", str(adjudication),
                "--output", str(self.root / "applied"),
                "--adjudicated-by", ADJUDICATOR,
            ])
        self.assertEqual(code, 3)


if __name__ == "__main__":
    unittest.main()
