"""Hermetic tests for the prompt-v1 reviewer: no network, temporary fixtures."""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

TOOL_ROOT = Path(__file__).resolve().parents[1]
REPO_ROOT = TOOL_ROOT.parents[1]
sys.path.insert(0, str(TOOL_ROOT))

from pool_drafter import cli  # noqa: E402
from pool_drafter.client import Completion, FatalClientError  # noqa: E402
from pool_drafter.review import (  # noqa: E402
    CACHE,
    DOCUMENT_GRADE_KEYS,
    PASSAGE_GRADE_KEYS,
    QUERY_CHECK_KEYS,
    ROW_KEYS,
    ReviewContext,
    ReviewError,
    ReviewLimits,
    build_evidence,
    check_reviewer,
    check_self_review,
    load_draft_rows,
    load_review_documents,
    load_review_prompt,
    parse_review_reply,
    plan_review,
    run_reviews,
    write_log,
)

HASH = "a" * 64
DRAFTER = "llm:thinkingmachines/Inkling-2-Mini@c9d028302cd0f035fdf8e7e91f089a4ce94d2195"
REVIEWER = "llm:deepseek-flash@2026-11-29"

DOCS = {
    "doc-a": ("Faraday notes", "Faraday induction.\n\nCoils and flux.", ["Faraday induction.", "Coils and flux."]),
    "doc-b": ("Invoice", "Invoice 42.", ["Invoice 42."]),
    "doc-c": ("Service agreement", "Service agreement.\n\nTermination clause.", ["Service agreement.", "Termination clause."]),
    "doc-d": ("Maintenance plan", "Maintenance plan.", ["Maintenance plan."]),
    "doc-e": ("Field theory", "Field theory notes.", ["Field theory notes."]),
}

QUERIES = {
    "q1": {"_id": "q1", "text": "electromagnetic induction", "language": "en", "language_slice": "en",
           "category": "conceptual", "configuration": "default", "target_languages": ["en"], "filters": None},
    "q2": {"_id": "q2", "text": "service agreement termination", "language": "en", "language_slice": "en",
           "category": "exploratory", "configuration": "default", "target_languages": ["en"], "filters": None},
    "q7": {"_id": "q7", "text": "service agreement in txt", "language": "en", "language_slice": "en",
           "category": "mixed_semantic_metadata", "configuration": "default", "target_languages": ["en"],
           "filters": {"extensions": ["txt"], "folder_prefix": "files/documents/secret/",
                       "modified_after": "2018-01-01T00:00:00Z", "modified_before": "2020-01-01T00:00:00Z"}},
    **{f"q{n}": {"_id": f"q{n}", "text": f"topic {n}", "language": "en", "language_slice": "en",
                 "category": "conceptual", "configuration": "default", "target_languages": ["en"], "filters": None}
       for n in (3, 4, 5, 6)},
}

# One draft document judgment per (query, document): (grade, evidence passage ids).
DRAFTS = {
    "q1": [("doc-a", 2, ["doc-a:p:b-0001"]), ("doc-b", 0, [])],
    "q2": [("doc-c", 2, ["doc-c:p:b-0001"]), ("doc-d", 1, ["doc-d:p:b-0001"])],
    **{f"q{n}": [("doc-a", 1, ["doc-a:p:b-0001"])] for n in (3, 4, 5, 6)},
    "q7": [("doc-c", 2, ["doc-c:p:b-0001"]), ("doc-d", 0, [])],
}
PASSAGE_GRADES = {
    "q1": [("doc-a:p:b-0001", 2)],
    "q2": [("doc-c:p:b-0001", 2), ("doc-d:p:b-0001", 1)],
    **{f"q{n}": [("doc-a:p:b-0001", 1)] for n in (3, 4, 5, 6)},
    "q7": [("doc-c:p:b-0001", 2)],
}


def sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


def checks(**overrides) -> dict:
    values = {key: True for key in QUERY_CHECK_KEYS[:-1]} | {"near_duplicate_of": None}
    values.update(overrides)
    return values


def accept_reply(query_id: str) -> str:
    return json.dumps(
        {
            "query_id": query_id,
            "verdict": "accept",
            "query_checks": checks(),
            "document_grades": [],
            "passage_grades": [],
            "missing_documents": [],
            "proposed_query": None,
            "notes": "checked every draft judgment against the text; no change",
        }
    )


class FatalClient:
    """Refuses the run on the first request, like an exhausted account."""

    def __init__(self):
        self.calls = 0

    def complete(self, messages):
        self.calls += 1
        raise FatalClientError("the model endpoint answered HTTP 402; check the key and its credits")


class TruncatedClient:
    """Returns a cut-off reply three times, like a max_tokens stop."""

    def __init__(self):
        self.calls = 0

    def complete(self, messages):
        self.calls += 1
        return Completion(
            '{"query_id": "q1", "verdict": "acc',
            "fp-test",
            {"completion_tokens": 4096, "prompt_tokens": 40000},
            "length",
        )


class FakeClient:
    """Answers by query id, records calls, and never opens a socket."""

    def __init__(self, replies: dict[str, list[str]] | None = None):
        self.replies = {key: list(value) for key, value in (replies or {}).items()}
        self.calls: list[str] = []
        self.threads: set[str] = set()
        self._lock = threading.Lock()

    def complete(self, messages):
        evidence = json.loads(messages[1]["content"])
        query_id = evidence["query"]["query_id"]
        with self._lock:
            self.calls.append(query_id)
            self.threads.add(threading.current_thread().name)
            queue = self.replies.get(query_id) or []
            content = queue.pop(0) if queue else accept_reply(query_id)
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

    def provenance() -> dict:
        return {"adjudicated_by": None, "drafted_by": DRAFTER, "llm_prompt_sha256": HASH,
                "state": "draft", "verified_by": []}

    pool = root / "pool"
    pool.mkdir()
    drafts, passages = [], []
    for query_id, items in DRAFTS.items():
        for document_id, grade, evidence in items:
            drafts.append(
                {
                    "document_id": document_id,
                    "document_text_sha256": sha(DOCS[document_id][1]),
                    "evidence_passage_ids": evidence,
                    "grade": grade,
                    "judgment_set_id": "sdc-v2",
                    "provenance": provenance(),
                    "query_id": query_id,
                    "subtopic_labels": ["termination"] if query_id == "q2" and grade >= 2 else [],
                }
            )
        for passage_id, grade in PASSAGE_GRADES[query_id]:
            passages.append(
                {
                    "document_id": passage_id.split(":p:", 1)[0],
                    "evidence_spans": [],
                    "grade": grade,
                    "judgment_set_id": "sdc-v2",
                    "passage_id": passage_id,
                    "passage_text_sha256": HASH,
                    "provenance": provenance(),
                    "query_id": query_id,
                }
            )
    write_jsonl(pool / "qrels.draft.documents.jsonl", drafts)
    write_jsonl(pool / "qrels.draft.passages.jsonl", passages)
    return {"corpus": corpus, "judgment_set": judgment_set, "pool": pool}


class ReviewFixture(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.paths = make_fixture(self.root)
        self.documents, self.corpus_ids = load_review_documents(
            self.paths["corpus"], {"doc-a", "doc-b", "doc-c", "doc-d"}
        )
        self.document_rows, self.passage_rows = load_draft_rows(self.paths["pool"])
        self.plan = plan_review(self.document_rows, self.passage_rows, QUERIES)
        self.prompt = load_review_prompt(REPO_ROOT / "docs" / "benchmarks" / "judgment-review-prompt.md")
        self.context = ReviewContext(
            self.prompt, FakeClient(), "FUPiA", REVIEWER, "sdc-v2", "sdc-v1", "dev"
        )

    def evidence(self, query_id: str = "q1"):
        draft = next(item for item in self.plan.queries if item.query_id == query_id)
        return build_evidence(
            query=QUERIES[query_id],
            draft=draft,
            documents=self.documents,
            corpus_ids=self.corpus_ids,
            set_id="sdc-v2",
            base_set_id="sdc-v1",
            split="dev",
            limits=ReviewLimits(),
        )

    def cache_path(self) -> Path:
        return self.root / CACHE


class PromptTests(ReviewFixture):
    def test_committed_review_prompt_loads_and_hashes_like_apply_review(self):
        # SPEC-0004-R20: the log is tied to the prompt text the reviewer saw.
        path = REPO_ROOT / "docs" / "benchmarks" / "judgment-review-prompt.md"
        text = path.read_text(encoding="utf-8")
        block = text.split("<!-- PROMPT v2 BEGIN -->", 1)[1].split("<!-- PROMPT v2 END -->", 1)[0]
        lines = block.strip("\n").split("\n")
        expected = hashlib.sha256(("\n".join(lines[1:-1]) + "\n").encode("utf-8")).hexdigest()
        self.assertEqual(self.prompt.sha256, expected)
        self.assertEqual(self.prompt.version, "v2")
        self.assertTrue(self.prompt.text.startswith("ROLE\nYou are an independent relevance assessor"))
        # v2: what a reviewer of a pool is told about long files and files without text.
        rules = " ".join(self.prompt.text.split())
        self.assertIn("A long file may be sent in part", rules)
        self.assertIn("A file without text has grade 0.", rules)

    def test_rubric_note_is_sent_only_when_given(self):
        # A plan decision's reading of the rubric reaches the reviewer only on request.
        self.assertNotIn("set_rubric", json.loads(self.evidence("q1").message))
        draft = next(item for item in self.plan.queries if item.query_id == "q1")
        noted = build_evidence(
            query=QUERIES["q1"], draft=draft, documents=self.documents, corpus_ids=self.corpus_ids,
            set_id="sdc-v2", base_set_id="sdc-v1", split="dev", limits=ReviewLimits(),
            rubric_note=("The anchor city is part of the intent.",),
        )
        self.assertEqual(json.loads(noted.message)["set_rubric"], ["The anchor city is part of the intent."])

    def test_prompt_holds_only_that_querys_drafts_text_and_evidence(self):
        # SPEC-0004-R21: the reviewer verifies against the corpus text.
        message = self.evidence("q1").message
        payload = json.loads(message)
        self.assertEqual(payload["query"]["query_id"], "q1")
        self.assertEqual(payload["query"]["text"], "electromagnetic induction")
        self.assertEqual([row["document_id"] for row in payload["draft_document_grades"]], ["doc-a", "doc-b"])
        self.assertEqual([row["document_id"] for row in payload["documents"]], ["doc-a", "doc-b"])
        self.assertEqual(
            [passage["passage_id"] for passage in payload["documents"][0]["passages"]],
            ["doc-a:p:b-0001", "doc-a:p:b-0002"],
        )
        self.assertIn("Coils and flux.", message)  # the evidence is inline, not a file reference
        for absent in ["service agreement termination", "doc-c", "doc-d", "doc-e"]:
            self.assertNotIn(absent, message)

    def test_prompt_sends_no_path_and_is_deterministic(self):
        first, second = self.evidence("q1"), self.evidence("q1")
        self.assertEqual(first.message, second.message)
        self.assertNotIn("files/documents/secret", first.message)
        self.assertNotIn("relative_path", first.message)
        self.assertNotIn(self.paths["corpus"].as_posix(), first.message)

    def test_filter_facts_are_booleans_that_need_no_path(self):
        payload = json.loads(self.evidence("q7").message)
        facts = payload["documents"][0]["filters"]
        self.assertEqual(set(facts), {"extensions", "folder_prefix", "modified_after", "modified_before"})
        self.assertTrue(all(isinstance(value, bool) for value in facts.values()))
        self.assertTrue(payload["documents"][0]["filters_match"])

    def test_evidence_is_bounded_by_the_character_limits(self):
        draft = next(item for item in self.plan.queries if item.query_id == "q1")
        small = build_evidence(
            query=QUERIES["q1"],
            draft=draft,
            documents=self.documents,
            corpus_ids=self.corpus_ids,
            set_id="sdc-v2",
            base_set_id="sdc-v1",
            split="dev",
            limits=ReviewLimits(document_chars=8, passage_chars=4, evidence_chars=10_000),
        )
        payload = json.loads(small.message)
        self.assertTrue(all(len(row["text"]) <= 8 for row in payload["documents"]))
        self.assertTrue(all(len(passage["text"]) <= 4 for row in payload["documents"] for passage in row["passages"]))
        self.assertTrue(all(row["text_truncated"] for row in payload["documents"]))


class ReplyTests(ReviewFixture):
    def test_a_valid_fix_grades_reply_round_trips_the_v1_row_shape(self):
        # SPEC-0004-R20: the row is the prompt-v1 log row.
        reply = json.dumps(
            {
                "query_id": "q1",
                "verdict": "fix_grades",
                "query_checks": checks(),
                "document_grades": [
                    {"document_id": "doc-a", "draft_grade": 2, "grade": 3,
                     "evidence_passage_ids": ["doc-a:p:b-0001"], "subtopic_labels": [],
                     "reason": "states Faraday induction directly"},
                    {"document_id": "doc-b", "draft_grade": 0, "grade": 0,
                     "evidence_passage_ids": [], "subtopic_labels": [], "reason": "invoice, not induction"},
                ],
                "passage_grades": [
                    {"passage_id": "doc-a:p:b-0001", "draft_grade": 2, "grade": 3, "reason": "the answer"}
                ],
                "missing_documents": ["doc-e"],
                "proposed_query": None,
                "notes": "raised doc-a to 3",
            }
        )
        row = parse_review_reply(reply, self.evidence("q1"))
        self.assertEqual(list(row), list(ROW_KEYS))
        self.assertEqual(list(row["query_checks"]), list(QUERY_CHECK_KEYS))
        self.assertEqual(list(row["document_grades"][0]), list(DOCUMENT_GRADE_KEYS))
        self.assertEqual(list(row["passage_grades"][0]), list(PASSAGE_GRADE_KEYS))
        self.assertEqual(row["document_grades"][0]["grade"], 3)
        self.assertEqual(row, json.loads(json.dumps(row)))

    def test_a_fix_query_reply_carries_the_rewrites_judgments(self):
        # The prompt (docs/benchmarks/judgment-review-prompt.md) asks a
        # fix_query for "a rewrite and its full judgments"; the validator used
        # to reject the grades it asked for, so the reviewer could not answer
        # (D-0121). The grades are recorded, never applied to the old query.
        reply = json.dumps(
            {
                "query_id": "q1",
                "verdict": "fix_query",
                "query_checks": checks(unique_target=False),
                "document_grades": [
                    {"document_id": "doc-a", "draft_grade": 2, "grade": 3,
                     "evidence_passage_ids": ["doc-a:p:b-0001"], "subtopic_labels": [],
                     "reason": "states Faraday induction directly"},
                ],
                "passage_grades": [
                    {"passage_id": "doc-a:p:b-0001", "draft_grade": 2, "grade": 3, "reason": "the answer"}
                ],
                "missing_documents": [],
                "proposed_query": {"text": "Faraday induction coils"},
                "notes": "rewrote the query to single out doc-a",
            }
        )
        row = parse_review_reply(reply, self.evidence("q1"))
        self.assertEqual(row["verdict"], "fix_query")
        self.assertEqual(row["proposed_query"], {"text": "Faraday induction coils"})
        self.assertEqual(row["document_grades"][0]["grade"], 3)

    def test_a_fix_query_reply_still_needs_a_rewrite(self):
        reply = json.dumps(
            {
                "query_id": "q1",
                "verdict": "fix_query",
                "query_checks": checks(unique_target=False),
                "document_grades": [],
                "passage_grades": [],
                "missing_documents": [],
                "proposed_query": None,
                "notes": "checked",
            }
        )
        with self.assertRaises(ReviewError):
            parse_review_reply(reply, self.evidence("q1"))

    def test_every_verdict_has_a_valid_shape(self):
        # The log carries all five prompt-v1 verdicts.
        base = {"query_id": "q1", "query_checks": checks(), "document_grades": [],
                "passage_grades": [], "missing_documents": [], "proposed_query": None, "notes": "checked"}
        rows = {
            "accept": {**base, "verdict": "accept"},
            "reject": {**base, "verdict": "reject", "query_checks": checks(plausible=False)},
            "fix_query": {
                **base,
                "verdict": "fix_query",
                "query_checks": checks(unique_target=False),
                "proposed_query": {"text": "Faraday induction coils"},
            },
            "needs_adjudication": {**base, "verdict": "needs_adjudication", "notes": "two documents fit equally"},
        }
        evidence = self.evidence("q1")
        for verdict, payload in rows.items():
            with self.subTest(verdict):
                row = parse_review_reply(json.dumps(payload), evidence)
                self.assertEqual(row["verdict"], verdict)
                self.assertEqual(list(row), list(ROW_KEYS))

    def test_accept_with_thinking_and_prose_is_parsed(self):
        reply = " thinkingchecking</think>Here it is: " + accept_reply("q1")
        self.assertEqual(parse_review_reply(reply, self.evidence("q1"))["verdict"], "accept")

    def test_an_accept_that_lists_the_grades_of_the_draft_changes_nothing(self):
        evidence = self.evidence("q1")
        document = {"document_id": "doc-a", "draft_grade": 2, "grade": 2,
                    "evidence_passage_ids": ["doc-a:p:b-0001"], "subtopic_labels": [], "reason": "covers it"}
        passage = {"passage_id": "doc-a:p:b-0001", "draft_grade": 2, "grade": 2, "reason": "the answer"}
        reply = {**json.loads(accept_reply("q1")), "document_grades": [document], "passage_grades": [passage]}
        row = parse_review_reply(json.dumps(reply), evidence)
        self.assertEqual((row["verdict"], row["document_grades"], row["passage_grades"]), ("accept", [], []))
        # One other grade among them is a change, and an accept has none.
        for changed in ({"passage_grades": [dict(passage, grade=1)]}, {"document_grades": [dict(document, grade=1)]}):
            with self.subTest(changed), self.assertRaises(ReviewError):
                parse_review_reply(json.dumps({**reply, **changed}), evidence)

    def test_json_inside_a_think_block_is_parsed(self):
        # A reasoning endpoint can leave the answer inside the think block;
        # stripping the block first used to delete the only object.
        reply = " thinkingweighing every draft against the text\n" + accept_reply("q1") + "\n</think>"
        self.assertEqual(parse_review_reply(reply, self.evidence("q1"))["verdict"], "accept")

    def test_an_example_object_before_the_answer_is_skipped(self):
        example = json.dumps({**json.loads(accept_reply("q1")), "query_id": "q2"})
        reply = example + "\nthe answer is\n" + accept_reply("q1")
        self.assertEqual(parse_review_reply(reply, self.evidence("q1"))["verdict"], "accept")

    def test_empty_and_truncated_replies_ask_for_one_object(self):
        evidence = self.evidence("q1")
        for reply in ("", "   ", '{"query_id": "q1", "verdict": "acc'):
            with self.subTest(reply=reply):
                with self.assertRaises(ReviewError):
                    parse_review_reply(reply, evidence)

    def test_invalid_replies_raise_a_specific_correction(self):
        good_doc = {"document_id": "doc-a", "draft_grade": 2, "grade": 3,
                    "evidence_passage_ids": ["doc-a:p:b-0001"], "subtopic_labels": [], "reason": "states it"}
        good_passage = {"passage_id": "doc-a:p:b-0001", "draft_grade": 2, "grade": 3, "reason": "the answer"}
        base = {"query_id": "q1", "verdict": "fix_grades", "query_checks": checks(),
                "document_grades": [good_doc], "passage_grades": [good_passage],
                "missing_documents": [], "proposed_query": None, "notes": "changed doc-a"}
        cases = {
            "not json": "nothing here",
            "wrong query": {**base, "query_id": "q2"},
            "unknown verdict": {**base, "verdict": "maybe"},
            "grade range": {**base, "document_grades": [dict(good_doc, grade=4)]},
            "bool grade": {**base, "document_grades": [dict(good_doc, grade=True)]},
            "draft grade mismatch": {**base, "document_grades": [dict(good_doc, draft_grade=0)]},
            "unknown document": {**base, "document_grades": [dict(good_doc, document_id="doc-z")]},
            "other query document": {**base, "document_grades": [dict(good_doc, document_id="doc-c")]},
            "unknown passage": {**base, "passage_grades": [dict(good_passage, passage_id="doc-b:p:b-0001")]},
            "evidence from another document": {**base, "document_grades": [dict(good_doc, evidence_passage_ids=["doc-b:p:b-0001"])]},
            "no evidence for grade 3": {**base, "document_grades": [dict(good_doc, evidence_passage_ids=[])]},
            "evidence not graded positive": {**base, "passage_grades": [dict(good_passage, grade=0)]},
            "accept with changes": {**base, "verdict": "accept"},
            "accept with a false check": {**base, "verdict": "accept", "document_grades": [], "passage_grades": [],
                                          "query_checks": checks(plausible=False)},
            "fix_grades without changes": {**base, "document_grades": [], "passage_grades": []},
            "fix_query without rewrite": {**base, "verdict": "fix_query", "document_grades": [], "passage_grades": []},
            "reject with grades": {**base, "verdict": "reject"},
            "empty notes": {**base, "notes": "  "},
            "missing doc already drafted": {**base, "missing_documents": ["doc-b"]},
            "missing unknown doc": {**base, "missing_documents": ["doc-z"]},
            "document change without passage grades": {**base, "passage_grades": []},
            "empty query_checks": {**base, "query_checks": {}},
        }
        evidence = self.evidence("q1")
        for name, payload in cases.items():
            with self.subTest(name):
                with self.assertRaises(ReviewError):
                    parse_review_reply(json.dumps(payload), evidence)

    def test_exploratory_grade_needs_snake_case_labels(self):
        base = {
            "query_id": "q2",
            "verdict": "fix_grades",
            "query_checks": checks(),
            "document_grades": [{"document_id": "doc-c", "draft_grade": 2, "grade": 3,
                                 "evidence_passage_ids": ["doc-c:p:b-0001"], "subtopic_labels": [],
                                 "reason": "termination clause"}],
            "passage_grades": [{"passage_id": "doc-c:p:b-0001", "draft_grade": 2, "grade": 3, "reason": "the clause"}],
            "missing_documents": [],
            "proposed_query": None,
            "notes": "raised doc-c",
        }
        with self.assertRaises(ReviewError):
            parse_review_reply(json.dumps(base), self.evidence("q2"))
        base["document_grades"][0]["subtopic_labels"] = ["Termination Clause"]
        with self.assertRaises(ReviewError):
            parse_review_reply(json.dumps(base), self.evidence("q2"))
        base["document_grades"][0]["subtopic_labels"] = ["termination_clause"]
        row = parse_review_reply(json.dumps(base), self.evidence("q2"))
        self.assertEqual(row["document_grades"][0]["subtopic_labels"], ["termination_clause"])


class SelectionTests(ReviewFixture):
    def test_only_draft_records_are_reviewed_and_unknown_states_are_refused(self):
        # SPEC-0004-R20: only a draft may be verified.
        rows = [json.loads(json.dumps(row)) for row in self.document_rows]
        passages = [json.loads(json.dumps(row)) for row in self.passage_rows]
        for row in rows:
            if row["query_id"] == "q3":
                row["provenance"]["state"] = "verified"
        for row in passages:
            if row["query_id"] == "q3":
                row["provenance"]["state"] = "rejected"
        plan = plan_review(rows, passages, QUERIES)
        self.assertEqual((plan.decided_documents, plan.decided_passages), (1, 1))
        self.assertNotIn("q3", [query.query_id for query in plan.queries])
        self.assertIn("q1", [query.query_id for query in plan.queries])
        rows[0]["provenance"]["state"] = "published"
        with self.assertRaises(ReviewError):
            plan_review(rows, passages, QUERIES)

    def test_pool_rows_missing_fields_are_refused_without_a_crash(self):
        rows = [json.loads(json.dumps(row)) for row in self.document_rows]
        del rows[0]["grade"]
        with self.assertRaises(ReviewError):
            plan_review(rows, self.passage_rows, QUERIES)
        rows = [json.loads(json.dumps(row)) for row in self.document_rows]
        rows[0]["provenance"] = {}
        with self.assertRaises(ReviewError):
            plan_review(rows, self.passage_rows, QUERIES)
        with self.assertRaises(ReviewError):
            plan_review([], self.passage_rows, QUERIES)
        rows = [row for row in self.document_rows if not (row["query_id"] == "q1" and row["document_id"] == "doc-a")]
        with self.assertRaises(ReviewError):
            # q1's doc-a passage draft has no document draft left to review it with.
            plan_review(rows, self.passage_rows, QUERIES)

    def test_self_review_of_the_drafter_family_is_refused(self):
        # SPEC-0004-R20 / ADR-0026: never verify your own or your family's draft.
        for reviewer in [
            "llm:thinkingmachines/Inkling-2-Mini@2026-11-30",
            "llm:Inkling-2-Mini@2026-11-30",
            "llm:THINKINGMACHINES/inkling-2-mini@2026-11-30",
        ]:
            with self.subTest(reviewer=reviewer):
                with self.assertRaises(ReviewError):
                    check_self_review(reviewer, (DRAFTER,))
        check_self_review(REVIEWER, (DRAFTER,))
        check_self_review(REVIEWER, ("tool:qrels-drafter@0.1.0",))  # a tool draft has no family

    def test_reviewer_identity_must_be_pinned(self):
        check_reviewer(REVIEWER, "FUPiA")
        for bad in ["FUPiA", "llm:model", "llm:model@latest", "llm:model@FUPiA"]:
            with self.subTest(bad=bad):
                with self.assertRaises(ReviewError):
                    check_reviewer(bad, "FUPiA")


class RunTests(ReviewFixture):
    def test_log_is_written_from_the_cache_and_reports_completeness(self):
        # SPEC-0004-R21: the log is the reviewer's output, not applied here.
        evidences = [self.evidence("q1"), self.evidence("q2")]
        stats = run_reviews(self.context, evidences, self.cache_path(), workers=1)
        self.assertEqual((stats["ok"], stats["failed"], stats["cached"]), (2, 0, 0))
        output = self.root / "reviews" / "sdc-v2.deepseek-flash.prompt-v1.jsonl"
        summary = write_log(self.context, evidences, self.cache_path(), output)
        self.assertTrue(summary["complete"])
        self.assertEqual(summary["verdict_counts"]["accept"], 2)
        rows = [json.loads(line) for line in output.read_text(encoding="utf-8").splitlines()]
        self.assertEqual([row["query_id"] for row in rows], ["q1", "q2"])
        for row in rows:
            self.assertEqual(list(row), list(ROW_KEYS))

    def test_invalid_reply_is_retried_with_a_correction_then_left_missing(self):
        client = FakeClient({"q1": ["not json", accept_reply("q1")], "q2": ["bad"] * 3})
        context = ReviewContext(self.prompt, client, "FUPiA", REVIEWER, "sdc-v2", "sdc-v1", "dev")
        evidences = [self.evidence("q1"), self.evidence("q2")]
        stats = run_reviews(context, evidences, self.cache_path(), workers=1)
        self.assertEqual((stats["ok"], stats["failed"]), (1, 1))
        summary = write_log(context, evidences, self.cache_path(), self.root / "log.jsonl")
        self.assertFalse(summary["complete"])
        self.assertEqual(summary["missing_sample"], ["q2"])
        self.assertEqual(client.calls.count("q2"), 3)
        self.assertEqual(len((self.root / "log.jsonl").read_text(encoding="utf-8").splitlines()), 1)

    def test_resume_skips_cached_queries(self):
        first = FakeClient({"q1": [accept_reply("q1")]})
        context = ReviewContext(self.prompt, first, "FUPiA", REVIEWER, "sdc-v2", "sdc-v1", "dev")
        run_reviews(context, [self.evidence("q1")], self.cache_path(), workers=1)
        second = FakeClient({"q2": [accept_reply("q2")]})
        resumed = ReviewContext(self.prompt, second, "FUPiA", REVIEWER, "sdc-v2", "sdc-v1", "dev")
        stats = run_reviews(resumed, [self.evidence("q1"), self.evidence("q2")], self.cache_path(), workers=1)
        self.assertEqual((stats["cached"], stats["requested"]), (1, 1))
        self.assertEqual(second.calls, ["q2"])

    def test_a_changed_draft_invalidates_the_cache(self):
        run_reviews(self.context, [self.evidence("q1")], self.cache_path(), workers=1)
        rows = [json.loads(json.dumps(row)) for row in self.document_rows]
        for row in rows:
            if row["query_id"] == "q1" and row["document_id"] == "doc-a":
                row["grade"] = 3
        plan = plan_review(rows, self.passage_rows, QUERIES)
        draft = next(item for item in plan.queries if item.query_id == "q1")
        changed = build_evidence(
            query=QUERIES["q1"], draft=draft, documents=self.documents,
            corpus_ids=self.corpus_ids, set_id="sdc-v2", base_set_id="sdc-v1", split="dev",
            limits=ReviewLimits(),
        )
        client = FakeClient()
        context = ReviewContext(self.prompt, client, "FUPiA", REVIEWER, "sdc-v2", "sdc-v1", "dev")
        stats = run_reviews(context, [changed], self.cache_path(), workers=1)
        self.assertEqual((stats["cached"], stats["requested"]), (0, 1))

    def test_a_fatal_endpoint_error_stops_the_run_instead_of_recording_failures(self):
        client = FatalClient()
        context = ReviewContext(self.prompt, client, "FUPiA", REVIEWER, "sdc-v2", "sdc-v1", "dev")
        with self.assertRaises(FatalClientError):
            run_reviews(
                context,
                [self.evidence(qid) for qid in ("q1", "q2", "q3", "q4", "q5")],
                self.cache_path(),
                workers=1,
            )
        # One worker may already be inside the second request; the rest are
        # cancelled, and no per-query failure row is written.
        self.assertLessEqual(client.calls, 2)
        self.assertFalse(self.cache_path().exists())

    def test_a_failed_reply_keeps_a_content_free_diagnostic(self):
        # A cut-off reply and an empty one look identical to the summary; the
        # cache row keeps the shape so the cause is known without the text.
        client = TruncatedClient()
        context = ReviewContext(self.prompt, client, "FUPiA", REVIEWER, "sdc-v2", "sdc-v1", "dev")
        stats = run_reviews(context, [self.evidence("q1")], self.cache_path(), workers=1)
        self.assertEqual(stats["failed"], 1)
        row = json.loads(self.cache_path().read_text(encoding="utf-8").splitlines()[0])
        self.assertEqual(row["reply"]["finish_reason"], "length")
        self.assertEqual(row["reply"]["completion_tokens"], 4096)
        self.assertGreater(row["reply"]["content_chars"], 0)
        self.assertNotIn("content", row["reply"])

    def test_cli_exits_two_with_one_clean_line_on_a_fatal_endpoint(self):
        args = [
            "review",
            "--judgment-set", str(self.root / "sdc-v1"),
            "--split", "dev",
            "--pool", str(self.root / "pool"),
            "--corpus", str(self.root / "corpus"),
            "--output", str(self.root / "reviews" / "out.jsonl"),
            "--model", "FUPiA",
            "--reviewed-by", REVIEWER,
            "--base-url", "https://example.invalid/v1",
        ]
        client = FatalClient()
        err = io.StringIO()
        with mock.patch.dict(os.environ, {"SEEKY_DRAFT_API_KEY": "sk-test-SECRET"}), \
                mock.patch.object(cli, "OpenAICompatibleClient", lambda *a, **k: client), \
                contextlib.redirect_stderr(err):
            code = cli.main(args)
        self.assertEqual(code, 2)
        self.assertIn("HTTP 402", err.getvalue())
        self.assertNotIn("Traceback", err.getvalue())
        self.assertNotIn("sk-test-SECRET", err.getvalue())
        self.assertGreaterEqual(client.calls, 1)
        self.assertLessEqual(client.calls, 2)

    def test_workers_above_the_cap_are_refused(self):
        with self.assertRaises(ReviewError):
            run_reviews(self.context, [self.evidence("q1")], self.cache_path(), workers=17)
        with self.assertRaises(ReviewError):
            run_reviews(self.context, [self.evidence("q1")], self.cache_path(), workers=0)

    def test_concurrency_stays_within_the_worker_count(self):
        evidences = [self.evidence(query_id) for query_id in ("q1", "q2", "q3", "q4", "q5", "q6")]
        client = FakeClient()
        context = ReviewContext(self.prompt, client, "FUPiA", REVIEWER, "sdc-v2", "sdc-v1", "dev")
        run_reviews(context, evidences, self.cache_path(), workers=2)
        self.assertLessEqual(len(client.threads), 2)
        self.assertEqual(len(client.calls), 6)

    def test_cache_rows_hold_no_credential(self):
        run_reviews(self.context, [self.evidence("q1")], self.cache_path(), workers=1)
        self.assertNotIn("Bearer", self.cache_path().read_text(encoding="utf-8"))


class CliTests(ReviewFixture):
    def args(self, **overrides) -> list[str]:
        values = {
            "--judgment-set": str(self.paths["judgment_set"]),
            "--split": "dev",
            "--pool": str(self.paths["pool"]),
            "--corpus": str(self.paths["corpus"]),
            "--output": str(self.root / "reviews" / "sdc-v2.deepseek-flash.prompt-v1.jsonl"),
            "--model": "FUPiA",
            "--reviewed-by": REVIEWER,
            "--base-url": "http://127.0.0.1:9/v1",
            "--cache": str(self.root / "cache.jsonl"),
        }
        values.update(overrides)
        argv = ["review"]
        for key, value in values.items():
            argv.extend([key, value])
        return argv

    def output_path(self) -> Path:
        return self.root / "reviews" / "sdc-v2.deepseek-flash.prompt-v1.jsonl"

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
        self.assertEqual(summary["reviewed_queries"], 7)
        self.assertTrue(summary["complete"])
        rows = [json.loads(line) for line in self.output_path().read_text(encoding="utf-8").splitlines()]
        self.assertEqual([row["query_id"] for row in rows], ["q1", "q2", "q3", "q4", "q5", "q6", "q7"])
        self.assertNotIn("sk-test-SECRET-123", self.output_path().read_text(encoding="utf-8"))

    def test_cli_exits_three_while_a_query_is_missing(self):
        client = FakeClient({"q4": ["bad"] * 3})
        code, out, _ = self.run_cli(self.args(), client)
        self.assertEqual(code, 3)
        self.assertEqual(json.loads(out)["missing_queries"], 1)

    def test_cli_exits_two_without_a_key(self):
        with mock.patch.dict(os.environ, {}, clear=True):
            with contextlib.redirect_stderr(io.StringIO()) as err:
                code = cli.main(self.args())
        self.assertEqual(code, 2)
        self.assertIn("SEEKY_DRAFT_API_KEY", err.getvalue())

    def test_cli_refuses_self_review(self):
        client = FakeClient()
        code, _, err = self.run_cli(self.args(**{"--reviewed-by": "llm:Inkling-2-Mini@2026-11-30"}), client)
        self.assertEqual(code, 2)
        self.assertIn("model family", err)
        self.assertEqual(client.calls, [])

    def test_cli_refuses_an_incompatible_corpus(self):
        manifest_path = self.paths["judgment_set"] / "judgment-set.json"
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["compatible_corpus_hashes"] = ["b" * 64]
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        code, _, err = self.run_cli(self.args(), FakeClient())
        self.assertEqual(code, 2)
        self.assertIn("not compatible", err)

    def test_cli_limit_reviews_only_the_first_queries(self):
        client = FakeClient()
        code, out, _ = self.run_cli(self.args(**{"--limit": "2"}), client)
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out)["reviewed_queries"], 2)
        self.assertEqual(sorted(client.calls), ["q1", "q2"])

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


if __name__ == "__main__":
    unittest.main()
