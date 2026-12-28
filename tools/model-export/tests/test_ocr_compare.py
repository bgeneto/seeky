"""The tool of the OCR model comparison, on synthetic inputs without network or models."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import numpy as np
import pytest
from PIL import Image, ImageDraw

from seeky_model_export import artifacts, ocr_compare
from seeky_model_export.artifacts import ArtifactError
from seeky_model_export.dequantize_published import DequantizeError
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


# Steps of the quantized graph below: its input, its hidden values, its output.
_INPUT_STEP, _HIDDEN_STEP, _OUTPUT_STEP = 0.05, 0.04, 0.1


def _tensor(name: str, values, dtype):
    from onnx import numpy_helper

    return numpy_helper.from_array(np.asarray(values, dtype=dtype), name)


def _model(nodes, initializers, input_name: str, output_name: str, shapes, also_inputs=()):
    """A checked model with one FP32 input and one FP32 output."""
    import onnx
    from onnx import TensorProto, helper

    values = [helper.make_tensor_value_info(input_name, TensorProto.FLOAT, shapes[0])]
    values += [helper.make_tensor_value_info(w.name, w.data_type, w.dims) for w in also_inputs]
    output = helper.make_tensor_value_info(output_name, TensorProto.FLOAT, shapes[1])
    graph = helper.make_graph(nodes, "graph", values, [output], initializer=initializers)
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], ir_version=8)
    onnx.checker.check_model(model)
    return model


def _float_graph(input_name: str, output_name: str):
    """A convolution in FP32 whose weight is also listed as an input."""
    from onnx import helper

    rng = np.random.default_rng(1)
    weight = _tensor("weight", rng.uniform(-0.5, 0.5, (3, 2, 3, 3)), np.float32)
    node = helper.make_node("Conv", [input_name, "weight"], [output_name])
    return _model([node], [weight], input_name, output_name, ([1, 2, 5, 5], [1, 3, 3, 3]), [weight])


def _quantized_graph(input_name: str, output_name: str):
    """A convolution in INT8 with every form of quantization step that is removed.

    Per-channel INT8 weights, an INT32 bias without a zero point, a value with
    two dequantizations, a pair after a pair, and a pair that ends at the output.
    """
    from onnx import helper

    rng = np.random.default_rng(2)
    channel_steps = [0.01, 0.008, 0.012]
    weights = [
        _tensor("w_q", rng.integers(-50, 51, (3, 2, 3, 3)), np.int8),
        _tensor("w_s", channel_steps, np.float32),
        _tensor("w_z", [0, 0, 0], np.int8),
        _tensor("b_q", [200, -300, 100], np.int32),
        _tensor("b_s", [_INPUT_STEP * step for step in channel_steps], np.float32),
        _tensor("x_s", _INPUT_STEP, np.float32),
        _tensor("x_z", 128, np.uint8),
        _tensor("h_s", _HIDDEN_STEP, np.float32),
        _tensor("h_z", 128, np.uint8),
        _tensor("y_s", _OUTPUT_STEP, np.float32),
        _tensor("y_z", 128, np.uint8),
    ]

    def q(source, result, prefix):
        return helper.make_node("QuantizeLinear", [source, f"{prefix}_s", f"{prefix}_z"], [result])

    def dq(source, result, prefix, **attributes):
        names = [source, f"{prefix}_s", f"{prefix}_z"]
        return helper.make_node("DequantizeLinear", names, [result], **attributes)

    nodes = [
        q(input_name, "xq", "x"),
        dq("xq", "xd", "x"),
        dq("w_q", "w", "w", axis=0),
        helper.make_node("DequantizeLinear", ["b_q", "b_s"], ["b"], axis=0),
        helper.make_node("Conv", ["xd", "w", "b"], ["c"]),
        q("c", "cq", "h"),
        dq("cq", "c1", "h"),
        dq("cq", "c2", "h"),
        q("c1", "c1q", "h"),
        dq("c1q", "c3", "h"),
        helper.make_node("Add", ["c3", "c2"], ["sum"]),
        q("sum", "sq", "y"),
        dq("sq", output_name, "y"),
    ]
    return _model(nodes, weights, input_name, output_name, ([1, 2, 5, 5], [1, 3, 3, 3]))


def _grid_input() -> np.ndarray:
    """An input that the quantization of the graph above keeps exactly."""
    steps = np.random.default_rng(3).integers(-20, 21, (1, 2, 5, 5))
    return steps.astype(np.float32) * np.float32(_INPUT_STEP)


def _outputs(model, value: np.ndarray) -> np.ndarray:
    ort = pytest.importorskip("onnxruntime")
    options = ort.SessionOptions()
    options.intra_op_num_threads = 1
    session = ort.InferenceSession(model.SerializeToString(), options, providers=["CPUExecutionProvider"])
    return session.run(None, {session.get_inputs()[0].name: value})[0]


def _quantization_steps(model) -> list[str]:
    steps = ("QuantizeLinear", "DequantizeLinear")
    return [node.op_type for node in model.graph.node if node.op_type in steps]


def test_a_graph_without_its_quantization_steps_gives_the_same_numbers():
    onnx = pytest.importorskip("onnx")
    quantized = _quantized_graph("x", "y")
    expected = _outputs(quantized, _grid_input())

    removed = ocr_compare.remove_quantization(quantized)

    onnx.checker.check_model(removed)
    assert [node.op_type for node in removed.graph.node] == ["Conv", "Add"]
    assert [value.name for value in removed.graph.input] == ["x"]
    assert [value.name for value in removed.graph.output] == ["y"]
    assert {weight.name for weight in removed.graph.initializer} == {"w", "b"}
    assert {weight.data_type for weight in removed.graph.initializer} == {onnx.TensorProto.FLOAT}
    assert np.abs(_outputs(removed, _grid_input()) - expected).max() <= _OUTPUT_STEP * 1.001


def test_a_stored_weight_is_dequantized_along_its_axis_and_for_every_reader():
    onnx = pytest.importorskip("onnx")
    from onnx import helper, numpy_helper

    # One weight with two dequantizations: per column with a zero point, and as a whole.
    stored = np.array([[1, 2], [3, 250]], dtype=np.uint8)
    nodes = [
        helper.make_node("DequantizeLinear", ["q", "s", "z"], ["a"], axis=1),
        helper.make_node("DequantizeLinear", ["q", "t"], ["b"]),
        helper.make_node("Add", ["a", "b"], ["sum"]),
        helper.make_node("Add", ["x", "sum"], ["y"]),
    ]
    weights = [
        _tensor("q", stored, np.uint8),
        _tensor("s", [0.5, 2.0], np.float32),
        _tensor("z", [1, 2], np.uint8),
        _tensor("t", 3.0, np.float32),
    ]
    removed = ocr_compare.remove_quantization(_model(nodes, weights, "x", "y", ([2, 2], [2, 2])))

    onnx.checker.check_model(removed)
    values = {weight.name: numpy_helper.to_array(weight) for weight in removed.graph.initializer}
    np.testing.assert_array_equal(values["a"], np.array([[0, 0], [1, 496]], dtype=np.float32))
    np.testing.assert_array_equal(values["b"], stored.astype(np.float32) * 3)
    assert set(values) == {"a", "b"}


def test_an_output_of_the_graph_keeps_its_name_when_its_source_cannot_take_it():
    onnx = pytest.importorskip("onnx")
    from onnx import helper

    # The pair quantizes the input of the graph, which keeps its own name.
    nodes = [
        helper.make_node("QuantizeLinear", ["x", "s"], ["xq"]),
        helper.make_node("DequantizeLinear", ["xq", "s"], ["y"]),
    ]
    model = _model(nodes, [_tensor("s", 0.5, np.float32)], "x", "y", ([2], [2]))

    removed = ocr_compare.remove_quantization(model)

    onnx.checker.check_model(removed)
    assert [(node.op_type, list(node.input), list(node.output)) for node in removed.graph.node] == [
        ("Identity", ["x"], ["y"])
    ]
    assert not removed.graph.initializer


def test_the_fp16_form_keeps_fp32_at_its_ends():
    onnx = pytest.importorskip("onnx")
    pytest.importorskip("onnxruntime")
    removed = ocr_compare.remove_quantization(_quantized_graph("x", "y"))
    expected = _outputs(removed, _grid_input())

    half = ocr_compare.half_precision(removed)

    onnx.checker.check_model(half)
    ends = [*half.graph.input, *half.graph.output]
    assert {value.type.tensor_type.elem_type for value in ends} == {onnx.TensorProto.FLOAT}
    assert [value.name for value in ends] == ["x", "y"]
    assert {weight.data_type for weight in half.graph.initializer} == {onnx.TensorProto.FLOAT16}
    np.testing.assert_allclose(_outputs(half, _grid_input()), expected, atol=0.01)


@pytest.mark.parametrize(
    "change",
    ["another node reads", "another node reads too", "the graph gives it", "another scale", "not a stored weight"],
)
def test_an_unexpected_use_of_a_quantized_value_is_an_error(change):
    onnx = pytest.importorskip("onnx")
    from onnx import TensorProto, helper

    model = _quantized_graph("x", "y")
    nodes = {node.output[0]: node for node in model.graph.node}
    if change == "another node reads":
        nodes["c1"].op_type = "Identity"
        del nodes["c1"].input[1:]
    elif change == "another node reads too":
        model.graph.node.append(helper.make_node("Identity", ["cq"], ["copy"]))
    elif change == "the graph gives it":
        model.graph.output.append(helper.make_tensor_value_info("cq", TensorProto.UINT8, None))
    elif change == "another scale":
        nodes["c1"].input[1] = "y_s"
    else:
        nodes["w"].input[0] = "x"

    with pytest.raises(DequantizeError):
        ocr_compare.remove_quantization(model)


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
    (folder / "det.onnx").write_bytes(_float_graph("cur_det_in", "cur_det_out").SerializeToString())
    (folder / "rec.onnx").write_bytes(_float_graph("cur_rec_in", "cur_rec_out").SerializeToString())
    (folder / "rec_dict.txt").write_bytes("x\ny\n中\n".encode())
    for name in ("LICENSE", "NOTICE", "parity.jsonl"):
        (folder / name).write_bytes(name.encode())
    return folder


def test_the_packs_name_the_right_hashes_and_characters(tmp_path):
    onnx = pytest.importorskip("onnx")
    pytest.importorskip("onnxruntime")
    current = _current_pack(tmp_path / "current")
    sumo = tmp_path / "sumo"
    sumo.mkdir()
    (sumo / "det.onnx").write_bytes(_quantized_graph("sumo_det_in", "sumo_det_out").SerializeToString())
    (sumo / "rec.onnx").write_bytes(_quantized_graph("sumo_rec_in", "sumo_rec_out").SerializeToString())
    (sumo / "rec.classes.json").write_text(json.dumps(["", "a", "ç", " "]), encoding="utf-8")

    summary = ocr_compare.make_packs(current, sumo, tmp_path / "packs")
    ocr_compare.make_packs(current, sumo, tmp_path / "again")

    expected = {
        "current": ("cur", "cur", 2000, 0.5),
        "current-1280": ("cur", "cur", 1280, 0.5),
        "sumo": ("sumo", "sumo", 2000, 0.85),
        "sumo-1280": ("sumo", "sumo", 1280, 0.85),
        "sumo-det": ("sumo", "cur", 2000, 0.5),
        "sumo-rec": ("cur", "sumo", 2000, 0.85),
        "sumo-050": ("sumo", "sumo", 2000, 0.5),
    }
    floating = {
        "sumo-fp32": ("sumo", "fp32"),
        "sumo-fp16": ("sumo", "fp16"),
        "current-fp16": ("current", "fp16"),
    }
    assert sorted(path.name for path in (tmp_path / "packs").iterdir()) == sorted([*expected, *floating])
    assert list(summary) == [*expected, *floating]
    files = sorted(path.relative_to(tmp_path / "packs") for path in (tmp_path / "packs").rglob("*"))
    for file in files:
        if (tmp_path / "packs" / file).is_file():
            assert (tmp_path / "packs" / file).read_bytes() == (tmp_path / "again" / file).read_bytes(), file
    for arm, (base, precision) in floating.items():
        pack = tmp_path / "packs" / arm
        model = json.loads((pack / "model.json").read_text(encoding="utf-8"))
        wanted = json.loads((tmp_path / "packs" / base / "model.json").read_text(encoding="utf-8"))
        wanted["id"] = f"ocr/{arm}"
        for component, file in zip(wanted["components"], ("det.onnx", "rec.onnx"), strict=True):
            payload = (pack / file).read_bytes()
            component["variants"][0].update(
                variant_id=f"{precision}-cpu",
                precision=precision,
                files=[{"path": file, "bytes": len(payload), "sha256": hashlib.sha256(payload).hexdigest()}],
            )
            graph = onnx.load(pack / file)
            onnx.checker.check_model(graph)
            assert not _quantization_steps(graph)
            stem = f"{expected[base][0]}_{file[:3]}"
            assert ocr_compare.graph_names(pack / file) == (f"{stem}_in", f"{stem}_out")
            ends = [graph.graph.input[0], graph.graph.output[0]]
            assert {value.type.tensor_type.elem_type for value in ends} == {onnx.TensorProto.FLOAT}
            stored = onnx.TensorProto.FLOAT16 if precision == "fp16" else onnx.TensorProto.FLOAT
            assert {weight.data_type for weight in graph.graph.initializer} == {stored}
        # Everything else is as in the pack it is made from.
        assert model == wanted
        for name in ("rec_dict.txt", "LICENSE", "NOTICE", "parity.jsonl"):
            assert (pack / name).read_bytes() == (tmp_path / "packs" / base / name).read_bytes()
        assert summary[arm]["characters"] == summary[base]["characters"]
        assert summary[arm]["model_bytes"] == sum((pack / name).stat().st_size for name in ("det.onnx", "rec.onnx"))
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


def test_the_texts_from_the_card_are_compared_with_the_processor(tmp_path):
    pages = _pages(tmp_path / "pages", count=3)
    runs = tmp_path / "runs"
    for arm in ("card-sumo-fp16", "current", "card-current", "sumo-fp32"):
        _run(runs, arm, pages)
    report = ocr_compare.score(pages, runs, processes=1, draws=10)
    assert [(row["arm"], row["base"]) for row in report["comparisons"]] == [
        ("sumo-fp32", "current"),
        ("card-current", "current"),
        ("card-sumo-fp16", "current"),
    ]
    _run(runs, "card-other", pages)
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
