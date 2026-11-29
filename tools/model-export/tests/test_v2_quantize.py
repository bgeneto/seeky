# SPEC-0005 R26: quantization matrix, external data, dev-only calibration.
import json

import pytest

import support_v2
from seeky_model_export.deadline import Deadline
from seeky_model_export.export_run import provenance_summary
from seeky_model_export.quantize import QuantizationError
from seeky_model_export.quantize_run import MATRIX, load_calibration, run_quantize, variant_precisions


def _calibration(tmp_path, split="dev", name="input"):
    path = tmp_path / "calibration.jsonl"
    rows = [{"split": split, "graph": "text", "inputs": {name: [[0.5, -0.5, 1.0, 0.0]]}}]
    rows.append({"split": split, "graph": "text", "inputs": {name: [[-1.0, 0.25, 0.75, 2.0]]}})
    path.write_text("\n".join(json.dumps(row) for row in rows) + "\n", encoding="utf-8")
    return path


def test_quantize_matrix_and_external_data(tmp_path):
    model_dir = support_v2.matmul_model_dir(tmp_path / "model")
    published = support_v2.write_tiny_onnx(tmp_path, "upstream.onnx", seed=3)
    matrix = MATRIX + ("published_mixed",)

    report = run_quantize(
        model_dir=model_dir,
        matrix=matrix,
        deadline=Deadline(180),
        calibration_path=_calibration(tmp_path),
        method="entropy",
        exclude_ops=("Softmax",),
        published=published,
    )

    assert report["status"] == "ok"
    assert {row["precision"] for row in report["variants"]} == set(matrix)
    import onnxruntime as ort

    for precision in matrix:
        path = model_dir / f"text.{precision}.onnx"
        assert path.is_file(), precision
        ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    assert (model_dir / "text.int4_matmul_nbits.onnx.data").is_file()
    operations = {
        node.op_type
        for node in __import__("onnx").load(model_dir / "text.int4_matmul_nbits.onnx").graph.node
    }
    assert "MatMulNBits" in operations
    dynamic = {
        node.op_type
        for node in __import__("onnx").load(model_dir / "text.int8_dynamic.onnx").graph.node
    }
    assert "MatMulInteger" in dynamic
    static = {
        node.op_type
        for node in __import__("onnx").load(model_dir / "text.int8_static_qdq.onnx").graph.node
    }
    assert {"QuantizeLinear", "DequantizeLinear"} <= static

    written = json.loads((model_dir / "quantize-report.json").read_text())
    assert written["status"] == "ok"
    for row in written["variants"]:
        for item in row["files"]:
            assert len(item["sha256"]) == 64
            assert item["bytes"] == (model_dir / item["path"]).stat().st_size
    # Provenance is untouched by quantization and stays readable.
    assert provenance_summary(model_dir)["status"] == "ok"


def test_quantize_rejects_test_split_calibration(tmp_path):
    model_dir = support_v2.matmul_model_dir(tmp_path / "model")
    calibration = _calibration(tmp_path, split="test")

    with pytest.raises(QuantizationError) as failure:
        load_calibration(calibration)
    assert "dev split" in str(failure.value)
    assert not list(model_dir.glob("text.int8_static_qdq.onnx*"))


def test_failed_quantization_cleans_up_partial_files(tmp_path):
    model_dir = support_v2.matmul_model_dir(tmp_path / "model")
    calibration = _calibration(tmp_path, name="not_an_input")

    with pytest.raises(QuantizationError):
        run_quantize(
            model_dir=model_dir,
            matrix=("int8_static_qdq",),
            deadline=Deadline(120),
            calibration_path=calibration,
        )

    assert not list(model_dir.glob("text.int8_static_qdq.onnx*"))
    report = json.loads((model_dir / "quantize-report.json").read_text())
    assert report["status"] == "failed"
    assert report["variants"] == []
    assert report["failures"][0]["precision"] == "int8_static_qdq"
    assert str(tmp_path) not in json.dumps(report)


def test_variant_precisions_includes_published_mixed(tmp_path):
    # SPEC-0005 R27: an ingested upstream graph is a deployment variant, so
    # ``parity`` must compare it; otherwise the emitted manifest can never carry
    # a parity group for it and the engine can never select it.
    model_dir = support_v2.matmul_model_dir(tmp_path / "model")
    support_v2.write_tiny_onnx(model_dir, "text.published_mixed.onnx", seed=5)

    assert variant_precisions(model_dir) == {"text": ["fp32", "published_mixed"]}
