"""Tier 3 non-generative learned-sparse document expansion (OpenSearch multilingual).

Implements the inference-free query / single-pass document sparse encoder
architecture matching `opensearch-project/opensearch-neural-sparse-encoding-multilingual-v1`
(Apache-2.0, ADR-0022 compliant, 100% P6 / ADR-0021 compliant):
  - Document side: single non-autoregressive MLM forward pass,
    `max_pool(log(1 + relu(logits)))` across non-padding tokens, pruned to top-K
    weighted vocabulary terms (`max_terms_per_doc`, `min_weight`).
  - Query side: inference-free tokenizer lookup (weight = 1.0 per unique token),
    so query latency is sub-millisecond on CPU.
  - Retrieval: exact sparse dot product over an in-memory inverted posting index,
    fused into Seeky's RRF ranking alongside Tier 1 (`T1a`).
"""

from __future__ import annotations

import math
import re
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
from typing import Protocol, Sequence

import numpy as np

TOKEN_RE = re.compile(r"[0-9A-Za-zÀ-ÖØ-öø-ÿ]+")


class SparseDocumentEncoder(Protocol):
    """Narrow protocol for inference-free-query learned-sparse retrieval."""

    def encode_documents(self, texts: Sequence[str]) -> list[dict[str, float]]: ...
    def encode_query(self, text: str) -> dict[str, float]: ...


def prune_sparse_vector(
    term_weights: dict[str, float],
    max_terms: int = 96,
    min_weight: float = 0.05,
) -> dict[str, float]:
    """Prune a sparse term-weight map to at most `max_terms` entries >= `min_weight`."""
    filtered = [
        (term, float(w))
        for term, w in term_weights.items()
        if term and math.isfinite(w) and w >= min_weight
    ]
    filtered.sort(key=lambda item: (-item[1], item[0]))
    return dict(filtered[:max_terms])


def splade_pool_logits(
    logits: np.ndarray,
    attention_mask: np.ndarray,
) -> np.ndarray:
    """Compute SPLADE / OpenSearch neural-sparse pooling: max_t log(1 + ReLU(logits_t)).

    Args:
        logits: shape `(batch, seq_len, vocab_size)`, float32.
        attention_mask: shape `(batch, seq_len)`, 1 for real tokens, 0 for pad.
    Returns:
        shape `(batch, vocab_size)`, float32 non-negative sparse activations.
    """
    activated = np.log1p(np.maximum(logits.astype(np.float32), 0.0))
    mask = attention_mask.astype(np.float32)[..., None]
    masked = activated * mask
    return masked.max(axis=1)


class SparseInvertedIndex:
    """In-memory weighted inverted index for exact sparse dot-product retrieval."""

    def __init__(
        self,
        doc_ids: Sequence[str],
        doc_vectors: Sequence[dict[str, float]],
        max_terms_per_doc: int = 96,
        min_weight: float = 0.05,
    ) -> None:
        self.doc_ids = list(doc_ids)
        self.postings: dict[str, list[tuple[str, float]]] = defaultdict(list)
        self.doc_vectors: dict[str, dict[str, float]] = {}
        for did, raw_vec in zip(doc_ids, doc_vectors):
            pruned = prune_sparse_vector(raw_vec, max_terms=max_terms_per_doc, min_weight=min_weight)
            self.doc_vectors[did] = pruned
            for term, weight in pruned.items():
                self.postings[term].append((did, weight))

    def search(self, query_weights: dict[str, float], limit: int = 100) -> list[str]:
        """Return top-`limit` doc_ids ordered by exact sparse inner product."""
        if not query_weights:
            return []
        scores: dict[str, float] = {}
        for term, q_w in query_weights.items():
            if q_w <= 0.0:
                continue
            for did, d_w in self.postings.get(term, ()):
                scores[did] = scores.get(did, 0.0) + q_w * d_w
        ranked = sorted(scores.items(), key=lambda item: (-item[1], item[0]))
        return [did for did, _ in ranked[:limit]]

    def stats(self) -> dict[str, float]:
        """Return average non-zero terms per document and unique vocabulary size."""
        counts = [len(v) for v in self.doc_vectors.values()]
        return {
            "vocab_size": float(len(self.postings)),
            "mean_terms_per_doc": round(float(np.mean(counts)) if counts else 0.0, 2),
        }

    def sparse_pollutes_distractor(
        self,
        query_weights: dict[str, float],
        watch_distractors: Sequence[str],
        min_matched_terms: int = 2,
    ) -> bool:
        """Check whether a watch_distractor's sparse vector falsely activates >= `min_matched_terms`
        non-year query tokens (auditing term-expansion false positives on negative queries).
        """
        stop = {
            "de", "da", "do", "das", "dos", "em", "no", "na", "para", "com", "por",
            "of", "to", "in", "for", "the", "and", "or", "a", "an", "from",
        }
        q_terms = {
            t.lower()
            for t in query_weights
            if len(t) >= 3 and t.lower() not in stop and not re.fullmatch(r"(?:19|20)\d{2}", t)
        }
        if not q_terms:
            return False
        for did in watch_distractors:
            d_vec = self.doc_vectors.get(did, {})
            d_terms = {t.lower() for t in d_vec}
            if len(q_terms & d_terms) >= min_matched_terms:
                return True
        return False


class OnnxSparseDocumentEncoder:
    """ONNX Runtime MLM sparse encoder (inference-free query side)."""

    def __init__(
        self,
        model_path: Path,
        tokenizer_path: Path,
        max_tokens: int = 512,
        max_terms_per_doc: int = 96,
        min_weight: float = 0.05,
    ) -> None:
        import onnxruntime as ort
        from tokenizers import Tokenizer

        self.max_tokens = max_tokens
        self.max_terms_per_doc = max_terms_per_doc
        self.min_weight = min_weight
        self.tokenizer = Tokenizer.from_file(str(tokenizer_path))
        self.tokenizer.enable_truncation(max_length=max_tokens)
        self.tokenizer.enable_padding(pad_id=0, pad_token="[PAD]")
        self.id_to_token = {idx: tok for tok, idx in self.tokenizer.get_vocab().items()}
        self.special_ids = set(self.tokenizer.encode("", add_special_tokens=True).ids)
        self.session = ort.InferenceSession(str(model_path), providers=["CPUExecutionProvider"])
        self.input_names = {inp.name for inp in self.session.get_inputs()}

    def encode_documents(self, texts: Sequence[str], batch_size: int = 16) -> list[dict[str, float]]:
        results: list[dict[str, float]] = []
        for i in range(0, len(texts), batch_size):
            batch = list(texts[i : i + batch_size])
            encs = self.tokenizer.encode_batch(batch)
            ids = np.array([e.ids for e in encs], dtype=np.int64)
            mask = np.array([e.attention_mask for e in encs], dtype=np.int64)
            feeds: dict[str, np.ndarray] = {"input_ids": ids, "attention_mask": mask}
            if "token_type_ids" in self.input_names:
                feeds["token_type_ids"] = np.zeros_like(ids)
            logits = self.session.run(None, feeds)[0]
            pooled = splade_pool_logits(logits, mask)
            for row in pooled:
                nz = np.where(row >= self.min_weight)[0]
                raw: dict[str, float] = {}
                for tid in nz:
                    tid_int = int(tid)
                    if tid_int in self.special_ids:
                        continue
                    tok = self.id_to_token.get(tid_int, "")
                    if not tok or (tok.startswith("[") and tok.endswith("]")):
                        continue
                    raw[tok] = float(row[tid_int])
                results.append(
                    prune_sparse_vector(raw, max_terms=self.max_terms_per_doc, min_weight=self.min_weight)
                )
        return results

    def encode_query(self, text: str) -> dict[str, float]:
        """Inference-free query encoding: tokenizer lookup with unit weights."""
        enc = self.tokenizer.encode(text, add_special_tokens=False)
        out: dict[str, float] = {}
        for tid in enc.ids:
            if tid in self.special_ids:
                continue
            tok = self.id_to_token.get(tid, "")
            if tok:
                out[tok] = 1.0
        return out


class TransformersSparseDocumentEncoder:
    """PyTorch/Transformers Stage A wrapper for `opensearch-neural-sparse-encoding-multilingual-v1`."""

    def __init__(
        self,
        model_id: str = "opensearch-project/opensearch-neural-sparse-encoding-multilingual-v1",
        revision: str = "1e0f096c2b51",
        max_tokens: int = 512,
        max_terms_per_doc: int = 96,
        min_weight: float = 0.05,
    ) -> None:
        import torch
        from transformers import AutoModelForMaskedLM, AutoTokenizer

        self._torch = torch
        self.max_tokens = max_tokens
        self.max_terms_per_doc = max_terms_per_doc
        self.min_weight = min_weight
        self.tokenizer = AutoTokenizer.from_pretrained(model_id, revision=revision)
        self.model = AutoModelForMaskedLM.from_pretrained(model_id, revision=revision)
        self.model.eval()
        self.special_ids = set(self.tokenizer.all_special_ids)
        self.id_to_token = {idx: tok for tok, idx in self.tokenizer.get_vocab().items()}

    def encode_documents(self, texts: Sequence[str], batch_size: int = 16) -> list[dict[str, float]]:
        results: list[dict[str, float]] = []
        with self._torch.no_grad():
            for i in range(0, len(texts), batch_size):
                batch = list(texts[i : i + batch_size])
                enc = self.tokenizer(
                    batch,
                    padding=True,
                    truncation=True,
                    max_length=self.max_tokens,
                    return_tensors="pt",
                )
                logits = self.model(**enc).logits.cpu().numpy()
                mask = enc["attention_mask"].cpu().numpy()
                pooled = splade_pool_logits(logits, mask)
                for row in pooled:
                    nz = np.where(row >= self.min_weight)[0]
                    raw: dict[str, float] = {}
                    for tid in nz:
                        tid_int = int(tid)
                        if tid_int in self.special_ids:
                            continue
                        tok = self.id_to_token.get(tid_int, "")
                        if tok:
                            raw[tok] = float(row[tid_int])
                    results.append(
                        prune_sparse_vector(raw, max_terms=self.max_terms_per_doc, min_weight=self.min_weight)
                    )
        return results

    def encode_query(self, text: str) -> dict[str, float]:
        ids = self.tokenizer.encode(text, add_special_tokens=False)
        out: dict[str, float] = {}
        for tid in ids:
            if tid in self.special_ids:
                continue
            tok = self.id_to_token.get(tid, "")
            if tok:
                out[tok] = 1.0
        return out


# Small deterministic bilingual expansion lexicon strictly for hermetic CI unit tests
# (never used for real benchmark claims).
_MOCK_EXPANSIONS: dict[str, tuple[tuple[str, float], ...]] = {
    "kwh": (("energia", 1.8), ("eletrica", 1.6), ("luz", 1.5), ("electricity", 1.7), ("energy", 1.6), ("bill", 1.4)),
    "hidrometro": (("agua", 1.8), ("water", 1.6), ("bill", 1.3)),
    "pix": (("comprovante", 1.6), ("pagamento", 1.5), ("transferencia", 1.5), ("payment", 1.5), ("bank", 1.4), ("transfer", 1.4)),
    "wire": (("transfer", 1.6), ("bank", 1.5), ("payment", 1.5), ("comprovante", 1.4), ("transferencia", 1.4)),
    "nascimento": (("certidao", 1.8), ("birth", 1.7), ("certificate", 1.6)),
    "casamento": (("certidao", 1.8), ("marriage", 1.7), ("certificate", 1.6)),
    "locadora": (("aluguel", 1.7), ("carro", 1.6), ("car", 1.6), ("rental", 1.6), ("contract", 1.4)),
    "doutorado": (("tese", 1.8), ("phd", 1.7), ("thesis", 1.7)),
    "colesterol": (("exame", 1.6), ("sangue", 1.6), ("blood", 1.6), ("cholesterol", 1.7)),
    "danfe": (("nota", 1.7), ("fiscal", 1.7), ("invoice", 1.5), ("receipt", 1.5)),
    "slr": (("camera", 1.8), ("fotografica", 1.5), ("receipt", 1.4), ("nota", 1.3), ("fiscal", 1.3)),
}


@dataclass
class DeterministicSparseMockEncoder:
    """Hermetic, hardware-free sparse encoder for CI unit tests."""

    max_terms_per_doc: int = 96
    min_weight: float = 0.05

    def encode_documents(self, texts: Sequence[str]) -> list[dict[str, float]]:
        out: list[dict[str, float]] = []
        for text in texts:
            weights: dict[str, float] = {}
            for tok in TOKEN_RE.findall(text.lower()):
                if len(tok) < 2:
                    continue
                weights[tok] = max(weights.get(tok, 0.0), 1.0)
                for exp_term, exp_w in _MOCK_EXPANSIONS.get(tok, ()):
                    weights[exp_term] = max(weights.get(exp_term, 0.0), exp_w)
            out.append(
                prune_sparse_vector(weights, max_terms=self.max_terms_per_doc, min_weight=self.min_weight)
            )
        return out

    def encode_query(self, text: str) -> dict[str, float]:
        return {tok: 1.0 for tok in TOKEN_RE.findall(text.lower()) if len(tok) >= 2}
