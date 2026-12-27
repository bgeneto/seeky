"""`apply-review` turns a prompt-v1 review log into provenance (ADR-0026, WP-1.4).

The second `sdc-v1` review returns JSON Lines verdicts; applying them by hand
across tens of thousands of records is error-prone. Only draft records change,
a reviewer's changed or added records become its own drafts, and a reviewer
can never verify its own draft.
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import support
from qrels_drafter import cli
from qrels_drafter.jsonio import jsonl_bytes, load_json, pretty_bytes, read_jsonl, write_bytes
from qrels_drafter.review import apply_review, prompt_sha256

REVIEWER = "llm:other-model@2026-11-28"
PROMPT = support.REPO_ROOT / "docs" / "benchmarks" / "judgment-review-prompt.md"
DESK_PROMPT = support.REPO_ROOT / "docs" / "benchmarks" / "desk-question-review-prompt.md"
NEGATIVES = "negative_queries.draft.jsonl"
TOOL = "tool:desk-maker@1.0.0"
DRAFTER = "llm:example/hosted-drafter@2026-12-01"
FILES = ("queries.draft.jsonl", "qrels.draft.documents.jsonl", "qrels.draft.passages.jsonl")


def validate(directory: Path) -> subprocess.CompletedProcess:
    """``judgments validate --allow-draft`` of the generator."""

    environment = dict(os.environ)
    environment["PYTHONPATH"] = str(support.GENERATOR)
    return subprocess.run(
        [sys.executable, "-m", "sdc_generator", "judgments", "validate", "--allow-draft",
         "--set", str(directory), "--corpus", str(support.CORPUS)],
        cwd=str(support.REPO_ROOT), env=environment, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )


def draft_provenance(drafted_by: str) -> dict:
    hash_field = "tool_config_sha256" if drafted_by.startswith("tool:") else "llm_prompt_sha256"
    return {"adjudicated_by": None, "drafted_by": drafted_by, "state": "draft", "verified_by": [],
            hash_field: "a" * 64}


def write_desk_draft(directory: Path) -> None:
    """A small desk draft: a tool question, a cross-lingual model question, two without an answer."""

    corpus = support.CORPUS
    documents = [row for row in read_jsonl(corpus / "corpus.jsonl")
                 if row["metadata"]["file_class"] == "document" and not row["metadata"]["duplicate_cluster_ids"]]
    passages: dict[str, dict] = {}
    for row in read_jsonl(corpus / "passages.jsonl"):
        passages.setdefault(row["document_id"], row)
    seed = "sdc-desk-v1-split-v1"
    directory.mkdir(parents=True)
    write_bytes(directory / "judgment-set.json", pretty_bytes({
        "schema_version": 1, "judgment_set_id": "sdc-desk-v1", "state": "draft", "split_seed": seed,
        "split_by": "family", "compatible_corpus_hashes": [load_json(corpus / "manifest.json")["corpus_hash"]],
        "query_counts": {"dev": 0, "test": 0}, "negative_query_counts": {"dev": 0, "test": 0},
        "query_file_sha256": {}, "file_sha256": {}, "test_pool_system_ids": [], "supersedes": None,
        "test_exposure": "unexposed",
    }))
    queries, judged_documents, judged_passages = [], [], []
    for query_id, document, kind, category, language, language_slice, drafted_by in (
        ("q-desk-1", documents[0], "title", "known_item", "en-US", "en", TOOL),
        ("q-desk-2", documents[1], "two_languages", "cross_language", "pt-BR", "cross_lingual", DRAFTER),
    ):
        queries.append({
            "_id": query_id, "text": f"synthetic words {query_id}", "language": language,
            "target_languages": ["en"], "language_slice": language_slice, "category": category,
            "kind": kind, "answer": "family", "configuration": "default", "split": "dev", "filters": None,
            "provenance": draft_provenance(drafted_by),
        })
        passage = passages[document["_id"]]
        common = {"judgment_set_id": "sdc-desk-v1", "query_id": query_id, "document_id": document["_id"],
                  "grade": 3}
        judged_documents.append(common | {
            "document_text_sha256": document["metadata"]["text_sha256"], "evidence_passage_ids": [passage["_id"]],
            "subtopic_labels": [], "provenance": draft_provenance(drafted_by)})
        judged_passages.append(common | {
            "passage_id": passage["_id"], "passage_text_sha256": passage["text_sha256"], "evidence_spans": [],
            "provenance": draft_provenance(drafted_by)})
    negatives = []
    for query_id in ("q-desk-none-1", "q-desk-none-2"):
        digest = hashlib.sha256(f"SDC1\0{seed}\0negative-query-split\0{query_id}".encode()).digest()
        negatives.append({
            "_id": query_id, "text": f"absent subject {query_id}", "language": "pt-BR", "kind": "no_answer",
            "reason": "subject_missing", "split": "dev" if digest[0] < 128 else "test",
            "provenance": draft_provenance(TOOL),
        })
    for name, rows in zip((*FILES, NEGATIVES), (queries, judged_documents, judged_passages, negatives)):
        write_bytes(directory / name, jsonl_bytes(rows))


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

    def _cited(self, query_id: str, file_grade: int) -> tuple[str, str]:
        """A file of the query with one evidence passage, at the grade given."""

        rows = read_jsonl(self.directory / "qrels.draft.documents.jsonl")
        row = next(row for row in rows if row["query_id"] == query_id and row["evidence_passage_ids"])
        row["grade"] = file_grade
        write_bytes(self.directory / "qrels.draft.documents.jsonl", jsonl_bytes(rows))
        [passage_id] = row["evidence_passage_ids"]
        return row["document_id"], passage_id

    def _passage_grade(self, query_id: str, passage_id: str, grade: int) -> dict:
        return {"query_id": query_id, "verdict": "fix_grades",
                "passage_grades": [{"passage_id": passage_id, "grade": grade}]}

    def test_the_evidence_of_a_file_leaves_with_the_grade_of_its_passage(self):
        query_id = self.ids[0]
        document_id, passage_id = self._cited(query_id, 1)
        summary = self._apply([self._passage_grade(query_id, passage_id, 0)])
        _, documents, passages = self._rows(query_id)
        row = next(row for row in documents if row["document_id"] == document_id)
        self.assertEqual((row["grade"], row["evidence_passage_ids"]), (1, []))
        # The file record changed, so another reviewer has to verify it.
        self.assertEqual(row["provenance"]["state"], "draft")
        self.assertEqual(row["provenance"]["drafted_by"], REVIEWER)
        self.assertEqual(next(r for r in passages if r["passage_id"] == passage_id)["grade"], 0)
        self.assertEqual(summary["reviewer_drafts"], 2)
        finished = validate(self.directory)
        self.assertEqual(finished.returncode, 0, finished.stdout + finished.stderr)

    def test_a_log_that_leaves_a_relevant_file_without_evidence_writes_nothing(self):
        query_id = self.ids[0]
        document_id, passage_id = self._cited(query_id, 2)
        before = {path.name: path.read_bytes() for path in self.directory.iterdir()}
        with self.assertRaisesRegex(ValueError, f"{query_id}/{document_id}"):
            self._apply([self._passage_grade(query_id, passage_id, 0)])
        self.assertEqual({path.name: path.read_bytes() for path in self.directory.iterdir()}, before)

    def test_the_evidence_of_a_verified_file_is_disputed_and_not_removed(self):
        query_id = self.ids[0]
        document_id, passage_id = self._cited(query_id, 3)
        # The first reviewer changes the passage: the file stays verified.
        self._apply([self._passage_grade(query_id, passage_id, 2)])
        second = "llm:second-model@2026-12-26"
        summary = self._apply([self._passage_grade(query_id, passage_id, 0)], reviewer=second)
        _, documents, passages = self._rows(query_id)
        row = next(row for row in documents if row["document_id"] == document_id)
        self.assertEqual(row["evidence_passage_ids"], [passage_id])
        self.assertEqual(row["provenance"]["disputed_by"], [second])
        passage = next(r for r in passages if r["passage_id"] == passage_id)
        self.assertEqual((passage["grade"], passage["provenance"]["state"]), (2, "draft"))
        self.assertEqual(summary["out_of_scope"], [f"{query_id}/{passage_id}"])
        self.assertEqual(summary["open_disagreements"], [query_id])
        finished = validate(self.directory)
        self.assertEqual(finished.returncode, 0, finished.stdout + finished.stderr)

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

    def test_a_rejected_query_that_was_verified_waits_for_a_third_reviewer(self):
        target, other = self.ids[0], self.ids[1]
        self._apply([{"query_id": target, "verdict": "accept"}])
        before = self._rows(target)
        summary = self._apply([
            {"query_id": target, "verdict": "reject"},
            {"query_id": other, "verdict": "accept"},
        ], reviewer="llm:second-model@2026-12-26")
        self.assertEqual((summary["needs_adjudication"], summary["reject"]), ([target], 0))
        self.assertEqual(summary["open_disagreements"], [target])
        # Nothing changes but the mark of the disagreement.
        self.assertEqual(before[0]["provenance"].pop("state"), "verified")
        query, documents, passages = self._rows(target)
        self.assertEqual(query["provenance"].pop("state"), "verified")
        self.assertEqual(query["provenance"].pop("disputed_by"), ["llm:second-model@2026-12-26"])
        self.assertEqual((query, documents, passages), before)
        self.assertEqual(self._rows(other)[0]["provenance"]["state"], "verified")

    def test_generator_accepts_the_reviewed_set(self):
        self._apply([
            {"query_id": self.ids[0], "verdict": "accept"},
            {"query_id": self.ids[1], "verdict": "reject"},
        ])
        finished = validate(self.directory)
        self.assertEqual(finished.returncode, 0, finished.stdout + finished.stderr)

    def test_a_set_without_questions_without_an_answer_is_written_as_before(self):
        # A file of that name which the manifest does not count is left alone (SPEC-0004 4.7).
        stray = b'{"_id":"q-stray","other":"fields"}\n'
        (self.directory / NEGATIVES).write_bytes(stray)
        names = sorted(path.name for path in self.directory.iterdir())
        target = self.ids[0]
        expected = {}
        for name in FILES:
            rows = read_jsonl(self.directory / name)
            for row in rows:
                if row.get("query_id", row.get("_id")) == target:
                    row["provenance"] |= {"state": "verified", "verified_by": [REVIEWER]}
            expected[name] = jsonl_bytes(rows)
        self._apply([{"query_id": target, "verdict": "accept"}])
        for name in FILES:
            self.assertEqual((self.directory / name).read_bytes(), expected[name], name)
        self.assertEqual((self.directory / NEGATIVES).read_bytes(), stray)
        self.assertEqual(sorted(path.name for path in self.directory.iterdir()), names)
        with self.assertRaises(ValueError):
            self._apply([{"query_id": "q-stray", "verdict": "accept"}])


SECOND = "llm:second-model@2026-12-26"
THIRD = "human:third"


class Disagreement(unittest.TestCase):
    """What a second reviewer disputes stays marked until a third one decides (SPEC-0004 5.5)."""

    setUp = ApplyReview.setUp
    tearDown = ApplyReview.tearDown
    _apply = ApplyReview._apply
    _rows = ApplyReview._rows

    def _bytes(self) -> dict:
        return {path.name: path.read_bytes() for path in self.directory.iterdir()}

    def _records(self, query_id: str) -> list[dict]:
        query, documents, passages = self._rows(query_id)
        return [query, *documents, *passages]

    def _disputed_query(self, verdict: str = "reject") -> str:
        self._apply([{"query_id": self.ids[0], "verdict": "accept"}])
        self._apply([{"query_id": self.ids[0], "verdict": verdict}], reviewer=SECOND)
        return self.ids[0]

    def _disputed_grade(self) -> tuple[str, str]:
        """A verified question, and the document whose grade the second reviewer disputes."""

        query_id = self.ids[0]
        self._apply([{"query_id": query_id, "verdict": "accept"}])
        row = next(row for row in self._rows(query_id)[1] if row["grade"] >= 1)
        summary = self._apply([self._grade(query_id, row, 0)], reviewer=SECOND)
        self.assertEqual(summary["open_disagreements"], [query_id])
        return query_id, row["document_id"]

    def _grade(self, query_id: str, row: dict, grade: int) -> dict:
        return {"query_id": query_id, "verdict": "fix_grades", "passage_grades": [], "document_grades": [
            {"document_id": row["document_id"], "grade": grade,
             "evidence_passage_ids": row["evidence_passage_ids"] if grade else [], "subtopic_labels": []}]}

    def _document(self, query_id: str, document_id: str) -> dict:
        return next(row for row in self._rows(query_id)[1] if row["document_id"] == document_id)

    def test_another_grade_for_a_verified_row_marks_that_row(self):
        self._apply([{"query_id": self.ids[0], "verdict": "accept"}])
        before = self._rows(self.ids[0])
        query_id, document_id = self._disputed_grade()
        self.assertEqual(validate(self.directory).returncode, 0)
        after = self._rows(query_id)
        row = next(row for row in after[1] if row["document_id"] == document_id)
        self.assertEqual(row["provenance"].pop("disputed_by"), [SECOND])
        # The grade and the rest of the provenance stay.
        self.assertEqual(after, before)

    def test_a_rewrite_or_an_undecided_verdict_on_a_verified_question_marks_it(self):
        for verdict in ("fix_query", "needs_adjudication"):
            with self.subTest(verdict):
                self.tearDown()
                self.setUp()
                query_id = self.ids[0]
                self._apply([{"query_id": query_id, "verdict": "accept"}])
                before = self._rows(query_id)
                # The reviewer who verified it does not disagree with anyone.
                self.assertEqual(self._apply([{"query_id": query_id, "verdict": verdict}])["open_disagreements"], [])
                summary = self._apply([{"query_id": query_id, "verdict": verdict}], reviewer=SECOND)
                self.assertEqual((summary[verdict], summary["open_disagreements"]), ([query_id], [query_id]))
                self.assertEqual(validate(self.directory).returncode, 0)
                after = self._rows(query_id)
                self.assertEqual(after[0]["provenance"].pop("disputed_by"), [SECOND])
                self.assertEqual(after, before)

    def test_the_third_reviewer_upholds_a_question(self):
        for second in ("reject", "fix_query", "needs_adjudication"):
            with self.subTest(second):
                self.tearDown()
                self.setUp()
                self._upholds(self._disputed_query(second))

    def _upholds(self, query_id: str) -> None:
        summary = self._apply([{"query_id": query_id, "verdict": "accept"}], reviewer=THIRD)
        self.assertEqual((summary["open_disagreements"], summary["adjudicated_records"]), ([], 1))
        provenance = self._rows(query_id)[0]["provenance"]
        self.assertEqual(provenance["state"], "adjudicated")
        self.assertEqual(provenance["adjudicated_by"], THIRD)
        self.assertEqual(provenance["verified_by"], [REVIEWER, SECOND, THIRD])
        self.assertNotIn("disputed_by", provenance)
        finished = validate(self.directory)
        self.assertEqual(finished.returncode, 0, finished.stdout + finished.stderr)

    def test_the_third_reviewer_rejects_a_question(self):
        query_id = self._disputed_query()
        summary = self._apply([{"query_id": query_id, "verdict": "reject"}], reviewer=THIRD)
        self.assertEqual((summary["open_disagreements"], summary["reject"]), ([], 1))
        for row in self._records(query_id):
            self.assertEqual(row["provenance"]["state"], "rejected")
            self.assertIsNone(row["provenance"]["adjudicated_by"])
            self.assertNotIn("disputed_by", row["provenance"])
        self.assertEqual(self._rows(query_id)[0]["provenance"]["verified_by"], [REVIEWER, SECOND, THIRD])
        finished = validate(self.directory)
        self.assertEqual(finished.returncode, 0, finished.stdout + finished.stderr)

    def test_the_third_reviewer_decides_a_grade_either_way(self):
        for decided in ("the first grade", "another grade"):
            with self.subTest(decided):
                self.tearDown()
                self.setUp()
                query_id, document_id = self._disputed_grade()
                row = self._document(query_id, document_id)
                grade = row["grade"] if decided == "the first grade" else 0
                entry = self._grade(query_id, row, grade)
                summary = self._apply([entry], reviewer=THIRD)
                self.assertEqual(summary["open_disagreements"], [])
                self.assertEqual(summary["reviewer_drafts"], 0)
                row = self._document(query_id, document_id)
                self.assertEqual(row["grade"], grade)
                self.assertEqual(row["provenance"]["state"], "adjudicated")
                self.assertEqual(row["provenance"]["adjudicated_by"], THIRD)
                self.assertEqual(row["provenance"]["verified_by"], [REVIEWER, SECOND, THIRD])

    def test_a_reviewer_who_gave_a_verdict_is_not_the_third(self):
        # The first reviewer, the second, and the one who drafted the question.
        writer = "llm:writer@2026-12-26"
        rows = read_jsonl(self.directory / "queries.draft.jsonl")
        provenance = rows[0]["provenance"]
        provenance.pop("tool_config_sha256", None)
        provenance |= {"drafted_by": writer, "llm_prompt_sha256": "0" * 64}
        write_bytes(self.directory / "queries.draft.jsonl", jsonl_bytes(rows))
        query_id = self._disputed_query()
        before = self._bytes()
        for reviewer in (REVIEWER, SECOND, writer):
            for verdict in ("accept", "reject"):
                with self.subTest(reviewer=reviewer, verdict=verdict):
                    summary = self._apply([{"query_id": query_id, "verdict": verdict}], reviewer=reviewer)
                    self.assertEqual(summary["open_disagreements"], [query_id])
                    self.assertEqual(summary["needs_adjudication"], [query_id])
                    self.assertEqual(self._bytes(), before)

    def test_a_rewrite_or_an_undecided_verdict_leaves_it_open(self):
        query_id = self._disputed_query()
        before = self._bytes()
        for verdict in ("fix_query", "needs_adjudication"):
            with self.subTest(verdict):
                summary = self._apply([{"query_id": query_id, "verdict": verdict}], reviewer=THIRD)
                self.assertEqual(summary["open_disagreements"], [query_id])
                self.assertEqual(self._bytes(), before)


class ApplyReviewToADeskDraft(unittest.TestCase):
    """A desk draft has questions that no file answers in a file of their own (SPEC-0004 R32)."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="qrels-review-desk-"))
        self.addCleanup(shutil.rmtree, self.root, True)
        self.directory = self.root / "bench" / "qrels" / "sdc" / "drafts" / "sdc-desk-v1"
        write_desk_draft(self.directory)
        self.log = self.root / "review.jsonl"

    def _write_log(self, entries: list[dict]) -> None:
        self.log.write_text("".join(json.dumps(entry) + "\n" for entry in entries), encoding="utf-8")

    def _apply(self, entries: list[dict], reviewer: str = REVIEWER) -> dict:
        self._write_log(entries)
        return apply_review(support.CORPUS, self.directory, self.log, reviewer, "b" * 64)

    def _provenance(self) -> dict:
        return {row["_id"]: row["provenance"]
                for name in (FILES[0], NEGATIVES) for row in read_jsonl(self.directory / name)}

    def _bytes(self) -> dict:
        return {path.name: path.read_bytes() for path in self.directory.iterdir()}

    def test_the_verdicts_verify_or_reject_every_question(self):
        summary = self._apply([
            {"query_id": "q-desk-1", "verdict": "accept"},
            {"query_id": "q-desk-2", "verdict": "accept"},
            {"query_id": "q-desk-none-1", "verdict": "accept"},
            {"query_id": "q-desk-none-2", "verdict": "reject"},
        ])
        self.assertEqual((summary["accept"], summary["reject"]), (3, 1))
        provenance = self._provenance()
        self.assertEqual(
            {query_id: value["state"] for query_id, value in provenance.items()},
            {"q-desk-1": "verified", "q-desk-2": "verified",
             "q-desk-none-1": "verified", "q-desk-none-2": "rejected"},
        )
        for value in provenance.values():
            self.assertEqual(value["verified_by"], [REVIEWER])
        for name in FILES[1:]:
            for row in read_jsonl(self.directory / name):
                self.assertEqual(row["provenance"]["state"], "verified", name)
        # The tool's and the other model's drafts are both drafts that the generator takes as verified.
        finished = validate(self.directory)
        self.assertEqual(finished.returncode, 0, finished.stdout + finished.stderr)
        self.assertEqual(json.loads(finished.stdout.strip().splitlines()[-1])["negative_queries"], 1)

    def test_a_reviewer_never_verifies_its_own_question_without_an_answer(self):
        rows = read_jsonl(self.directory / NEGATIVES)
        rows[0]["provenance"] = draft_provenance(REVIEWER)
        write_bytes(self.directory / NEGATIVES, jsonl_bytes(rows))
        before = self._bytes()
        with self.assertRaises(ValueError):
            self._apply([{"query_id": "q-desk-1", "verdict": "accept"},
                         {"query_id": "q-desk-none-1", "verdict": "accept"}])
        self.assertEqual(self._bytes(), before)

    def test_a_question_without_an_answer_gets_no_judgment(self):
        before = self._bytes()
        document_id = read_jsonl(self.directory / FILES[1])[0]["document_id"]
        with self.assertRaisesRegex(ValueError, "no judgments"):
            self._apply([{"query_id": "q-desk-none-1", "verdict": "fix_grades", "document_grades": [
                {"document_id": document_id, "grade": 0, "evidence_passage_ids": [], "subtopic_labels": []}]}])
        self.assertEqual(self._bytes(), before)

    def test_an_id_in_both_files_is_refused(self):
        rows = read_jsonl(self.directory / NEGATIVES)
        rows[0]["_id"] = "q-desk-1"
        write_bytes(self.directory / NEGATIVES, jsonl_bytes(rows))
        before = self._bytes()
        with self.assertRaisesRegex(ValueError, "q-desk-1"):
            self._apply([{"query_id": "q-desk-1", "verdict": "accept"}])
        self.assertEqual(self._bytes(), before)

    def test_the_drafts_of_a_model_reviewer_carry_the_prompt_of_the_set(self):
        passage = read_jsonl(self.directory / FILES[2])[0]
        self._write_log([{"query_id": passage["query_id"], "verdict": "fix_grades",
                          "passage_grades": [{"passage_id": passage["passage_id"], "grade": 1}]}])
        arguments = ["apply-review", "--corpus", str(support.CORPUS), "--set", str(self.directory),
                     "--review", str(self.log), "--reviewer", REVIEWER]
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(arguments), 0)
        changed = next(row for row in read_jsonl(self.directory / FILES[2])
                       if row["passage_id"] == passage["passage_id"] and row["query_id"] == passage["query_id"])
        self.assertEqual(changed["provenance"]["llm_prompt_sha256"], prompt_sha256(DESK_PROMPT))


if __name__ == "__main__":
    unittest.main()
