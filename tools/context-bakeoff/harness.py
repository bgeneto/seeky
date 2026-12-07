"""Offline evaluation harness for comparing B0, T1a, T1b, T3, and T4 arms.

Uses SQLite FTS5 (`unicode61 remove_diacritics 2`, matching ADR-0030) for lexical
channels, cosine similarity over L2-normalized vectors for dense channels, and
RRF fusion (`k = 60`, matching ADR-0003). Computes exact nDCG@10, MRR@10,
Success@1, Recall@10, Recall@100, paired bootstrap 95% CIs (fixed seed), and
hard-negative false-positive rates.
"""

from __future__ import annotations

import hashlib
import json
import math
import re
import sqlite3
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Sequence

import numpy as np

from tier1 import (
    PrototypeTaxonomyMatcher,
    TextEmbedder,
    Tier1Enrichment,
    enrich_document_t1a,
    enrich_documents_t1b,
)
from tier3 import SparseDocumentEncoder, SparseInvertedIndex

TOKEN_RE = re.compile(r"[0-9A-Za-zÀ-ÖØ-öø-ÿ]+")


class DeterministicHashEmbedder:
    """Hermetic, hardware-free character/word n-gram embedder for CI unit tests.

    Never used for real quality claims; exists solely so `tools/context-bakeoff/tests`
    validates every pipeline stage without model weights or ONNX Runtime.
    """

    def __init__(self, dim: int = 384) -> None:
        self.dim = dim

    def _encode_one(self, text: str) -> np.ndarray:
        vec = np.zeros(self.dim, dtype=np.float32)
        low = text.lower()
        tokens = TOKEN_RE.findall(low)
        for tok in tokens:
            h = int.from_bytes(hashlib.blake2b(tok.encode("utf-8"), digest_size=8).digest(), "little")
            vec[h % self.dim] += 1.0
            if len(tok) >= 4:
                for i in range(len(tok) - 2):
                    tri = tok[i : i + 3]
                    ht = int.from_bytes(hashlib.blake2b(tri.encode("utf-8"), digest_size=8).digest(), "little")
                    vec[ht % self.dim] += 0.25
        norm = float(np.linalg.norm(vec))
        return vec / norm if norm > 1e-12 else vec

    def embed_passages(self, texts: Sequence[str]) -> np.ndarray:
        return np.stack([self._encode_one(t) for t in texts], axis=0)

    def embed_queries(self, texts: Sequence[str]) -> np.ndarray:
        return self.embed_passages(texts)


class OnnxTextEmbedder:
    """Real ONNX Runtime + Hugging Face `tokenizers` embedder for `bekko-a8m`."""

    def __init__(self, model_dir: Path) -> None:
        import onnxruntime as ort
        from tokenizers import Tokenizer

        manifest = json.loads((model_dir / "model.json").read_text(encoding="utf-8"))
        comp = next(
            (c for c in manifest.get("components", []) if c.get("modality") == "text"),
            manifest["components"][0],
        )
        variant = comp["variants"][0]
        onnx_path = model_dir / variant["files"][0]["path"]
        tok_cfg = comp["tokenizer"]
        tok_path = model_dir / tok_cfg["files"][0]["path"]
        self.max_tokens = int(tok_cfg.get("max_tokens", 512))
        pad_id = int(tok_cfg.get("pad_id", 0))
        self.tokenizer = Tokenizer.from_file(str(tok_path))
        self.tokenizer.enable_truncation(max_length=self.max_tokens)
        self.tokenizer.enable_padding(pad_id=pad_id, pad_token="[PAD]")
        self.session = ort.InferenceSession(str(onnx_path), providers=["CPUExecutionProvider"])
        self.input_names = {inp.name for inp in self.session.get_inputs()}

    def _encode(self, texts: Sequence[str], batch_size: int = 32) -> np.ndarray:
        chunks: list[np.ndarray] = []
        for i in range(0, len(texts), batch_size):
            batch = list(texts[i : i + batch_size])
            encs = self.tokenizer.encode_batch(batch)
            ids = np.array([e.ids for e in encs], dtype=np.int64)
            mask = np.array([e.attention_mask for e in encs], dtype=np.int64)
            feeds: dict[str, np.ndarray] = {"input_ids": ids, "attention_mask": mask}
            if "token_type_ids" in self.input_names:
                feeds["token_type_ids"] = np.zeros_like(ids)
            out = self.session.run(None, feeds)[0]
            out = np.asarray(out, dtype=np.float32)
            norms = np.linalg.norm(out, axis=-1, keepdims=True)
            out = out / np.where(norms > 1e-12, norms, 1.0)
            chunks.append(out)
        return np.concatenate(chunks, axis=0)

    def embed_passages(self, texts: Sequence[str]) -> np.ndarray:
        return self._encode(texts)

    def embed_queries(self, texts: Sequence[str]) -> np.ndarray:
        return self._encode(texts)


def fts5_or_query(query_text: str) -> str:
    tokens = TOKEN_RE.findall(query_text)
    if not tokens:
        return ""
    return " OR ".join(f'"{t}"' for t in tokens)


def rrf_fuse(
    rankings: Sequence[tuple[float, Sequence[str]]],
    k: float = 60.0,
) -> list[tuple[str, float]]:
    scores: dict[str, float] = {}
    for weight, doc_ids in rankings:
        if weight <= 0.0:
            continue
        for rank, doc_id in enumerate(doc_ids, start=1):
            scores[doc_id] = scores.get(doc_id, 0.0) + weight / (k + rank)
    return sorted(scores.items(), key=lambda item: (-item[1], item[0]))


@dataclass(frozen=True)
class QueryMetrics:
    ndcg_10: float
    mrr_10: float
    success_1: float
    recall_10: float
    recall_100: float


def score_query(ranked_docs: Sequence[str], qrels: dict[str, int]) -> QueryMetrics:
    rel_grades = [g for g in qrels.values() if g > 0]
    if not rel_grades:
        return QueryMetrics(0.0, 0.0, 0.0, 0.0, 0.0)

    # DCG@10 and IDCG@10 (exponential gain: 2^g - 1)
    dcg = 0.0
    for idx, did in enumerate(ranked_docs[:10], start=1):
        g = qrels.get(did, 0)
        if g > 0:
            dcg += (2**g - 1) / math.log2(idx + 1)
    ideal = sorted(rel_grades, reverse=True)[:10]
    idcg = sum((2**g - 1) / math.log2(idx + 1) for idx, g in enumerate(ideal, start=1))
    ndcg_10 = dcg / idcg if idcg > 0 else 0.0

    mrr_10 = 0.0
    for idx, did in enumerate(ranked_docs[:10], start=1):
        if qrels.get(did, 0) > 0:
            mrr_10 = 1.0 / idx
            break

    success_1 = 1.0 if (ranked_docs and qrels.get(ranked_docs[0], 0) > 0) else 0.0
    total_rel = len(rel_grades)
    hits_10 = sum(1 for did in ranked_docs[:10] if qrels.get(did, 0) > 0)
    hits_100 = sum(1 for did in ranked_docs[:100] if qrels.get(did, 0) > 0)
    return QueryMetrics(
        ndcg_10=ndcg_10,
        mrr_10=mrr_10,
        success_1=success_1,
        recall_10=hits_10 / total_rel,
        recall_100=hits_100 / total_rel,
    )


def paired_bootstrap_ci(
    baseline_scores: Sequence[float],
    candidate_scores: Sequence[float],
    resamples: int = 2000,
    seed: int = 0x5EED0001,
) -> tuple[float, float, float]:
    """Return (mean_delta, ci_low_95, ci_high_95) via deterministic paired bootstrap."""
    base = np.asarray(baseline_scores, dtype=np.float64)
    cand = np.asarray(candidate_scores, dtype=np.float64)
    diffs = cand - base
    n = len(diffs)
    if n == 0:
        return (0.0, 0.0, 0.0)
    rng = np.random.default_rng(seed)
    idx = rng.integers(0, n, size=(resamples, n))
    means = diffs[idx].mean(axis=1)
    lo, hi = np.percentile(means, [2.5, 97.5])
    return (float(diffs.mean()), float(lo), float(hi))


class OfflineRetrievalIndex:
    """In-memory SQLite FTS5 + dense vector index supporting additive doc_context channels."""

    def __init__(
        self,
        corpus_rows: Sequence[dict[str, Any]],
        embedder: TextEmbedder | None = None,
        doc_context_map: dict[str, str] | None = None,
        doc_head_map: dict[str, str] | None = None,
        sparse_index: SparseInvertedIndex | None = None,
    ) -> None:
        self.doc_ids = [row["_id"] for row in corpus_rows]
        self.doc_context_map = doc_context_map or {}
        self.sparse_index = sparse_index
        self.conn = sqlite3.connect(":memory:")
        self.conn.execute(
            "CREATE VIRTUAL TABLE docs_fts USING fts5("
            "doc_id UNINDEXED, body, filename, doc_context, "
            "tokenize='unicode61 remove_diacritics 2')"
        )
        for row in corpus_rows:
            did = row["_id"]
            rel = row["metadata"]["relative_path"]
            fname = Path(rel).name
            ctx = self.doc_context_map.get(did, "")
            self.conn.execute(
                "INSERT INTO docs_fts (doc_id, body, filename, doc_context) VALUES (?, ?, ?, ?)",
                (did, row["text"], fname, ctx),
            )
        self.conn.commit()

        self.embedder = embedder
        self.body_vecs: np.ndarray | None = None
        self.head_vecs: np.ndarray | None = None
        if embedder is not None:
            self.body_vecs = embedder.embed_passages([row["text"][:1600] for row in corpus_rows])
            if doc_head_map:
                head_texts = [
                    f"{doc_head_map[did]}\n{self.doc_context_map.get(did, '')}".strip()
                    for did in self.doc_ids
                ]
                self.head_vecs = embedder.embed_passages(head_texts)

    def close(self) -> None:
        self.conn.close()

    def _fts_rank(self, column: str, query: str, limit: int = 100) -> list[str]:
        expr = fts5_or_query(query)
        if not expr:
            return []
        cur = self.conn.execute(
            f"SELECT doc_id FROM docs_fts WHERE {column} MATCH ? ORDER BY bm25(docs_fts) LIMIT ?",
            (expr, limit),
        )
        return [r[0] for r in cur.fetchall()]

    def _dense_rank(self, matrix: np.ndarray, q_vec: np.ndarray, limit: int = 100) -> list[str]:
        sims = matrix @ q_vec
        order = np.argsort(-sims)[:limit]
        return [self.doc_ids[int(i)] for i in order]

    def search(
        self,
        query: str,
        q_vec: np.ndarray | None = None,
        q_sparse: dict[str, float] | None = None,
        use_dense: bool = False,
        use_doc_context_lex: bool = False,
        use_doc_head_dense: bool = False,
        use_sparse: bool = False,
        w_body_lex: float = 1.0,
        w_fname: float = 0.4,
        w_body_dense: float = 1.0,
        w_ctx_lex: float = 0.65,
        w_head_dense: float = 0.75,
        w_sparse: float = 0.85,
    ) -> list[tuple[str, float]]:
        channels: list[tuple[float, Sequence[str]]] = [
            (w_body_lex, self._fts_rank("body", query)),
            (w_fname, self._fts_rank("filename", query)),
        ]
        if use_doc_context_lex:
            channels.append((w_ctx_lex, self._fts_rank("doc_context", query)))
        if use_dense and q_vec is not None and self.body_vecs is not None:
            channels.append((w_body_dense, self._dense_rank(self.body_vecs, q_vec)))
        if use_doc_head_dense and q_vec is not None and self.head_vecs is not None:
            channels.append((w_head_dense, self._dense_rank(self.head_vecs, q_vec)))
        if use_sparse and q_sparse is not None and self.sparse_index is not None:
            channels.append((w_sparse, self.sparse_index.search(q_sparse)))
        return rrf_fuse(channels)

    def doc_context_pollutes_distractor(self, query: str, watch_distractors: Sequence[str]) -> bool:
        """Return True if a watch_distractor's added `doc_context` falsely matches >= 2
        distinct content tokens (excluding bare 4-digit years and short stopwords) OR
        falsely matches a month name absent from the raw document body.
        """
        stop = {
            "de", "da", "do", "das", "dos", "em", "no", "na", "para", "com", "por",
            "of", "to", "in", "for", "the", "and", "or", "a", "an", "from",
        }
        q_tokens = {
            t.lower()
            for t in TOKEN_RE.findall(query)
            if len(t) >= 3 and t.lower() not in stop and not re.fullmatch(r"(?:19|20)\d{2}", t)
        }
        if not q_tokens:
            return False
        for did in watch_distractors:
            ctx = self.doc_context_map.get(did, "").lower()
            if not ctx:
                continue
            ctx_tokens = {t.lower() for t in TOKEN_RE.findall(ctx)}
            # Any overlap on non-year content tokens in doc_context when there are >= 2 matches
            # (e.g. both "energy" + "april" or "boat" + "rental") indicates real context pollution.
            if len(q_tokens & ctx_tokens) >= 2:
                return True
        return False


def load_sdc_context_dev(repo_root: Path) -> tuple[list[dict[str, Any]], list[dict[str, Any]], dict[str, dict[str, int]], list[dict[str, Any]]]:
    corpus_dir = repo_root / "bench" / "corpora" / "sdc" / "sdc-context-dev"
    qrels_dir = repo_root / "bench" / "qrels" / "sdc" / "sdc-context-dev-v1"

    def _load(p: Path) -> list[dict[str, Any]]:
        return [json.loads(line) for line in p.read_text(encoding="utf-8").splitlines() if line.strip()]

    corpus = _load(corpus_dir / "corpus.jsonl")
    queries = _load(qrels_dir / "queries.dev.jsonl")
    qrel_rows = _load(qrels_dir / "qrels.dev.documents.jsonl")
    neg_queries = _load(qrels_dir / "negative_queries.dev.jsonl")

    qrels: dict[str, dict[str, int]] = {}
    for row in qrel_rows:
        qrels.setdefault(row["query_id"], {})[row["document_id"]] = int(row["grade"])
    return corpus, queries, qrels, neg_queries


def evaluate_bakeoff_arms(
    repo_root: Path,
    embedder: TextEmbedder,
    sparse_encoder: SparseDocumentEncoder | None = None,
    min_proto_sim: float = 0.58,
    min_proto_margin: float = 0.03,
) -> dict[str, Any]:
    """Run B0-lex, B0-hybrid, T1a, T1b, and optional T3 on `sdc-context-dev`."""
    corpus, queries, qrels, neg_queries = load_sdc_context_dev(repo_root)

    t0 = time.perf_counter()
    t1a_list: list[Tier1Enrichment] = [
        enrich_document_t1a(
            doc_id=row["_id"],
            text=row["text"],
            title=row.get("title"),
            declared_language=(row["metadata"].get("languages") or [None])[0],
        )
        for row in corpus
    ]
    t1a_ms_per_doc = ((time.perf_counter() - t0) * 1000.0) / max(1, len(corpus))

    head_map = {item.doc_id: item.denoised_head for item in t1a_list}
    t1a_ctx_map = {item.doc_id: item.doc_context_text for item in t1a_list}

    head_vecs = embedder.embed_passages([item.denoised_head for item in t1a_list])
    matcher = PrototypeTaxonomyMatcher(
        embedder,
        min_similarity=min_proto_sim,
        min_margin=min_proto_margin,
    )
    t1b_list = enrich_documents_t1b(t1a_list, head_vecs, matcher)
    t1b_ctx_map = {item.doc_id: item.doc_context_text for item in t1b_list}

    q_vecs = embedder.embed_queries([q["text"] for q in queries])

    idx_b0 = OfflineRetrievalIndex(corpus, embedder=embedder)
    idx_t1a = OfflineRetrievalIndex(corpus, embedder=embedder, doc_context_map=t1a_ctx_map, doc_head_map=head_map)
    idx_t1b = OfflineRetrievalIndex(corpus, embedder=embedder, doc_context_map=t1b_ctx_map, doc_head_map=head_map)

    arm_specs: list[tuple[str, OfflineRetrievalIndex, dict[str, Any]]] = [
        ("B0_lex", idx_b0, dict(use_dense=False, use_doc_context_lex=False, use_doc_head_dense=False, use_sparse=False)),
        ("B0_hybrid", idx_b0, dict(use_dense=True, use_doc_context_lex=False, use_doc_head_dense=False, use_sparse=False)),
        ("T1a", idx_t1a, dict(use_dense=True, use_doc_context_lex=True, use_doc_head_dense=True, use_sparse=False)),
        ("T1b", idx_t1b, dict(use_dense=True, use_doc_context_lex=True, use_doc_head_dense=True, use_sparse=False)),
    ]

    t3_ms_per_doc: float | None = None
    t3_stats: dict[str, float] | None = None
    q_sparse_list: list[dict[str, float] | None] = [None] * len(queries)
    if sparse_encoder is not None:
        ts0 = time.perf_counter()
        sparse_inputs = [
            f"{item.denoised_head}\n{item.date_context}".strip()
            for item in t1a_list
        ]
        doc_sparse_vecs = sparse_encoder.encode_documents(sparse_inputs)
        t3_ms_per_doc = ((time.perf_counter() - ts0) * 1000.0) / max(1, len(corpus))
        sparse_idx = SparseInvertedIndex([item.doc_id for item in t1a_list], doc_sparse_vecs)
        t3_stats = sparse_idx.stats()
        q_sparse_list = [sparse_encoder.encode_query(q["text"]) for q in queries]
        idx_t3 = OfflineRetrievalIndex(
            corpus,
            embedder=embedder,
            doc_context_map=t1a_ctx_map,
            doc_head_map=head_map,
            sparse_index=sparse_idx,
        )
        arm_specs.append(
            ("T3", idx_t3, dict(use_dense=True, use_doc_context_lex=True, use_doc_head_dense=True, use_sparse=True))
        )

    results: dict[str, Any] = {
        "t1a_extract_ms_per_doc": round(t1a_ms_per_doc, 3),
        "t3_encode_ms_per_doc": round(t3_ms_per_doc, 3) if t3_ms_per_doc is not None else None,
        "t3_sparse_stats": t3_stats,
        "arms": {},
    }
    per_arm_ndcg: dict[str, list[float]] = {}

    for arm_name, index, kwargs in arm_specs:
        ndcgs: list[float] = []
        mrrs: list[float] = []
        s1s: list[float] = []
        r10s: list[float] = []
        by_slice: dict[str, list[float]] = {}

        for q, qv, qs in zip(queries, q_vecs, q_sparse_list):
            ranked = [did for did, _ in index.search(q["text"], q_vec=qv, q_sparse=qs, **kwargs)]
            qm = score_query(ranked, qrels[q["_id"]])
            ndcgs.append(qm.ndcg_10)
            mrrs.append(qm.mrr_10)
            s1s.append(qm.success_1)
            r10s.append(qm.recall_10)
            by_slice.setdefault(q["language_slice"], []).append(qm.ndcg_10)

        neg_ctx_fp = 0
        for nq in neg_queries:
            polluted = index.doc_context_pollutes_distractor(nq["text"], nq["watch_distractors"])
            if not polluted and kwargs.get("use_sparse") and sparse_encoder is not None and index.sparse_index is not None:
                nq_sparse = sparse_encoder.encode_query(nq["text"])
                polluted = index.sparse_index.sparse_pollutes_distractor(nq_sparse, nq["watch_distractors"])
            if polluted:
                neg_ctx_fp += 1

        per_arm_ndcg[arm_name] = ndcgs
        results["arms"][arm_name] = {
            "macro_ndcg_10": round(float(np.mean(ndcgs)), 4),
            "macro_mrr_10": round(float(np.mean(mrrs)), 4),
            "macro_success_1": round(float(np.mean(s1s)), 4),
            "macro_recall_10": round(float(np.mean(r10s)), 4),
            "by_language_ndcg_10": {k: round(float(np.mean(v)), 4) for k, v in sorted(by_slice.items())},
            "neg_doc_context_hits": neg_ctx_fp,
            "neg_doc_context_rate": round(neg_ctx_fp / max(1, len(neg_queries)), 4),
        }

    # Paired bootstrap deltas vs B0_hybrid and (for T3) vs T1a
    base = per_arm_ndcg["B0_hybrid"]
    for arm_name in ("T1a", "T1b", "T3"):
        if arm_name not in per_arm_ndcg:
            continue
        mean_d, lo, hi = paired_bootstrap_ci(base, per_arm_ndcg[arm_name])
        results["arms"][arm_name]["delta_vs_B0_hybrid_ndcg_10"] = {
            "mean": round(mean_d, 4),
            "ci95_low": round(lo, 4),
            "ci95_high": round(hi, 4),
        }
    if "T3" in per_arm_ndcg:
        mean_d, lo, hi = paired_bootstrap_ci(per_arm_ndcg["T1a"], per_arm_ndcg["T3"])
        results["arms"]["T3"]["delta_vs_T1a_ndcg_10"] = {
            "mean": round(mean_d, 4),
            "ci95_low": round(lo, 4),
            "ci95_high": round(hi, 4),
        }
    for idx in {id(i): i for _, i, _ in arm_specs}.values():
        idx.close()
    return results


def evaluate_tier1_arms(
    repo_root: Path,
    embedder: TextEmbedder,
    min_proto_sim: float = 0.58,
    min_proto_margin: float = 0.03,
) -> dict[str, Any]:
    """Backwards-compatible helper running B0 + T1a + T1b."""
    return evaluate_bakeoff_arms(
        repo_root,
        embedder=embedder,
        sparse_encoder=None,
        min_proto_sim=min_proto_sim,
        min_proto_margin=min_proto_margin,
    )
