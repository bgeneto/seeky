"""Candidate bundle for hs-rerank-1 (WP-4.8 reranker screening).

The recipe deploys the upstream published ONNX graph; this module exists so
the toolchain's ``export`` stage can build the **fp32 reference** the parity
check measures against, and so ``parity`` can tokenize ``(query, passage)``
pairs. Weights stay outside every Git worktree: set
``SEEKY_RERANK_MODEL_DIR`` to the pinned local model directory (``config.json``,
``tokenizer.json``, ``model.safetensors``) and run offline
(``HF_HUB_OFFLINE=1`` + ``local_files_only=True``).

Deployment shape (README has the exact commands):

* reference: the exported fp32 sequence-classification graph, ``logits``
  ``[batch, 1]``;
* deployed: the published ``onnx/model.onnx`` at the pinned revision, whose
  vocabulary table is already stored in int8, plus an optional int8 dynamic
  quantization of its transformer blocks.

No sampling, no prompts, and no generation: a cross-encoder returns one logit
per pair (P6, ADR-0021).
"""

from __future__ import annotations

import os
from pathlib import Path

import numpy as np

MODEL_KEY = "hs-rerank-1"
MODULE = "candidate_models.py"
MAX_TOKENS = 8192
PUBLISHED_ONNX = "onnx/model.onnx"


def _model_directory() -> Path:
    """The pinned local model directory, never inside a Git worktree."""
    value = os.environ.get("SEEKY_RERANK_MODEL_DIR")
    if not value:
        raise RuntimeError("SEEKY_RERANK_MODEL_DIR must point at the pinned hs-rerank-1 files")
    directory = Path(value).expanduser().resolve()
    if (directory / ".git").exists() or any(parent.name == ".git" for parent in directory.parents):
        raise RuntimeError("SEEKY_RERANK_MODEL_DIR must be outside every Git worktree")
    if not (directory / "tokenizer.json").is_file():
        raise RuntimeError("SEEKY_RERANK_MODEL_DIR has no tokenizer.json")
    return directory


def _threads() -> int:
    return max(1, int(os.environ.get("SEEKY_RERANK_THREADS", "8")))


class _CrossEncoderGraph:
    """The exported reference graph: one logit per ``(query, passage)`` pair."""

    def __new__(cls, model):
        import torch

        class CrossEncoderGraph(torch.nn.Module):
            def __init__(self) -> None:
                super().__init__()
                self.model = model

            def forward(self, input_ids, attention_mask):
                output = self.model(input_ids=input_ids, attention_mask=attention_mask)
                return output.logits.float()

        return CrossEncoderGraph()


class Bundle:
    """Export, tokenize, and (unused here) rank for hs-rerank-1."""

    def __init__(self) -> None:
        self._tokenizer = None
        self._model = None

    # -- loading -----------------------------------------------------------
    def _load(self) -> None:
        if self._model is not None:
            return
        import torch
        from transformers import AutoModelForSequenceClassification, AutoTokenizer

        torch.set_num_threads(_threads())
        directory = _model_directory()
        self._tokenizer = AutoTokenizer.from_pretrained(
            str(directory), local_files_only=True
        )
        self._model = AutoModelForSequenceClassification.from_pretrained(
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
        graph = _CrossEncoderGraph(self._model)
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
            name="cross_encoder",
            module=graph,
            args=example,
            input_names=("input_ids", "attention_mask"),
            output_names=("logits",),
            dynamic_axes={
                "input_ids": {0: "batch", 1: "sequence"},
                "attention_mask": {0: "batch", 1: "sequence"},
            },
            static_args=static_args,
        )
        return ExportBundle(graphs=(export_graph,))

    # -- tokenisation ------------------------------------------------------
    def _encode(self, queries: list[str], passages: list[str]) -> dict[str, np.ndarray]:
        self._load()
        encoded = self._tokenizer(
            list(queries),
            list(passages),
            padding=True,
            truncation=True,
            max_length=MAX_TOKENS,
            return_tensors="np",
        )
        return {
            "input_ids": np.asarray(encoded["input_ids"], dtype=np.int64),
            "attention_mask": np.asarray(encoded["attention_mask"], dtype=np.int64),
        }

    def tokenize(self, pairs: list[tuple[str, str]]) -> dict[str, np.ndarray]:
        """Encode ``(query, passage)`` pairs; the toolchain's single-encode hook."""
        queries = [query for query, _ in pairs]
        passages = [passage for _, passage in pairs]
        return self._encode(queries, passages)

    def tokenize_pair(self, queries: list[str], passages: list[str]) -> dict[str, np.ndarray]:
        """Encode aligned query/passage lists for the parity stage."""
        return self._encode(queries, passages)

    # -- screening bundle interface (not used: the gate runs seeky-bench) --
    def rank(self, queries: list[dict], documents: list[dict]):  # noqa: ANN001
        raise NotImplementedError("WP-4.8 measures the deployed engine, not this bundle")


def build_hs_rerank_1() -> Bundle:
    """The one zero-argument factory named by ``candidate.json``."""
    return Bundle()


__all__ = ["MODEL_KEY", "MODULE", "MAX_TOKENS", "PUBLISHED_ONNX", "Bundle", "build_hs_rerank_1"]
