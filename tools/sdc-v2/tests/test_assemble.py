"""Assembler tests: counts, provenance, exclusions, refusals (SPEC-0004 R20/R24).

Every test is hermetic: synthetic fixtures in a temporary directory, no
network, no committed corpus data.
"""

from __future__ import annotations

import hashlib
import json
import tempfile
import unittest
from pathlib import Path

import support

from sdc_v2.assemble import DRAFT_FILES, Options, assemble
from sdc_v2.errors import AssemblyError
from sdc_v2.jsonio import jsonl_bytes, pretty_json_bytes


def _manifest(output: Path) -> dict:
    return json.loads((output / "judgment-set.json").read_text(encoding="utf-8"))


def _refreeze(v1: Path) -> None:
    """Rewrite the manifest digests after a deliberate tamper with v1."""

    manifest = json.loads((v1 / "judgment-set.json").read_text(encoding="utf-8"))
    manifest["file_sha256"] = {
        name: hashlib.sha256((v1 / name).read_bytes()).hexdigest()
        for name in manifest["file_sha256"]
    }
    (v1 / "judgment-set.json").write_bytes(pretty_json_bytes(manifest))


def _append(path: Path, row: dict) -> None:
    data = path.read_bytes()
    if data and not data.endswith(b"\n"):
        data += b"\n"
    path.write_bytes(data + jsonl_bytes([row]))


class AssembleTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.corpus, self.v1, self.pool = support.build(self.root)
        self.output = support.draft_output(self.root)

    def options(self, **kwargs) -> Options:
        return Options(
            v1=kwargs.pop("v1", self.v1),
            pool=kwargs.pop("pool", self.pool),
            output=kwargs.pop("output", self.output),
            **kwargs,
        )

    # -- the assembled set ------------------------------------------------

    def test_assemble_excludes_a_recorded_dev_query(self) -> None:
        # D-0133: a query whose pairs cannot be judged leaves the set, listed
        # with a reason; it is not graded 0 and the rest of the set is intact.
        exclusions = self.root / "excluded.jsonl"
        exclusions.write_text(
            json.dumps({"query_id": "q-sdc-v1-000002", "reason": "no evidence citation"}) + "\n",
            encoding="utf-8",
        )
        assemble(self.options(exclude_queries=exclusions))
        queries = [
            json.loads(line)
            for line in (self.output / "queries.draft.jsonl").read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
        manifest = _manifest(self.output)
        self.assertNotIn("q-sdc-v1-000002", {row["_id"] for row in queries})
        self.assertEqual(
            manifest["excluded_queries"],
            [{"query_id": "q-sdc-v1-000002", "reason": "no evidence citation"}],
        )
        self.assertEqual(manifest["query_counts"]["dev"], 1)

    def test_assemble_writes_the_draft_layout_with_expected_counts(self) -> None:
        report = assemble(self.options())

        self.assertEqual(
            sorted(path.name for path in self.output.iterdir()),
            sorted([*DRAFT_FILES, "judgment-set.json"]),
        )
        manifest = _manifest(self.output)
        self.assertEqual(manifest["judgment_set_id"], "sdc-v2")
        self.assertEqual(manifest["state"], "draft")
        self.assertEqual(manifest["supersedes"], "sdc-v1")
        self.assertEqual(manifest["test_exposure"], "unexposed")
        self.assertEqual(manifest["query_counts"], {"dev": 2, "test": 1})
        self.assertEqual(manifest["query_file_sha256"], {})
        self.assertEqual(manifest["file_sha256"], {})
        self.assertEqual(manifest["compatible_corpus_hashes"], [support.CORPUS_HASH])
        # three carried documents + one verified pool document
        self.assertEqual(report["totals"]["documents"], 4)
        # carried: alpha (grade 3), beta (grade 0), gamma (grade 2); added: beta
        self.assertEqual(report["carried"]["documents"], 3)
        self.assertEqual(report["added"], {"documents": 1, "passages": 1})
        self.assertEqual(report["excluded_pool_rows"], {"documents": {"draft": 1, "rejected": 1}, "passages": {"draft": 1}})

    def test_assemble_carries_the_v1_queries_unchanged(self) -> None:
        report = assemble(self.options())

        carried = support.read_rows(self.output / DRAFT_FILES[0])
        self.assertEqual([row["_id"] for row in carried], [q["_id"] for q in sorted(support.QUERIES, key=lambda q: q["_id"])])
        self.assertEqual(report["queries"], {"dev": 2, "test": 1})
        # Only the version changes; every other query field is v1's.
        expected = {query["_id"]: query for query in support.QUERIES}
        for row in carried:
            self.assertEqual(row["category"], expected[row["_id"]]["category"])
            self.assertEqual(row["provenance"]["verified_by"], ["llm:deepseek-flash@2026-11-28"])
            if row["category"] == "known_item":
                self.assertTrue(row["provenance"]["drafted_by"].startswith("tool:"))
                self.assertEqual(row["provenance"]["tool_config_sha256"], support.TOOL_HASH)
            else:
                self.assertEqual(
                    row["provenance"]["drafted_by"], "llm:claude-opus-5-5@claude-opus-5-5"
                )
                self.assertEqual(row["provenance"]["llm_prompt_sha256"], support.TOOL_HASH)

    def test_assemble_rewrites_only_the_judgment_set_id_of_carried_rows(self) -> None:
        assemble(self.options())
        carried = support.read_rows(self.output / DRAFT_FILES[1])
        alpha = next(row for row in carried if row["document_id"] == "doc-alpha")
        self.assertEqual(alpha["judgment_set_id"], "sdc-v2")
        self.assertEqual(
            alpha["provenance"],
            {
                "adjudicated_by": "human:reviewer-b",
                "drafted_by": "human:reviewer-a",
                "state": "adjudicated",
                "verified_by": ["human:reviewer-a", "human:reviewer-b"],
            },
        )
        self.assertEqual(alpha["document_text_sha256"], hashlib.sha256(support.DOCUMENTS["doc-alpha"]["text"].encode()).hexdigest())

    def test_assemble_preserves_the_pool_draft_and_review_provenance(self) -> None:
        assemble(self.options())
        documents = support.read_rows(self.output / DRAFT_FILES[1])
        added = next(
            row
            for row in documents
            if row["query_id"] == "q-sdc-v1-000001" and row["document_id"] == "doc-beta"
        )
        self.assertEqual(added["grade"], 2)
        self.assertEqual(added["provenance"]["drafted_by"], support.POOL_DRAFTER)
        self.assertEqual(added["provenance"]["verified_by"], [support.POOL_REVIEWER])
        self.assertEqual(added["provenance"]["llm_prompt_sha256"], support.BRIEF_HASH)
        self.assertEqual(added["provenance"]["state"], "verified")
        self.assertIsNone(added["provenance"]["adjudicated_by"])
        self.assertEqual(added["judgment_set_id"], "sdc-v2")

    def test_assemble_excludes_draft_and_rejected_pool_judgments(self) -> None:
        assemble(self.options())
        rows = support.read_rows(self.output / DRAFT_FILES[1]) + support.read_rows(
            self.output / DRAFT_FILES[2]
        )
        states = {row["provenance"]["state"] for row in rows}
        self.assertEqual(states, {"verified", "adjudicated"})

    def test_assemble_discloses_every_unjudged_pooled_pair(self) -> None:
        report = assemble(self.options())

        self.assertEqual(report["pool"]["pooled_pairs"], 6)
        self.assertEqual(report["pool"]["already_judged_by_v1"], 1)
        self.assertEqual(report["pool"]["judged_pairs"], 2)
        self.assertEqual(report["pool"]["unjudged_pairs"], 4)
        self.assertEqual(
            sorted(report["unjudged_pairs_detail"]),
            [
                ["q-sdc-v1-000001", "doc-gamma"],
                ["q-sdc-v1-000002", "doc-alpha"],
                ["q-sdc-v1-000002", "doc-delta"],
                ["q-sdc-v1-000002", "doc-gamma"],
            ],
        )
        self.assertIn("were not given a grade", report["pool"]["disclosure"])
        # Disclosure never invents a row.
        judged = {(row["query_id"], row["document_id"]) for row in support.read_rows(self.output / DRAFT_FILES[1])}
        for pair in report["unjudged_pairs_detail"]:
            self.assertNotIn(tuple(pair), judged)

    def test_assemble_declares_the_v1_panel_plus_the_dense_only_run(self) -> None:
        report = assemble(self.options())
        panel = _manifest(self.output)["test_pool_system_ids"]
        self.assertEqual(panel[:2], ["b0-poc-cpu", "b0-poc-lexical"])
        self.assertIn("b0-dense-only", panel)
        self.assertTrue(report["dense_only_observed"])

    def test_assemble_does_not_declare_the_dense_only_run_when_absent(self) -> None:
        rows = [row for row in support.pool_rows() if row["system_id"] != "b0-dense-only"]
        pool = support.write_pool(self.root / "pool-cpu", rows=rows)
        report = assemble(self.options(pool=pool))
        self.assertFalse(report["dense_only_observed"])
        self.assertNotIn("b0-dense-only", _manifest(self.output)["test_pool_system_ids"])

    def test_assemble_keeps_every_origin_row_in_the_pool(self) -> None:
        assemble(self.options())
        pools = support.read_rows(self.output / DRAFT_FILES[3])
        self.assertEqual(len(pools), len(support.pool_rows()))
        self.assertIn("known_target", {row["origin"] for row in pools})
        # the pool keeps every discovery row, judged or not (SPEC-0004 4.6)
        self.assertEqual(len({(row["query_id"], row["document_id"]) for row in pools}), 6)

    # -- refusals ---------------------------------------------------------

    def test_assemble_refuses_duplicate_query_rows(self) -> None:
        duplicate = dict(
            support.read_rows(self.v1 / "queries.dev.jsonl")[0]
        )
        _append(self.v1 / "queries.dev.jsonl", duplicate)
        _refreeze(self.v1)
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options())
        self.assertEqual(caught.exception.code, "DUPLICATE")
        self.assertEqual(caught.exception.file, "queries.dev.jsonl")

    def test_assemble_refuses_duplicate_document_rows(self) -> None:
        duplicate = dict(support.read_rows(self.v1 / "qrels.dev.documents.jsonl")[0])
        _append(self.v1 / "qrels.dev.documents.jsonl", duplicate)
        _refreeze(self.v1)
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options())
        self.assertEqual(caught.exception.code, "DUPLICATE")

    def test_assemble_refuses_duplicate_pool_rows(self) -> None:
        rows = support.pool_rows()
        pool = support.write_pool(self.root / "pool-duplicate", rows=[*rows, dict(rows[0])])
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "DUPLICATE")
        self.assertEqual(caught.exception.file, "pools.draft.jsonl")

    def test_assemble_refuses_a_pool_system_outside_the_dev_panel(self) -> None:
        rows = support.pool_rows()
        rows[0] = dict(rows[0], system_id="b0-filename-only")
        pool = support.write_pool(self.root / "pool-outside", rows=rows)
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "POOL_INVALID")
        self.assertEqual(caught.exception.field, "system_id")

    def test_assemble_refuses_a_verified_judgment_without_verified_evidence(self) -> None:
        documents = support.pool_documents()
        passages = [row for row in support.pool_passages() if row["document_id"] != "doc-beta"]
        pool = support.write_pool(self.root / "pool-no-evidence", documents=documents, passages=passages)
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "PROVENANCE_INCOMPLETE")
        self.assertIn("doc-beta:p:b-0001", caught.exception.message)

    def test_assemble_refuses_a_pool_judgment_for_a_pair_v1_already_judged(self) -> None:
        documents = [
            *support.pool_documents(),
            support._document_row(
                "q-sdc-v1-000001", "doc-alpha", 3, support._pool_verified(), "sdc-v2"
            ),
        ]
        pool = support.write_pool(self.root / "pool-overlap", documents=documents)
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "DUPLICATE")

    def test_assemble_refuses_a_pool_that_claims_complete_but_misses_a_pair(self) -> None:
        pool = support.write_pool(self.root / "pool-complete", summary={"complete": True})
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "POOL_INVALID")
        self.assertIn("claims complete", caught.exception.message)

    def test_assemble_refuses_a_pool_drafted_for_another_set(self) -> None:
        pool = support.write_pool(
            self.root / "pool-stale", summary={"judgment_set_id": "sdc-v3"}
        )
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "POOL_INVALID")
        self.assertEqual(caught.exception.field, "judgment_set_id")

    def test_assemble_refuses_a_stale_v1_file(self) -> None:
        _append(self.v1 / "queries.dev.jsonl", {"_id": "q-sdc-v1-999999"})
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options())
        self.assertEqual(caught.exception.file, "queries.dev.jsonl")
        self.assertIn("file_sha256", caught.exception.message)

    def test_assemble_refuses_a_v1_set_that_is_not_published(self) -> None:
        draft_v1 = support.write_v1(self.root / "v1-draft", state="split_frozen")
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(v1=draft_v1))
        self.assertEqual(caught.exception.code, "INELIGIBLE")
        self.assertEqual(caught.exception.field, "state")

    def test_assemble_refuses_output_outside_the_drafts_quarantine(self) -> None:
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(output=self.root / "elsewhere" / "sdc-v2"))
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")
        self.assertEqual(caught.exception.field, "output")

    def test_assemble_refuses_to_overwrite_an_existing_set(self) -> None:
        assemble(self.options())
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options())
        self.assertEqual(caught.exception.code, "OUTPUT_EXISTS")

    def test_assemble_force_replaces_only_its_own_files(self) -> None:
        assemble(self.options())
        assemble(self.options(force=True))
        self.assertEqual(
            sorted(path.name for path in self.output.iterdir()),
            sorted([*DRAFT_FILES, "judgment-set.json"]),
        )
        (self.output / "reviewers.json").write_text("{}\n", encoding="utf-8")
        (self.output / "notes.txt").write_text("x\n", encoding="utf-8")
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(force=True))
        self.assertEqual(caught.exception.code, "OUTPUT_EXISTS")
        self.assertTrue((self.output / "notes.txt").exists())

    def test_assemble_dry_run_writes_nothing(self) -> None:
        report = assemble(self.options(dry_run=True))
        self.assertFalse(self.output.exists())
        self.assertEqual(report["written"], [])
        self.assertEqual(report["totals"]["documents"], 4)
        self.assertEqual(report["pool"]["unjudged_pairs"], 4)

    def test_assemble_ignores_extra_files_in_a_review_applied_pool(self) -> None:
        # qrels-drafter apply-review leaves the draft set's own files in place.
        (self.pool / "queries.draft.jsonl").write_text("{}\n", encoding="utf-8")
        (self.pool / "judgment-set.json").write_text("{}\n", encoding="utf-8")
        (self.pool / "responses.jsonl").write_text("{}\n", encoding="utf-8")
        report = assemble(self.options())
        self.assertEqual(report["totals"]["documents"], 4)
        self.assertFalse((self.output / "responses.jsonl").exists())

    def test_assemble_refuses_a_draft_judgment_inside_the_published_set(self) -> None:
        documents = support.read_rows(self.v1 / "qrels.dev.documents.jsonl")
        documents[0] = dict(
            documents[0],
            provenance={
                "adjudicated_by": None,
                "drafted_by": "human:reviewer-a",
                "state": "draft",
                "verified_by": [],
            },
        )
        (self.v1 / "qrels.dev.documents.jsonl").write_bytes(jsonl_bytes(documents))
        _refreeze(self.v1)
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options())
        self.assertEqual(caught.exception.code, "INELIGIBLE")

    def test_assemble_refuses_a_pool_row_with_another_corpus_hash(self) -> None:
        rows = support.pool_rows()
        rows[0] = dict(rows[0], corpus_hash="f" * 64)
        pool = support.write_pool(self.root / "pool-hash", rows=rows)
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "POOL_INVALID")
        self.assertEqual(caught.exception.field, "corpus_hash")

    def test_assemble_refuses_a_pool_row_for_an_unknown_query(self) -> None:
        rows = support.pool_rows()
        rows[0] = dict(rows[0], query_id="q-sdc-v1-999999")
        pool = support.write_pool(self.root / "pool-unknown", rows=rows)
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "POOL_INVALID")
        self.assertEqual(caught.exception.field, "query_id")

    # -- publication paths ------------------------------------------------

    def test_assemble_split_frozen_inherits_the_v1_query_hashes(self) -> None:
        assemble(self.options(state="split_frozen"))
        manifest = _manifest(self.output)
        v1 = json.loads((self.v1 / "judgment-set.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["state"], "split_frozen")
        self.assertEqual(manifest["query_file_sha256"], v1["query_file_sha256"])
        self.assertEqual(manifest["file_sha256"], {})

    def test_assemble_split_frozen_refuses_a_changed_query_membership(self) -> None:
        v1 = support.write_v1(self.root / "v1-extra", extra_query=True)
        manifest = json.loads((v1 / "judgment-set.json").read_text(encoding="utf-8"))
        # Claim v1's frozen hashes for a set that now has an extra query.
        original = support.write_v1(self.root / "v1-base")
        manifest["query_file_sha256"] = json.loads(
            (original / "judgment-set.json").read_text(encoding="utf-8")
        )["query_file_sha256"]
        (v1 / "judgment-set.json").write_bytes(pretty_json_bytes(manifest))
        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(v1=v1, state="split_frozen"))
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")
        self.assertIn("frozen membership", caught.exception.message)

    def test_assemble_published_preview_partitions_the_splits(self) -> None:
        preview = self.root / "preview"
        report = assemble(self.options(published_preview=preview))

        self.assertEqual(
            sorted(path.name for path in preview.iterdir()),
            [
                "pools.dev.jsonl",
                "pools.test.jsonl",
                "qrels.dev.documents.jsonl",
                "qrels.dev.passages.jsonl",
                "qrels.test.documents.jsonl",
                "qrels.test.passages.jsonl",
                "queries.dev.jsonl",
                "queries.test.jsonl",
            ],
        )
        self.assertEqual(len(support.read_rows(preview / "pools.dev.jsonl")), len(support.pool_rows()))
        self.assertEqual((preview / "pools.test.jsonl").read_bytes(), b"")
        self.assertEqual(len(support.read_rows(preview / "queries.test.jsonl")), 1)
        dev_documents = support.read_rows(preview / "qrels.dev.documents.jsonl")
        test_documents = support.read_rows(preview / "qrels.test.documents.jsonl")
        self.assertEqual(len(dev_documents) + len(test_documents), report["totals"]["documents"])
        self.assertTrue(all(row["query_id"] != "q-sdc-v1-000003" for row in dev_documents))

    def test_assemble_reports_the_corpus_hash_from_v1(self) -> None:
        report = assemble(self.options(corpus=self.corpus))
        self.assertEqual(report["corpus_hash"], support.CORPUS_HASH)
        self.assertEqual(report["corpus"]["corpus_hash"], support.CORPUS_HASH)
        self.assertEqual(_manifest(self.output)["compatible_corpus_hashes"], [support.CORPUS_HASH])

    def test_assemble_refuses_a_stale_target_hash_when_the_corpus_is_given(self) -> None:
        corpus = support.write_corpus(self.root / "corpus-other")
        passages = [
            dict(row, text="changed passage text", text_sha256=support._sha("changed passage text"))
            for row in support.read_rows(corpus / "passages.jsonl")
        ]
        (corpus / "passages.jsonl").write_bytes(jsonl_bytes(passages))
        manifest = json.loads((corpus / "manifest.json").read_text(encoding="utf-8"))
        manifest["sidecars"]["passages.jsonl"] = hashlib.sha256(
            (corpus / "passages.jsonl").read_bytes()
        ).hexdigest()
        (corpus / "manifest.json").write_bytes(pretty_json_bytes(manifest))

        with self.assertRaises(AssemblyError) as caught:
            assemble(self.options(corpus=corpus))
        self.assertEqual(caught.exception.code, "STALE_TARGET")

    def test_assemble_writes_the_json_report(self) -> None:
        report_path = self.root / "assembly-report.json"
        assemble(self.options(report=report_path))
        written = json.loads(report_path.read_text(encoding="utf-8"))
        self.assertEqual(written["judgment_set_id"], "sdc-v2")
        self.assertEqual(written["pool"]["unjudged_pairs"], 4)
        self.assertNotIn("unjudged_pairs_detail", written)


class EncodingTest(unittest.TestCase):
    def test_canonical_encoding_matches_the_generator(self) -> None:
        """The hashes this tool writes must equal the generator's byte for byte."""

        from sdc_generator.jsonio import jsonl_bytes as generator_jsonl

        rows = [
            {"_id": "q-2", "text": "ação", "n": 2},
            {"_id": "q-1", "text": "plain", "n": None},
        ]
        self.assertEqual(jsonl_bytes(rows), generator_jsonl(rows))


if __name__ == "__main__":
    unittest.main()
