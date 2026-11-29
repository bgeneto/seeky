"""Reference-runtime embedder bundles for the WP-2.6 Stage A quality screen.

One generic implementation, one zero-argument factory per candidate. Each
bundle runs the candidate **as published** (PyTorch/Transformers, fp32) on the
dev screening set and returns ranked document IDs; it implements no retrieval
metric — ``seeky-bench bakeoff --stage screen`` computes every metric with
``seeky-eval``.

Provenance and behaviour per candidate come from the published
sentence-transformers configuration: pooling mode, query/passage prompts, and
normalisation. Documents are truncated to 512 tokens for every candidate so all
models see the same input; the models' longer native context is not exercised
at Stage A (a Stage B chunking question, [methodology 8.4]).

Model weights live outside every Git worktree; set ``SEEKY_STAGE_A_MODELS`` to
that root. The bundle never touches the network: ``local_files_only=True`` and
the caller runs with ``HF_HUB_OFFLINE=1``.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any

import numpy as np

MAX_TOKENS = 512
TOP_K = 100


def _models_root() -> Path:
    value = os.environ.get("SEEKY_STAGE_A_MODELS")
    if not value:
        raise RuntimeError("SEEKY_STAGE_A_MODELS must point at the external model root")
    root = Path(value).expanduser().resolve()
    if (root / ".git").exists():
        raise RuntimeError("SEEKY_STAGE_A_MODELS must be outside every Git worktree")
    return root


def _threads() -> int:
    return max(1, int(os.environ.get("SEEKY_STAGE_A_THREADS", "8")))


class ReferenceEmbedder:
    """A published embedding model behind a ``rank(queries, documents)`` bundle."""

    def __init__(self, key: str, *, pooling: str, query_prefix: str = "", passage_prefix: str = "",
                 trust_remote_code: bool = False, dimension: int) -> None:
        self.key = key
        self.pooling = pooling
        self.query_prefix = query_prefix
        self.passage_prefix = passage_prefix
        self.trust_remote_code = trust_remote_code
        self.dimension = dimension
        self._tokenizer = None
        self._model = None
        self._torch = None

    # -- loading -----------------------------------------------------------
    def _load(self) -> None:
        if self._model is not None:
            return
        import torch
        from transformers import AutoModel, AutoTokenizer

        torch.set_num_threads(_threads())
        directory = _models_root() / "models" / self.key
        if not directory.is_dir():
            raise RuntimeError(f"model directory is missing for {self.key}")
        self._torch = torch
        self._tokenizer = AutoTokenizer.from_pretrained(
            str(directory), local_files_only=True, trust_remote_code=self.trust_remote_code
        )
        self._model = AutoModel.from_pretrained(
            str(directory),
            local_files_only=True,
            trust_remote_code=self.trust_remote_code,
            dtype=torch.float32,
        )
        self._model.eval()

    # -- encoding ----------------------------------------------------------
    def _pool(self, hidden, mask):
        if self.pooling == "cls":
            return hidden[:, 0]
        if self.pooling == "last":
            index = mask.sum(dim=1).clamp(min=1) - 1
            return hidden[self._torch.arange(hidden.shape[0]), index]
        weights = mask.unsqueeze(-1).to(hidden.dtype)
        return (hidden * weights).sum(dim=1) / weights.sum(dim=1).clamp(min=1e-6)

    def _encode(self, texts: list[str], prefix: str, batch_size: int | None = None) -> np.ndarray:
        self._load()
        torch = self._torch
        batch_size = batch_size or int(os.environ.get("SEEKY_STAGE_A_BATCH", "32"))
        vectors: list[np.ndarray] = []
        for start in range(0, len(texts), batch_size):
            batch = [prefix + text for text in texts[start:start + batch_size]]
            inputs = self._tokenizer(
                batch, padding=True, truncation=True, max_length=MAX_TOKENS, return_tensors="pt"
            )
            with torch.inference_mode():
                output = self._model(**inputs)
            pooled = self._pool(output.last_hidden_state, inputs["attention_mask"])
            pooled = torch.nn.functional.normalize(pooled.float(), p=2.0, dim=1)
            vectors.append(pooled.cpu().numpy().astype(np.float32, copy=False))
        return np.concatenate(vectors, axis=0)

    # -- screening bundle interface ---------------------------------------
    def rank(self, queries: list[dict[str, Any]], documents: list[dict[str, Any]]) -> dict[str, list[tuple[str, float]]]:
        query_matrix = self._encode([row["text"] for row in queries], self.query_prefix)
        document_matrix = self._encode([row["text"] for row in documents], self.passage_prefix)
        doc_ids = [row["id"] for row in documents]
        take = min(TOP_K, document_matrix.shape[0])
        result: dict[str, list[tuple[str, float]]] = {}
        for row, query in zip(query_matrix, queries, strict=True):
            scores = document_matrix @ row
            if take < scores.shape[0]:
                candidate = np.argpartition(-scores, take - 1)[:take]
            else:
                candidate = np.arange(scores.shape[0])
            ordered = sorted(candidate.tolist(), key=lambda index: (-float(scores[index]), doc_ids[index]))
            result[query["id"]] = [(doc_ids[index], float(scores[index])) for index in ordered[:take]]
        return result


class StaticEmbedder:
    """Model2Vec-style static embedder: mean of pre-computed token vectors."""

    def __init__(self, key: str, dimension: int) -> None:
        self.key = key
        self.dimension = dimension
        self._tokenizer = None
        self._matrix = None
        self._ids = None

    def _load(self) -> None:
        if self._matrix is not None:
            return
        from safetensors.numpy import load_file
        from transformers import AutoTokenizer

        directory = _models_root() / "models" / self.key
        self._tokenizer = AutoTokenizer.from_pretrained(str(directory), local_files_only=True)
        weights = load_file(str(directory / "model.safetensors"))
        matrix = weights.get("embeddings")
        if matrix is None:
            raise RuntimeError("static model has no 'embeddings' tensor")
        self._matrix = np.asarray(matrix, dtype=np.float32)

    def _encode(self, texts: list[str]) -> np.ndarray:
        self._load()
        vectors = np.zeros((len(texts), self._matrix.shape[1]), dtype=np.float32)
        for index, text in enumerate(texts):
            ids = self._tokenizer(text, add_special_tokens=False, truncation=True, max_length=MAX_TOKENS)["input_ids"]
            ids = [token for token in ids if 0 <= token < self._matrix.shape[0]]
            if ids:
                vectors[index] = self._matrix[ids].mean(axis=0)
        norms = np.linalg.norm(vectors, axis=1, keepdims=True)
        return vectors / np.clip(norms, 1e-12, None)

    def rank(self, queries: list[dict[str, Any]], documents: list[dict[str, Any]]) -> dict[str, list[tuple[str, float]]]:
        query_matrix = self._encode([row["text"] for row in queries])
        document_matrix = self._encode([row["text"] for row in documents])
        doc_ids = [row["id"] for row in documents]
        take = min(TOP_K, document_matrix.shape[0])
        result: dict[str, list[tuple[str, float]]] = {}
        for row, query in zip(query_matrix, queries, strict=True):
            scores = document_matrix @ row
            candidate = np.argpartition(-scores, take - 1)[:take] if take < scores.shape[0] else np.arange(scores.shape[0])
            ordered = sorted(candidate.tolist(), key=lambda index: (-float(scores[index]), doc_ids[index]))
            result[query["id"]] = [(doc_ids[index], float(scores[index])) for index in ordered[:take]]
        return result


# --- zero-argument factories (referenced from candidates-*.json) ----------

def build_e5_small():
    return ReferenceEmbedder("e5-small", pooling="mean", query_prefix="query: ",
                             passage_prefix="passage: ", dimension=384)


def build_e5_base():
    return ReferenceEmbedder("e5-base", pooling="mean", query_prefix="query: ",
                             passage_prefix="passage: ", dimension=768)


def build_granite_97m_r2():
    return ReferenceEmbedder("granite-97m-r2", pooling="cls", dimension=384)


def build_granite_278m():
    return ReferenceEmbedder("granite-278m", pooling="cls", dimension=768)


def build_granite_311m_r2():
    return ReferenceEmbedder("granite-311m-r2", pooling="cls", dimension=768)


def build_bekko_a25m():
    return ReferenceEmbedder("bekko-a25m", pooling="mean", dimension=384)


def build_bekko_a8m():
    return ReferenceEmbedder("bekko-a8m", pooling="mean", dimension=384)


def build_arctic_m_v2():
    # Loaded with transformers' native `gte` implementation: the in-repo
    # trust_remote_code module asserts on xformers, which is not part of the
    # pinned CPU environment (recorded in the report as a deviation).
    return ReferenceEmbedder("arctic-m-v2", pooling="cls", query_prefix="query: ",
                             trust_remote_code=False, dimension=768)


def build_gte_multilingual_base():
    return ReferenceEmbedder("gte-multilingual-base", pooling="cls", dimension=768)


def build_potion_128m():
    return StaticEmbedder("potion-128m", dimension=256)


def build_bge_m3():
    return ReferenceEmbedder("bge-m3", pooling="cls", dimension=1024)


def build_qwen3_embedding_0_6b():
    return ReferenceEmbedder(
        "qwen3-embedding-0.6b",
        pooling="last",
        query_prefix="Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery:",
        dimension=1024,
    )


__all__ = [
    "MAX_TOKENS", "TOP_K", "ReferenceEmbedder", "StaticEmbedder",
    "build_arctic_m_v2", "build_bekko_a8m", "build_bekko_a25m", "build_bge_m3",
    "build_e5_base", "build_e5_small", "build_granite_278m", "build_granite_311m_r2",
    "build_granite_97m_r2", "build_gte_multilingual_base", "build_potion_128m",
    "build_qwen3_embedding_0_6b",
]
