"""ONNX export for every model role (SPEC-0005 R25).

The candidate module builds tiny or real PyTorch graphs; this module owns the
export contract so every role records the same provenance: exporter versions,
opset, attention mode, static buckets, hashes, and unsupported operators on
failure. Seeds are fixed, and no stage touches the network.
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path
from typing import Any

from .artifacts import ArtifactError, failure_reason, sha256_file, write_json
from .candidates import (
    CandidateError,
    CandidateSpec,
    ExportBundle,
    ExportContext,
    ExportGraph,
)
from .deadline import Deadline, GateTimeout

EXPORTER_VERSION = "2.0.0"
OPSET_DEFAULT = 17


class ExportError(RuntimeError):
    """A typed export failure."""


def export_provenance_path(model_dir: Path) -> Path:
    return model_dir / "export-provenance.json"


def _versions() -> dict[str, str]:
    import onnx
    import onnxruntime
    import torch

    return {
        "package": "seeky-model-export",
        "version": EXPORTER_VERSION,
        "implementation": "torch.onnx.export",
        "torch": torch.__version__,
        "onnx": onnx.__version__,
        "onnxruntime": onnxruntime.__version__,
    }


def _fix_seed(seed: int) -> None:
    import numpy as np
    import torch

    torch.manual_seed(seed)
    np.random.seed(seed)


def _record_file(path: Path) -> dict[str, Any]:
    return {
        "path": path.name,
        "bytes": path.stat().st_size,
        "sha256": sha256_file(path),
    }


def _unsupported_from_error(error: BaseException) -> list[str]:
    """Operator names an exporter named while refusing to convert a graph."""
    message = str(error)
    found: list[str] = []
    for token in message.replace("(", " ").replace(")", " ").replace(",", " ").split():
        cleaned = token.strip("'\"`[]:")
        if cleaned.startswith("aten::") or cleaned.startswith("onnx::"):
            found.append(cleaned)
    return sorted(set(found))


def _verify_session(path: Path) -> None:
    import onnxruntime as ort

    try:
        ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    except Exception as error:
        raise ExportError("exported graph cannot create an ONNX Runtime session") from error


def _export_one(graph: ExportGraph, destination: Path, *, opset: int) -> Path:
    import torch

    destination.parent.mkdir(parents=True, exist_ok=True)
    try:
        # The TorchScript exporter is deterministic and keeps the traced graph
        # free of the dynamo runtime; the product only needs the ONNX graph.
        torch.onnx.export(
            graph.module,
            tuple(graph.args),
            str(destination),
            input_names=list(graph.input_names),
            output_names=list(graph.output_names),
            dynamic_axes=graph.dynamic_axes,
            opset_version=opset,
            do_constant_folding=True,
            dynamo=False,
        )
    except Exception as error:
        destination.unlink(missing_ok=True)
        raise ExportError(failure_reason(error)) from error
    _verify_session(destination)
    return destination


def _remove_graph_files(model_dir: Path, graph: str) -> None:
    for path in model_dir.glob(f"{graph}*.onnx*"):
        path.unlink(missing_ok=True)


def export_candidate(
    *,
    workspace: Path,
    spec_path: Path,
    model_dir: Path,
    deadline: Deadline,
    static_buckets: tuple[int, ...] | None = None,
    attention: str | None = None,
) -> dict[str, Any]:
    """Export every graph of one candidate into ``model_dir``.

    Writes ``candidate.json``, the copied candidate module, the ONNX graphs, and
    ``export-provenance.json``. On a timeout or a failure the partial graph files
    of this run are removed and the failure is recorded atomically.
    """
    spec = CandidateSpec.load(spec_path)
    buckets = spec.static_buckets if static_buckets is None else tuple(static_buckets)
    mode = spec.attention if attention is None else attention
    context = ExportContext(attention=mode, static_buckets=buckets, opset=spec.opset)
    model_dir.mkdir(parents=True, exist_ok=True)

    provenance: dict[str, Any] = {
        "schema_version": 1,
        "candidate_id": spec.id,
        "revision": spec.revision,
        "candidate_digest": spec.digest(),
        "exporter": _versions(),
        "opset": spec.opset,
        "attention": mode,
        "seed": context.seed,
        "static_buckets": list(buckets),
        "status": "running",
        "graphs": [],
        "unsupported_operators": [],
        "failure": None,
    }
    started: list[str] = []
    try:
        deadline.check("export:load-bundle")
        bundle = spec.load_bundle()
        exporter = getattr(bundle, "export", None)
        if not callable(exporter):
            raise CandidateError("candidate bundle has no export method")
        exported = exporter(context)
        if not isinstance(exported, ExportBundle):
            raise CandidateError("candidate export must return an ExportBundle")
        declared = {graph for component in spec.components for graph in component.graphs}
        produced = {graph.name for graph in exported.graphs}
        if produced != declared:
            raise CandidateError(
                "candidate exported graphs do not match the declared component graphs"
            )
        _fix_seed(context.seed)
        for name in sorted(declared):
            graph = exported.by_name(name)
            deadline.check(f"export:{name}")
            files: list[dict[str, Any]] = []
            unsupported: list[str] = []
            try:
                destination = model_dir / f"{name}.onnx"
                started.append(name)
                _export_one(graph, destination, opset=spec.opset)
                files.append({"path": destination.name, **_record_file(destination), "shape": "dynamic"})
                for sequence in buckets:
                    deadline.check(f"export:{name}:b1s{sequence}")
                    if graph.static_args is None:
                        raise ExportError(
                            "a static bucket was requested but the graph supplies no static inputs"
                        )
                    bucket_path = model_dir / f"{name}.b1s{sequence}.onnx"
                    _export_one(
                        ExportGraph(
                            name=name,
                            module=graph.module,
                            args=tuple(graph.static_args(1, sequence)),
                            input_names=graph.input_names,
                            output_names=graph.output_names,
                            dynamic_axes=None,
                        ),
                        bucket_path,
                        opset=spec.opset,
                    )
                    files.append(
                        {
                            "path": bucket_path.name,
                            **_record_file(bucket_path),
                            "shape": {"batch": 1, "sequence": sequence},
                        }
                    )
            except Exception as error:
                if isinstance(error, GateTimeout):
                    raise
                unsupported = _unsupported_from_error(error)
                provenance["unsupported_operators"] = sorted(
                    set(provenance["unsupported_operators"]) | set(unsupported)
                )
                provenance["graphs"].append(
                    {
                        "name": name,
                        "status": "failed",
                        "files": [],
                        "unsupported_operators": unsupported,
                        "error": failure_reason(error),
                    }
                )
                provenance["status"] = "failed"
                provenance["failure"] = {"stage": f"export:{name}", "reason": failure_reason(error)}
                raise ExportError(failure_reason(error)) from error
            provenance["graphs"].append(
                {
                    "name": name,
                    "status": "ok",
                    "files": files,
                    "unsupported_operators": [],
                    "error": None,
                }
            )
        _install_spec(spec, model_dir)
        provenance["status"] = "ok"
        write_json(export_provenance_path(model_dir), provenance)
        return provenance
    except BaseException as error:
        for name in started:
            _remove_graph_files(model_dir, name)
        if isinstance(error, GateTimeout):
            provenance["status"] = "timed_out"
        elif provenance["status"] == "running":
            provenance["status"] = "failed"
            provenance["failure"] = {"stage": "export", "reason": "export stopped"}
        raise
    finally:
        if provenance["status"] != "ok":
            # A timeout never leaves an export that looks complete.
            try:
                write_json(export_provenance_path(model_dir), provenance)
            except ArtifactError:
                pass


def _install_spec(spec: CandidateSpec, model_dir: Path) -> None:
    """Copy the candidate document and module so later stages need no source tree."""
    module_name = spec.module.name
    target = model_dir / module_name
    if spec.module.resolve() != target.resolve():
        shutil.copyfile(spec.module, target)
    for component in spec.components:
        if component.tokenizer is None:
            continue
        for name in component.tokenizer.files:
            source = spec.source_path.parent / name
            if source.is_file() and source.resolve() != (model_dir / name).resolve():
                destination = model_dir / name
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(source, destination)
    raw = dict(spec.raw)
    raw["module"] = module_name
    write_json(model_dir / "candidate.json", raw)


def load_model_spec(model_dir: Path) -> CandidateSpec:
    """Load the candidate document installed by ``export``."""
    installed = Path(model_dir) / "candidate.json"
    if not installed.is_file():
        raise CandidateError("model directory has no candidate.json; run export first")
    return CandidateSpec.load(installed)


def variant_files(model_dir: Path, precision: str) -> dict[str, list[Path]]:
    """Static-bucket and dynamic graph files of one precision.

    Returns ``{"dynamic": [<graph>.onnx], "static": [<graph>.b1s<n>.onnx]}``.
    """
    dynamic: list[Path] = []
    static: list[Path] = []
    for graph in sorted(model_dir.glob("*.onnx")):
        stem = graph.name[: -len(".onnx")]
        parts = stem.split(".", 1)
        if len(parts) == 1:
            if precision == "fp32":
                dynamic.append(graph)
            continue
        name, suffix = parts
        if suffix == precision:
            dynamic.append(graph)
        elif suffix.startswith(f"{precision}.") and ".b1s" in suffix:
            static.append(graph)
    return {"dynamic": dynamic, "static": static}


def provenance_summary(model_dir: Path) -> dict[str, Any]:
    path = export_provenance_path(model_dir)
    if not path.is_file():
        raise ExportError("export provenance is missing")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ExportError("export provenance cannot be read") from error
