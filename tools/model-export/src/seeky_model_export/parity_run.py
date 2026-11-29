"""Parity verification of deployed variants against the fp32 reference (R27).

Every variant is compared on the frozen ``dev`` inputs with the methodology
section 8.4 tolerances for its area; a variant receives a parity group only when
every applicable tolerance passes. NPU execution-provider probes run in an
isolated child process, so a native crash is a recorded result and never loses
the CPU parity evidence (WP-0.6 K3).
"""

from __future__ import annotations

import base64
import hashlib
import json
import subprocess
import sys
from pathlib import Path
from typing import Any

import numpy as np

from .artifacts import failure_reason, sha256_file, write_json
from .candidates import ComponentSpec
from .deadline import Deadline
from .export_run import load_model_spec
from .parity import embedding_parity, ocr_parity, reranker_parity
from .quantize_run import variant_precisions

NPU_PROBE_TIMEOUT_SECONDS = 300.0


class ParityRunError(RuntimeError):
    """A typed parity stage failure."""


def parity_report_path(model_dir: Path) -> Path:
    return Path(model_dir) / "parity.json"


def vectors_path(model_dir: Path, component: str) -> Path:
    return Path(model_dir) / f"parity-{component}.jsonl"


def load_parity_dataset(path: str | Path) -> dict[str, Any]:
    """Load the frozen parity inputs; only the ``dev`` split is accepted."""
    source = Path(path)
    try:
        document = json.loads(source.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ParityRunError("parity dataset cannot be read as JSON") from error
    if not isinstance(document, dict):
        raise ParityRunError("parity dataset must be an object")
    if document.get("schema_version") != 1:
        raise ParityRunError("parity dataset schema_version must be 1")
    if document.get("split") != "dev":
        raise ParityRunError("parity inputs must come from the dev split")
    items = document.get("items")
    if not isinstance(items, list) or not items:
        raise ParityRunError("parity dataset needs a non-empty items list")
    if not all(isinstance(item, dict) for item in items):
        raise ParityRunError("parity dataset items must be objects")
    ids = [item.get("id") for item in items]
    if not all(isinstance(item_id, str) and item_id for item_id in ids):
        raise ParityRunError("parity dataset items need IDs")
    if len(set(ids)) != len(ids):
        raise ParityRunError("parity dataset item IDs must be unique")
    qrels = document.get("qrels", {})
    if not isinstance(qrels, dict):
        raise ParityRunError("parity dataset qrels must be an object")
    document["qrels"] = qrels
    return document


def _array_inputs(value: Any, name: str) -> dict[str, np.ndarray]:
    if not isinstance(value, dict) or not value:
        raise ParityRunError(f"{name} must be a non-empty object")
    arrays = {}
    for key, item in value.items():
        array = np.asarray(item)
        if not np.issubdtype(array.dtype, np.number):
            raise ParityRunError(f"{name}.{key} must be numeric")
        if np.issubdtype(array.dtype, np.floating) and array.dtype != np.float32:
            array = array.astype(np.float32)
        if not np.isfinite(array.astype(np.float64)).all():
            raise ParityRunError(f"{name}.{key} must be finite")
        arrays[key] = array
    return arrays


def _bundle_method(bundle: Any, name: str) -> Any:
    method = getattr(bundle, name, None)
    if not callable(method):
        raise ParityRunError(f"candidate bundle has no {name} method for this role")
    return method


def _item_inputs(bundle: Any, item: dict[str, Any]) -> dict[str, np.ndarray]:
    if item.get("inputs") is not None:
        return _array_inputs(item["inputs"], f"item {item['id']} inputs")
    kind = item.get("kind")
    if kind in ("query", "passage"):
        text = item.get("text")
        if not isinstance(text, str):
            raise ParityRunError(f"item {item['id']} needs text or fixed inputs")
        return _bundle_method(bundle, "tokenize")([text])
    if kind == "pair":
        query = item.get("query")
        passage = item.get("passage")
        if not isinstance(query, str) or not isinstance(passage, str):
            raise ParityRunError(f"item {item['id']} needs a query and a passage")
        return _bundle_method(bundle, "tokenize_pair")([query], [passage])
    if kind in ("image", "ocr_image"):
        encoded = item.get("image_base64")
        if not isinstance(encoded, str):
            raise ParityRunError(f"item {item['id']} needs image bytes or fixed inputs")
        try:
            data = base64.b64decode(encoded, validate=True)
        except ValueError as error:
            raise ParityRunError(f"item {item['id']} image is not base64") from error
        return _bundle_method(bundle, "preprocess_image")(data)
    raise ParityRunError(f"item {item['id']} has an unknown kind {kind!r}")


class _Sessions:
    """Reuse one ONNX Runtime session per variant for the whole parity run."""

    def __init__(self, provider: str) -> None:
        self.provider = provider
        self._sessions: dict[str, Any] = {}

    def run(self, path: Path, inputs: dict[str, np.ndarray]) -> list[np.ndarray]:
        import onnxruntime as ort

        key = str(path.resolve())
        session = self._sessions.get(key)
        if session is None:
            providers = (
                ["OpenVINOExecutionProvider", "CPUExecutionProvider"]
                if self.provider == "openvino"
                else ["CPUExecutionProvider"]
            )
            try:
                session = ort.InferenceSession(key, providers=providers)
            except Exception as error:
                raise ParityRunError(failure_reason(error)) from error
            self._sessions[key] = session
        try:
            return session.run(None, inputs)
        except Exception as error:
            raise ParityRunError(failure_reason(error)) from error


def _embedding_index(component: ComponentSpec) -> int:
    for index, output in enumerate(component.outputs):
        if output.role == "embeddings":
            return index
    return 0


def _vector(outputs: list[np.ndarray], index: int) -> np.ndarray:
    value = np.asarray(outputs[index], dtype=np.float64).reshape(-1)
    norm = float(np.linalg.norm(value))
    if not np.isfinite(value).all() or norm == 0.0:
        raise ParityRunError("a parity output is not a finite vector")
    return value / norm


def _metrics_embedding(
    reference: Path,
    candidate: Path,
    component: ComponentSpec,
    dataset: dict[str, Any],
    bundle: Any,
    sessions: _Sessions,
) -> dict[str, Any]:
    queries = [item for item in dataset["items"] if item.get("kind") == "query"]
    passages = [item for item in dataset["items"] if item.get("kind") == "passage"]
    if not queries or not passages:
        raise ParityRunError("embedding parity needs query and passage items")
    index = _embedding_index(component)
    reference_queries = [_vector(sessions.run(reference, _item_inputs(bundle, item)), index) for item in queries]
    reference_passages = [_vector(sessions.run(reference, _item_inputs(bundle, item)), index) for item in passages]
    candidate_queries = [_vector(sessions.run(candidate, _item_inputs(bundle, item)), index) for item in queries]
    candidate_passages = [_vector(sessions.run(candidate, _item_inputs(bundle, item)), index) for item in passages]
    metrics = embedding_parity(
        np.stack(reference_queries),
        np.stack(reference_passages),
        np.stack(candidate_queries),
        np.stack(candidate_passages),
        [item["id"] for item in queries],
        [item["id"] for item in passages],
        qrels=dataset["qrels"],
    )
    delta = metrics["nDCG@10_delta"]
    metrics["nDCG@10_drop_points"] = None if delta is None else float(100.0 * -delta)
    return metrics


def _metrics_reranker(
    reference: Path,
    candidate: Path,
    dataset: dict[str, Any],
    bundle: Any,
    sessions: _Sessions,
) -> dict[str, Any]:
    pairs = [item for item in dataset["items"] if item.get("kind") == "pair"]
    if not pairs:
        raise ParityRunError("reranker parity needs pair items")
    reference_scores: dict[str, dict[str, float]] = {}
    candidate_scores: dict[str, dict[str, float]] = {}
    for item in pairs:
        inputs = _item_inputs(bundle, item)
        reference_value = float(np.asarray(sessions.run(reference, inputs)[0]).reshape(-1)[0])
        candidate_value = float(np.asarray(sessions.run(candidate, inputs)[0]).reshape(-1)[0])
        reference_scores.setdefault(item["query"], {})[item["passage"]] = reference_value
        candidate_scores.setdefault(item["query"], {})[item["passage"]] = candidate_value
    order = list(reference_scores)
    metrics = reranker_parity(
        [{query: reference_scores[query]} for query in order],
        [{query: candidate_scores[query]} for query in order],
        dataset["qrels"],
        k=10,
    )
    metrics["nDCG@10_drop_points"] = float(100.0 * -metrics["nDCG@10_delta"])
    return metrics


def _metrics_ocr(
    reference: Path,
    candidate: Path,
    dataset: dict[str, Any],
    bundle: Any,
    sessions: _Sessions,
) -> dict[str, Any]:
    items = [item for item in dataset["items"] if item.get("kind") == "ocr_image"]
    if not items:
        raise ParityRunError("OCR parity needs ocr_image items")
    decode = _bundle_method(bundle, "decode")
    expected: list[str] = []
    reference_texts: list[str] = []
    candidate_texts: list[str] = []
    for item in items:
        expected_text = item.get("expected_text")
        if not isinstance(expected_text, str):
            raise ParityRunError(f"item {item['id']} needs expected_text")
        inputs = _item_inputs(bundle, item)
        expected.append(expected_text)
        reference_texts.append(str(decode(sessions.run(reference, inputs))))
        candidate_texts.append(str(decode(sessions.run(candidate, inputs))))
    return ocr_parity(expected, reference_texts, candidate_texts)


def _metrics_image_cosine(
    reference: Path,
    candidate: Path,
    component: ComponentSpec,
    dataset: dict[str, Any],
    bundle: Any,
    sessions: _Sessions,
) -> dict[str, Any]:
    """Per-item cosine for a vision graph that is not a text decoder."""
    items = [item for item in dataset["items"] if item.get("kind") in ("image", "ocr_image")]
    if not items:
        raise ParityRunError("vision parity needs image items")
    index = _embedding_index(component)
    values = []
    for item in items:
        inputs = _item_inputs(bundle, item)
        reference_vector = _vector(sessions.run(reference, inputs), index)
        candidate_vector = _vector(sessions.run(candidate, inputs), index)
        values.append(float(np.dot(reference_vector, candidate_vector)))
    return {
        "item_count": len(items),
        "mean_cosine": float(np.mean(values)),
        "neighbor_recall_at_100": None,
        "nDCG@10_delta": None,
        "nDCG@10_drop_points": None,
    }


def _reasons(metrics: dict[str, Any], thresholds: dict[str, Any], role: str) -> list[str]:
    reasons: list[str] = []
    if role in ("embedding", "sparse"):
        if thresholds.get("min_mean_cosine") is not None and metrics["mean_cosine"] < thresholds["min_mean_cosine"]:
            reasons.append(f"mean_cosine {metrics['mean_cosine']:.6f} < {thresholds['min_mean_cosine']}")
        if (
            thresholds.get("min_neighbor_recall_at_100") is not None
            and metrics["neighbor_recall_at_100"] < thresholds["min_neighbor_recall_at_100"]
        ):
            reasons.append(
                "neighbor_recall_at_100 "
                f"{metrics['neighbor_recall_at_100']:.6f} < {thresholds['min_neighbor_recall_at_100']}"
            )
        if (
            thresholds.get("max_ndcg10_drop_points") is not None
            and metrics.get("nDCG@10_drop_points") is not None
            and metrics["nDCG@10_drop_points"] > thresholds["max_ndcg10_drop_points"]
        ):
            reasons.append(
                f"nDCG@10 drop {metrics['nDCG@10_drop_points']:.4f} points > "
                f"{thresholds['max_ndcg10_drop_points']}"
            )
    elif role in ("rerank", "snippet"):
        if (
            thresholds.get("min_kendall_tau_b") is not None
            and metrics["mean_kendall_tau_b"] < thresholds["min_kendall_tau_b"]
        ):
            reasons.append(
                f"kendall_tau_b {metrics['mean_kendall_tau_b']:.6f} < {thresholds['min_kendall_tau_b']}"
            )
        if (
            thresholds.get("max_ndcg10_drop_points") is not None
            and metrics["nDCG@10_drop_points"] > thresholds["max_ndcg10_drop_points"]
        ):
            reasons.append(
                f"nDCG@10 drop {metrics['nDCG@10_drop_points']:.4f} points > "
                f"{thresholds['max_ndcg10_drop_points']}"
            )
    elif role in ("ocr_detect", "ocr_recognize", "ocr_transcribe"):
        if (
            thresholds.get("max_cer_delta_points") is not None
            and metrics["cer_delta_points"] > thresholds["max_cer_delta_points"]
        ):
            reasons.append(
                f"CER delta {metrics['cer_delta_points']:.4f} points > "
                f"{thresholds['max_cer_delta_points']}"
            )
        if metrics["hallucination_delta_points"] > 0:
            reasons.append(f"hallucination delta {metrics['hallucination_delta_points']:.4f} points > 0")
    else:
        raise ParityRunError(f"no parity rule for role {role}")
    return reasons


def _parity_group(role: str, reference_digest: str, thresholds: dict[str, Any]) -> str:
    payload = json.dumps(
        {"role": role, "reference": reference_digest, "thresholds": thresholds},
        sort_keys=True,
        separators=(",", ":"),
    )
    return "pg-v1-" + hashlib.sha256(payload.encode("utf-8")).hexdigest()[:16]


def _round(value: Any) -> Any:
    if isinstance(value, (float, np.floating)):
        return round(float(value), 6)
    if isinstance(value, np.ndarray):
        return [round(float(item), 6) for item in value.reshape(-1)]
    return value


def _expected_records(
    component: ComponentSpec,
    dataset: dict[str, Any],
    bundle: Any,
    reference: Path,
    sessions: _Sessions,
) -> list[dict[str, Any]]:
    """Reference outputs replayed by ``seeky-infer`` parity-on-load."""
    metric = component.parity.metric
    records: list[dict[str, Any]] = []
    if metric == "cosine":
        index = _embedding_index(component)
        for item in dataset["items"]:
            kind = item.get("kind")
            if component.modality == "image":
                if kind not in ("image", "query", "ocr_image"):
                    continue
                record = {
                    "id": item["id"],
                    "kind": "image",
                    "format": item.get("format", "png"),
                    "expected": _round(_vector(sessions.run(reference, _item_inputs(bundle, item)), index)),
                }
            else:
                if kind not in ("query", "passage"):
                    continue
                record = {
                    "id": item["id"],
                    "kind": kind,
                    "text": item.get("text"),
                    "expected": _round(_vector(sessions.run(reference, _item_inputs(bundle, item)), index)),
                }
            if item.get("image_base64"):
                record["image_base64"] = item["image_base64"]
            elif item.get("inputs"):
                record["inputs"] = item["inputs"]
            records.append(record)
    elif metric in ("kendall_tau_b", "logit_delta"):
        for item in dataset["items"]:
            if item.get("kind") != "pair":
                continue
            value = float(np.asarray(sessions.run(reference, _item_inputs(bundle, item))[0]).reshape(-1)[0])
            records.append(
                {
                    "id": item["id"],
                    "kind": "pair",
                    "query": item.get("query"),
                    "passage": item.get("passage"),
                    "expected_logit": round(value, 6),
                }
            )
    elif metric in ("cer_delta", "exact_text"):
        decode = _bundle_method(bundle, "decode")
        for item in dataset["items"]:
            if item.get("kind") != "ocr_image":
                continue
            text = str(decode(sessions.run(reference, _item_inputs(bundle, item))))
            record = {
                "id": item["id"],
                "kind": "ocr_image",
                "format": item.get("format", "png"),
                "expected_text": text,
            }
            if item.get("image_base64"):
                record["image_base64"] = item["image_base64"]
            else:
                record["inputs"] = item.get("inputs")
            records.append(record)
    else:
        raise ParityRunError(f"no parity vector format for metric {metric}")
    records.sort(key=lambda record: record["id"])
    return records


def run_npu_probe(
    command: list[str] | None,
    *,
    timeout_seconds: float = NPU_PROBE_TIMEOUT_SECONDS,
) -> dict[str, Any]:
    """Run one NPU EP probe in a child process and record a native crash."""
    argv = command or [sys.executable, "-m", "seeky_model_export.parity_child"]
    try:
        completed = subprocess.run(
            argv,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout_seconds,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        return {"status": "unavailable", "exit_code": None, "reason": failure_reason(error)}
    if completed.returncode != 0:
        return {
            "status": "crashed",
            "exit_code": completed.returncode,
            "reason": "NPU probe process ended without a result",
        }
    record = None
    for line in reversed(completed.stdout.splitlines()):
        if line.startswith("{"):
            try:
                record = json.loads(line)
            except json.JSONDecodeError:
                record = None
            break
    if not isinstance(record, dict):
        return {
            "status": "crashed",
            "exit_code": completed.returncode,
            "reason": "NPU probe produced no JSON result",
        }
    record.setdefault("status", "passed")
    record.setdefault("exit_code", completed.returncode)
    return record


def run_parity(
    *,
    model_dir: Path,
    dataset_path: str | Path,
    deadline: Deadline,
    provider: str = "cpu",
    isolate_child: bool = False,
    npu_probe_command: list[str] | None = None,
) -> dict[str, Any]:
    """Compare every deployed variant with the fp32 reference on ``dev`` inputs."""
    spec = load_model_spec(model_dir)
    dataset = load_parity_dataset(dataset_path)
    bundle = spec.load_bundle()
    precisions = variant_precisions(model_dir)
    npu_probe: dict[str, Any] | None = None
    effective_provider = provider
    if provider == "openvino":
        npu_probe = run_npu_probe(npu_probe_command if isolate_child else None)
        if npu_probe.get("status") != "passed":
            # A native crash keeps its evidence and leaves CPU parity intact.
            effective_provider = "cpu"
            npu_probe["fallback"] = "cpu"
    sessions = _Sessions(effective_provider)
    report: dict[str, Any] = {
        "schema_version": 1,
        "candidate_id": spec.id,
        "revision": spec.revision,
        "role": spec.role,
        "dataset": {
            "split": dataset["split"],
            "sha256": sha256_file(dataset_path),
            "item_count": len(dataset["items"]),
        },
        "provider": provider,
        "npu_probe": npu_probe,
        "components": [],
        "status": "running",
    }
    try:
        for component in spec.components:
            deadline.check(f"parity:{component.name}")
            thresholds = component.parity.thresholds.as_manifest()
            reference = model_dir / f"{component.graphs[-1]}.onnx"
            if not reference.is_file():
                raise ParityRunError(
                    f"component {component.name} has no fp32 reference graph in the model directory"
                )
            group = _parity_group(spec.role, sha256_file(reference), thresholds)
            records = _expected_records(component, dataset, bundle, reference, sessions)
            vectors = vectors_path(model_dir, component.name)
            _write_jsonl(vectors, records)
            variants = []
            for graph in component.graphs:
                for precision in precisions.get(graph, []):
                    deadline.check(f"parity:{component.name}:{graph}:{precision}")
                    candidate = (
                        model_dir / f"{graph}.onnx"
                        if precision == "fp32"
                        else model_dir / f"{graph}.{precision}.onnx"
                    )
                    try:
                        if spec.role in ("embedding", "sparse"):
                            metrics = _metrics_embedding(
                                reference, candidate, component, dataset, bundle, sessions
                            )
                        elif spec.role in ("rerank", "snippet"):
                            metrics = _metrics_reranker(reference, candidate, dataset, bundle, sessions)
                        elif component.decode is not None:
                            metrics = _metrics_ocr(reference, candidate, dataset, bundle, sessions)
                        else:
                            metrics = _metrics_image_cosine(
                                reference, candidate, component, dataset, bundle, sessions
                            )
                    except ParityRunError as error:
                        raise ParityRunError(
                            f"{component.name}/{precision}: {failure_reason(error)}"
                        ) from error
                    reasons = _reasons(metrics, thresholds, spec.role)
                    variants.append(
                        {
                            "component": component.name,
                            "graph": graph,
                            "precision": precision,
                            "variant_id": f"{graph}-{precision}",
                            "files": [{"name": candidate.name, "sha256": sha256_file(candidate)}],
                            "provider": effective_provider,
                            "passed": not reasons,
                            "parity_group": group if not reasons else None,
                            "reasons": reasons,
                            "metrics": {key: _round(value) for key, value in metrics.items()},
                        }
                    )
            report["components"].append(
                {
                    "name": component.name,
                    "reference": {"precision": "fp32", "sha256": sha256_file(reference)},
                    "parity_group": group,
                    "vectors": {
                        "path": vectors.name,
                        "sha256": sha256_file(vectors),
                        "item_count": len(records),
                    },
                    "variants": variants,
                }
            )
    except BaseException:
        report["status"] = "failed"
        write_json(parity_report_path(model_dir), report)
        raise
    report["status"] = "ok"
    write_json(parity_report_path(model_dir), report)
    return report


def _write_jsonl(path: Path, records: list[dict[str, Any]]) -> None:
    text = "".join(
        json.dumps(record, sort_keys=True, separators=(",", ":"), ensure_ascii=True) + "\n"
        for record in records
    )
    temporary = path.with_name(path.name + ".tmp")
    try:
        temporary.write_text(text, encoding="utf-8", newline="\n")
        temporary.replace(path)
    except OSError as error:
        temporary.unlink(missing_ok=True)
        raise ParityRunError("parity vectors cannot be written") from error


def load_parity_report(model_dir: Path) -> dict[str, Any]:
    path = parity_report_path(model_dir)
    if not path.is_file():
        raise ParityRunError("parity report is missing; run parity first")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ParityRunError("parity report cannot be read") from error


__all__ = [
    "NPU_PROBE_TIMEOUT_SECONDS",
    "ParityRunError",
    "load_parity_dataset",
    "load_parity_report",
    "parity_report_path",
    "run_npu_probe",
    "run_parity",
    "vectors_path",
]
