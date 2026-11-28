"""`apply-review` turns a prompt-v1 review log into provenance (ADR-0026, WP-1.4).

The second `sdc-v1` review returns JSON Lines verdicts; applying them by hand
across tens of thousands of records is error-prone. Only draft records change,
a reviewer's changed or added records become its own drafts, and a reviewer
can never verify its own draft.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import support
from qrels_drafter.jsonio import jsonl_bytes, read_jsonl, write_bytes
from qrels_drafter.review import apply_review, prompt_sha256

REVIEWER = "llm:other-model@2026-11-28"
PROMPT = support.REPO_ROOT / "docs" / "benchmarks" / "judgment-review-prompt.md"


class ApplyReview(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="qrels-review-"))
        self.directory = self.root / "bench" / "qrels" / "sdc" / "drafts" / "sdc-v1"
        shutil.copytree(support.draft_fixture(), self.directory)
        self.queries = read_jsonl(self.directory / "queries.draft.jsonl")
        self.documents = read_jsonl(self.directory / "qrels.draft.documents.jsonl")
        self.ids = [row["_id"] for row in self.queries]
        self.prompt_hash = prompt_sha256(PROMPT)

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def _apply(self, entries: list[dict], reviewer: str = REVIEWER) -> dict:
        log = self.root / "review.jsonl"
        log.write_text("".join(json.dumps(entry) + "\n" for entry in entries), encoding="utf-8")
        return apply_review(support.CORPUS, self.directory, log, reviewer, self.prompt_hash)

    def _rows(self, query_id: str):
        queries = {row["_id"]: row for row in read_jsonl(self.directory / "queries.draft.jsonl")}
        documents = [r for r in read_jsonl(self.directory / "qrels.draft.documents.jsonl") if r["query_id"] == query_id]
        passages = [r for r in read_jsonl(self.directory / "qrels.draft.passages.jsonl") if r["query_id"] == query_id]
        return queries[query_id], documents, passages

    def test_accept_verifies_every_record_of_the_query_only(self):
        target, other = self.ids[0], self.ids[1]
        self._apply([{"query_id": target, "verdict": "accept"}])
        query, documents, passages = self._rows(target)
        for row in [query, *documents, *passages]:
            self.assertEqual(row["provenance"]["state"], "verified")
            self.assertEqual(row["provenance"]["verified_by"], [REVIEWER])
        query, documents, passages = self._rows(other)
        for row in [query, *documents, *passages]:
            self.assertEqual(row["provenance"]["state"], "draft")

    def test_reject_rejects_the_query_and_its_records(self):
        self._apply([{"query_id": self.ids[0], "verdict": "reject"}])
        query, documents, passages = self._rows(self.ids[0])
        for row in [query, *documents, *passages]:
            self.assertEqual(row["provenance"]["state"], "rejected")

    def test_fix_grades_makes_changed_and_added_records_the_reviewers_drafts(self):
        query_id = self.ids[0]
        _, documents, _ = self._rows(query_id)
        changed = next(row for row in documents if row["grade"] >= 1)
        judged = {row["document_id"] for row in documents}
        corpus_ids = [row["_id"] for row in read_jsonl(support.CORPUS / "corpus.jsonl")]
        added = next(doc for doc in corpus_ids if doc not in judged)
        self._apply([{
            "query_id": query_id,
            "verdict": "fix_grades",
            "document_grades": [
                {"document_id": changed["document_id"], "draft_grade": changed["grade"], "grade": 0,
                 "evidence_passage_ids": [], "subtopic_labels": []},
                {"document_id": added, "draft_grade": None, "grade": 0,
                 "evidence_passage_ids": [], "subtopic_labels": []},
            ],
            "passage_grades": [],
        }])
        query, documents, passages = self._rows(query_id)
        self.assertEqual(query["provenance"]["state"], "verified")
        rows = {row["document_id"]: row for row in documents}
        for doc_id in (changed["document_id"], added):
            provenance = rows[doc_id]["provenance"]
            self.assertEqual(provenance["state"], "draft", doc_id)
            self.assertEqual(provenance["drafted_by"], REVIEWER)
            self.assertEqual(provenance["llm_prompt_sha256"], self.prompt_hash)
            self.assertEqual(rows[doc_id]["grade"], 0)
            self.assertEqual(rows[doc_id]["evidence_passage_ids"], [])
        for doc_id, row in rows.items():
            if doc_id not in (changed["document_id"], added):
                self.assertEqual(row["provenance"]["state"], "verified", doc_id)

    def test_a_reviewer_never_verifies_its_own_draft(self):
        query_id = self.ids[0]
        rows = read_jsonl(self.directory / "queries.draft.jsonl")
        for row in rows:
            if row["_id"] == query_id:
                row["provenance"]["drafted_by"] = REVIEWER
                row["provenance"].pop("tool_config_sha256", None)
                row["provenance"]["llm_prompt_sha256"] = "0" * 64
        write_bytes(self.directory / "queries.draft.jsonl", jsonl_bytes(rows))
        before = (self.directory / "queries.draft.jsonl").read_bytes()
        with self.assertRaises(ValueError):
            self._apply([{"query_id": self.ids[1], "verdict": "accept"}, {"query_id": query_id, "verdict": "accept"}])
        self.assertEqual((self.directory / "queries.draft.jsonl").read_bytes(), before)

    def test_unknown_query_or_verdict_writes_nothing(self):
        before = (self.directory / "queries.draft.jsonl").read_bytes()
        for entry in ({"query_id": "q-missing", "verdict": "accept"}, {"query_id": self.ids[0], "verdict": "maybe"}):
            with self.assertRaises(ValueError):
                self._apply([entry])
            self.assertEqual((self.directory / "queries.draft.jsonl").read_bytes(), before)

    def test_fix_query_and_adjudication_change_nothing(self):
        before = (self.directory / "queries.draft.jsonl").read_bytes()
        summary = self._apply([
            {"query_id": self.ids[0], "verdict": "fix_query"},
            {"query_id": self.ids[1], "verdict": "needs_adjudication"},
        ])
        self.assertEqual(summary["fix_query"], [self.ids[0]])
        self.assertEqual(summary["needs_adjudication"], [self.ids[1]])
        self.assertEqual((self.directory / "queries.draft.jsonl").read_bytes(), before)

    def test_generator_accepts_the_reviewed_set(self):
        self._apply([
            {"query_id": self.ids[0], "verdict": "accept"},
            {"query_id": self.ids[1], "verdict": "reject"},
        ])
        environment = dict(os.environ)
        environment["PYTHONPATH"] = str(support.GENERATOR)
        finished = subprocess.run(
            [sys.executable, "-m", "sdc_generator", "judgments", "validate", "--allow-draft",
             "--set", str(self.directory), "--corpus", str(support.CORPUS)],
            cwd=str(support.REPO_ROOT), env=environment, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        self.assertEqual(finished.returncode, 0, finished.stdout + finished.stderr)


if __name__ == "__main__":
    unittest.main()
