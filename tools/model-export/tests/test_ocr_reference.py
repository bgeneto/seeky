# The reference of the OCR fixture pages: the settings come from the pack's
# model.json. Hermetic: no runtime reads a page.
import json
import sys
from pathlib import Path

from seeky_model_export import ocr_reference

RECIPE = Path(__file__).resolve().parents[1] / "recipes" / "sumoocr-tiny"


def _manifest():
    return json.loads((RECIPE / "model.json").read_text(encoding="utf-8"))


def test_the_settings_of_the_reference_are_those_of_the_manifest():
    settings = ocr_reference.settings(_manifest(), RECIPE, Path("d.onnx"), Path("r.onnx"), 1)
    assert (settings["Det.model_path"], settings["Rec.model_path"]) == ("d.onnx", "r.onnx")
    assert (settings["Det.thresh"], settings["Det.box_thresh"], settings["Det.unclip_ratio"]) == (
        0.3,
        0.4,
        1.6,
    )
    assert settings["Det.mean"] == settings["Det.std"] == [0.5, 0.5, 0.5]
    assert settings["Rec.rec_img_shape"] == [3, 40, 320]
    assert settings["Rec.rec_keys_path"] == str(RECIPE / "rec_dict.txt")
    assert (settings["Global.text_score"], settings["Rec.rec_batch_num"]) == (0.85, 1)


def test_only_the_part_of_the_model_is_written(tmp_path, monkeypatch):
    other = {"page": {"truth": "a text", "reference": "x", "reference_line_by_line": "x"}}
    reference = tmp_path / "reference.json"
    reference.write_text(json.dumps({"ocr/other": other}), encoding="utf-8")
    monkeypatch.setattr(
        ocr_reference,
        "_read",
        lambda params, page: f"{page.name} {params['Rec.rec_batch_num']}",
    )
    arguments = ["ocr_reference", "--manifest", str(RECIPE / "model.json"), "--det", "d.onnx"]
    monkeypatch.setattr(sys, "argv", [*arguments, "--rec", "r.onnx", "--fixtures", str(tmp_path)])

    ocr_reference.main()

    assert json.loads(reference.read_text(encoding="utf-8")) == {
        "ocr/other": other,
        "ocr/sumoocr-tiny": {
            "page": {
                "truth": "a text",
                "reference": "page.png 6",
                "reference_line_by_line": "page.png 1",
            }
        },
    }
