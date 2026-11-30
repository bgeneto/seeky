# SPEC-0005 R28: deterministic, schema-valid, self-contained model.json emission.
import copy
import json

import pytest

import support_v2
from seeky_model_export.artifacts import sha256_file
from seeky_model_export.deadline import Deadline
from seeky_model_export.manifest_run import (
    DEFAULT_LOAD_CHECK_RECORDS,
    ManifestError,
    emit_manifest,
    validate_manifest,
)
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


def _parity(tmp_path, model, records=4):
    basis = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    queries = (records + 1) // 2
    passages = records // 2
    items = []
    qrels = {}
    for index in range(queries):
        items.append(
            {"id": f"q{index}", "kind": "query", "inputs": {"input": [basis[index % 4]]}}
        )
        if index < passages:
            qrels[f"q{index}"] = {f"p{index}": 3}
    for index in range(passages):
        items.append(
            {
                "id": f"p{index}",
                "kind": "passage",
                "inputs": {"input": [basis[(index + 1) % 4]]},
            }
        )
    dataset = tmp_path / "dev-parity.json"
    dataset.write_text(
        json.dumps({"schema_version": 1, "split": "dev", "items": items, "qrels": qrels})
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
        load_check_records=4,
    )
    emit_manifest(
        model_dir=model,
        parity_path=model,
        license_dir=license_dir,
        out_dir=second,
        deadline=Deadline(120),
        load_check_records=4,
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
        load_check_records=4,
    )
    tampered = copy.deepcopy(manifest)
    tampered["components"][0]["parity"]["vectors_file"]["sha256"] = "0" * 64
    with pytest.raises(ManifestError):
        validate_manifest(tampered, out)
    tampered = copy.deepcopy(manifest)
    tampered["components"][0]["io"]["truncatable_to"] = [16, 4]
    with pytest.raises(ManifestError):
        validate_manifest(tampered, out)


def _rows(path):
    return [line for line in path.read_text(encoding="utf-8").splitlines() if line]


def _by_kind(rows):
    grouped = {}
    for line in rows:
        record = json.loads(line)
        grouped.setdefault(record["kind"], []).append(line)
    return grouped


# SPEC-0005 R28: the deployed manifest carries a fixed load-check subset of the
# parity fixture, split across every workload kind, and the full report stays
# untouched as bake-off evidence.
def test_emit_manifest_ships_load_check_subset_and_keeps_full_report(tmp_path):
    model = _model(tmp_path)
    report = _parity(tmp_path, model, records=24)
    assert report["status"] == "ok"
    full_report = (model / "parity.json").read_bytes()
    full_vectors = (model / "parity-text.jsonl").read_bytes()
    source = _rows(model / "parity-text.jsonl")
    assert len(source) == 24
    license_dir = _license(tmp_path / "license")

    out = tmp_path / "out-subset"
    manifest = emit_manifest(
        model_dir=model,
        parity_path=model,
        license_dir=license_dir,
        out_dir=out,
        deadline=Deadline(120),
        load_check_records=5,
    )

    emitted = _rows(out / "parity_text.jsonl")
    assert len(emitted) == 5
    # Odd N: the first kind (passage, first in the fixture's stored order) takes
    # the extra record; each kind contributes its own prefix in stored order.
    source_kinds = _by_kind(source)
    selected_kinds = _by_kind(emitted)
    assert set(selected_kinds) == {"passage", "query"}
    assert len(selected_kinds["passage"]) == 3
    assert len(selected_kinds["query"]) == 2
    assert selected_kinds["passage"] == source_kinds["passage"][:3]
    assert selected_kinds["query"] == source_kinds["query"][:2]
    assert emitted == [line for line in source if line in set(emitted)]
    artifact = manifest["components"][0]["parity"]["vectors_file"]
    assert artifact["path"] == "parity_text.jsonl"
    assert artifact["bytes"] == (out / "parity_text.jsonl").stat().st_size
    assert artifact["sha256"] == sha256_file(out / "parity_text.jsonl")
    assert artifact["bytes"] < len(full_vectors)
    validate_manifest(manifest, out)

    # The full report and the full fixture are evidence and never rewritten.
    assert (model / "parity.json").read_bytes() == full_report
    assert (model / "parity-text.jsonl").read_bytes() == full_vectors
    assert json.loads((model / "parity.json").read_text())["components"][0]["vectors"][
        "item_count"
    ] == 24


# SPEC-0005 R28: a default-sized check covers both workloads, so the deployed
# check never verifies only one prompt path.
def test_emit_manifest_load_check_covers_every_workload_kind(tmp_path):
    model = _model(tmp_path)
    _parity(tmp_path, model, records=24)
    license_dir = _license(tmp_path / "license")
    out = tmp_path / "out-kinds"
    emit_manifest(
        model_dir=model,
        parity_path=model,
        license_dir=license_dir,
        out_dir=out,
        deadline=Deadline(120),
    )

    emitted = _rows(out / "parity_text.jsonl")
    assert len(emitted) == DEFAULT_LOAD_CHECK_RECORDS
    grouped = _by_kind(emitted)
    assert set(grouped) == {"passage", "query"}
    assert len(grouped["passage"]) == DEFAULT_LOAD_CHECK_RECORDS // 2
    assert len(grouped["query"]) == DEFAULT_LOAD_CHECK_RECORDS // 2


# SPEC-0005 R28: a kind that runs short donates its surplus to the other kinds
# instead of shrinking the check below N.
def test_emit_manifest_load_check_fills_leftover_from_other_kinds(tmp_path):
    model = _model(tmp_path)
    _parity(tmp_path, model, records=4)
    records = [{"id": f"p{i}", "kind": "passage"} for i in range(3)]
    records += [{"id": f"q{i}", "kind": "query"} for i in range(9)]
    (model / "parity-text.jsonl").write_text(
        "".join(
            json.dumps(
                {**record, "text": "x", "expected": [1.0, 0.0, 0.0, 0.0]},
                sort_keys=True,
                separators=(",", ":"),
            )
            + "\n"
            for record in records
        ),
        encoding="utf-8",
    )
    license_dir = _license(tmp_path / "license")
    out = tmp_path / "out-leftover"
    emit_manifest(
        model_dir=model,
        parity_path=model,
        license_dir=license_dir,
        out_dir=out,
        deadline=Deadline(120),
        load_check_records=8,
    )

    grouped = _by_kind(_rows(out / "parity_text.jsonl"))
    assert len(grouped["passage"]) == 3
    assert len(grouped["query"]) == 5
    assert sum(len(lines) for lines in grouped.values()) == 8


# SPEC-0005 R28: the per-kind split is a pure function of the fixture, so an
# emission is byte-identical on repeat (no clock or randomness).
def test_emit_manifest_load_check_selection_is_deterministic(tmp_path):
    model = _model(tmp_path)
    _parity(tmp_path, model, records=24)
    license_dir = _license(tmp_path / "license")

    outputs = []
    for name in ("out-first", "out-second"):
        out = tmp_path / name
        emit_manifest(
            model_dir=model,
            parity_path=model,
            license_dir=license_dir,
            out_dir=out,
            deadline=Deadline(120),
            load_check_records=7,
        )
        outputs.append(out)

    first, second = outputs
    assert (first / "parity_text.jsonl").read_bytes() == (second / "parity_text.jsonl").read_bytes()
    assert (first / "model.json").read_bytes() == (second / "model.json").read_bytes()
    rows = _rows(first / "parity_text.jsonl")
    assert len(rows) == 7
    assert set(_by_kind(rows)) == {"passage", "query"}


# SPEC-0005 R28: a count the fixture cannot satisfy is refused, not clamped.
@pytest.mark.parametrize("count", [0, -1, 25])
def test_emit_manifest_refuses_out_of_range_load_check_count(tmp_path, count):
    model = _model(tmp_path)
    _parity(tmp_path, model, records=24)
    license_dir = _license(tmp_path / "license")
    out = tmp_path / "out-range"
    with pytest.raises(ManifestError, match="load check"):
        emit_manifest(
            model_dir=model,
            parity_path=model,
            license_dir=license_dir,
            out_dir=out,
            deadline=Deadline(120),
            load_check_records=count,
        )
    assert not out.exists()


# SPEC-0005 R28: a check too small to cover every kind is refused, never
# deployed with one workload silently unchecked.
def test_emit_manifest_refuses_load_check_below_kind_count(tmp_path):
    model = _model(tmp_path)
    _parity(tmp_path, model, records=24)
    license_dir = _license(tmp_path / "license")
    out = tmp_path / "out-kinds"
    with pytest.raises(ManifestError, match="cannot cover"):
        emit_manifest(
            model_dir=model,
            parity_path=model,
            license_dir=license_dir,
            out_dir=out,
            deadline=Deadline(120),
            load_check_records=1,
        )
    assert not out.exists()


# SPEC-0005 R28: a malformed or empty fixture fails closed with a typed error.
def test_emit_manifest_refuses_unusable_parity_fixture(tmp_path):
    model = _model(tmp_path)
    _parity(tmp_path, model, records=4)
    license_dir = _license(tmp_path / "license")
    vectors = model / "parity-text.jsonl"

    for content in ("", "\n\n", "not json\n", "[1, 2]\n", '{"id": "x"}\n'):
        vectors.write_text(content, encoding="utf-8")
        with pytest.raises(ManifestError):
            emit_manifest(
                model_dir=model,
                parity_path=model,
                license_dir=license_dir,
                out_dir=tmp_path / "out-bad",
                deadline=Deadline(120),
                load_check_records=1,
            )
        assert not (tmp_path / "out-bad").exists()


def test_default_load_check_records_is_sixteen():
    assert DEFAULT_LOAD_CHECK_RECORDS == 16
