# ADR-0130: the SumoOCR tiny OCR pack recipe.
#
# The pack is the one the comparison of 2026-12-27 measured. Its two graphs are
# built by stage_pack from the published INT8 files; weights are never committed
# (AGENTS 7). These tests check the committed files and pins without a model.
import json
from pathlib import Path

from seeky_model_export.artifacts import sha256_file

RECIPE = Path(__file__).resolve().parents[1] / "recipes" / "sumoocr-tiny"

REVISION = "09471fb1612668491f9904a14e0407e76d7aaae8"
SOURCE = f"https://huggingface.co/docsumo/sumoOCR-tiny/resolve/{REVISION}/sumoocr/models/"
SOURCES = {
    "det.onnx": "78bed24595282cb897e1cd51e09fb620b85a0f8a7551d81cd640c49e933bf86e",
    "rec.onnx": "8db35a6113fab67651cda4f146899ca8fc4a0475d95f324b03964ec6519d2d2d",
}
# The measured FP32 graphs: what stage_pack has to build.
RESULTS = {
    "det.onnx": (1787145, "ae50405091b864e77c702fe1586e5d3f8fb128edd1f042a7d661dd9a9a794863"),
    "rec.onnx": (2461710, "a85f22a4c79ba05ebd8bdc8aca797812765f64d6eafeac547ac7db10faeefada"),
}
COMMITTED = {
    "model.json": (5701, "03b1b4a5928010b918ec7e6f650c1ce2bed00c93dc55a17dac2102ce2fe3345e"),
    "rec_dict.txt": (2407, "8a66ae6053f3dbe469f3fee3c4d4df445332da0a16902a3690181f590c2a8d12"),
    "parity.jsonl": (188, "fa47faa14b9a91b525fd4e4267c06f76a66cf8fccf7f2c531c2d8d91daf9a038"),
    "LICENSE": (11338, "a0364a138c8080394709350b6f229282cfd39c96c51a50b642dfe62983a0cf25"),
    "NOTICE": (1194, "bee267dfa017eee73cc131673a5a95912fcd7f6bafac1bb4cec2d07115b611da"),
}


def _json(name):
    return json.loads((RECIPE / name).read_text(encoding="utf-8"))


def test_committed_recipe_files_match_their_pins():
    for name, (size, digest) in COMMITTED.items():
        assert (RECIPE / name).stat().st_size == size, f"{name} size drifted"
        assert sha256_file(RECIPE / name) == digest, f"{name} digest drifted"
    assert sorted(path.name for path in RECIPE.iterdir()) == sorted(
        [*COMMITTED, "README.md", "pack.json"]
    )


def test_pack_builds_the_graphs_from_the_pinned_revision_and_copies_the_rest():
    pack = _json("pack.json")
    assert pack["asset"] == f"ocr/sumoocr-tiny/{REVISION[:8]}-fp32"
    sources = {entry["path"]: entry["from"] for entry in pack["files"]}
    expected = {
        name: {"dequantize_published": {"url": SOURCE + name, "sha256": digest}}
        for name, digest in SOURCES.items()
    }
    expected.update({name: {"recipe": name} for name in COMMITTED})
    assert sources == {f"ocr/sumoocr-tiny/{name}": source for name, source in expected.items()}


def test_manifest_names_the_pack_its_licence_and_its_origin():
    manifest = _json("model.json")
    assert manifest["id"] == "ocr/sumoocr-tiny"
    assert _json("pack.json")["asset"] == f"{manifest['id']}/{manifest['revision']}"
    assert manifest["license"] == {
        "spdx": "Apache-2.0",
        "status": "allowed",
        "license_file": "LICENSE",
        "notice_file": "NOTICE",
        "upstream_url": f"https://huggingface.co/docsumo/sumoOCR-tiny/tree/{REVISION}",
        "use_policy_note": None,
    }
    recipes = [part["image_preprocessing"]["recipe_id"] for part in manifest["components"]]
    assert recipes == ["sumoocr-det-v1", "sumoocr-rec-v1"]


def test_manifest_pins_the_measured_graphs_and_the_committed_files():
    detector, recognizer = _json("model.json")["components"]
    for component, name in ((detector, "det.onnx"), (recognizer, "rec.onnx")):
        size, digest = RESULTS[name]
        [variant] = component["variants"]
        assert (variant["precision"], variant["parity_group"]) == ("fp32", "sumoocr-tiny-fp32")
        assert variant["files"] == [{"path": name, "bytes": size, "sha256": digest}]
        size, digest = COMMITTED["parity.jsonl"]
        assert component["parity"]["vectors_file"] == {
            "path": "parity.jsonl",
            "bytes": size,
            "sha256": digest,
        }
    size, digest = COMMITTED["rec_dict.txt"]
    assert recognizer["ocr"]["dictionary"] == {
        "path": "rec_dict.txt",
        "bytes": size,
        "sha256": digest,
    }


def test_the_dictionary_holds_the_756_latin_characters():
    # The recognizer has 758 classes; the engine adds the blank and the space.
    characters = (RECIPE / "rec_dict.txt").read_bytes().decode("utf-8").split("\n")
    assert characters.pop() == ""
    assert len(characters) == len(set(characters)) == 756
    assert all(len(character) == 1 and character not in " \r" for character in characters)
    assert set("ãõçáàâéêíóôúÃÕÇÉ") <= set(characters)


def test_the_licence_files_name_both_origins_the_revision_and_the_change():
    assert "Apache License" in (RECIPE / "LICENSE").read_text(encoding="utf-8")
    notice = (RECIPE / "NOTICE").read_text(encoding="utf-8")
    for needle in ("Docsumo", "PaddlePaddle", REVISION, "quantization steps", "FP32"):
        assert needle in notice, needle
