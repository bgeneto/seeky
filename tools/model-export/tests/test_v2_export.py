# SPEC-0005 R25: export every role, static buckets, attention mode, provenance.
import json

import pytest

import support_v2
from seeky_model_export.candidates import CandidateSpec, ExportContext
from seeky_model_export.deadline import Deadline
from seeky_model_export.export_run import ExportError, export_candidate


def _export(tmp_path, path, **kwargs):
    model_dir = tmp_path / "model"
    provenance = export_candidate(
        workspace=tmp_path,
        spec_path=path,
        model_dir=model_dir,
        deadline=Deadline(120),
        **kwargs,
    )
    return model_dir, provenance


def test_export_encoder_and_static_bucket(tmp_path):
    spec = support_v2.write_candidate(tmp_path)
    model_dir, provenance = _export(tmp_path, spec)

    assert (model_dir / "text.onnx").is_file()
    assert (model_dir / "text.b1s8.onnx").is_file()
    assert (model_dir / "text.b1s16.onnx").is_file()

    import onnx

    dynamic = onnx.load(model_dir / "text.onnx")
    assert dynamic.graph.input[0].type.tensor_type.shape.dim[1].dim_param
    bucket = onnx.load(model_dir / "text.b1s16.onnx")
    dims = [dim.dim_value for dim in bucket.graph.input[0].type.tensor_type.shape.dim]
    assert dims == [1, 16]

    import onnxruntime as ort

    for name in ("text.onnx", "text.b1s8.onnx", "text.b1s16.onnx"):
        ort.InferenceSession(str(model_dir / name), providers=["CPUExecutionProvider"])

    assert provenance["status"] == "ok"
    assert [entry["name"] for entry in provenance["graphs"]] == ["text"]
    recorded = {item["path"] for item in provenance["graphs"][0]["files"]}
    assert recorded == {"text.onnx", "text.b1s8.onnx", "text.b1s16.onnx"}
    for item in provenance["graphs"][0]["files"]:
        assert len(item["sha256"]) == 64
        assert item["bytes"] == (model_dir / item["path"]).stat().st_size
    # The model is self-describing: later stages need no source tree.
    assert (model_dir / "candidate.json").is_file()
    assert (model_dir / "tiny_models.py").is_file()
    CandidateSpec.load(model_dir / "candidate.json")


def test_export_split_ocr_graph(tmp_path):
    document = support_v2.candidate_document("tiny_models.py", role="ocr_transcribe")
    vision = support_v2.text_component(
        name="vision",
        modality="image",
        graphs=["vision"],
        tokenizer=None,
        prompts=None,
        inputs=[{"name": "pixel_values", "dtype": "f32", "role": "pixel_values"}],
        outputs=[
            {"name": "encoder_hidden_states", "dtype": "f32", "role": "encoder_hidden_states"}
        ],
        pooling="none",
        normalize=False,
        metric=None,
        dimension=4,
        truncatable_to=[],
        image_preprocessing={
            "recipe_id": "img-exact4-rgb-norm05-nchw-v1",
            "resize_policy": "exact",
            "width": 4,
            "height": 4,
            "interpolation": "bilinear",
            "color_space": "rgb",
            "rescale_factor": 0.00392156862745098,
            "mean": [0.5, 0.5, 0.5],
            "std": [0.5, 0.5, 0.5],
            "layout": "nchw",
            "token_budget": None,
        },
    )
    decoder = support_v2.text_component(
        name="decoder",
        graphs=["decoder"],
        decode={
            "strategy": "greedy",
            "max_new_tokens": 16,
            "eos_token_ids": [2],
            "repetition_window": 8,
            "cancel_check_interval": 4,
        },
        prompts={
            "query": None,
            "passage": None,
            "instruction": None,
            "fixed_transcription_prompt": "OCR:",
        },
    )
    document["components"] = [vision, decoder]
    document["modalities"] = ["text", "image"]
    spec = support_v2.write_candidate(
        tmp_path, support_v2.SPLIT_OCR_MODULE, document=document
    )

    model_dir, provenance = _export(tmp_path, spec, static_buckets=())

    assert (model_dir / "vision.onnx").is_file()
    assert (model_dir / "decoder.onnx").is_file()
    assert {entry["name"] for entry in provenance["graphs"]} == {"vision", "decoder"}

    import onnxruntime as ort

    decoder = ort.InferenceSession(
        str(model_dir / "decoder.onnx"), providers=["CPUExecutionProvider"]
    )
    names = {item.name for item in decoder.get_inputs()}
    assert names == {"input_ids", "encoder_hidden_states", "past_key_values"}
    outputs = {item.name for item in decoder.get_outputs()}
    assert outputs == {"logits", "present_key_values"}


def test_export_records_opset_and_attention_mode(tmp_path):
    spec = support_v2.write_candidate(tmp_path)
    model_dir, provenance = _export(
        tmp_path, spec, attention="sdpa", static_buckets=()
    )

    assert provenance["attention"] == "sdpa"
    assert provenance["opset"] == 17
    assert provenance["seed"] == 0
    assert provenance["exporter"]["implementation"] == "torch.onnx.export"
    assert provenance["exporter"]["torch"]
    assert provenance["exporter"]["onnxruntime"]
    assert provenance["unsupported_operators"] == []
    assert json.loads((model_dir / "export-provenance.json").read_text()) == provenance


def test_export_failure_records_unsupported_operators_and_leaves_no_partial_graph(tmp_path):
    spec = support_v2.write_candidate(tmp_path, support_v2.FAILING_MODULE)

    with pytest.raises(ExportError):
        _export(tmp_path, spec)

    model_dir = tmp_path / "model"
    assert not list(model_dir.glob("*.onnx"))
    provenance = json.loads((model_dir / "export-provenance.json").read_text())
    assert provenance["status"] == "failed"
    assert "aten::grid_sampler_2d" in provenance["unsupported_operators"]
    graph = provenance["graphs"][0]
    assert graph["status"] == "failed"
    assert graph["unsupported_operators"] == ["aten::grid_sampler_2d"]
    # Never a local path in the recorded failure.
    assert str(tmp_path) not in json.dumps(provenance)


def test_export_context_rejects_unknown_attention_mode():
    with pytest.raises(Exception):
        ExportContext(attention="flash", static_buckets=(), opset=17)
