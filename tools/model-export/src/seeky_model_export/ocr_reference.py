"""The reference for the OCR fixture pages of ``seeky-infer``.

RapidOCR reads the pages with the settings of a pack's ``model.json``. It is not
Seeky's runtime, and it cuts and decodes lines as Seeky does, so a difference
points to the engine or to the graphs. ``--det`` and ``--rec`` name the graphs
as their vendor published them. The part of ``reference.json`` for the id of
the model is written; the parts of other models stay.

    python -m seeky_model_export.ocr_reference --manifest recipes/<pack>/model.json \\
        --det <det.onnx> --rec <rec.onnx> --fixtures <crates/seeky-infer/tests/fixtures/ocr>
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from typing import Any


def settings(manifest: dict[str, Any], pack: Path, det: Path, rec: Path, batch: int) -> dict[str, Any]:
    """The RapidOCR parameters that say what ``manifest`` says to Seeky."""
    detector, recognizer = manifest["components"]
    det_image, det_ocr = detector["image_preprocessing"], detector["ocr"]
    rec_image, rec_ocr = recognizer["image_preprocessing"], recognizer["ocr"]
    if det_image["resize_policy"] != "shortest_edge":
        raise ValueError("only a detector that scales the shortest edge is supported")
    return {
        "Det.model_path": str(det),
        "Det.mean": det_image["mean"],
        "Det.std": det_image["std"],
        "Det.limit_side_len": det_image["width"],
        "Det.limit_type": "min",
        "Det.thresh": det_ocr["binarize_threshold"],
        "Det.box_thresh": det_ocr["box_threshold"],
        "Det.unclip_ratio": det_ocr["unclip_ratio"],
        "Det.max_candidates": det_ocr["max_candidates"],
        "Det.use_dilation": det_ocr["dilate"],
        "Rec.model_path": str(rec),
        "Rec.rec_keys_path": str(pack / rec_ocr["dictionary"]["path"]),
        "Rec.rec_img_shape": [3, rec_image["height"], rec_image["width"]],
        "Rec.rec_batch_num": batch,
        "Global.text_score": rec_ocr["min_line_score"],
        "Global.max_side_len": det_ocr["page_max_side"],
        "Global.min_side_len": det_ocr["page_min_side"],
        "Global.use_cls": False,
        "EngineConfig.onnxruntime.intra_op_num_threads": 4,
        "EngineConfig.onnxruntime.inter_op_num_threads": 1,
    }


def _read(params: dict[str, Any], page: Path) -> str:
    from rapidocr import RapidOCR  # on use; the settings need no runtime

    texts = getattr(RapidOCR(params=params)(page), "txts", None)
    return "" if texts is None else "\n".join(str(text) for text in texts)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for name in ("--manifest", "--det", "--rec", "--fixtures"):
        parser.add_argument(name, required=True, type=Path)
    args = parser.parse_args()
    manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
    target = args.fixtures / "reference.json"
    reference = json.loads(target.read_text(encoding="utf-8"))
    # Every model reads the same pages, so their truth is in any part.
    truths = {page: entry["truth"] for part in reference.values() for page, entry in part.items()}
    part = {}
    for page, truth in truths.items():
        part[page] = {"truth": truth}
        # Six lines in a batch is RapidOCR's own way; a batch pads its lines,
        # which changes what the recognizer sees, so one line at a time too.
        for key, batch in (("reference", 6), ("reference_line_by_line", 1)):
            params = settings(manifest, args.manifest.parent, args.det, args.rec, batch)
            part[page][key] = _read(params, args.fixtures / f"{page}.png")
    reference[manifest["id"]] = part
    text = json.dumps(reference, indent=2, ensure_ascii=False) + "\n"
    target.write_text(text, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
