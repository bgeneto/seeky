"""Wrap a vendor-published ONNX graph with the pooling the manifest declares.

Published sentence-transformers ONNX exports stop at ``last_hidden_state``; the
product's text component expects one ``sentence_embedding`` per input, with the
pooling the Stage A reference used. This appends mean or CLS pooling plus L2
normalisation, so the deployed graph is comparable with the Stage B fp32
reference and the manifest's ``pooling: in_graph`` stays true.

The wrapper changes no weight and no arithmetic of the encoder. It is the
Stage B evidence script
``docs/benchmarks/results/2026-11-28-embedding-bakeoff/stage-b/wrap_published.py``
moved into the package unchanged, so ``stage_pack`` rebuilds the deployed graph
byte for byte (onnx 1.19.1, protobuf 7.36.2, numpy 2.3.5).

    python -m seeky_model_export.wrap_published --source <vendor.onnx>         --pooling mean --out <model-dir>/text.published_mixed.onnx
"""

from __future__ import annotations

import argparse
from pathlib import Path

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper

EPSILON = 1e-12


def _axes(name: str, values: list[int]) -> onnx.TensorProto:
    return numpy_helper.from_array(np.asarray(values, dtype=np.int64), name=name)


def _mean_pooling(hidden: str, mask: str) -> tuple[list, list]:
    nodes = [
        helper.make_node("Cast", [mask], ["mask_f"], to=TensorProto.FLOAT, name="pool_mask_cast"),
        helper.make_node("Unsqueeze", ["mask_f", "mask_axes"], ["mask_3d"], name="pool_mask_unsqueeze"),
        helper.make_node("Mul", [hidden, "mask_3d"], ["masked_hidden"], name="pool_mask_mul"),
        helper.make_node("ReduceSum", ["masked_hidden", "seq_axes"], ["hidden_sum"], keepdims=1, name="pool_sum"),
        helper.make_node("ReduceSum", ["mask_3d", "seq_axes"], ["mask_sum"], keepdims=1, name="pool_count"),
        helper.make_node("Div", ["hidden_sum", "mask_sum"], ["pooled_3d"], name="pool_div"),
        helper.make_node("Squeeze", ["pooled_3d", "seq_axes"], ["pooled"], name="pool_squeeze"),
    ]
    initializers = [
        _axes("mask_axes", [2]),
        _axes("seq_axes", [1]),
    ]
    return nodes, initializers


def _cls_pooling(hidden: str, mask: str) -> tuple[list, list]:
    nodes = [
        helper.make_node(
            "Slice", [hidden, "cls_starts", "cls_ends", "cls_axes"], ["cls_slice"], name="pool_cls_slice"
        ),
        helper.make_node("Squeeze", ["cls_slice", "cls_axes"], ["pooled"], name="pool_cls_squeeze"),
    ]
    initializers = [
        numpy_helper.from_array(np.asarray([0], dtype=np.int64), "cls_starts"),
        numpy_helper.from_array(np.asarray([1], dtype=np.int64), "cls_ends"),
        numpy_helper.from_array(np.asarray([1], dtype=np.int64), "cls_axes"),
    ]
    return nodes, initializers


def normalisation(pooled: str) -> tuple[list, list]:
    nodes = [
        helper.make_node("Mul", [pooled, pooled], ["squared"], name="norm_square"),
        helper.make_node("ReduceSum", ["squared", "last_axis"], ["squared_sum"], keepdims=1, name="norm_sum"),
        helper.make_node("Sqrt", ["squared_sum"], ["norm"], name="norm_sqrt"),
        helper.make_node("Max", ["norm", "epsilon"], ["norm_safe"], name="norm_epsilon"),
        helper.make_node("Div", [pooled, "norm_safe"], ["sentence_embedding"], name="norm_div"),
    ]
    initializers = [
        _axes("last_axis", [1]),
        numpy_helper.from_array(np.asarray(EPSILON, dtype=np.float32), "epsilon"),
    ]
    return nodes, initializers


def wrap(source: Path, destination: Path, pooling: str) -> dict[str, object]:
    model = onnx.load(str(source))
    graph = model.graph
    if len(graph.output) != 1:
        raise SystemExit(f"{source.name}: expected one output, found {len(graph.output)}")
    hidden = graph.output[0].name
    mask = next((value.name for value in graph.input if "mask" in value.name), None)
    if mask is None:
        raise SystemExit(f"{source.name}: no attention_mask input to pool with")

    pool_nodes, pool_init = _mean_pooling(hidden, mask) if pooling == "mean" else _cls_pooling(hidden, mask)
    norm_nodes, norm_init = normalisation("pooled")

    # The former graph output becomes an internal tensor of the same name.
    hidden_info = graph.output[0]
    del graph.output[:]
    graph.output.extend(
        [helper.make_tensor_value_info("sentence_embedding", TensorProto.FLOAT, ["batch", "hidden"])]
    )
    graph.value_info.append(hidden_info)
    graph.node.extend(pool_nodes + norm_nodes)
    graph.initializer.extend(pool_init + norm_init)

    onnx.checker.check_model(model)
    destination.parent.mkdir(parents=True, exist_ok=True)
    onnx.save(model, str(destination))
    return {
        "source_bytes": source.stat().st_size,
        "output_bytes": destination.stat().st_size,
        "pooling": pooling,
        "encoder_output": hidden,
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", required=True)
    parser.add_argument("--pooling", choices=["mean", "cls"], required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    info = wrap(Path(args.source), Path(args.out), args.pooling)
    print(info)


if __name__ == "__main__":
    main()
