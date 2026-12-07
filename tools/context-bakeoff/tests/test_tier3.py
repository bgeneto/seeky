"""Unit tests for Tier 3 non-generative learned-sparse retrieval arm."""

from __future__ import annotations

import math
import sys
import unittest
from pathlib import Path

import numpy as np

TOOLS_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = Path(__file__).resolve().parents[3]
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

from harness import DeterministicHashEmbedder, evaluate_bakeoff_arms  # noqa: E402
from tier3 import (  # noqa: E402
    DeterministicSparseMockEncoder,
    SparseInvertedIndex,
    prune_sparse_vector,
    splade_pool_logits,
)


class TestTier3SparsePoolingAndPruning(unittest.TestCase):
    def test_splade_pool_respects_attention_mask_and_relu_log1p(self) -> None:
        # Shape: (batch=1, seq_len=3, vocab=3)
        # Position 2 is padded with huge logits that MUST be ignored.
        logits = np.array(
            [[[-5.0, 1.0, 0.0], [2.0, -1.0, 3.0], [99.0, 99.0, 99.0]]],
            dtype=np.float32,
        )
        mask = np.array([[1, 1, 0]], dtype=np.int64)
        pooled = splade_pool_logits(logits, mask)
        self.assertEqual(pooled.shape, (1, 3))
        self.assertAlmostEqual(float(pooled[0, 0]), math.log1p(2.0), places=5)
        self.assertAlmostEqual(float(pooled[0, 1]), math.log1p(1.0), places=5)
        self.assertAlmostEqual(float(pooled[0, 2]), math.log1p(3.0), places=5)

    def test_prune_sparse_vector_caps_terms_and_filters_non_finite(self) -> None:
        raw = {
            "a": 0.02,
            "b": 1.5,
            "c": 2.0,
            "d": float("nan"),
            "e": float("inf"),
            "f": 0.8,
        }
        pruned = prune_sparse_vector(raw, max_terms=2, min_weight=0.05)
        self.assertEqual(list(pruned.keys()), ["c", "b"])
        self.assertAlmostEqual(pruned["c"], 2.0)
        self.assertAlmostEqual(pruned["b"], 1.5)


class TestTier3InvertedIndexAndHarness(unittest.TestCase):
    def test_sparse_inverted_index_exact_dot_product_and_fp_audit(self) -> None:
        idx = SparseInvertedIndex(
            doc_ids=["d1", "d2"],
            doc_vectors=[
                {"energia": 2.0, "bill": 1.5, "march": 1.2},
                {"agua": 2.0, "bill": 1.5, "april": 1.2},
            ],
        )
        ranked = idx.search({"energia": 1.0, "bill": 1.0})
        self.assertEqual(ranked, ["d1", "d2"])
        self.assertTrue(idx.sparse_pollutes_distractor({"agua": 1.0, "bill": 1.0}, ["d2"]))
        self.assertFalse(idx.sparse_pollutes_distractor({"boat": 1.0, "rental": 1.0}, ["d1", "d2"]))

    def test_hermetic_bakeoff_runs_with_t3_arm(self) -> None:
        embedder = DeterministicHashEmbedder(dim=384)
        sparse = DeterministicSparseMockEncoder()
        report = evaluate_bakeoff_arms(
            REPO_ROOT,
            embedder=embedder,
            sparse_encoder=sparse,
            min_proto_sim=0.35,
            min_proto_margin=0.02,
        )
        self.assertIn("T3", report["arms"])
        self.assertIn("delta_vs_T1a_ndcg_10", report["arms"]["T3"])
        self.assertIsNotNone(report["t3_encode_ms_per_doc"])
        self.assertGreater(report["t3_sparse_stats"]["mean_terms_per_doc"], 10.0)
        # Mock bilingual sparse expansion should lift cross-lingual nDCG@10 over T1a
        self.assertGreater(
            report["arms"]["T3"]["by_language_ndcg_10"]["cross_lingual"],
            report["arms"]["T1a"]["by_language_ndcg_10"]["cross_lingual"],
        )


if __name__ == "__main__":
    unittest.main()
