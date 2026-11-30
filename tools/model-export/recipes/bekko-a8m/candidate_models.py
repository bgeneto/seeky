"""Deployed-variant bundles for the WP-2.6 Stage B deployment screen.

One generic bundle, one zero-argument factory per finalist. It reproduces the
Stage A reference behaviour (pooling, prompts, truncation) inside a single ONNX
graph: encoder, pooling, and L2 normalisation all live in the graph, so the
product's ``seeky-infer`` text component receives a ready ``sentence_embedding``.

Weights stay outside every Git worktree; set ``SEEKY_STAGE_B_MODELS`` to the
Stage A model root (``<root>/models/<candidate>``). The bundle never touches the
network: ``local_files_only=True`` and the caller runs with ``HF_HUB_OFFLINE=1``.

Pooling and truncation match ``reference_embedder.py`` so the deployed vectors
are comparable with the Stage A cache:

| candidate | pooling | prompts | dimension |
|---|---|---|---|
| `bekko-a8m`, `bekko-a25m` | mean | none | 384 |
| `granite-97m-r2` | CLS | none | 384 |
| `gte-multilingual-base` | CLS | none | 768 |
"""

from __future__ import annotations

import os
from pathlib import Path

import numpy as np

MAX_TOKENS = 512

MODELS: dict[str, dict[str, object]] = {
    "bekko-a8m": {"pooling": "mean", "dimension": 384},
    "bekko-a25m": {"pooling": "mean", "dimension": 384},
    "granite-97m-r2": {"pooling": "cls", "dimension": 384},
    "gte-multilingual-base": {"pooling": "cls", "dimension": 768},
}


def _models_root() -> Path:
    value = os.environ.get("SEEKY_STAGE_B_MODELS")
    if not value:
        raise RuntimeError("SEEKY_STAGE_B_MODELS must point at the external model root")
    root = Path(value).expanduser().resolve()
    if (root / ".git").exists():
        raise RuntimeError("SEEKY_STAGE_B_MODELS must be outside every Git worktree")
    return root


def _threads() -> int:
    return max(1, int(os.environ.get("SEEKY_STAGE_B_THREADS", "8")))


def _tokenizer_directory(key: str) -> Path:
    directory = _models_root() / "models" / key
    if not directory.is_dir():
        raise RuntimeError(f"model directory is missing for {key}")
    return directory


class _EmbeddingGraph:
    """The exported graph: encoder, pooling, and normalisation in one module."""

    def __new__(cls, model, pooling: str):
        import torch

        class EmbeddingGraph(torch.nn.Module):
            def __init__(self) -> None:
                super().__init__()
                self.model = model
                self.pooling = pooling

            def forward(self, input_ids, attention_mask):
                output = self.model(input_ids=input_ids, attention_mask=attention_mask)
                hidden = output.last_hidden_state
                if self.pooling == "cls":
                    pooled = hidden[:, 0]
                else:
                    weights = attention_mask.unsqueeze(-1).to(hidden.dtype)
                    pooled = (hidden * weights).sum(dim=1) / weights.sum(dim=1).clamp(min=1e-6)
                return torch.nn.functional.normalize(pooled.float(), p=2.0, dim=1)

        return EmbeddingGraph()


class Bundle:
    """Export, tokenize, and (unused here) rank for one candidate."""

    def __init__(self, key: str) -> None:
        if key not in MODELS:
            raise RuntimeError(f"unknown Stage B candidate {key}")
        self.key = key
        self.pooling = str(MODELS[key]["pooling"])
        self.dimension = int(MODELS[key]["dimension"])  # type: ignore[arg-type]
        self._tokenizer = None
        self._model = None

    # -- loading -----------------------------------------------------------
    def _load(self) -> None:
        if self._model is not None:
            return
        import torch
        from transformers import AutoModel, AutoTokenizer

        torch.set_num_threads(_threads())
        directory = _tokenizer_directory(self.key)
        self._tokenizer = AutoTokenizer.from_pretrained(str(directory), local_files_only=True)
        self._model = AutoModel.from_pretrained(
            str(directory),
            local_files_only=True,
            dtype=torch.float32,
            attn_implementation="eager",
        )
        self._model.eval()

    # -- export ------------------------------------------------------------
    def export(self, context):  # noqa: ANN001 - the toolchain's bundle contract
        import torch

        from seeky_model_export.candidates import ExportBundle, ExportGraph

        self._load()
        graph = _EmbeddingGraph(self._model, self.pooling)
        example = (
            torch.ones((1, 16), dtype=torch.long),
            torch.ones((1, 16), dtype=torch.long),
        )

        def static_args(batch: int, sequence: int):
            return (
                torch.ones((batch, sequence), dtype=torch.long),
                torch.ones((batch, sequence), dtype=torch.long),
            )

        export_graph = ExportGraph(
            name="text",
            module=graph,
            args=example,
            input_names=("input_ids", "attention_mask"),
            output_names=("sentence_embedding",),
            dynamic_axes={
                "input_ids": {0: "batch", 1: "sequence"},
                "attention_mask": {0: "batch", 1: "sequence"},
            },
            static_args=static_args,
        )
        return ExportBundle(graphs=(export_graph,))

    # -- tokenisation ------------------------------------------------------
    def tokenize(self, texts: list[str]) -> dict[str, np.ndarray]:
        self._load()
        encoded = self._tokenizer(
            list(texts),
            padding=True,
            truncation=True,
            max_length=MAX_TOKENS,
            return_tensors="np",
        )
        return {
            "input_ids": np.asarray(encoded["input_ids"], dtype=np.int64),
            "attention_mask": np.asarray(encoded["attention_mask"], dtype=np.int64),
        }

    # -- screening bundle interface (not used by Stage B) ------------------
    def rank(self, queries: list[dict], documents: list[dict]):  # noqa: ANN001
        raise NotImplementedError("Stage B measures the deployed engine, not this bundle")


def build_bekko_a8m():
    return Bundle("bekko-a8m")


def build_bekko_a25m():
    return Bundle("bekko-a25m")


def build_granite_97m_r2():
    return Bundle("granite-97m-r2")


def build_gte_multilingual_base():
    return Bundle("gte-multilingual-base")


__all__ = [
    "MAX_TOKENS",
    "MODELS",
    "Bundle",
    "build_bekko_a8m",
    "build_bekko_a25m",
    "build_granite_97m_r2",
    "build_gte_multilingual_base",
]
