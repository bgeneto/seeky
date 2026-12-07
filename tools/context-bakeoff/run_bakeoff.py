#!/usr/bin/env python3
"""Reproducible CLI runner for the Wave 2 contextual retrieval bake-off (S2.3).

Compares B0_lex, B0_hybrid, T1a, T1b, and T3 (OpenSearch multilingual neural
sparse) using real `bekko-a8m` ONNX weights on `sdc-context-dev` and optionally
`sdc-v2` (`dev` split only; never touches `test` per ADR-0047).
"""

from __future__ import annotations

import argparse
import ctypes
import json
import sys
import time
from pathlib import Path
from typing import Any

import numpy as np

TOOLS_DIR = Path(__file__).resolve().parent
REPO_ROOT = TOOLS_DIR.parents[1]
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

from harness import (  # noqa: E402
    OfflineRetrievalIndex,
    OnnxTextEmbedder,
    evaluate_bakeoff_arms,
    paired_bootstrap_ci,
    score_query,
)
from tier1 import (  # noqa: E402
    PrototypeTaxonomyMatcher,
    enrich_document_t1a,
    enrich_documents_t1b,
)
from tier3 import (  # noqa: E402
    SparseInvertedIndex,
    TransformersSparseDocumentEncoder,
)


def current_peak_rss_mb() -> float | None:
    """Return process peak working set in MB on Windows (stdlib ctypes, no psutil)."""
    try:
        class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
            _fields_ = [
                ("cb", ctypes.c_ulong),
                ("PageFaultCount", ctypes.c_ulong),
                ("PeakWorkingSetSize", ctypes.c_size_t),
                ("WorkingSetSize", ctypes.c_size_t),
                ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                ("PagefileUsage", ctypes.c_size_t),
                ("PeakPagefileUsage", ctypes.c_size_t),
            ]

        pmc = PROCESS_MEMORY_COUNTERS()
        pmc.cb = ctypes.sizeof(pmc)
        handle = ctypes.windll.kernel32.GetCurrentProcess()
        if ctypes.windll.psapi.GetProcessMemoryInfo(handle, ctypes.byref(pmc), pmc.cb):
            return round(pmc.PeakWorkingSetSize / (1024 * 1024), 1)
    except Exception:
        return None
    return None


def load_sdc_dev_slice(corpus_dir: Path, qrels_dir: Path) -> tuple[list[dict[str, Any]], list[dict[str, Any]], dict[str, dict[str, int]]]:
    def _load(p: Path) -> list[dict[str, Any]]:
        return [json.loads(line) for line in p.read_text(encoding="utf-8").splitlines() if line.strip()]

    corpus = _load(corpus_dir / "corpus.jsonl")
    queries = [
        q for q in _load(qrels_dir / "queries.dev.jsonl")
        if q.get("configuration", "default") == "default"
    ]
    qrel_rows = _load(qrels_dir / "qrels.dev.documents.jsonl")
    qrels: dict[str, dict[str, int]] = {}
    for row in qrel_rows:
        qrels.setdefault(row["query_id"], {})[row["document_id"]] = int(row["grade"])
    # Keep only queries that have at least one positive doc in corpus
    doc_ids = {r["_id"] for r in corpus}
    filtered_queries = [
        q for q in queries
        if any(g > 0 and did in doc_ids for did, g in qrels.get(q["_id"], {}).items())
    ]
    return corpus, filtered_queries, qrels


def evaluate_generic_dev(
    corpus_dir: Path,
    qrels_dir: Path,
    embedder: OnnxTextEmbedder,
    sparse_encoder: TransformersSparseDocumentEncoder | None = None,
    min_proto_sim: float = 0.58,
    min_proto_margin: float = 0.03,
) -> dict[str, Any]:
    """Run B0_lex, B0_hybrid, T1a, T1b, and optional T3 on an SDC dev slice."""
    corpus, queries, qrels = load_sdc_dev_slice(corpus_dir, qrels_dir)
    t0 = time.perf_counter()
    t1a_list = [
        enrich_document_t1a(
            doc_id=row["_id"],
            text=row["text"],
            title=row.get("title"),
            declared_language=(row["metadata"].get("languages") or [None])[0],
        )
        for row in corpus
    ]
    t1a_ms = ((time.perf_counter() - t0) * 1000.0) / max(1, len(corpus))
    head_map = {item.doc_id: item.denoised_head for item in t1a_list}
    t1a_ctx_map = {item.doc_id: item.doc_context_text for item in t1a_list}

    tb0 = time.perf_counter()
    body_vecs = embedder.embed_passages([row["text"][:1600] for row in corpus])
    body_embed_ms = ((time.perf_counter() - tb0) * 1000.0) / max(1, len(corpus))

    th0 = time.perf_counter()
    head_vecs = embedder.embed_passages([item.denoised_head for item in t1a_list])
    head_embed_ms = ((time.perf_counter() - th0) * 1000.0) / max(1, len(corpus))

    tp0 = time.perf_counter()
    matcher = PrototypeTaxonomyMatcher(embedder, min_similarity=min_proto_sim, min_margin=min_proto_margin)
    t1b_list = enrich_documents_t1b(t1a_list, head_vecs, matcher)
    proto_ms = ((time.perf_counter() - tp0) * 1000.0) / max(1, len(corpus))
    t1b_ctx_map = {item.doc_id: item.doc_context_text for item in t1b_list}

    q_vecs = embedder.embed_queries([q["text"] for q in queries])

    # Build indexes sharing precomputed body/head vectors to keep benchmark fast
    def make_index(ctx_map: dict[str, str], use_head: bool, sparse_idx: SparseInvertedIndex | None = None) -> OfflineRetrievalIndex:
        idx = OfflineRetrievalIndex(corpus, embedder=None, doc_context_map=ctx_map, sparse_index=sparse_idx)
        idx.body_vecs = body_vecs
        idx.head_vecs = head_vecs if use_head else None
        return idx

    idx_b0 = make_index({}, False)
    idx_t1a = make_index(t1a_ctx_map, True)
    idx_t1b = make_index(t1b_ctx_map, True)

    arms: list[tuple[str, OfflineRetrievalIndex, dict[str, Any]]] = [
        ("B0_lex", idx_b0, dict(use_dense=False, use_doc_context_lex=False, use_doc_head_dense=False, use_sparse=False)),
        ("B0_hybrid", idx_b0, dict(use_dense=True, use_doc_context_lex=False, use_doc_head_dense=False, use_sparse=False)),
        ("T1a", idx_t1a, dict(use_dense=True, use_doc_context_lex=True, use_doc_head_dense=True, use_sparse=False)),
        ("T1b", idx_t1b, dict(use_dense=True, use_doc_context_lex=True, use_doc_head_dense=True, use_sparse=False)),
    ]

    t3_ms = None
    q_sparse_list: list[dict[str, float] | None] = [None] * len(queries)
    if sparse_encoder is not None:
        ts0 = time.perf_counter()
        doc_sparse = sparse_encoder.encode_documents(
            [f"{item.denoised_head}\n{item.date_context}".strip() for item in t1a_list]
        )
        t3_ms = ((time.perf_counter() - ts0) * 1000.0) / max(1, len(corpus))
        s_idx = SparseInvertedIndex([item.doc_id for item in t1a_list], doc_sparse)
        q_sparse_list = [sparse_encoder.encode_query(q["text"]) for q in queries]
        arms.append(
            ("T3", make_index(t1a_ctx_map, True, s_idx), dict(use_dense=True, use_doc_context_lex=True, use_doc_head_dense=True, use_sparse=True))
        )

    out: dict[str, Any] = {
        "document_count": len(corpus),
        "query_count": len(queries),
        "timings_ms_per_doc": {
            "body_embed_cpu": round(body_embed_ms, 2),
            "t1a_extract_cpu": round(t1a_ms, 3),
            "t1a_head_embed_cpu": round(head_embed_ms, 2),
            "t1b_proto_match_cpu": round(proto_ms, 3),
            "t3_sparse_encode_cpu": round(t3_ms, 2) if t3_ms is not None else None,
        },
        "t1b_tagged_docs": sum(1 for item in t1b_list if item.matched_archetypes),
        "arms": {},
    }
    per_arm_ndcg: dict[str, list[float]] = {}
    for name, idx, kw in arms:
        ndcgs, mrrs, s1s, r10s = [], [], [], []
        by_lang: dict[str, list[float]] = {}
        for q, qv, qs in zip(queries, q_vecs, q_sparse_list):
            ranked = [did for did, _ in idx.search(q["text"], q_vec=qv, q_sparse=qs, **kw)]
            qm = score_query(ranked, qrels[q["_id"]])
            ndcgs.append(qm.ndcg_10)
            mrrs.append(qm.mrr_10)
            s1s.append(qm.success_1)
            r10s.append(qm.recall_10)
            by_lang.setdefault(q["language_slice"], []).append(qm.ndcg_10)
        per_arm_ndcg[name] = ndcgs
        out["arms"][name] = {
            "macro_ndcg_10": round(float(np.mean(ndcgs)), 4),
            "macro_mrr_10": round(float(np.mean(mrrs)), 4),
            "macro_success_1": round(float(np.mean(s1s)), 4),
            "macro_recall_10": round(float(np.mean(r10s)), 4),
            "by_language_ndcg_10": {k: round(float(np.mean(v)), 4) for k, v in sorted(by_lang.items())},
        }
    for idx in {id(i): i for _, i, _ in arms}.values():
        idx.close()

    base = per_arm_ndcg["B0_hybrid"]
    for name in ("T1a", "T1b", "T3"):
        if name in per_arm_ndcg:
            md, lo, hi = paired_bootstrap_ci(base, per_arm_ndcg[name])
            out["arms"][name]["delta_vs_B0_hybrid_ndcg_10"] = {
                "mean": round(md, 4),
                "ci95_low": round(lo, 4),
                "ci95_high": round(hi, 4),
            }
    if "T3" in per_arm_ndcg:
        md, lo, hi = paired_bootstrap_ci(per_arm_ndcg["T1a"], per_arm_ndcg["T3"])
        out["arms"]["T3"]["delta_vs_T1a_ndcg_10"] = {
            "mean": round(md, 4),
            "ci95_low": round(lo, 4),
            "ci95_high": round(hi, 4),
        }
    return out


def main() -> None:
    parser = argparse.ArgumentParser(description="Run Wave 2 contextual retrieval bake-off.")
    parser.add_argument("--model-dir", required=True, type=Path, help="Path to bekko-a8m model pack directory.")
    parser.add_argument("--with-t3", action="store_true", help="Include Tier 3 OpenSearch multilingual neural sparse.")
    parser.add_argument("--with-sdc-smoke", action="store_true", help="Also run non-regression on sdc-smoke dev.")
    parser.add_argument("--min-proto-sim", type=float, default=0.58)
    parser.add_argument("--min-proto-margin", type=float, default=0.03)
    parser.add_argument("--output", type=Path, required=True, help="Output JSON path.")
    args = parser.parse_args()

    embedder = OnnxTextEmbedder(args.model_dir)
    peak_after_embedder = current_peak_rss_mb()

    sparse_encoder = None
    peak_after_sparse = None
    if args.with_t3:
        sparse_encoder = TransformersSparseDocumentEncoder()
        peak_after_sparse = current_peak_rss_mb()

    ctx_res = evaluate_bakeoff_arms(
        REPO_ROOT,
        embedder=embedder,
        sparse_encoder=sparse_encoder,
        min_proto_sim=args.min_proto_sim,
        min_proto_margin=args.min_proto_margin,
    )
    # Also time real bekko-a8m body vs head embedding on sdc-context-dev
    ctx_corpus_dir = REPO_ROOT / "bench" / "corpora" / "sdc" / "sdc-context-dev"
    ctx_qrels_dir = REPO_ROOT / "bench" / "qrels" / "sdc" / "sdc-context-dev-v1"
    ctx_timed = evaluate_generic_dev(
        ctx_corpus_dir,
        ctx_qrels_dir,
        embedder=embedder,
        sparse_encoder=sparse_encoder,
        min_proto_sim=args.min_proto_sim,
        min_proto_margin=args.min_proto_margin,
    )
    ctx_res["timings_ms_per_doc"] = ctx_timed["timings_ms_per_doc"]
    ctx_res["t1b_tagged_docs"] = ctx_timed["t1b_tagged_docs"]

    payload: dict[str, Any] = {
        "embedder": "hotchpotch/bekko-embedding-v1-a8m@c721113d (published_mixed CPU)",
        "tier3_model": (
            "opensearch-project/opensearch-neural-sparse-encoding-multilingual-v1@1e0f096c2b51 (CPU fp32)"
            if args.with_t3
            else None
        ),
        "peak_rss_mb_embedder_only": peak_after_embedder,
        "peak_rss_mb_with_t3": peak_after_sparse,
        "peak_rss_mb_final": current_peak_rss_mb(),
        "sdc_context_dev": ctx_res,
    }

    if args.with_sdc_smoke:
        payload["sdc_smoke_dev"] = evaluate_generic_dev(
            REPO_ROOT / "bench" / "corpora" / "sdc" / "sdc-smoke",
            REPO_ROOT / "bench" / "qrels" / "sdc" / "sdc-smoke-v1",
            embedder=embedder,
            sparse_encoder=sparse_encoder,
            min_proto_sim=args.min_proto_sim,
            min_proto_margin=args.min_proto_margin,
        )

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps(payload, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
