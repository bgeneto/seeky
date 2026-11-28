"""The committed set under bench/qrels/sdc/drafts/sdc-v1 (WP-1.4; H6 reviewed, splits frozen)."""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import unittest

import support
from qrels_drafter import config
from qrels_drafter.audit import _ABSOLUTE, _SECRET
from qrels_drafter.jsonio import load_json, read_jsonl

SDC_S = support.REPO_ROOT / "bench" / "corpora" / "sdc" / "sdc-s"
_SHA256 = re.compile(r"^[0-9a-f]{64}$")


@unittest.skipUnless(
    (support.COMMITTED / "judgment-set.json").is_file(), "the committed draft is absent"
)
class CommittedDraft(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.queries = read_jsonl(support.COMMITTED / "queries.draft.jsonl")
        cls.documents = read_jsonl(support.COMMITTED / "qrels.draft.documents.jsonl")
        cls.passages = read_jsonl(support.COMMITTED / "qrels.draft.passages.jsonl")
        cls.manifest = load_json(support.COMMITTED / "judgment-set.json")
        # freeze-split counts and pairs only the queries a review kept.
        cls.included = [query for query in cls.queries if query["provenance"]["state"] != "rejected"]
        cls.splits = {
            "dev": sum(1 for query in cls.included if query["split"] == "dev"),
            "test": sum(1 for query in cls.included if query["split"] == "test"),
        }

    def test_full_query_set_meets_category_and_split_minima(self):
        self.assertGreaterEqual(len(self.included), 600)
        for split, count in self.splits.items():
            self.assertGreaterEqual(count, 300, split)
        for category in config.CATEGORIES:
            for split in ("dev", "test"):
                count = sum(
                    1
                    for query in self.included
                    if query["category"] == category and query["split"] == split
                )
                self.assertGreaterEqual(count, 30, f"{category}/{split}")

    def test_language_and_cross_lingual_slices_meet_minima(self):
        for slice_name, minimum in (
            ("pt", 100),
            ("en", 100),
            ("cross_lingual", 60),
            ("non_latin_non_regression", 10),
        ):
            total = sum(1 for query in self.included if query["language_slice"] == slice_name)
            self.assertGreaterEqual(total, minimum, slice_name)
        for language in ("es", "fr", "de"):
            total = sum(1 for query in self.included if query["language"].split("-")[0] == language)
            self.assertGreaterEqual(total, 20, language)

    def test_every_stratum_is_even_and_balanced(self):
        strata: dict[tuple, dict[str, int]] = {}
        for query in self.included:
            key = (query["category"], query["language_slice"], query["configuration"])
            strata.setdefault(key, {"dev": 0, "test": 0})[query["split"]] += 1
        self.assertTrue(strata)
        for key, counts in strata.items():
            self.assertEqual(counts["dev"], counts["test"], key)

    def test_tool_and_llm_provenance_follow_the_category_split(self):
        for query in self.queries:
            tool = query["provenance"]["drafted_by"].startswith("tool:")
            self.assertEqual(tool, query["category"] in config.TEMPLATE_CATEGORIES, query["_id"])
            if tool:
                self.assertNotEqual(query["language_slice"], "cross_lingual")

    def test_h6_provenance_has_no_self_verification_and_stays_quarantined(self):
        # Every record was reviewed by a model other than its drafter, so the
        # splits are frozen; publishing waits for the WP-1.7 B0 pools.
        self.assertEqual(self.manifest["state"], "split_frozen")
        for row in self.queries + self.documents + self.passages:
            prov = row["provenance"]
            state = prov["state"]
            drafted_by = prov["drafted_by"]
            verified_by = prov["verified_by"]
            self.assertIn(state, ("draft", "verified", "adjudicated", "rejected"))
            self.assertNotIn(drafted_by, verified_by)
            self.assertNotEqual(state, "draft", "a frozen set has no unreviewed record")
            if state == "verified":
                self.assertTrue(verified_by)
                self.assertIsNone(prov["adjudicated_by"])
            if drafted_by.startswith("llm:"):
                self.assertRegex(str(prov.get("llm_prompt_sha256")), _SHA256)
                self.assertNotIn("tool_config_sha256", prov)
            elif drafted_by.startswith("tool:"):
                self.assertRegex(str(prov.get("tool_config_sha256")), _SHA256)
                self.assertNotIn("llm_prompt_sha256", prov)
            blob = json.dumps(row, ensure_ascii=False)
            self.assertIsNone(_ABSOLUTE.search(blob), "personal or absolute path leak")
            self.assertIsNone(_SECRET.search(blob), "secret-like token leak")

    @unittest.skipUnless(SDC_S.is_dir(), "sdc-s is not materialized locally")
    def test_committed_draft_passes_generator_validation(self):
        environment = dict(os.environ)
        environment["PYTHONPATH"] = str(support.GENERATOR)
        finished = subprocess.run(
            [
                sys.executable,
                "-m",
                "sdc_generator",
                "judgments",
                "validate",
                "--allow-draft",
                "--set",
                str(support.COMMITTED),
                "--corpus",
                str(SDC_S),
            ],
            cwd=str(support.REPO_ROOT),
            env=environment,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        self.assertEqual(finished.returncode, 0, finished.stderr)
        self.assertIn('"state":"split_frozen"', finished.stdout)

    def test_readme_pins_the_model_and_tool(self):
        notice = (support.TOOL_ROOT / "NOTICE.md").read_text(encoding="utf-8")
        self.assertIn(config.DEFAULT_MODEL.revision, notice)
        self.assertIn(config.DEFAULT_MODEL.weight_sha256, notice)
        self.assertIn(config.DEFAULT_MODEL.license, notice)

    def test_manifest_matches_spec_0004_4_7(self):
        self.assertEqual(self.manifest["judgment_set_id"], "sdc-v1")
        self.assertEqual(self.manifest["split_seed"], "sdc-v1-split-v1")
        self.assertEqual(self.manifest["test_exposure"], "unexposed")
        self.assertEqual(self.manifest["file_sha256"], {})
        self.assertEqual(sorted(self.manifest["query_file_sha256"]), ["dev", "test"])
        for digest in self.manifest["query_file_sha256"].values():
            self.assertRegex(digest, _SHA256)
        self.assertEqual(self.manifest["query_counts"], self.splits)
        self.assertEqual(
            self.manifest["compatible_corpus_hashes"],
            ["3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4"],
        )


if __name__ == "__main__":
    unittest.main()
