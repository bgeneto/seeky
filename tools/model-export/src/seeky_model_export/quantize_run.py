"""Quantization matrix for deployed variants (SPEC-0005 R26).

Every variant is derived from the fp32 reference, verified by creating an ONNX
Runtime session, and removed again if any step fails. Calibration data must be
``dev``-split; a ``test`` row is refused before a single model byte is written.
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path
from typing import Any

import numpy as np

from .artifacts import failure_reason, sha256_file, write_json
from .candidates import CandidateError
from .deadline import Deadline
from .export_run import load_model_spec, provenance_summary
from .quantize import (
    ArrayCalibrationReader,
    QuantizationError,
    quantize_dynamic_model,
    quantize_static_model,
)

MATRIX = (
    "fp16",
    "int8_dynamic",
    "int8_static_qdq",
    "int8_weight_only",
    "int4_matmul_nbits",
)
CALIBRATION_METHODS = ("entropy", "percentile", "minmax")
DEFAULT_EXCLUDE_OPS = ("LayerNorm", "Softmax")


def parse_matrix(value: str) -> tuple[str, ...]:
    requested = [item.strip() for item in value.split(",") if item.strip()]
    if not requested:
        raise QuantizationError("quantization matrix must not be empty")
    unknown = sorted(set(requested) - set(MATRIX))
    if unknown:
        raise QuantizationError(f"unknown quantization variant: {', '.join(unknown)}")
    # Stable order independent of how the caller listed the matrix.
    return tuple(item for item in MATRIX if item in requested)


def _arrays(value: Any, name: str) -> dict[str, np.ndarray]:
    if not isinstance(value, dict) or not value:
        raise QuantizationError(f"{name} must be a non-empty object")
    arrays = {}
    for key, item in value.items():
        array = np.asarray(item)
        if not np.issubdtype(array.dtype, np.number):
            raise QuantizationError(f"{name}.{key} must be numeric")
        if np.issubdtype(array.dtype, np.floating) and array.dtype != np.float32:
            # ONNX Runtime calibration expects the graph's declared dtype; JSON
            # numbers arrive as float64.
            array = array.astype(np.float32)
        if not np.isfinite(array.astype(np.float64)).all():
            raise QuantizationError(f"{name}.{key} must be finite")
        arrays[key] = array
    return arrays


def load_calibration(path: str | Path) -> dict[str, list[dict[str, np.ndarray]]]:
    """Read ``dev`` calibration rows, grouped by graph name.

    The file is JSONL; each line is ``{"split": "dev", "graph": "text",
    "inputs": {"input_ids": [...]}}``. Any other split is a hard refusal: the
    ``test`` split is used once, in Stage C (methodology section 8.2).
    """
    source = Path(path)
    try:
        lines = source.read_text(encoding="utf-8").splitlines()
    except (OSError, UnicodeError) as error:
        raise QuantizationError("calibration data cannot be read") from error
    grouped: dict[str, list[dict[str, np.ndarray]]] = {}
    for index, line in enumerate(lines, start=1):
        if not line.strip():
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError as error:
            raise QuantizationError(f"calibration row {index} is not JSON") from error
        if not isinstance(row, dict):
            raise QuantizationError(f"calibration row {index} must be an object")
        split = row.get("split")
        if split != "dev":
            raise QuantizationError(
                "calibration data must come from the dev split; refusing "
                f"row {index} declared as {split!r}"
            )
        graph = row.get("graph")
        if not isinstance(graph, str) or not graph:
            raise QuantizationError(f"calibration row {index} needs a graph name")
        grouped.setdefault(graph, []).append(_arrays(row.get("inputs"), f"row {index} inputs"))
    if not grouped:
        raise QuantizationError("calibration data is empty")
    return grouped


def _remove_outputs(path: Path) -> None:
    for candidate in (path, path.with_name(path.name + ".data")):
        try:
            candidate.unlink(missing_ok=True)
        except OSError:
            pass


def _verify_session(path: Path) -> None:
    import onnxruntime as ort

    try:
        ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    except Exception as error:
        raise QuantizationError("quantized variant cannot create an ONNX Runtime session") from error


def _external_data_model(path: Path, location: str) -> None:
    """Force ONNX external data so ``int4`` always ships as model + data."""
    import onnx
    from onnx.external_data_helper import convert_model_to_external_data

    model = onnx.load(path)
    convert_model_to_external_data(
        model, all_tensors_to_one_file=True, location=location, size_threshold=0
    )
    onnx.save_model(model, str(path))


def _excluded_nodes(source: Path, exclude_ops: tuple[str, ...]) -> list[str]:
    if not exclude_ops:
        return []
    import onnx

    model = onnx.load(source)
    return [
        node.name
        for node in model.graph.node
        if node.op_type in exclude_ops and node.name
    ]


def _force_int4(source: Path, destination: Path) -> None:
    from onnxruntime.quantization.matmul_nbits_quantizer import (
        DefaultWeightOnlyQuantConfig,
        MatMulNBitsQuantizer,
    )

    quantizer = MatMulNBitsQuantizer(
        str(source),
        block_size=32,
        is_symmetric=True,
        algo_config=DefaultWeightOnlyQuantConfig(block_size=32, is_symmetric=True, bits=4),
    )
    quantizer.process()
    import onnx
    from onnx.external_data_helper import convert_model_to_external_data

    model = quantizer.model.model
    convert_model_to_external_data(
        model,
        all_tensors_to_one_file=True,
        location=destination.name + ".data",
        size_threshold=0,
    )
    onnx.save_model(model, str(destination))


def quantize_variant(
    source: str | Path,
    destination: str | Path,
    precision: str,
    *,
    graph: str,
    calibration: dict[str, list[dict[str, np.ndarray]]] | None = None,
    method: str = "entropy",
    exclude_ops: tuple[str, ...] = DEFAULT_EXCLUDE_OPS,
) -> Path:
    """Quantize one fp32 graph into one deployment variant."""
    source_path = Path(source)
    target = Path(destination)
    if precision not in MATRIX:
        raise QuantizationError(f"unknown quantization variant {precision}")
    if method not in CALIBRATION_METHODS:
        raise QuantizationError(f"unknown calibration method {method}")
    if not source_path.is_file():
        raise QuantizationError("quantization input graph is missing")
    target.parent.mkdir(parents=True, exist_ok=True)
    _remove_outputs(target)
    try:
        if precision == "fp16":
            import onnx
            from onnxruntime.transformers.float16 import convert_float_to_float16

            model = convert_float_to_float16(onnx.load(source_path), keep_io_types=True)
            onnx.save(model, str(target))
        elif precision == "int8_dynamic":
            quantize_dynamic_model(source_path, target)
        elif precision == "int8_static_qdq":
            rows = (calibration or {}).get(graph)
            if not rows:
                raise QuantizationError(
                    "int8_static_qdq needs dev calibration rows for its graph"
                )
            reader = ArrayCalibrationReader(source_path, rows)
            quantize_static_model(
                source_path,
                target,
                reader,
                method=method,
                nodes_to_exclude=_excluded_nodes(source_path, exclude_ops),
            )
        elif precision == "int8_weight_only":
            from onnxruntime.quantization import QuantType, quantize_dynamic

            # ORT's weight-only form: MatMul weights quantized, no other ops.
            quantize_dynamic(
                source_path,
                target,
                op_types_to_quantize=["MatMul"],
                per_channel=True,
                reduce_range=False,
                weight_type=QuantType.QInt8,
                extra_options={"WeightSymmetric": True},
            )
        else:  # int4_matmul_nbits
            _force_int4(source_path, target)
        _verify_session(target)
        return target
    except QuantizationError:
        _remove_outputs(target)
        raise
    except Exception as error:
        _remove_outputs(target)
        raise QuantizationError(failure_reason(error)) from error


def ingest_published(source: str | Path, destination: str | Path) -> Path:
    """Copy an upstream published variant without touching its graph."""
    source_path = Path(source)
    target = Path(destination)
    if not source_path.is_file():
        raise QuantizationError("published ONNX variant is missing")
    target.parent.mkdir(parents=True, exist_ok=True)
    _remove_outputs(target)
    try:
        shutil.copyfile(source_path, target)
        data = source_path.with_name(source_path.name + ".data")
        if data.is_file():
            shutil.copyfile(data, target.with_name(target.name + ".data"))
        _verify_session(target)
    except Exception as error:
        _remove_outputs(target)
        if isinstance(error, QuantizationError):
            raise
        raise QuantizationError(failure_reason(error)) from error
    return target


def _record(path: Path) -> dict[str, Any]:
    record = {"path": path.name, "bytes": path.stat().st_size, "sha256": sha256_file(path)}
    data = path.with_name(path.name + ".data")
    if data.is_file():
        record["external_data"] = {
            "path": data.name,
            "bytes": data.stat().st_size,
            "sha256": sha256_file(data),
        }
    return record


def run_quantize(
    *,
    model_dir: Path,
    matrix: tuple[str, ...],
    deadline: Deadline,
    calibration_path: str | Path | None = None,
    method: str = "entropy",
    exclude_ops: tuple[str, ...] = DEFAULT_EXCLUDE_OPS,
    published: str | Path | None = None,
) -> dict[str, Any]:
    """Quantize every graph of the exported candidate into every requested variant."""
    spec = load_model_spec(model_dir)
    provenance = provenance_summary(model_dir)
    if provenance.get("status") != "ok":
        raise CandidateError("export did not complete; quantize refuses a partial model")
    calibration = load_calibration(calibration_path) if calibration_path else None
    if "int8_static_qdq" in matrix and calibration is None:
        raise QuantizationError("int8_static_qdq requires --calibration-data from the dev split")
    graphs = [graph for component in spec.components for graph in component.graphs]
    published_for = None
    if published is not None:
        if len(graphs) != 1:
            raise QuantizationError(
                "--ingest-published is supported for a single-graph candidate"
            )
        published_for = graphs[0]

    report: dict[str, Any] = {
        "schema_version": 1,
        "candidate_id": spec.id,
        "revision": spec.revision,
        "matrix": list(matrix),
        "calibration_method": method,
        "exclude_ops": list(exclude_ops),
        "published_mixed": published is not None,
        "variants": [],
        "failures": [],
        "status": "running",
    }
    for graph in graphs:
        for precision in matrix:
            deadline.check(f"quantize:{graph}:{precision}")
            destination = model_dir / f"{graph}.{precision}.onnx"
            source = model_dir / f"{graph}.onnx"
            try:
                if precision == "published_mixed":
                    if published is None or published_for != graph:
                        raise QuantizationError(
                            "published_mixed needs --ingest-published for this graph"
                        )
                    ingest_published(published, destination)
                else:
                    quantize_variant(
                        source,
                        destination,
                        precision,
                        graph=graph,
                        calibration=calibration,
                        method=method,
                        exclude_ops=exclude_ops,
                    )
            except QuantizationError as error:
                record = {
                    "graph": graph,
                    "precision": precision,
                    "status": "failed",
                    "reason": failure_reason(error),
                }
                report["failures"].append(record)
                report["status"] = "failed"
                write_json(model_dir / "quantize-report.json", report)
                raise
            report["variants"].append(
                {
                    "graph": graph,
                    "precision": precision,
                    "status": "ok",
                    "files": [_record(destination)],
                }
            )
    report["status"] = "ok"
    write_json(model_dir / "quantize-report.json", report)
    return report


def variant_precisions(model_dir: Path) -> dict[str, list[str]]:
    """Map each graph to the precisions present in the model directory."""
    spec = load_model_spec(model_dir)
    result: dict[str, list[str]] = {}
    for component in spec.components:
        for graph in component.graphs:
            found = []
            # ``published_mixed`` is an ingested upstream graph: it reaches
            # parity like any other variant, otherwise the emitted manifest can
            # never select it (SPEC-0005 R27).
            for precision in ("fp32",) + MATRIX + ("published_mixed",):
                if precision == "fp32":
                    if (model_dir / f"{graph}.onnx").is_file():
                        found.append("fp32")
                    continue
                if (model_dir / f"{graph}.{precision}.onnx").is_file():
                    found.append(precision)
            result[graph] = found
    return result


__all__ = [
    "CALIBRATION_METHODS",
    "DEFAULT_EXCLUDE_OPS",
    "MATRIX",
    "QuantizationError",
    "ingest_published",
    "load_calibration",
    "parse_matrix",
    "quantize_variant",
    "run_quantize",
    "variant_precisions",
]
