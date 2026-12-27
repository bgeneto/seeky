"""Hermetic tests: no network, synthetic fixtures in a temporary directory."""

from __future__ import annotations

import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path

TOOL_ROOT = Path(__file__).resolve().parents[1]
REPO_ROOT = TOOL_ROOT.parents[1]
sys.path.insert(0, str(TOOL_ROOT))
sys.path.insert(0, str(REPO_ROOT / "tools" / "sdc-generator"))

from pool_drafter.client import Completion  # noqa: E402
from pool_drafter.draft import (  # noqa: E402
    DraftContext,
    DraftError,
    check_drafted_by,
    emit,
    load_documents,
    run_drafts,
)
from pool_drafter.judge import Brief, JudgmentError, load_brief, parse_judgment  # noqa: E402
from pool_drafter.pool import PoolError, RunSpec, build_pool, parse_run_spec, read_run  # noqa: E402
from sdc_generator import judgments as generator  # noqa: E402

HASH = "a" * 64


def sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


def make_corpus(root: Path) -> Path:
    corpus = root / "corpus"
    corpus.mkdir()
    (corpus / "manifest.json").write_text(json.dumps({"corpus_hash": HASH}), encoding="utf-8")
    docs, passages = [], []
    for doc, texts in {"doc-a": ["Faraday induction.", "Coils and flux."], "doc-b": ["Invoice 42."]}.items():
        full = "\n\n".join(texts)
        docs.append({"_id": doc, "title": doc, "text": full, "metadata": {"text_sha256": sha(full), "languages": ["en"], "source_set_id": "synthetic-office-v1"}})
        offset = 0
        for index, text in enumerate(texts, 1):
            passages.append(
                {"_id": f"{doc}:p:b-{index:04d}", "document_id": doc, "start_utf8": offset, "text": text, "text_sha256": sha(text)}
            )
            offset += len(text.encode("utf-8")) + 2
    write_jsonl(corpus / "corpus.jsonl", docs)
    write_jsonl(corpus / "passages.jsonl", list(reversed(passages)))
    return corpus


QUERIES = {
    "q1": {"_id": "q1", "text": "electromagnetic induction", "language": "en", "category": "conceptual", "target_languages": ["en"], "filters": None},
    "q2": {"_id": "q2", "text": "topics", "language": "en", "category": "exploratory", "target_languages": ["en"], "filters": None},
}


class FakeClient:
    def __init__(self, replies: list[str]):
        self.replies = list(replies)
        self.calls = 0

    def complete(self, messages):
        self.calls += 1
        return Completion(self.replies.pop(0) if self.replies else self.default, "fp-test", {})

    default = '{"grade": 0, "passages": [], "subtopic_labels": [], "reason": "no"}'


class PoolTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())

    def run_file(self, name: str, lines: list[str]) -> Path:
        path = self.tmp / name
        path.write_text("\n".join(lines) + "\n", encoding="utf-8")
        return path

    def test_pool_is_depth_limited_union_minus_judged_pairs(self):
        # SPEC-0004-R24: union of every system through depth k.
        a = self.run_file("a.trec", ["q1 Q0 doc-a 1 1.0 runA", "q1 Q0 doc-b 2 0.5 runA", "q1 Q0 doc-c 3 0.1 runA"])
        b = self.run_file("b.trec", ["q1 Q0 doc-b 1 1.0 runB", "q2 Q0 doc-a 1 1.0 runB"])
        pool = build_pool([RunSpec("s1", a), RunSpec("s2", b)], 2, HASH, {("q1", "doc-a")}, {"q1", "q2"})
        self.assertEqual(pool.targets, [("q1", "doc-b"), ("q2", "doc-a")])
        self.assertEqual(pool.judged_hits, 1)
        self.assertEqual(len(pool.rows), 4)  # doc-c is below depth 2
        keys = [row.sort_key() for row in pool.rows]
        self.assertEqual(keys, sorted(keys))

    def test_pool_rows_match_the_generator_schema(self):
        a = self.run_file("a.trec", ["q1 Q0 doc-a 1 1.0 runA"])
        row = build_pool([RunSpec("s1", a)], 20, HASH, set()).rows[0].as_dict()
        self.assertEqual(set(row), generator.POOL_KEYS)
        self.assertIsNone(row["passage_id"])

    def test_malformed_run_lines_are_refused_without_a_crash(self):
        for line in ["q1 Q0 doc-a x 1.0 r", "q1 Q0 doc-a", "q1 Q0 doc-a 0 1.0 r"]:
            with self.subTest(line=line):
                with self.assertRaises(PoolError):
                    read_run(RunSpec("s", self.run_file("bad.trec", [line])), 20, HASH)

    def test_shared_run_id_across_runs_is_refused(self):
        a = self.run_file("a.trec", ["q1 Q0 doc-a 1 1.0 same"])
        b = self.run_file("b.trec", ["q1 Q0 doc-b 1 1.0 same"])
        with self.assertRaises(PoolError):
            build_pool([RunSpec("s1", a), RunSpec("s2", b)], 20, HASH, set())

    def test_run_spec_accepts_an_explicit_run_id(self):
        spec = parse_run_spec("sys:rid=some/path.trec")
        self.assertEqual((spec.system_id, spec.run_id, spec.path.name), ("sys", "rid", "path.trec"))
        with self.assertRaises(PoolError):
            parse_run_spec("no-path")

    def test_unknown_query_ids_are_refused(self):
        a = self.run_file("a.trec", ["qX Q0 doc-a 1 1.0 r"])
        with self.assertRaises(PoolError):
            build_pool([RunSpec("s1", a)], 20, HASH, set(), {"q1"})


class JudgmentTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.docs = load_documents(make_corpus(self.tmp), {"doc-a", "doc-b"})

    def test_committed_brief_loads_and_hashes_the_fenced_text(self):
        brief = load_brief(REPO_ROOT / "docs" / "benchmarks" / "pool-judgment-brief.md")
        self.assertEqual(brief.version, "v2")
        self.assertEqual(brief.sha256, sha(brief.text))
        self.assertTrue(brief.text.startswith("You draft one candidate relevance judgment"))

    def test_passages_are_ordered_by_offset(self):
        self.assertEqual([p[0] for p in self.docs["doc-a"].passages], ["doc-a:p:b-0001", "doc-a:p:b-0002"])

    def test_valid_reply_with_thinking_and_prose_is_parsed(self):
        reply = '<think>hmm</think> Here: {"grade": 3, "passages": [{"passage_id": "doc-a:p:b-0001", "grade": 3}], "subtopic_labels": ["x"], "reason": "states it"}'
        judgment = parse_judgment(reply, QUERIES["q1"], self.docs["doc-a"])
        self.assertEqual(judgment.grade, 3)
        self.assertEqual(judgment.subtopic_labels, ())  # labels only for exploratory

    def test_valid_reply_inside_a_think_block_is_parsed(self):
        reply = ' thinkinghmm\n{"grade": 3, "passages": [{"passage_id": "doc-a:p:b-0001", "grade": 3}], "subtopic_labels": [], "reason": "states it"}\n</think>'
        judgment = parse_judgment(reply, QUERIES["q1"], self.docs["doc-a"])
        self.assertEqual(judgment.grade, 3)

    def test_invalid_replies_raise_a_correction(self):
        q, d = QUERIES["q1"], self.docs["doc-a"]
        cases = {
            "not json": "nothing here",
            "grade range": '{"grade": 4, "passages": []}',
            "bool grade": '{"grade": true, "passages": []}',
            "unknown passage": '{"grade": 3, "passages": [{"passage_id": "doc-b:p:b-0001", "grade": 3}]}',
            "no evidence": '{"grade": 2, "passages": []}',
            "zero with positive": '{"grade": 0, "passages": [{"passage_id": "doc-a:p:b-0001", "grade": 2}]}',
            "duplicate passage": '{"grade": 3, "passages": [{"passage_id": "doc-a:p:b-0001", "grade": 3}, {"passage_id": "doc-a:p:b-0001", "grade": 3}]}',
        }
        for name, reply in cases.items():
            with self.subTest(name):
                with self.assertRaises(JudgmentError):
                    parse_judgment(reply, q, d)

    def test_exploratory_high_grade_needs_snake_case_labels(self):
        reply = '{"grade": 2, "passages": [{"passage_id": "doc-a:p:b-0001", "grade": 2}], "subtopic_labels": %s}'
        with self.assertRaises(JudgmentError):
            parse_judgment(reply % "[]", QUERIES["q2"], self.docs["doc-a"])
        with self.assertRaises(JudgmentError):
            parse_judgment(reply % '["Not Snake"]', QUERIES["q2"], self.docs["doc-a"])
        ok = parse_judgment(reply % '["faraday_law"]', QUERIES["q2"], self.docs["doc-a"])
        self.assertEqual(ok.subtopic_labels, ("faraday_law",))


class DraftTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.corpus = make_corpus(self.tmp)
        run = self.tmp / "a.trec"
        run.write_text("q1 Q0 doc-a 1 1.0 rA\nq1 Q0 doc-b 2 0.5 rA\n", encoding="utf-8")
        self.pool = build_pool([RunSpec("s1", run)], 20, HASH, set(), set(QUERIES))
        self.docs = load_documents(self.corpus, {"doc-a", "doc-b"})
        self.brief = Brief("v1", "instruction", sha("instruction"))
        self.out = self.tmp / "out"

    def context(self, client) -> DraftContext:
        return DraftContext(self.brief, client, "alias", "llm:test-model@rev1", QUERIES, self.docs)

    def test_drafted_by_must_be_pinned_and_not_the_alias(self):
        # ADR-0028 decision 2.
        check_drafted_by("llm:model@2026-11-29", "FUPiA")
        for bad in ["FUPiA", "llm:model", "llm:model@FUPiA", "llm:model@latest"]:
            with self.subTest(bad=bad):
                with self.assertRaises(DraftError):
                    check_drafted_by(bad, "FUPiA")

    def test_invalid_reply_is_retried_with_a_correction_then_emitted(self):
        client = FakeClient(
            [
                '{"grade": 2, "passages": []}',  # invalid: no evidence
                '{"grade": 2, "passages": [{"passage_id": "doc-a:p:b-0002", "grade": 2}], "subtopic_labels": [], "reason": "ok"}',
            ]
        )
        stats = run_drafts(self.context(client), self.pool.targets, self.out, workers=1, progress=None)
        self.assertEqual(stats["ok"], 2)
        summary = emit(self.context(client), self.pool, self.pool.targets, self.out, "sdc-v2", [], "dev", 20)
        self.assertTrue(summary["complete"])
        documents = [json.loads(line) for line in (self.out / "qrels.draft.documents.jsonl").read_text().splitlines()]
        passages = [json.loads(line) for line in (self.out / "qrels.draft.passages.jsonl").read_text().splitlines()]
        for row in documents:
            self.assertEqual(set(row), generator.DOCUMENT_QREL_KEYS)
            self.assertEqual(row["provenance"]["state"], "draft")
            self.assertEqual(row["provenance"]["verified_by"], [])
            self.assertEqual(row["provenance"]["llm_prompt_sha256"], self.brief.sha256)
        for row in passages:
            self.assertEqual(set(row), generator.PASSAGE_QREL_KEYS)
        graded = {row["document_id"]: row for row in documents}
        self.assertEqual(graded["doc-a"]["evidence_passage_ids"], ["doc-a:p:b-0002"])
        self.assertEqual(graded["doc-b"]["evidence_passage_ids"], [])

    def test_resume_skips_cached_pairs_and_retries_failures(self):
        failing = FakeClient(["bad"] * 3 + ['{"grade": 0, "passages": []}'])
        first = run_drafts(self.context(failing), self.pool.targets, self.out, workers=1, progress=None)
        self.assertEqual((first["ok"], first["failed"]), (1, 1))
        second_client = FakeClient([])
        second = run_drafts(self.context(second_client), self.pool.targets, self.out, workers=1, progress=None)
        self.assertEqual((second["cached"], second["requested"]), (1, 1))
        self.assertEqual(second_client.calls, 1)

    def test_another_question_with_the_same_id_is_asked_again(self):
        # A new draft of a set gives the number of a question to another one.
        run_drafts(self.context(FakeClient([])), self.pool.targets, self.out, workers=1, progress=None)
        client = FakeClient([])
        context = self.context(client)
        query_id = self.pool.targets[0][0]
        context.queries = {**context.queries, query_id: {**context.queries[query_id], "text": "another one"}}
        second = run_drafts(context, self.pool.targets, self.out, workers=1, progress=None)
        asked = sum(target[0] == query_id for target in self.pool.targets)
        self.assertEqual((second["requested"], client.calls), (asked, asked))

    def test_partial_cache_emits_an_incomplete_summary(self):
        run_drafts(self.context(FakeClient([])), self.pool.targets[:1], self.out, workers=1, progress=None)
        with self.assertRaisesRegex(DraftError, "1 of 2 replies are missing"):
            emit(self.context(FakeClient([])), self.pool, self.pool.targets, self.out, "sdc-v2", [], "dev", 20)
        self.assertFalse((self.out / "draft-summary.json").exists())
        summary = emit(
            self.context(FakeClient([])), self.pool, self.pool.targets, self.out, "sdc-v2", [], "dev", 20, partial=True
        )
        self.assertFalse(summary["complete"])
        self.assertEqual(summary["missing_pairs"], 1)

    def test_secrets_never_reach_the_output(self):
        run_drafts(self.context(FakeClient([])), self.pool.targets, self.out, workers=1, progress=None)
        emit(self.context(FakeClient([])), self.pool, self.pool.targets, self.out, "sdc-v2", [], "dev", 20)
        for path in self.out.iterdir():
            self.assertNotIn("Bearer", path.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
