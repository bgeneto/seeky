# SPEC-0005 R27: parity groups only when every tolerance passes; isolated NPU probe.
import copy
import json
import sys

import support_v2
from seeky_model_export.deadline import Deadline
from seeky_model_export.parity_run import run_parity

DECODER_MODULE = '''
class Bundle:
    def decode(self, outputs):
        index = int(max(range(len(outputs[0][0])), key=lambda i: outputs[0][0][i]))
        return {0: "a", 1: "b"}.get(index, "")


def build():
    return Bundle()
'''


def _component(metric, thresholds, **overrides):
    component = support_v2.text_component()
    component["parity"] = copy.deepcopy(component["parity"])
    component["parity"]["metric"] = metric
    component["parity"]["thresholds"] = thresholds
    component.update(overrides)
    return component


def _spec(tmp_path, *, role, component, module_source=support_v2.EMBEDDER_MODULE, module_name="tiny_models.py"):
    document = support_v2.candidate_document(module_name, role=role)
    document["components"] = [component]
    document["space_id"] = "tiny/2026.11.r1"
    return support_v2.write_candidate(
        tmp_path, module_source, document=document, module_name=module_name
    )


def _embedding_dataset(tmp_path):
    items = [
        {"id": "q0", "kind": "query", "inputs": {"input": [[1.0, 0.0, 0.0, 0.0]]}},
        {"id": "q1", "kind": "query", "inputs": {"input": [[0.0, 1.0, 0.0, 0.0]]}},
        {"id": "p0", "kind": "passage", "inputs": {"input": [[1.0, 0.0, 0.0, 0.0]]}},
        {"id": "p1", "kind": "passage", "inputs": {"input": [[0.0, 1.0, 0.0, 0.0]]}},
    ]
    path = tmp_path / "dev-parity.json"
    path.write_text(
        json.dumps(
            {
                "schema_version": 1,
                "split": "dev",
                "items": items,
                "qrels": {"q0": {"p0": 3}, "q1": {"p1": 3}},
            }
        )
    )
    return path


def test_embedder_parity_requires_cosine_recall_and_ndcg(tmp_path):
    model_dir = tmp_path / "model"
    spec = _spec(
        model_dir,
        role="embedding",
        component=_component(
            "cosine",
            {
                "min_mean_cosine": 0.99,
                "min_neighbor_recall_at_100": 0.98,
                "max_ndcg10_drop_points": 0.5,
                "min_kendall_tau_b": None,
                "max_cer_delta_points": None,
                "min_cross_modal_recall_at_10": None,
            },
        ),
    )
    weights = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
    support_v2.write_matmul_weights(model_dir, "text.onnx", weights)
    support_v2.write_matmul_weights(model_dir, "text.fp16.onnx", weights)
    support_v2.write_matmul_weights(
        model_dir,
        "text.int8_dynamic.onnx",
        [[0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
    )
    support_v2.write_provenance(model_dir)
    dataset = _embedding_dataset(tmp_path)

    report = run_parity(
        model_dir=model_dir, dataset_path=dataset, deadline=Deadline(120)
    )

    assert report["status"] == "ok"
    variants = {row["precision"]: row for row in report["components"][0]["variants"]}
    assert variants["fp32"]["passed"] is True
    assert variants["fp32"]["parity_group"]
    assert variants["fp16"]["passed"] is True
    assert variants["fp16"]["parity_group"] == variants["fp32"]["parity_group"]
    assert variants["int8_dynamic"]["passed"] is False
    assert variants["int8_dynamic"]["parity_group"] is None
    assert variants["int8_dynamic"]["reasons"]
    assert any("mean_cosine" in reason for reason in variants["int8_dynamic"]["reasons"])
    assert variants["fp32"]["metrics"]["mean_cosine"] > 0.9999

    vectors = (model_dir / "parity-text.jsonl").read_text().strip().splitlines()
    assert len(vectors) == 4
    record = json.loads(vectors[0])
    assert record["kind"] in ("query", "passage")
    assert len(record["expected"]) == 4
    assert str(tmp_path) not in json.dumps(report)


def test_reranker_parity_requires_tau_and_ndcg(tmp_path):
    model_dir = tmp_path / "model"
    _spec(
        model_dir,
        role="rerank",
        component=_component(
            "kendall_tau_b",
            {
                "min_mean_cosine": None,
                "min_neighbor_recall_at_100": None,
                "max_ndcg10_drop_points": 0.5,
                "min_kendall_tau_b": 0.95,
                "max_cer_delta_points": None,
                "min_cross_modal_recall_at_10": None,
            },
        ),
    )
    weights = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]]
    support_v2.write_matmul_weights(model_dir, "text.onnx", weights)
    # A wrong ordering: the same inputs score in the reverse order.
    support_v2.write_matmul_weights(
        model_dir, "text.fp16.onnx", [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, 0.0]]
    )
    support_v2.write_provenance(model_dir)
    items = [
        {"id": "r0", "kind": "pair", "query": "q0", "passage": "p0", "inputs": {"input": [[3.0, 2.0, 1.0, 0.0]]}},
        {"id": "r1", "kind": "pair", "query": "q0", "passage": "p1", "inputs": {"input": [[2.0, 3.0, 1.0, 0.0]]}},
        {"id": "r2", "kind": "pair", "query": "q0", "passage": "p2", "inputs": {"input": [[1.0, 2.0, 3.0, 0.0]]}},
    ]
    dataset = tmp_path / "pairs.json"
    dataset.write_text(
        json.dumps(
            {
                "schema_version": 1,
                "split": "dev",
                "items": items,
                "qrels": {"q0": {"p0": 3, "p1": 2, "p2": 1}},
            }
        )
    )

    report = run_parity(model_dir=model_dir, dataset_path=dataset, deadline=Deadline(120))

    variants = {row["precision"]: row for row in report["components"][0]["variants"]}
    assert variants["fp32"]["passed"] is True
    assert variants["fp16"]["passed"] is False
    assert variants["fp16"]["parity_group"] is None
    assert any("kendall_tau_b" in reason for reason in variants["fp16"]["reasons"])
    record = json.loads((model_dir / "parity-text.jsonl").read_text().splitlines()[0])
    assert "expected_logit" in record


def test_ocr_parity_requires_cer_and_hallucination(tmp_path):
    model_dir = tmp_path / "model"
    _spec(
        model_dir,
        role="ocr_recognize",
        module_source=DECODER_MODULE,
        module_name="decoder_models.py",
        component=_component(
            "cer_delta",
            {
                "min_mean_cosine": None,
                "min_neighbor_recall_at_100": None,
                "max_ndcg10_drop_points": None,
                "min_kendall_tau_b": None,
                "max_cer_delta_points": 0.5,
                "min_cross_modal_recall_at_10": None,
            },
            decode={
                "strategy": "greedy",
                "max_new_tokens": 8,
                "eos_token_ids": [2],
                "repetition_window": 4,
                "cancel_check_interval": 2,
            },
        ),
    )
    reference = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
    ]
    degraded = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ]
    support_v2.write_matmul_weights(model_dir, "text.onnx", reference)
    support_v2.write_matmul_weights(model_dir, "text.fp16.onnx", degraded)
    support_v2.write_provenance(model_dir)
    items = [
        {
            "id": "o0",
            "kind": "ocr_image",
            "format": "png",
            "inputs": {"input": [[1.0, 0.0, 0.0, 0.0]]},
            "expected_text": "a",
        },
        {
            "id": "o1",
            "kind": "ocr_image",
            "format": "png",
            "inputs": {"input": [[0.0, 0.0, 0.0, 1.0]]},
            "expected_text": "",
        },
    ]
    dataset = tmp_path / "ocr.json"
    dataset.write_text(json.dumps({"schema_version": 1, "split": "dev", "items": items}))

    report = run_parity(model_dir=model_dir, dataset_path=dataset, deadline=Deadline(120))

    variants = {row["precision"]: row for row in report["components"][0]["variants"]}
    assert variants["fp32"]["passed"] is True
    assert variants["fp16"]["passed"] is False
    reasons = " ".join(variants["fp16"]["reasons"])
    assert "CER delta" in reasons
    assert "hallucination" in reasons


def test_npu_probe_crash_is_isolated_and_reported(tmp_path):
    model_dir = tmp_path / "model"
    _spec(
        model_dir,
        role="embedding",
        component=_component(
            "cosine",
            {
                "min_mean_cosine": 0.99,
                "min_neighbor_recall_at_100": 0.98,
                "max_ndcg10_drop_points": 0.5,
                "min_kendall_tau_b": None,
                "max_cer_delta_points": None,
                "min_cross_modal_recall_at_10": None,
            },
        ),
    )
    weights = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
    support_v2.write_matmul_weights(model_dir, "text.onnx", weights)
    support_v2.write_provenance(model_dir)

    report = run_parity(
        model_dir=model_dir,
        dataset_path=_embedding_dataset(tmp_path),
        deadline=Deadline(120),
        provider="openvino",
        isolate_child=True,
        npu_probe_command=[sys.executable, "-c", "import os; os._exit(139)"],
    )

    assert report["npu_probe"]["status"] == "crashed"
    assert report["npu_probe"]["exit_code"] == 139
    assert report["npu_probe"]["fallback"] == "cpu"
    variant = report["components"][0]["variants"][0]
    assert variant["provider"] == "cpu"
    assert variant["passed"] is True
