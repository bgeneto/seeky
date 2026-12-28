"""Turn a vendor-published INT8 ONNX graph into the same graph in FP32.

Published INT8 (QDQ) files are slower in ONNX Runtime than their FP32 form, so
Seeky ships the FP32 form (ADR-0130). Only the quantization steps change: a
dequantized weight is stored as FP32, and a pair of quantization and
dequantization goes away. ``stage_pack`` rebuilds the deployed files with it,
byte for byte (onnx 1.19.1, protobuf 7.36.2, numpy 2.3.5).

    python -m seeky_model_export.dequantize_published --source <int8.onnx> --out <fp32.onnx>
"""

from __future__ import annotations

import argparse
from pathlib import Path
from typing import Any

import numpy as np


class DequantizeError(ValueError):
    """A graph uses quantization in a form that this conversion does not support."""


def remove_quantization(model: Any) -> Any:
    """The ONNX model without its quantization steps, changed in place.

    A dequantized weight becomes a FP32 weight. A quantization and the
    dequantizations that undo it go away, so their readers take its input.
    Any other use of a quantized value is refused.
    """
    from onnx import helper, numpy_helper

    graph = model.graph
    if any(attribute.HasField("g") or attribute.graphs for node in graph.node for attribute in node.attribute):
        raise DequantizeError("a graph inside the graph is not supported")
    weights = {weight.name: weight for weight in graph.initializer}
    outputs = [value.name for value in graph.output]
    quantizations = {node.output[0]: node for node in graph.node if node.op_type == "QuantizeLinear"}
    unread = set(quantizations)

    def stored(name: str) -> np.ndarray:
        if name not in weights:
            raise DequantizeError("a quantization step needs a value that is not a stored weight")
        return numpy_helper.to_array(weights[name])

    def steps(node: Any) -> tuple[np.ndarray, np.ndarray, int]:
        """The scale, the zero point, and the axis of a quantization step."""
        scale = stored(node.input[1])
        zero = stored(node.input[2]) if len(node.input) > 2 and node.input[2] else np.zeros(scale.shape, np.int32)
        axis = next((attribute.i for attribute in node.attribute if attribute.name == "axis"), 1)
        if scale.ndim > 1 or zero.shape != scale.shape:
            raise DequantizeError("a quantization step is neither per tensor nor per axis")
        return scale, zero, axis

    def dequantized(node: Any) -> np.ndarray:
        values = stored(node.input[0])
        scale, zero, axis = steps(node)
        if values.dtype not in (np.int8, np.uint8, np.int32):
            raise DequantizeError("a dequantized weight is not INT8, UINT8, or INT32")
        if scale.ndim:
            if not -values.ndim <= axis < values.ndim or values.shape[axis] != scale.size:
                raise DequantizeError("the scales of a weight do not fit its axis")
            shape = [1] * values.ndim
            shape[axis] = scale.size
            scale, zero = scale.reshape(shape), zero.reshape(shape)
        difference = (values.astype(np.int64) - zero.astype(np.int64)).astype(np.float32)
        return np.asarray(difference * scale.astype(np.float32), dtype=np.float32)

    kept, floats = [], []
    replaced: dict[str, str] = {}
    for node in graph.node:
        read = set(node.input[1:] if node.op_type == "DequantizeLinear" else node.input)
        if read & set(quantizations):
            raise DequantizeError(f"a quantized value is read by {node.op_type}, not by its dequantization")
        if node.op_type == "QuantizeLinear":
            continue
        if node.op_type != "DequantizeLinear":
            kept.append(node)
            continue
        quantization = quantizations.get(node.input[0])
        if quantization is None:
            floats.append(numpy_helper.from_array(dequantized(node), node.output[0]))
            continue
        (scale, zero, axis), (other_scale, other_zero, other_axis) = steps(quantization), steps(node)
        same = np.array_equal(scale, other_scale) and np.array_equal(zero, other_zero)
        if not same or (scale.ndim and axis != other_axis):
            raise DequantizeError("a dequantization does not undo its quantization")
        replaced[node.output[0]] = quantization.input[0]
        unread.discard(node.input[0])
    if unread or set(quantizations) & set(outputs):
        raise DequantizeError("a quantization has no dequantization, or the graph gives its value")

    def resolve(name: str) -> str:
        while name in replaced:
            name = replaced[name]
        return name

    # An output of the graph keeps its name: its producer takes it, or a copy.
    produced = {name for node in kept for name in node.output}
    renamed: dict[str, str] = {}
    copies = []
    for output in outputs:
        if output not in replaced:
            continue
        source = resolve(output)
        if source in produced and source not in outputs and source not in renamed:
            renamed[source] = output
        else:
            source = renamed.get(source, source)
            copies.append(helper.make_node("Identity", [source], [output], name=f"{output}_copy"))
    for node in kept:
        for names in (node.input, node.output):
            resolved = [resolve(name) for name in names]
            names[:] = [renamed.get(name, name) for name in resolved]
    graph.ClearField("node")
    graph.node.extend([*kept, *copies])

    used = {name for node in graph.node for name in node.input} | set(outputs)
    initializers = [weight for weight in (*graph.initializer, *floats) if weight.name in used]
    dropped = set(weights) - {weight.name for weight in initializers}
    graph.ClearField("initializer")
    graph.initializer.extend(initializers)
    inputs = [value for value in graph.input if value.name not in dropped]
    graph.ClearField("input")
    graph.input.extend(inputs)
    alive = {value.name for value in (*inputs, *initializers)}
    alive.update(name for node in graph.node for name in node.output)
    infos = [value for value in graph.value_info if value.name in alive]
    graph.ClearField("value_info")
    graph.value_info.extend(infos)
    return model


def convert(source: Path, destination: Path) -> None:
    """Write the FP32 form of the graph in ``source`` to ``destination``."""
    import onnx  # on use, so that ocr_compare imports without it

    model = remove_quantization(onnx.load(str(source)))
    onnx.checker.check_model(model)
    destination.parent.mkdir(parents=True, exist_ok=True)
    onnx.save(model, str(destination))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    convert(args.source, args.out)


if __name__ == "__main__":
    main()
