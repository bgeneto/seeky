# ADR-0043 / SPEC-0005 R28: the committed default text-embedder pack recipe.
#
# The recipe directory is the offline half of the provisioned pack: the
# candidate spec, the emitted Model Manifest v1, the load-check parity vectors,
# and the licence bundle. Weights stay outside every worktree (AGENTS 7), so
# these tests check the committed artifacts against the pins the ADR and
# SPEC-0013 catalog name, without reading a model file.
import hashlib
import json
from pathlib import Path

from seeky_model_export.artifacts import sha256_file
from seeky_model_export.manifest_run import DEFAULT_LOAD_CHECK_RECORDS

RECIPE = Path(__file__).resolve().parents[1] / "recipes" / "bekko-a8m"

PINNED = {
    "model.json": (
        3132,
        "096d1af9b0244ed2c9ecba1a1ae93f5ae3163eba91c5121d69a2969afa04ae0d",
    ),
    "parity_text.jsonl": (
        200464,
        "4677bfcd5a37792c3a1d6cda78d3f4e723253b2e5581a701279bd5e67e4bc537",
    ),
    "LICENSE.txt": (
        1096,
        "94af252942125f04103b40da569d72443f3addf5f331f1fea9fa95dcbf5ddf67",
    ),
    "NOTICE.txt": (
        732,
        "11ce12f951143114cef90e0c4674ce221c5831714abe6818549518fc340d5c83",
    ),
}

# The deployed artifact the Stage B parity check measured (ADR-0043 decision 2).
DEPLOYED_ONNX = (
    "text_published_mixed.onnx",
    130099924,
    "5f9c543bc1ca125809c7f17e7b0a1a8e9cb7905390aeef0f533c04590982a4f8",
)
FP32_ONNX = (
    "text_fp32.onnx",
    424008593,
    "2c3318f734c56d4bc815429db4ef956493e4ec64097453f10309bf2964dffc4f",
)
TOKENIZER = (
    "tokenizer.json",
    34363442,
    "8bd47075711f75a143d1b78e01a41cc65c1c591b00d3cfeffc23db07adce1392",
)


def _manifest():
    return json.loads((RECIPE / "model.json").read_text(encoding="utf-8"))


def test_committed_recipe_files_match_their_pins():
    assert RECIPE.is_dir(), "the bekko-a8m recipe directory is missing"
    for name, (size, digest) in PINNED.items():
        path = RECIPE / name
        assert path.is_file(), f"{name} is missing"
        assert path.stat().st_size == size, f"{name} size drifted"
        assert sha256_file(path) == digest, f"{name} digest drifted"


def test_recipe_commits_no_model_weights():
    # AGENTS 7: weights never enter the repository. Only the recipe, the
    # manifest, the small load check, and the licence bundle may be committed.
    names = {path.name for path in RECIPE.iterdir() if path.is_file()}
    assert not [name for name in names if name.endswith((".onnx", ".data", ".onnx_data"))]
    assert "model.safetensors" not in names
    assert "tokenizer.json" not in names


def test_manifest_names_the_adr_0043_model_and_space():
    manifest = _manifest()
    assert manifest["schema_version"] == 1
    assert manifest["id"] == "bekko-a8m/c721113d"
    assert manifest["revision"] == "c721113d"
    assert manifest["space_id"] == "bekko-a8m/2026.11.r1"
    assert manifest["role"] == "embedding"
    assert manifest["modalities"] == ["text"]
    assert manifest["languages"] == ["pt", "en"]
    assert manifest["default_channel"] == "text"


def test_the_usual_difference_is_all_that_the_second_version_adds():
    # ADR-0133: installations are renewed without a new vector, so everything
    # else is what the first version (c721113d) had, to the last byte.
    manifest = _manifest()
    assert manifest.pop("usual_cosine_range") == 0.1357
    first = json.dumps(manifest, indent=2, sort_keys=True, ensure_ascii=False) + "\n"
    digest = hashlib.sha256(first.encode()).hexdigest()
    assert digest == "371cd292b487bfe047cec9084f485123fac23b887276e4f16f875206b3c20c76"


def test_manifest_licence_is_the_adr_0022_allowed_upstream_declaration():
    manifest = _manifest()
    licence = manifest["license"]
    assert licence["spdx"] == "MIT"
    assert licence["status"] == "allowed"
    assert licence["license_file"] == "LICENSE.txt"
    assert licence["notice_file"] == "NOTICE.txt"
    assert "c721113d59a1d91b447450324f51c4b3332c924a" in licence["upstream_url"]
    bundle = json.loads((RECIPE / "license.json").read_text(encoding="utf-8"))
    assert bundle["spdx"] == licence["spdx"]
    assert bundle["status"] == licence["status"]
    assert bundle["upstream_url"] == licence["upstream_url"]


def test_manifest_declares_the_deployed_variant_and_its_reference():
    components = _manifest()["components"]
    assert len(components) == 1
    component = components[0]
    assert component["name"] == "text"
    assert component["io"]["dimension"] == 384
    assert component["io"]["pooling"] == "in_graph"
    assert component["io"]["normalize"] is True
    assert component["io"]["truncatable_to"] == []
    assert component["tokenizer"]["max_tokens"] == 512
    assert component["tokenizer"]["revision"] == "c721113d"
    assert component["prompts"] == {
        "fixed_transcription_prompt": None,
        "instruction": None,
        "passage": None,
        "query": None,
    }

    # The pack declares and ships exactly the deployed variant. The fp32
    # reference graph the parity check measured is bake-off evidence and stays
    # outside the pack: seeky-infer preflights the first declared variant, so a
    # declared-but-absent reference graph would make the pack unloadable, and
    # shipping 424 MB of reference weights would not fit D2 (ADR-0043).
    variants = component["variants"]
    assert len(variants) == 1
    deployed = variants[0]
    assert deployed["variant_id"] == "text-published_mixed"
    assert deployed["precision"] == "published_mixed"
    name, size, digest = DEPLOYED_ONNX
    assert deployed["providers"] == ["cpu"]
    assert deployed["shape_mode"] == {"kind": "dynamic"}
    assert deployed["files"] == [{"path": name, "bytes": size, "sha256": digest}]
    assert deployed["parity_group"] == "pg-v1-ca5f41703f7a43aa"
    assert component["parity"]["reference_precision"] == "fp32"


def test_load_check_is_the_deterministic_sixteen_record_subset():
    manifest = _manifest()
    component = manifest["components"][0]
    vectors = component["parity"]["vectors_file"]
    assert vectors["path"] == "parity_text.jsonl"
    parity_path = RECIPE / vectors["path"]
    assert parity_path.stat().st_size == vectors["bytes"]
    assert sha256_file(parity_path) == vectors["sha256"]

    records = [
        json.loads(line)
        for line in parity_path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert len(records) == DEFAULT_LOAD_CHECK_RECORDS
    kinds = [record["kind"] for record in records]
    assert kinds.count("query") == DEFAULT_LOAD_CHECK_RECORDS // 2
    assert kinds.count("passage") == DEFAULT_LOAD_CHECK_RECORDS // 2
    for record in records:
        assert record["id"]
        assert record["text"]
        assert len(record["expected"]) == component["io"]["dimension"]
        assert all(value == value and abs(value) != float("inf") for value in record["expected"])

    # The manifest carries the load check, never the full 1,100-record report.
    assert vectors["bytes"] < 1_000_000


def test_candidate_spec_is_reproducible_and_path_free():
    spec = json.loads((RECIPE / "candidate.json").read_text(encoding="utf-8"))
    assert spec["schema_version"] == 1
    assert spec["id"] == _manifest()["id"]
    assert spec["revision"] == _manifest()["revision"]
    assert spec["space_id"] == _manifest()["space_id"]
    assert spec["module"] == "candidate_models.py"
    assert (RECIPE / spec["module"]).is_file()
    text = json.dumps(spec)
    assert "\\\\" not in text
    assert '": "C:' not in text
    assert "/Users/" not in text
