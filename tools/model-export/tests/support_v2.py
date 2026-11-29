"""Shared builders for the v2 model-export tests.

Every fixture is synthetic, offline, and created under the test's temporary
directory. No model weights, datasets, or network access are involved.
"""

from __future__ import annotations

import json
from pathlib import Path

EMBEDDER_MODULE = '''
import torch

from seeky_model_export.candidates import ExportBundle, ExportGraph


class TinyEmbedder(torch.nn.Module):
    def __init__(self, vocab=64, dim=8):
        super().__init__()
        self.embed = torch.nn.Embedding(vocab, dim)
        self.projection = torch.nn.Linear(dim, dim)

    def forward(self, input_ids):
        hidden = self.embed(input_ids).mean(dim=1)
        return torch.nn.functional.normalize(self.projection(hidden), dim=-1)


class Bundle:
    def __init__(self):
        self.calls = 0

    def export(self, context):
        self.calls += 1
        model = TinyEmbedder().eval()
        example = (torch.ones((1, 8), dtype=torch.long),)

        def static_args(batch, sequence):
            return (torch.ones((batch, sequence), dtype=torch.long),)

        graph = ExportGraph(
            name="text",
            module=model,
            args=example,
            input_names=("input_ids",),
            output_names=("sentence_embedding",),
            dynamic_axes={"input_ids": {0: "batch", 1: "sequence"}},
            static_args=static_args,
        )
        return ExportBundle(graphs=(graph,))


def build():
    return Bundle()
'''

FAILING_MODULE = '''
import torch


class Broken(torch.nn.Module):
    def forward(self, input_ids):
        raise RuntimeError("Unsupported operator aten::grid_sampler_2d")


class Bundle:
    def export(self, context):
        return _bundle()


def _bundle():
    from seeky_model_export.candidates import ExportBundle, ExportGraph

    graph = ExportGraph(
        name="text",
        module=Broken().eval(),
        args=(torch.ones((1, 4), dtype=torch.long),),
        input_names=("input_ids",),
        output_names=("sentence_embedding",),
    )
    return ExportBundle(graphs=(graph,))


def build():
    return Bundle()
'''

SPLIT_OCR_MODULE = '''
import torch

from seeky_model_export.candidates import ExportBundle, ExportGraph


class Vision(torch.nn.Module):
    def __init__(self, hidden=4):
        super().__init__()
        self.projection = torch.nn.Linear(3, hidden)

    def forward(self, pixel_values):
        # pixel_values: [batch, 3, height, width]
        pooled = pixel_values.mean(dim=(2, 3))
        return self.projection(pooled).unsqueeze(1)


class Decoder(torch.nn.Module):
    def __init__(self, vocab=8, hidden=4):
        super().__init__()
        self.head = torch.nn.Linear(hidden, vocab)

    def forward(self, input_ids, encoder_hidden_states, past_key_values):
        hidden = encoder_hidden_states + input_ids.to(torch.float32).unsqueeze(-1)
        logits = self.head(hidden).unsqueeze(1)
        present = past_key_values + 1.0
        return logits, present


class Bundle:
    def export(self, context):
        vision = ExportGraph(
            name="vision",
            module=Vision().eval(),
            args=(torch.zeros((1, 3, 4, 4), dtype=torch.float32),),
            input_names=("pixel_values",),
            output_names=("encoder_hidden_states",),
            dynamic_axes={"pixel_values": {0: "batch", 2: "height", 3: "width"}},
        )
        decoder = ExportGraph(
            name="decoder",
            module=Decoder().eval(),
            args=(
                torch.ones((1, 1, 4), dtype=torch.long),
                torch.zeros((1, 1, 4), dtype=torch.float32),
                torch.zeros((1, 1, 2, 2), dtype=torch.float32),
            ),
            input_names=("input_ids", "encoder_hidden_states", "past_key_values"),
            output_names=("logits", "present_key_values"),
            dynamic_axes={
                "input_ids": {1: "past_sequence"},
                "past_key_values": {2: "past_sequence"},
                "present_key_values": {2: "present_sequence"},
            },
        )
        return ExportBundle(graphs=(vision, decoder))


def build():
    return Bundle()
'''


def text_component(**overrides):
    component = {
        "name": "text",
        "modality": "text",
        "graphs": ["text"],
        "inputs": [{"name": "input_ids", "dtype": "i64", "role": "input_ids"}],
        "outputs": [{"name": "sentence_embedding", "dtype": "f32", "role": "embeddings"}],
        "pooling": "in_graph",
        "normalize": True,
        "metric": "cosine",
        "dimension": 8,
        "truncatable_to": [4],
        "output_activation": "none",
        "tokenizer": {
            "revision": "tok-v1",
            "files": ["tokenizer.json"],
            "padding_side": "right",
            "pad_id": 0,
            "bos_id": None,
            "eos_id": None,
            "max_tokens": 32,
            "add_special_tokens": True,
            "pair_format": None,
        },
        "prompts": {"query": "query: ", "passage": "passage: ", "instruction": None, "fixed_transcription_prompt": None},
        "image_preprocessing": None,
        "decode": None,
        "parity": {
            "reference_precision": "fp32",
            "metric": "cosine",
            "load_check_tolerance": 0.99,
            "thresholds": {
                "min_mean_cosine": 0.99,
                "min_neighbor_recall_at_100": 0.98,
                "max_ndcg10_drop_points": 0.5,
                "min_kendall_tau_b": None,
                "max_cer_delta_points": None,
                "min_cross_modal_recall_at_10": None,
            },
        },
    }
    component.update(overrides)
    return component


def candidate_document(module: str, *, components=None, **overrides):
    document = {
        "schema_version": 1,
        "id": "tiny/embedder/v1",
        "revision": "2026.11.r1",
        "role": "embedding",
        "modalities": ["text"],
        "space_id": "tiny/2026.11.r1",
        "languages": ["en"],
        "module": module,
        "factory": "build",
        "opset": 17,
        "attention": "eager",
        "static_buckets": [8, 16],
        "components": components or [text_component()],
    }
    document.update(overrides)
    return document


def write_candidate(
    directory: Path,
    module_source: str = EMBEDDER_MODULE,
    *,
    document: dict | None = None,
    module_name: str = "tiny_models.py",
    name: str = "candidate.json",
) -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    (directory / module_name).write_text(module_source, encoding="utf-8")
    spec = document if document is not None else candidate_document(module_name)
    spec = dict(spec)
    spec.setdefault("module", module_name)
    path = directory / name
    path.write_text(json.dumps(spec, indent=2) + "\n", encoding="utf-8")
    return path


def write_tokenizer(directory: Path, name: str = "tokenizer.json") -> Path:
    path = directory / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text('{"version": "1.0", "model": {"type": "wordpiece"}}\n', encoding="utf-8")
    return path


def write_provenance(directory: Path, graphs: tuple[str, ...] = ("text",)) -> None:
    """A minimal successful export provenance for stages that follow export."""
    from seeky_model_export.artifacts import sha256_file, write_json

    write_json(
        directory / "export-provenance.json",
        {
            "schema_version": 1,
            "candidate_id": "tiny/embedder/v1",
            "revision": "2026.11.r1",
            "exporter": {"implementation": "test", "version": "2.0.0"},
            "opset": 17,
            "attention": "eager",
            "seed": 0,
            "static_buckets": [],
            "status": "ok",
            "graphs": [
                {
                    "name": graph,
                    "status": "ok",
                    "files": [
                        {
                            "path": f"{graph}.onnx",
                            "bytes": (directory / f"{graph}.onnx").stat().st_size,
                            "sha256": sha256_file(directory / f"{graph}.onnx"),
                            "shape": "dynamic",
                        }
                    ],
                    "unsupported_operators": [],
                    "error": None,
                }
                for graph in graphs
            ],
            "unsupported_operators": [],
            "failure": None,
        },
    )


def matmul_model_dir(directory: Path, *, input_dim: int = 4) -> Path:
    """A minimal exported model directory holding one MatMul graph."""
    write_candidate(directory)
    write_tiny_onnx(directory, "text.onnx", input_dim=input_dim, output_dim=4)
    write_provenance(directory)
    return directory


def write_matmul_weights(directory: Path, name: str, weights: list[list[float]]) -> Path:
    """A deterministic MatMul graph with exact weights the test controls."""
    import numpy as np
    import onnx
    from onnx import TensorProto, helper

    matrix = np.asarray(weights, dtype=np.float32)
    input_dim, output_dim = matrix.shape
    graph = helper.make_graph(
        [helper.make_node("MatMul", ["input", "weights"], ["output"])],
        "tiny-fixed-matmul",
        [helper.make_tensor_value_info("input", TensorProto.FLOAT, [1, input_dim])],
        [helper.make_tensor_value_info("output", TensorProto.FLOAT, [1, output_dim])],
        [
            helper.make_tensor(
                "weights", TensorProto.FLOAT, [input_dim, output_dim], matrix.ravel()
            )
        ],
    )
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)])
    model.ir_version = 10
    onnx.checker.check_model(model)
    path = directory / name
    path.parent.mkdir(parents=True, exist_ok=True)
    onnx.save(model, path)
    return path


def write_tiny_onnx(
    directory: Path,
    name: str = "text.onnx",
    *,
    input_dim: int = 4,
    output_dim: int = 4,
    seed: int = 0,
    gain: float = 1.0,
) -> Path:
    """A deterministic MatMul graph used as a reference or variant artifact."""
    import numpy as np
    import onnx
    from onnx import TensorProto, helper

    rng = np.random.default_rng(seed)
    weights = (rng.normal(size=(input_dim, output_dim)) * gain).astype(np.float32)
    graph = helper.make_graph(
        [helper.make_node("MatMul", ["input", "weights"], ["output"])],
        "tiny-matmul",
        [helper.make_tensor_value_info("input", TensorProto.FLOAT, [1, input_dim])],
        [helper.make_tensor_value_info("output", TensorProto.FLOAT, [1, output_dim])],
        [helper.make_tensor("weights", TensorProto.FLOAT, [input_dim, output_dim], weights.ravel())],
    )
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)])
    model.ir_version = 10
    onnx.checker.check_model(model)
    path = directory / name
    path.parent.mkdir(parents=True, exist_ok=True)
    onnx.save(model, path)
    return path
