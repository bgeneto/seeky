# SPEC-0005 R24: external workspace, offline stages, bounded timeout semantics.
import json
import socket
from pathlib import Path

import pytest

import support_v2
from seeky_model_export import cli
from seeky_model_export.offline import OfflineViolation, offline


def test_workspace_inside_git_is_rejected(tmp_path):
    inside = tmp_path / "repo"
    (inside / ".git").mkdir(parents=True)
    spec = support_v2.write_candidate(tmp_path / "spec")
    code = cli.main(["--workspace", str(inside), "export", "--spec", str(spec)])
    assert code == 2
    assert not list(inside.glob("models"))


def test_offline_guard_blocks_a_network_call():
    with pytest.raises(OfflineViolation):
        with offline("quantize"):
            socket.create_connection(("example.invalid", 80))


def _calibration(tmp_path):
    path = tmp_path / "calibration.jsonl"
    path.write_text(
        json.dumps({"split": "dev", "graph": "text", "inputs": {"input": [[1.0, 0.0, 0.0, 0.0]]}})
        + "\n",
        encoding="utf-8",
    )
    return path


def _parity_dataset(tmp_path):
    path = tmp_path / "parity.json"
    path.write_text(
        json.dumps(
            {
                "schema_version": 1,
                "split": "dev",
                "items": [
                    {"id": "q0", "kind": "query", "inputs": {"input": [[1.0, 0.0, 0.0, 0.0]]}},
                    {"id": "p0", "kind": "passage", "inputs": {"input": [[1.0, 0.0, 0.0, 0.0]]}},
                ],
                "qrels": {"q0": {"p0": 3}},
            }
        ),
        encoding="utf-8",
    )
    return path


def test_offline_stages_make_no_network_calls(tmp_path, monkeypatch):
    workspace = tmp_path / "ws"
    model = support_v2.matmul_model_dir(workspace / "model")
    support_v2.write_tokenizer(model)
    license_dir = tmp_path / "license"
    license_dir.mkdir()
    (license_dir / "LICENSE.txt").write_text("Apache-2.0\n", encoding="utf-8")
    (license_dir / "NOTICE.txt").write_text("notice\n", encoding="utf-8")
    (license_dir / "license.json").write_text(
        json.dumps(
            {
                "spdx": "Apache-2.0",
                "status": "allowed",
                "license_file": "LICENSE.txt",
                "notice_file": "NOTICE.txt",
            }
        ),
        encoding="utf-8",
    )
    calls = []

    def forbidden(*_args, **_kwargs):
        calls.append(1)
        raise AssertionError("a network client was used")

    monkeypatch.setattr(socket, "create_connection", forbidden)

    assert (
        cli.main(
            [
                "--workspace",
                str(workspace),
                "quantize",
                "--model-dir",
                str(model),
                "--matrix",
                "fp16,int8_dynamic",
            ]
        )
        == 0
    )
    assert (
        cli.main(
            [
                "--workspace",
                str(workspace),
                "parity",
                "--model-dir",
                str(model),
                "--dataset",
                str(_parity_dataset(tmp_path)),
            ]
        )
        == 0
    )
    assert (
        cli.main(
            [
                "--workspace",
                str(workspace),
                "emit-manifest",
                "--model-dir",
                str(model),
                "--parity-report",
                str(model / "parity.json"),
                "--license-dir",
                str(license_dir),
                "--out",
                str(workspace / "manifest"),
                "--load-check-records",
                "2",
            ]
        )
        == 0
    )
    assert (workspace / "manifest" / "model.json").is_file()
    parity_rows = [
        line
        for line in (workspace / "manifest" / "parity_text.jsonl")
        .read_text(encoding="utf-8")
        .splitlines()
        if line
    ]
    assert len(parity_rows) == 2
    assert {json.loads(line)["kind"] for line in parity_rows} == {"passage", "query"}
    assert calls == []
    # Static-QDQ without dev calibration is refused before any model byte moves.
    assert (
        cli.main(
            [
                "--workspace",
                str(workspace),
                "quantize",
                "--model-dir",
                str(model),
                "--matrix",
                "int8_static_qdq",
            ]
        )
        == 1
    )


def test_timeout_writes_atomic_artifact_and_exits_124(tmp_path):
    workspace = tmp_path / "ws"
    spec = support_v2.write_candidate(tmp_path / "spec")
    code = cli.main(
        [
            "--workspace",
            str(workspace),
            "export",
            "--spec",
            str(spec),
            "--timeout-seconds",
            "0.0001",
        ]
    )
    assert code == cli.TIMEOUT_EXIT_CODE == 124
    artifact = workspace / "results" / "export-timeout.json"
    assert artifact.is_file()
    value = json.loads(artifact.read_text())
    assert value["status"] == "timed_out"
    assert value["gate"] == "export"
    assert value["stage"].startswith("export")


def test_export_defaults_under_the_external_workspace(tmp_path):
    workspace = tmp_path / "ws"
    spec = support_v2.write_candidate(tmp_path / "spec")
    code = cli.main(["--workspace", str(workspace), "export", "--spec", str(spec)])
    assert code == 0
    model_dir = Path(workspace) / "models" / "tiny-embedder-v1"
    assert (model_dir / "text.onnx").is_file()
