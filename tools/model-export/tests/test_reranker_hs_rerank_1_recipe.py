# WP-4.8 / ADR-0027: the committed reranker pack recipe.
#
# The recipe directory is the offline half of a provisioned reranker pack: the
# candidate spec and bundle, the pinned provenance, and the ADR-0022 licence
# bundle. Weights stay outside every worktree (AGENTS section 7), so these tests
# read no model file and never touch the network.
import hashlib
import json
from pathlib import Path

from seeky_model_export.candidates import CandidateSpec

RECIPE = Path(__file__).resolve().parents[1] / "recipes" / "reranker-hs-rerank-1"
REVISION = "6bc7caf42bfcd5873ed76309cd0785cb1f550f51"

PINNED = {
    "candidate.json": (
        1957,
        "3b94485f42e92a3e436758ae2c26b295954fbc48e83ebcb74bb168047e73b4af",
    ),
    "candidate_models.py": (
        6134,
        "c36ec51ad328c488e4bc381053dd7ca606bb0c0c70a76785f6397d60d9c6926b",
    ),
    "LICENSE.txt": (
        1081,
        "c169fe9682eeb08bad0c76204b1ced38d3eb0bb814ed63aab578fceb71395bf2",
    ),
    "NOTICE.txt": (
        945,
        "b846d22427b1b246e02b8e434a3340cef8c33eb6b001853b98278fc1cb195f13",
    ),
    "license.json": (
        249,
        "a541a9668025561fe524c4009b989351d85476e3b4007b41b4ea5d6a25cfc1d5",
    ),
}


def test_committed_recipe_files_match_their_pins():
    assert RECIPE.is_dir(), "the reranker recipe directory is missing"
    for name, (size, digest) in PINNED.items():
        path = RECIPE / name
        assert path.is_file(), f"{name} is missing"
        assert path.stat().st_size == size, f"{name} size drifted"
        assert hashlib.sha256(path.read_bytes()).hexdigest() == digest, f"{name} digest drifted"


def test_recipe_commits_no_model_weights():
    # AGENTS section 7: weights never enter the repository. Only the recipe and
    # the licence bundle may be committed here.
    names = {path.name for path in RECIPE.iterdir() if path.is_file()}
    assert not [name for name in names if name.endswith((".onnx", ".data", ".onnx_data"))]
    assert "model.safetensors" not in names
    assert "tokenizer.json" not in names


def test_candidate_spec_is_a_reranker_with_a_verified_parity_path():
    spec = CandidateSpec.load(RECIPE / "candidate.json")
    assert spec.schema_version == 1
    assert spec.role == "rerank"
    assert spec.modalities == ("text",)
    assert spec.space_id is None
    assert spec.id == "hs-rerank-1/6bc7caf4"
    assert len(spec.revision) == 8 and REVISION.startswith(spec.revision)
    assert spec.module.name == "candidate_models.py"
    assert spec.module.is_file()

    assert len(spec.components) == 1
    component = spec.components[0]
    assert component.name == "cross_encoder"
    assert [output.role for output in component.outputs] == ["logits"]
    assert [tensor.role for tensor in component.inputs] == ["input_ids", "attention_mask"]
    assert component.pooling == "none"
    assert component.normalize is False
    assert component.output_activation == "none"
    assert component.dimension is None
    assert component.parity.metric == "logit_delta"
    assert component.parity.thresholds.min_kendall_tau_b == 0.95
    assert component.tokenizer is not None
    assert component.tokenizer.pair_format == "tokenizer_pair"
    assert component.tokenizer.max_tokens == 8192
    assert component.tokenizer.pad_id == 0
    assert component.tokenizer.bos_id == 1
    assert component.tokenizer.eos_id == 1


def test_candidate_spec_is_reproducible_and_path_free():
    spec = json.loads((RECIPE / "candidate.json").read_text(encoding="utf-8"))
    text = json.dumps(spec)
    assert "\\\\" not in text
    assert '": "C:' not in text
    assert "/Users/" not in text


def test_licence_bundle_names_the_pinned_upstream_revision():
    licence = json.loads((RECIPE / "license.json").read_text(encoding="utf-8"))
    assert licence["spdx"] == "MIT"
    assert licence["status"] == "allowed"
    assert licence["license_file"] == "LICENSE.txt"
    assert licence["notice_file"] == "NOTICE.txt"
    assert licence["use_policy_note"] is None
    assert licence["upstream_url"].endswith("/tree/" + REVISION)
    notice = (RECIPE / "NOTICE.txt").read_text(encoding="utf-8")
    assert REVISION in notice
    assert "jhu-clsp/mmBERT-small" in notice
    # The MIT text is reproduced from the card declaration, the bekko precedent.
    assert "MIT License" in (RECIPE / "LICENSE.txt").read_text(encoding="utf-8")
