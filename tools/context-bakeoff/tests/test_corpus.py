"""Unit tests for the synthetic `sdc-context-dev` corpus and judgment set."""

from __future__ import annotations

import hashlib
import json
import re
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
CORPUS_DIR = REPO_ROOT / "bench" / "corpora" / "sdc" / "sdc-context-dev"
QRELS_DIR = REPO_ROOT / "bench" / "qrels" / "sdc" / "sdc-context-dev-v1"


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load_jsonl(path: Path) -> list[dict]:
    lines = [line for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    return [json.loads(line) for line in lines]


class TestContextCorpus(unittest.TestCase):
    def test_manifest_hashes_and_document_counts(self) -> None:
        manifest = json.loads((CORPUS_DIR / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["schema_version"], 1)
        self.assertEqual(manifest["corpus_id"], "sdc-context-dev")
        self.assertGreaterEqual(manifest["document_count"], 60)
        self.assertLessEqual(manifest["document_count"], 100)

        # Verify every listed file exists, is path-sorted, and matches its SHA-256
        paths = [f["path"] for f in manifest["files"]]
        self.assertEqual(paths, sorted(paths))
        self.assertEqual(len(paths), manifest["document_count"])
        for entry in manifest["files"]:
            fp = CORPUS_DIR / entry["path"]
            self.assertTrue(fp.is_file(), f"missing corpus file: {fp}")
            self.assertEqual(sha256_file(fp), entry["sha256"])

        # Verify sidecar hashes
        for name, expected_sha in manifest["sidecars"].items():
            sp = CORPUS_DIR / name
            self.assertTrue(sp.is_file(), f"missing sidecar: {sp}")
            self.assertEqual(sha256_file(sp), expected_sha)

        # Verify canonical corpus_hash matches seeky-eval's exact formula
        canonical = json.dumps(
            {
                "code_enabled_roots": manifest["code_enabled_roots"],
                "default_roots": manifest["default_roots"],
                "files": manifest["files"],
                "sidecars": manifest["sidecars"],
            },
            sort_keys=True,
            separators=(",", ":"),
            ensure_ascii=False,
        ).encode("utf-8")
        self.assertEqual(hashlib.sha256(canonical).hexdigest(), manifest["corpus_hash"])

    def test_judgment_set_integrity_and_splits(self) -> None:
        manifest = json.loads((CORPUS_DIR / "manifest.json").read_text(encoding="utf-8"))
        jset = json.loads((QRELS_DIR / "judgment-set.json").read_text(encoding="utf-8"))

        self.assertEqual(jset["schema_version"], 1)
        self.assertEqual(jset["judgment_set_id"], "sdc-context-dev-v1")
        self.assertIn(manifest["corpus_hash"], jset["compatible_corpus_hashes"])
        self.assertEqual(jset["query_counts"]["test"], 0)
        self.assertEqual(jset["test_exposure"], "not-applicable")

        for fname, expected in jset["file_sha256"].items():
            self.assertEqual(sha256_file(QRELS_DIR / fname), expected)

        queries = load_jsonl(QRELS_DIR / "queries.dev.jsonl")
        doc_qrels = load_jsonl(QRELS_DIR / "qrels.dev.documents.jsonl")
        passage_qrels = load_jsonl(QRELS_DIR / "qrels.dev.passages.jsonl")
        neg_queries = load_jsonl(QRELS_DIR / "negative_queries.dev.jsonl")

        self.assertGreaterEqual(len(queries), 40)
        self.assertLessEqual(len(queries), 60)
        self.assertGreaterEqual(len(neg_queries), 15)

        # Check language slice balance (pt, en, cross_lingual all represented)
        slices = {q["language_slice"] for q in queries}
        self.assertTrue({"pt", "en", "cross_lingual"}.issubset(slices))

        # Every positive query must have >= 1 grade-3 doc and >= 1 grade-0 distractor
        corpus_docs = {row["_id"] for row in load_jsonl(CORPUS_DIR / "corpus.jsonl")}
        q_ids = {q["_id"] for q in queries}
        self.assertEqual(len(q_ids), len(queries), "duplicate query IDs")

        for qid in q_ids:
            rel_rows = [r for r in doc_qrels if r["query_id"] == qid and r["grade"] >= 2]
            neg_rows = [r for r in doc_qrels if r["query_id"] == qid and r["grade"] == 0]
            self.assertGreaterEqual(len(rel_rows), 1, f"{qid} has no relevant docs")
            self.assertGreaterEqual(len(neg_rows), 1, f"{qid} has no distractor docs")
            for r in rel_rows + neg_rows:
                self.assertIn(r["document_id"], corpus_docs)

        # Every passage qrel must reference a valid passage in passages.jsonl
        valid_passages = {row["_id"] for row in load_jsonl(CORPUS_DIR / "passages.jsonl")}
        for pr in passage_qrels:
            self.assertIn(pr["passage_id"], valid_passages)

        # Negative queries must have valid watch_distractors and expected_relevant_count == 0
        for nq in neg_queries:
            self.assertEqual(nq["expected_relevant_count"], 0)
            for did in nq["watch_distractors"]:
                self.assertIn(did, corpus_docs)

    def test_zero_personal_paths_or_private_data(self) -> None:
        forbidden_patterns = [
            re.compile(r"[A-Za-z]:\\Users\\", re.IGNORECASE),
            re.compile(r"/Users/[A-Za-z0-9_.-]+/", re.IGNORECASE),
            re.compile(r"/home/[a-z0-9_.-]+/", re.IGNORECASE),
            re.compile(r"@(gmail|yahoo|hotmail|outlook)\.(com|com\.br)\b", re.IGNORECASE),
        ]
        for root in (CORPUS_DIR, QRELS_DIR):
            for fp in root.rglob("*"):
                if fp.is_file():
                    text = fp.read_text(encoding="utf-8")
                    for pat in forbidden_patterns:
                        self.assertIsNone(
                            pat.search(text),
                            f"forbidden pattern {pat.pattern!r} matched in {fp}",
                        )


if __name__ == "__main__":
    unittest.main()
