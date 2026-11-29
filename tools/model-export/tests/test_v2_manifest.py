# SPEC-0005 R28: deterministic, schema-valid, self-contained model.json emission.
import copy
import json

import pytest

import support_v2
from seeky_model_export.deadline import Deadline
from seeky_model_export.manifest_run import ManifestError, emit_manifest, validate_manifest
from seeky_model_export.parity_run import run_parity

WEIGHTS = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]


def _license(directory, spdx="Apache-2.0"):
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "LICENSE.txt").write_text("Apache License 2.0\n", encoding="utf-8")
    (directory / "NOTICE.txt").write_text("example notice\n", encoding="utf-8")
    (directory / "license.json").write_text(
        json.dumps(
            {
                "spdx": spdx,
                "status": "allowed",
                "license_file": "LICENSE.txt",
                "notice_file": "NOTICE.txt",
                "upstream_url": "https://example.invalid/model",
                "use_policy_note": None,
            }
        ),
        encoding="utf-8",
    )
    return directory


def _model(tmp_path, quantized=True):
    model = tmp_path / "model"
    document = support_v2.candidate_document("tiny_models.py")
    support_v2.write_candidate(model, document=document)
    support_v2.write_tiny_onnx(model, "text.onnx", seed=0)
    support_v2.write_tiny_onnx(model, "text.int8_dynamic.onnx", seed=0)
    support_v2.write_tokenizer(model)
    support_v2.write_provenance(model)
    return model


def _parity(tmp_path, model):
    items = [
        {"id": "q0", "kind": "query", "inputs": {"input": [[1.0, 0.0, 0.0, 0.0]]}},
        {"id": "q1", "kind": "query", "inputs": {"input": [[0.0, 1.0, 0.0, 0.0]]}},
        {"id": "p0", "kind": "passage", "inputs": {"input": [[1.0, 0.0, 0.0, 0.0]]}},
        {"id": "p1", "kind": "passage", "inputs": {"input": [[0.0, 1.0, 0.0, 0.0]]}},
    ]
    dataset = tmp_path / "dev-parity.json"
    dataset.write_text(
        json.dumps(
            {
                "schema_version": 1,
                "split": "dev",
                "items": items,
                "qrels": {"q0": {"p0": 3}, "q1": {"p1": 3}},
            }
        )
    )
    return run_parity(model_dir=model, dataset_path=dataset, deadline=Deadline(120))


def test_emit_manifest_deterministic_and_schema_valid(tmp_path):
    model = _model(tmp_path)
    report = _parity(tmp_path, model)
    assert report["status"] == "ok"
    license_dir = _license(tmp_path / "license")

    first = tmp_path / "out-a"
    second = tmp_path / "out-b"
    manifest = emit_manifest(
        model_dir=model,
        parity_path=model,
        license_dir=license_dir,
        out_dir=first,
        deadline=Deadline(120),
    )
    emit_manifest(
        model_dir=model,
        parity_path=model,
        license_dir=license_dir,
        out_dir=second,
        deadline=Deadline(120),
    )

    assert (first / "model.json").read_bytes() == (second / "model.json").read_bytes()
    assert (first / "parity_text.jsonl").read_bytes() == (second / "parity_text.jsonl").read_bytes()
    for name in (
        "model.json",
        "parity_text.jsonl",
        "tokenizer.json",
        "LICENSE.txt",
        "NOTICE.txt",
        "export-provenance.json",
        "text_fp32.onnx",
        "text_int8_dynamic.onnx",
    ):
        assert (first / name).is_file(), name

    written = json.loads((first / "model.json").read_text())
    assert written == manifest
    assert written["schema_version"] == 1
    assert written["role"] == "embedding"
    assert written["space_id"] == "tiny/2026.11.r1"
    assert written["default_channel"] == "text"
    component = written["components"][0]
    assert component["name"] == "text"
    assert component["io"]["dimension"] == 8
    assert component["tokenizer"]["files"][0]["path"] == "tokenizer.json"
    variants = {variant["variant_id"]: variant for variant in component["variants"]}
    assert variants["text-fp32"]["parity_group"]
    assert variants["text-int8_dynamic"]["parity_group"]
    assert len(variants["text-fp32"]["files"][0]["sha256"]) == 64
    assert component["parity"]["vectors_file"]["path"] == "parity_text.jsonl"

    validate_manifest(written, first)
    text = (first / "model.json").read_text()
    assert str(tmp_path) not in text
    assert "T:/" not in text and "C:\\\\" not in text


def test_emit_manifest_rejects_forbidden_license_and_tampered_artifact(tmp_path):
    model = _model(tmp_path)
    _parity(tmp_path, model)
    license_dir = _license(tmp_path / "license", spdx="GPL-3.0")
    with pytest.raises(ManifestError):
        emit_manifest(
            model_dir=model,
            parity_path=model,
            license_dir=license_dir,
            out_dir=tmp_path / "out-forbidden",
            deadline=Deadline(120),
        )

    license_dir = _license(tmp_path / "license-ok")
    out = tmp_path / "out-ok"
    manifest = emit_manifest(
        model_dir=model,
        parity_path=model,
        license_dir=license_dir,
        out_dir=out,
        deadline=Deadline(120),
    )
    tampered = copy.deepcopy(manifest)
    tampered["components"][0]["parity"]["vectors_file"]["sha256"] = "0" * 64
    with pytest.raises(ManifestError):
        validate_manifest(tampered, out)
    tampered = copy.deepcopy(manifest)
    tampered["components"][0]["io"]["truncatable_to"] = [16, 4]
    with pytest.raises(ManifestError):
        validate_manifest(tampered, out)
