"""The tool of the OCR model comparison, on synthetic inputs without network or models."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import pytest
from PIL import Image, ImageDraw

from seeky_model_export import artifacts, ocr_compare
from seeky_model_export.artifacts import ArtifactError
from seeky_model_export.ocr_compare import CompareError


class _Response:
    def __init__(self, payload: bytes) -> None:
        self.payload = payload

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False

    def raise_for_status(self) -> None:
        pass

    def iter_content(self, _size):
        yield self.payload


def test_a_download_with_another_hash_is_refused(tmp_path, monkeypatch):
    item = ocr_compare.Download("sub/a.bin", "https://example.invalid/a", hashlib.sha256(b"right").hexdigest())
    target = tmp_path / "downloads" / "sub" / "a.bin"

    monkeypatch.setattr(artifacts.requests, "get", lambda *_, **__: _Response(b"wrong"))
    with pytest.raises(ArtifactError):
        ocr_compare.fetch(tmp_path, [item])
    assert list(target.parent.iterdir()) == []

    monkeypatch.setattr(artifacts.requests, "get", lambda *_, **__: _Response(b"right"))
    assert ocr_compare.fetch(tmp_path, [item]) == {"downloaded": 1, "present": 0}

    def offline(*_, **__):
        raise AssertionError("a file with the right hash is not downloaded again")

    monkeypatch.setattr(artifacts.requests, "get", offline)
    assert ocr_compare.fetch(tmp_path, [item]) == {"downloaded": 0, "present": 1}


def _field(number: int, payload: bytes) -> bytes:
    """One length-delimited protobuf field (short payloads only)."""
    assert number < 16 and len(payload) < 128
    return bytes([number << 3 | 2, len(payload)]) + payload


def _graph(input_name: str, output_name: str) -> bytes:
    """A model with one input, one output, and a weight that is listed as an input."""
    value = lambda name: _field(1, name.encode())
    graph = (
        _field(5, _field(8, b"weight"))
        + _field(11, value("weight"))
        + _field(11, value(input_name))
        + _field(12, value(output_name))
    )
    # ir_version (a varint) and the graph.
    return b"\x08\x0a" + _field(7, graph)


def _component(name: str, ocr: dict) -> dict:
    return {
        "name": name,
        "io": {"inputs": [{"name": "old"}], "outputs": [{"name": "old"}]},
        "image_preprocessing": {"recipe_id": "current", "height": 48, "mean": [0.1] * 3, "std": [0.2] * 3},
        "ocr": ocr,
        "variants": [{"variant_id": "fp32-cpu", "precision": "fp32", "files": []}],
    }


def _current_pack(folder: Path) -> Path:
    folder.mkdir()
    detector = {"page_max_side": 2000, "binarize_threshold": 0.2, "box_threshold": 0.4, "unclip_ratio": 1.4}
    model = {
        "id": "ocr/shipped",
        "revision": "r1",
        "components": [_component("det", detector), _component("rec", {"min_line_score": 0.5})],
    }
    (folder / "model.json").write_text(json.dumps(model), encoding="utf-8")
    (folder / "det.onnx").write_bytes(_graph("cur_det_in", "cur_det_out"))
    (folder / "rec.onnx").write_bytes(_graph("cur_rec_in", "cur_rec_out"))
    (folder / "rec_dict.txt").write_bytes("x\ny\n中\n".encode())
    for name in ("LICENSE", "NOTICE", "parity.jsonl"):
        (folder / name).write_bytes(name.encode())
    return folder


def test_the_packs_name_the_right_hashes_and_characters(tmp_path):
    current = _current_pack(tmp_path / "current")
    sumo = tmp_path / "sumo"
    sumo.mkdir()
    (sumo / "det.onnx").write_bytes(_graph("sumo_det_in", "sumo_det_out"))
    (sumo / "rec.onnx").write_bytes(_graph("sumo_rec_in", "sumo_rec_out"))
    (sumo / "rec.classes.json").write_text(json.dumps(["", "a", "ç", " "]), encoding="utf-8")

    ocr_compare.make_packs(current, sumo, tmp_path / "packs")

    expected = {
        "current": ("cur", "cur", 2000, 0.5),
        "current-1280": ("cur", "cur", 1280, 0.5),
        "sumo": ("sumo", "sumo", 2000, 0.85),
        "sumo-1280": ("sumo", "sumo", 1280, 0.85),
        "sumo-det": ("sumo", "cur", 2000, 0.5),
        "sumo-rec": ("cur", "sumo", 2000, 0.85),
        "sumo-050": ("sumo", "sumo", 2000, 0.5),
    }
    assert sorted(path.name for path in (tmp_path / "packs").iterdir()) == sorted(expected)
    for arm, (det, rec, side, score) in expected.items():
        pack = tmp_path / "packs" / arm
        model = json.loads((pack / "model.json").read_text(encoding="utf-8"))
        detector, recognizer = model["components"]
        for component, file, owner in ((detector, "det.onnx", det), (recognizer, "rec.onnx", rec)):
            payload = (pack / file).read_bytes()
            variant = component["variants"][0]
            assert variant["files"] == [
                {"path": file, "bytes": len(payload), "sha256": hashlib.sha256(payload).hexdigest()}
            ]
            stem = f"{owner}_{file[:3]}"
            assert component["io"]["inputs"][0]["name"] == f"{stem}_in"
            assert component["io"]["outputs"][0]["name"] == f"{stem}_out"
            assert variant["precision"] == ("int8_static_qdq" if owner == "sumo" else "fp32")
        dictionary = (pack / "rec_dict.txt").read_bytes()
        assert dictionary.decode() == ("a\nç\n" if rec == "sumo" else "x\ny\n中\n")
        assert recognizer["ocr"]["dictionary"]["sha256"] == hashlib.sha256(dictionary).hexdigest()
        assert recognizer["ocr"]["min_line_score"] == score
        assert recognizer["image_preprocessing"]["height"] == (40 if rec == "sumo" else 48)
        assert detector["ocr"]["page_max_side"] == side
        thresholds = [detector["ocr"][key] for key in ("binarize_threshold", "box_threshold", "unclip_ratio")]
        assert thresholds == ([0.3, 0.4, 1.6] if det == "sumo" else [0.2, 0.4, 1.4])
        assert detector["image_preprocessing"]["mean"] == ([0.5] * 3 if det == "sumo" else [0.1] * 3)


def _picture() -> Image.Image:
    page = Image.new("RGB", (620, 877), "white")
    draw = ImageDraw.Draw(page)
    for row in range(20, 800, 40):
        draw.rectangle((60, row, 500, row + 12), fill="black")
    return page


def test_the_degraded_pages_are_the_same_twice():
    for name in ("print-scan", "print-poor"):
        first = ocr_compare.degrade(_picture(), name, (1, 2, 3))
        assert first == ocr_compare.degrade(_picture(), name, (1, 2, 3))
        assert first != ocr_compare.degrade(_picture(), name, (1, 2, 4))


def test_the_pages_of_a_book_follow_each_other_and_are_not_shared():
    paragraphs = [[f"w{index}-{word}" for word in range(6)] for index in range(30)]
    pages = ocr_compare.layout_pages(paragraphs, lambda text, _: len(text) <= 12, count=4, rows=7)
    words = [word for page in pages for _, line in page for word in line.split()]
    assert words == [word for paragraph in paragraphs for word in paragraph][: len(words)]
    assert all(row < 7 for page in pages for row, _ in page)
    with pytest.raises(CompareError):
        ocr_compare.layout_pages(paragraphs, lambda *_: True, count=40, rows=7)


def test_the_list_for_the_energy_has_30_pages_and_every_set():
    pages = {name: [f"{number:03d}" for number in range(40)] for name in ocr_compare.PRINT_SETS}
    pages |= {name: [f"{number:03d}" for number in range(50)] for name in ocr_compare.FORM_SETS}
    chosen = ocr_compare.energy_list(pages)
    assert len(chosen) == 30
    assert {name for name, _ in chosen} == set(ocr_compare.SETS)
    assert chosen[1] == ("forms-de", "014")


def _truth_text(set_name: str, number: int) -> str:
    return f"alpha beta gamma delta page {number} of {set_name}, épée."


def _pages(folder: Path, count: int = 12) -> Path:
    """Every set with `count` pages; a printed set holds Portuguese and English."""
    for set_name in ocr_compare.SETS:
        directory = folder / set_name
        directory.mkdir(parents=True)
        truth = {}
        for number in range(count):
            if set_name in ocr_compare.PRINT_SETS:
                name = f"{'en' if number % 2 else 'pt'}-{number:02d}.png"
            else:
                name = f"page-{number:03d}.jpg"
            (directory / name).write_bytes(b"")
            truth[name] = _truth_text(set_name, number)
        (directory / "truth.json").write_text(json.dumps(truth), encoding="utf-8")
    return folder


def _run(runs: Path, arm: str, pages: Path, change=lambda text: text) -> None:
    for set_name in ocr_compare.SETS:
        truth = json.loads((pages / set_name / "truth.json").read_text(encoding="utf-8"))
        directory = runs / arm / set_name
        directory.mkdir(parents=True)
        for ordinal, name in enumerate(sorted(truth), start=1):
            (directory / f"image-{ordinal}.txt").write_bytes(change(truth[name]).encode())


def test_the_tenth_picture_is_matched_with_the_tenth_page(tmp_path):
    pages = _pages(tmp_path / "pages")
    _run(tmp_path / "runs", "current", pages)
    loaded = ocr_compare.load_pages(pages)
    texts = ocr_compare.load_run(tmp_path / "runs" / "current", loaded)
    page = loaded["forms-pt"][9]
    assert page.name == "page-009.jpg"
    assert texts["forms-pt"][9] == _truth_text("forms-pt", 9)
    assert all(texts[name] == [page.truth for page in loaded[name]] for name in ocr_compare.SETS)


def test_a_missing_text_is_an_error(tmp_path):
    pages = _pages(tmp_path / "pages", count=3)
    runs = tmp_path / "runs"
    _run(runs, "current", pages)
    loaded = ocr_compare.load_pages(pages)
    extra = runs / "current" / "print-clean" / "image-4.txt"
    extra.write_bytes(b"")
    with pytest.raises(CompareError):
        ocr_compare.load_run(runs / "current", loaded)
    extra.unlink()
    (runs / "current" / "print-clean" / "image-2.txt").unlink()
    with pytest.raises(CompareError):
        ocr_compare.score(pages, runs, processes=1, draws=10)


def test_an_exact_text_has_no_error_and_a_full_f1():
    text = "Uma página, com acentuação e números 1,5."
    measured = ocr_compare.measure_page((text, text, True, True))
    assert measured["cer"] == measured["wer"] == 0
    assert measured["cer_no_diacritics"] == measured["wer_no_diacritics"] == 0
    assert measured["f1"] == measured["f1_no_case"] == 100
    assert measured["inserted"] == 0 and measured["empty"] == 0


def test_the_order_of_words_does_not_change_the_f1():
    measured = ocr_compare.measure_page(("Name: Ana (born 1990)", "1990 born ana NAME", False, False))
    assert measured["f1_no_case"] == 100
    assert measured["f1"] == pytest.approx(50)
    assert "cer" not in measured


def test_inserted_words_are_counted_apart_from_substitutions():
    assert ocr_compare.inserted_words("a b c".split(), "a x c".split()) == 0
    assert ocr_compare.inserted_words("a b c".split(), "a b b2 c d".split()) == 2
    assert ocr_compare.inserted_words("a b".split(), "b c".split()) == 0
    assert ocr_compare.inserted_words([], "a".split()) == 1


def test_a_paired_interval_contains_zero_for_equal_arms(tmp_path):
    pages = _pages(tmp_path / "pages", count=4)
    runs = tmp_path / "runs"
    for arm in ("current", "current-1280", "sumo-1280"):
        _run(runs, arm, pages, lambda text: text.replace("gamma", "gamm"))
    _run(runs, "sumo", pages, lambda _: "")

    report = ocr_compare.score(pages, runs, processes=1, draws=200)

    compared = {(row["arm"], row["base"]): row for row in report["comparisons"]}
    assert ("sumo-1280", "current-1280") in compared
    equal = compared[("sumo-1280", "current")]
    for group in equal["differences"].values():
        for interval in group.values():
            assert interval["low"] <= 0 <= interval["high"]
    assert equal["rule_1"]["pass"]
    assert set(equal["rule_1"]["languages"]) == {"pt", "en", "es", "fr", "de", "it"}
    assert not compared[("sumo", "current")]["rule_1"]["languages"]["pt"]["pass"]
    assert report["values"]["sumo"]["print/pt"]["pages_without_text"] == 6
    assert "inserted_word_rate" in report["values"]["current"]["print-clean"]
    assert "cer" not in report["values"]["current"]["forms-pt"]
    # Numbers and names of arms, sets and languages only.
    markdown = ocr_compare.render_markdown(report)
    for output in (json.dumps(report), markdown):
        assert "alpha" not in output and "page-0" not in output and str(tmp_path) not in output


def test_the_margins_are_strict_for_portuguese_and_english_only():
    across = {"diff": 0.6, "low": 0.2, "high": 1.0}
    beyond = {"diff": 0.9, "low": 0.6, "high": 1.2}
    differences = {f"print/{language}": {"cer": across} for language in ("pt", "es")}
    differences["print/fr"] = {"cer": beyond}
    verdict = ocr_compare.rule_1(differences)["languages"]
    assert not verdict["pt"]["pass"]
    assert verdict["es"]["pass"]
    assert not verdict["fr"]["pass"]
