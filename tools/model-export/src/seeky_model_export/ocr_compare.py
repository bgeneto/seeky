"""Pages with known text, packs, and scores for the OCR model comparison.

Plan 2026-12-27-ocr-model-comparison. Run as
``python -m seeky_model_export.ocr_compare <command> --workspace <dir>``. The
workspace lies outside every Git worktree and holds the downloads, the pages,
and the packs. No page and no text goes into the repository; ``score`` gives
numbers only.

The order of use: ``fetch``, ``packs``, ``pages``; then ``seeky-bench ocr
--text-dir <runs>/<arm>/<set>`` for each arm and set (and ``authors``); then
``score``. The texts of an arm from the graphics card go to ``card-<arm>``.
"""

from __future__ import annotations

import argparse
import copy
import importlib.util
import io
import json
import os
import shutil
import sys
import unicodedata
import zipfile
import zlib
from collections import Counter
from collections.abc import Callable, Iterator, Mapping, Sequence
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

from .artifacts import (
    ArtifactError,
    download_file,
    ensure_external_workspace,
    failure_reason,
    load_json,
    sha256_file,
    write_json,
)
from .data import DataError, strip_gutenberg
from .metrics import (
    character_error_rate,
    normalize_ocr_text,
    strip_diacritics,
    word_error_rate,
)
from .ocr_data import (
    FONT_ARCHIVE_SHA256,
    FONT_SIZE,
    FONT_URL,
    LINE_HEIGHT,
    MARGIN_BOTTOM,
    MARGIN_TOP,
    MARGIN_X,
    PAGE_HEIGHT,
    PAGE_WIDTH,
    OcrDataError,
    normalized_paragraphs,
)


class CompareError(RuntimeError):
    """An input of the comparison is missing or malformed."""


# ---------------------------------------------------------------------------
# fetch
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class Download:
    """A file under ``<workspace>/downloads``, its source, and its hash."""

    path: str
    url: str
    sha256: str


_SUMO = "https://huggingface.co/docsumo/sumoOCR-tiny/resolve/09471fb1612668491f9904a14e0407e76d7aaae8/"
_XFUND = "https://github.com/doc-analysis/XFUND/releases/download/v1.0/"
_FUNSD = "https://guillaumejaume.github.io/FUNSD/dataset.zip"
_GUTENBERG = "https://www.gutenberg.org/cache/epub/{0}/pg{0}.txt"
_FONT_ARCHIVE = "fonts/dejavu-fonts-ttf-2.37.zip"

_SUMO_FILES = {
    "LICENSE": "a0364a138c8080394709350b6f229282cfd39c96c51a50b642dfe62983a0cf25",
    "NOTICE": "73aa67a6fd7f713c4860f4f1ac8be2c87536064b8472305156fde88f0ec4ad20",
    "sumoocr/__init__.py": "bc12c42a78309d5a6f5156f12961bdc2b70328e2cfd1e4e05ed5e2cba5777cc2",
    "sumoocr/backend.py": "e58559d3131ec0805cd0f28855d48638a14742256399928aa9a5eb2499e2c391",
    "sumoocr/det.py": "51969fc2260694d2790b8d0acab97ca0ab069d910bf3c3dc8a577e773755e4a4",
    "sumoocr/ocr.py": "164cfba5526a0985645b4d7b2a035c6b5c6c18693aa410157f147163834658a5",
    "sumoocr/rec.py": "a2d0563a6c9402452d16cd6f0001edaea363a6e48f515193d36b6a03966bbcfd",
    "sumoocr/models/config.json": "13bd7314454407e72f927a9d1fbe2cea20b1d2b92087bba9e6419df6b7aeceec",
    "sumoocr/models/det.onnx": "78bed24595282cb897e1cd51e09fb620b85a0f8a7551d81cd640c49e933bf86e",
    "sumoocr/models/rec.classes.json": "f0535c555ba12fea4620ebcaf6fa44d84f7870322db28645d59bfd5292c8aeaa",
    "sumoocr/models/rec.onnx": "8db35a6113fab67651cda4f146899ca8fc4a0475d95f324b03964ec6519d2d2d",
}
_XFUND_FILES = {
    "de.val.json": "c51f7b1de2622ec404ac46a457bcf3dad57894df45962b3a2b23608a66c9f230",
    "de.val.zip": "13dd9929bf6854a4c6a97889c277358b803609043a1e35335a8e2a1ac3f3eccc",
    "es.val.json": "780acc900d7996210819ed4a205b32f64bc0e4ee3d1088de0e8e67fa7fe4139d",
    "es.val.zip": "8c0994e9132396d80175da9261dba5c3cb4f8083139b92c02bd30b4e5401aa0c",
    "fr.val.json": "67f031aff9be4df9563dd3ef820e95ef9e62a25b8a6b1a22b4f247c60ea2356c",
    "fr.val.zip": "596857f8b51ed827b0c7ef2160eeb05bfd3cf15de9edc9e53ef547834e8f39b0",
    "it.val.json": "3a3d505790607b7cf3e2c581c29ba317abec9a4059f04f378cbb8c3fba47bb7a",
    "it.val.zip": "4e2232d9abb562bbd2b394cf8a2932ceda20f7402eeb61a7ef65859bbead9d16",
    "pt.val.json": "10fd07ef1d9f66b0d72e55cb329a0172eee408d62e6f1dd271e1ff1a95a06c7b",
    "pt.val.zip": "4c50146dfa75afa3dcacf4c850fb54359bf28e221ffb779eb4957c4d226535f6",
}
# Public-domain books of Project Gutenberg: number, hash, and the first
# paragraph of the body (before it: contents, credits, and front matter).
_BOOKS = {
    "pt": (55752, "6f05c91043ba024f4e7e9c7a06ea503e577453516fd52dafe081d61cc6593f98", 0),
    "en": (35, "2892e919000e17c83e1dac51b30f4675db50536b644d7579fe8a89bb399a9bdc", 1),
    "es": (2000, "8a3738c61aa507f2319fad526a886c2de74c17c7ba1d64726c53d3591fa62321", 112),
    "fr": (17489, "a5de514ba7b9f2e1790e7e259c4e8b7a35ae1d29e4bf9a5f8767039c58b80503", 6),
    "de": (22367, "359d3f5983c812393f4bd7ee49a350ffffc7d476015e58d6b84b6c848dd2b0e9", 1),
}

DOWNLOADS: tuple[Download, ...] = (
    *(Download(f"sumo/{name}", _SUMO + name, digest) for name, digest in _SUMO_FILES.items()),
    *(Download(f"xfund/{name}", _XFUND + name, digest) for name, digest in _XFUND_FILES.items()),
    Download("funsd/dataset.zip", _FUNSD, "c31735649e4f441bcbb4fd0f379574f7520b42286e80b01d80b445649d54761f"),
    *(
        Download(f"books/{language}.txt", _GUTENBERG.format(number), digest)
        for language, (number, digest, _) in _BOOKS.items()
    ),
    Download(_FONT_ARCHIVE, FONT_URL, FONT_ARCHIVE_SHA256),
)


def _is_there(workspace: Path, item: Download) -> bool:
    target = workspace / "downloads" / item.path
    return target.is_file() and sha256_file(target) == item.sha256


def fetch(workspace: Path, downloads: Sequence[Download] = DOWNLOADS) -> dict[str, int]:
    """Download what is not there with the right hash; refuse any other hash."""
    counts = {"downloaded": 0, "present": 0}
    for item in downloads:
        if _is_there(workspace, item):
            counts["present"] += 1
            continue
        download_file(item.url, workspace / "downloads" / item.path, expected_sha256=item.sha256)
        counts["downloaded"] += 1
    return counts


# ---------------------------------------------------------------------------
# packs
# ---------------------------------------------------------------------------

# Arm: detector, recognizer, longest side of the page, lowest score of a line.
ARMS: dict[str, tuple[str, str, int, float]] = {
    "current": ("current", "current", 2000, 0.5),
    "current-1280": ("current", "current", 1280, 0.5),
    "sumo": ("sumo", "sumo", 2000, 0.85),
    "sumo-1280": ("sumo", "sumo", 1280, 0.85),
    "sumo-det": ("sumo", "current", 2000, 0.5),
    "sumo-rec": ("current", "sumo", 2000, 0.85),
    "sumo-050": ("sumo", "sumo", 2000, 0.5),
}
# Arm in floating point: the arm it is made from, and its number format.
FLOAT_ARMS: dict[str, tuple[str, str]] = {
    "sumo-fp32": ("sumo", "fp32"),
    "sumo-fp16": ("sumo", "fp16"),
    "current-fp16": ("current", "fp16"),
}
# The arms that also read the pages on the graphics card.
CARD_ARMS = tuple(f"card-{arm}" for arm in ("current", "sumo", *FLOAT_ARMS))


def _protobuf_fields(data: bytes) -> Iterator[tuple[int, Any]]:
    """The fields of one protobuf message: number, and integer or bytes."""
    position = 0

    def varint() -> int:
        nonlocal position
        value = shift = 0
        while True:
            byte = data[position]
            position += 1
            value |= (byte & 127) << shift
            shift += 7
            if byte < 128:
                return value

    while position < len(data):
        key = varint()
        wire = key & 7
        if wire == 0:
            yield key >> 3, varint()
            continue
        if wire == 2:
            length = varint()
        elif wire in (1, 5):
            length = 8 if wire == 1 else 4
        else:
            raise CompareError("the model file is not a protobuf this tool reads")
        yield key >> 3, data[position : position + length]
        position += length


def graph_names(path: Path) -> tuple[str, str]:
    """The names of the one input and the one output of an ONNX graph."""
    # ModelProto.graph = 7; GraphProto.initializer = 5, input = 11, output = 12;
    # TensorProto.name = 8; ValueInfoProto.name = 1.
    graph = next((value for number, value in _protobuf_fields(path.read_bytes()) if number == 7), None)
    if graph is None:
        raise CompareError("the model file has no graph")
    fields = list(_protobuf_fields(graph))

    def named(message: bytes, name_field: int) -> str:
        return next((value for number, value in _protobuf_fields(message) if number == name_field), b"").decode()

    weights = {named(value, 8) for number, value in fields if number == 5}
    inputs = [name for name in (named(v, 1) for n, v in fields if n == 11) if name not in weights]
    outputs = [named(value, 1) for number, value in fields if number == 12]
    if len(inputs) != 1 or len(outputs) != 1:
        raise CompareError("the model must have one input and one output")
    return inputs[0], outputs[0]


def _entry(path: Path) -> dict[str, Any]:
    return {"path": path.name, "bytes": path.stat().st_size, "sha256": sha256_file(path)}


def remove_quantization(model: Any) -> Any:
    """The ONNX model without its quantization steps, changed in place.

    A dequantized weight becomes a FP32 weight. A quantization and the
    dequantizations that undo it go away, so their readers take its input.
    Any other use of a quantized value is refused.
    """
    from onnx import helper, numpy_helper

    graph = model.graph
    if any(attribute.HasField("g") or attribute.graphs for node in graph.node for attribute in node.attribute):
        raise CompareError("a graph inside the graph is not supported")
    weights = {weight.name: weight for weight in graph.initializer}
    outputs = [value.name for value in graph.output]
    quantizations = {node.output[0]: node for node in graph.node if node.op_type == "QuantizeLinear"}
    unread = set(quantizations)

    def stored(name: str) -> np.ndarray:
        if name not in weights:
            raise CompareError("a quantization step needs a value that is not a stored weight")
        return numpy_helper.to_array(weights[name])

    def steps(node: Any) -> tuple[np.ndarray, np.ndarray, int]:
        """The scale, the zero point, and the axis of a quantization step."""
        scale = stored(node.input[1])
        zero = stored(node.input[2]) if len(node.input) > 2 and node.input[2] else np.zeros(scale.shape, np.int32)
        axis = next((attribute.i for attribute in node.attribute if attribute.name == "axis"), 1)
        if scale.ndim > 1 or zero.shape != scale.shape:
            raise CompareError("a quantization step is neither per tensor nor per axis")
        return scale, zero, axis

    def dequantized(node: Any) -> np.ndarray:
        values = stored(node.input[0])
        scale, zero, axis = steps(node)
        if values.dtype not in (np.int8, np.uint8, np.int32):
            raise CompareError("a dequantized weight is not INT8, UINT8, or INT32")
        if scale.ndim:
            if not -values.ndim <= axis < values.ndim or values.shape[axis] != scale.size:
                raise CompareError("the scales of a weight do not fit its axis")
            shape = [1] * values.ndim
            shape[axis] = scale.size
            scale, zero = scale.reshape(shape), zero.reshape(shape)
        difference = (values.astype(np.int64) - zero.astype(np.int64)).astype(np.float32)
        return np.asarray(difference * scale.astype(np.float32), dtype=np.float32)

    kept, floats = [], []
    replaced: dict[str, str] = {}
    for node in graph.node:
        read = set(node.input[1:] if node.op_type == "DequantizeLinear" else node.input)
        if read & set(quantizations):
            raise CompareError(f"a quantized value is read by {node.op_type}, not by its dequantization")
        if node.op_type == "QuantizeLinear":
            continue
        if node.op_type != "DequantizeLinear":
            kept.append(node)
            continue
        quantization = quantizations.get(node.input[0])
        if quantization is None:
            floats.append(numpy_helper.from_array(dequantized(node), node.output[0]))
            continue
        (scale, zero, axis), (other_scale, other_zero, other_axis) = steps(quantization), steps(node)
        same = np.array_equal(scale, other_scale) and np.array_equal(zero, other_zero)
        if not same or (scale.ndim and axis != other_axis):
            raise CompareError("a dequantization does not undo its quantization")
        replaced[node.output[0]] = quantization.input[0]
        unread.discard(node.input[0])
    if unread or set(quantizations) & set(outputs):
        raise CompareError("a quantization has no dequantization, or the graph gives its value")

    def resolve(name: str) -> str:
        while name in replaced:
            name = replaced[name]
        return name

    # An output of the graph keeps its name: its producer takes it, or a copy.
    produced = {name for node in kept for name in node.output}
    renamed: dict[str, str] = {}
    copies = []
    for output in outputs:
        if output not in replaced:
            continue
        source = resolve(output)
        if source in produced and source not in outputs and source not in renamed:
            renamed[source] = output
        else:
            source = renamed.get(source, source)
            copies.append(helper.make_node("Identity", [source], [output], name=f"{output}_copy"))
    for node in kept:
        for names in (node.input, node.output):
            resolved = [resolve(name) for name in names]
            names[:] = [renamed.get(name, name) for name in resolved]
    graph.ClearField("node")
    graph.node.extend([*kept, *copies])

    used = {name for node in graph.node for name in node.input} | set(outputs)
    initializers = [weight for weight in (*graph.initializer, *floats) if weight.name in used]
    dropped = set(weights) - {weight.name for weight in initializers}
    graph.ClearField("initializer")
    graph.initializer.extend(initializers)
    inputs = [value for value in graph.input if value.name not in dropped]
    graph.ClearField("input")
    graph.input.extend(inputs)
    alive = {value.name for value in (*inputs, *initializers)}
    alive.update(name for node in graph.node for name in node.output)
    infos = [value for value in graph.value_info if value.name in alive]
    graph.ClearField("value_info")
    graph.value_info.extend(infos)
    return model


def half_precision(model: Any) -> Any:
    """The FP32 model in FP16, with FP32 at its inputs and outputs."""
    from onnxruntime.transformers.float16 import convert_float_to_float16
    from onnxruntime.transformers.onnx_model import OnnxModel

    # A weight that is also listed as an input would stay in FP32, behind a cast.
    weights = {weight.name for weight in model.graph.initializer}
    inputs = [value for value in model.graph.input if value.name not in weights]
    model.graph.ClearField("input")
    model.graph.input.extend(inputs)
    model = convert_float_to_float16(model, keep_io_types=True)
    # The converter puts its casts at the end of the graph.
    OnnxModel.graph_topological_sort(model.graph)
    return model


def _write_float_model(path: Path, quantized: bool, precision: str) -> None:
    """Replace the model file by its form in floating point."""
    import onnx

    model = onnx.load(path)
    if quantized:
        model = remove_quantization(model)
    if precision == "fp16":
        model = half_precision(model)
    onnx.checker.check_model(model)
    onnx.save(model, path)


def _write_manifest(pack: Path, model: Mapping[str, Any]) -> None:
    (pack / "model.json").write_text(
        json.dumps(model, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n"
    )


def _pack_summary(pack: Path) -> dict[str, Any]:
    characters = (pack / "rec_dict.txt").read_bytes().decode("utf-8").splitlines()
    return {
        "characters": len(characters),
        "model_bytes": (pack / "det.onnx").stat().st_size + (pack / "rec.onnx").stat().st_size,
    }


def make_packs(current: Path, sumo: Path, out: Path) -> dict[str, dict[str, Any]]:
    """One pack per arm from the current pack and the files of SumoOCR.

    The arms in floating point are made from the files of another arm.
    """
    base = load_json(current / "model.json")
    classes = load_json(sumo / "rec.classes.json")
    # The engine adds the blank (first) and the space (last) itself.
    if classes[-1] != " " or any(not item or "\n" in item or "\r" in item for item in classes[1:-1]):
        raise CompareError("the SumoOCR classes are not blank, characters, and space")
    summary = {}
    for arm, (det, rec, side, score) in ARMS.items():
        pack = out / arm
        shutil.rmtree(pack, ignore_errors=True)
        pack.mkdir(parents=True)
        for name in ("LICENSE", "NOTICE", "parity.jsonl"):
            shutil.copyfile(current / name, pack / name)
        model = copy.deepcopy(base)
        model["id"] = f"ocr/{arm}"
        model["revision"] = "trial"
        components = {component["name"]: component for component in model["components"]}
        detector, recognizer = components["det"], components["rec"]

        shutil.copyfile((sumo if det == "sumo" else current) / "det.onnx", pack / "det.onnx")
        detector["ocr"]["page_max_side"] = side
        if det == "sumo":
            preprocessing = detector["image_preprocessing"]
            preprocessing["mean"] = [0.5] * 3
            preprocessing["std"] = [0.5] * 3
            preprocessing["recipe_id"] = "sumo-det"
            detector["ocr"].update(binarize_threshold=0.3, box_threshold=0.4, unclip_ratio=1.6)

        if rec == "sumo":
            shutil.copyfile(sumo / "rec.onnx", pack / "rec.onnx")
            (pack / "rec_dict.txt").write_bytes(("\n".join(classes[1:-1]) + "\n").encode("utf-8"))
            recognizer["image_preprocessing"]["height"] = 40
            recognizer["image_preprocessing"]["recipe_id"] = "sumo-rec"
        else:
            for name in ("rec.onnx", "rec_dict.txt"):
                shutil.copyfile(current / name, pack / name)
        recognizer["ocr"]["min_line_score"] = score
        recognizer["ocr"]["dictionary"] = _entry(pack / "rec_dict.txt")

        for component, file, owner in ((detector, "det.onnx", det), (recognizer, "rec.onnx", rec)):
            variant = component["variants"][0]
            variant["files"] = [_entry(pack / file)]
            input_name, output_name = graph_names(pack / file)
            component["io"]["inputs"][0]["name"] = input_name
            component["io"]["outputs"][0]["name"] = output_name
            if owner == "sumo":
                variant.update(precision="int8_static_qdq", variant_id="int8-cpu")
        _write_manifest(pack, model)
        summary[arm] = _pack_summary(pack)

    for arm, (source, precision) in FLOAT_ARMS.items():
        pack = out / arm
        shutil.rmtree(pack, ignore_errors=True)
        shutil.copytree(out / source, pack)
        model = load_json(pack / "model.json")
        model["id"] = f"ocr/{arm}"
        for component in model["components"]:
            variant = component["variants"][0]
            file = variant["files"][0]["path"]
            _write_float_model(pack / file, variant["precision"] == "int8_static_qdq", precision)
            variant["files"] = [_entry(pack / file)]
            variant.update(precision=precision, variant_id=f"{precision}-cpu")
        _write_manifest(pack, model)
        summary[arm] = _pack_summary(pack)
    return summary


# ---------------------------------------------------------------------------
# pages
# ---------------------------------------------------------------------------

SEED = 20261227
LANGUAGES = ("pt", "en", "es", "fr", "de")
PRINT_SETS = ("print-clean", "print-scan", "print-poor")
FORM_LANGUAGES = ("pt", "es", "fr", "de", "it", "en")
FORM_SETS = tuple(f"forms-{language}" for language in FORM_LANGUAGES)
SETS = PRINT_SETS + FORM_SETS
PAGES_PER_SET = 8
ENERGY_STEP = 14
MAX_WORD = 60
FONT_FILES = ("DejaVuSerif.ttf", "DejaVuSans.ttf", "DejaVuSansCondensed.ttf")
IMAGE_SUFFIXES = (".jpg", ".jpeg", ".png")


@dataclass(frozen=True)
class Profile:
    """How a printed page is made worse."""

    dpi: int
    skew_degrees: float
    blur_radius: float
    noise_sigma: float
    black: int
    white: int
    jpeg_quality: int


PROFILES = {
    "print-scan": Profile(200, 1.0, 0.6, 5.0, 0, 255, 60),
    "print-poor": Profile(150, 2.0, 0.9, 12.0, 60, 205, 35),
}


def degrade(page: Image.Image, name: str, seed: Sequence[int]) -> bytes:
    """A 300 dpi page as a gray, skewed, blurred, noisy JPEG of a scan."""
    profile = PROFILES[name]
    rng = np.random.default_rng([SEED, *seed])
    angle = float(rng.uniform(-profile.skew_degrees, profile.skew_degrees))
    gray = page.convert("L").rotate(angle, resample=Image.Resampling.BICUBIC, fillcolor=255)
    size = (round(page.width * profile.dpi / 300), round(page.height * profile.dpi / 300))
    gray = gray.resize(size, Image.Resampling.LANCZOS)
    gray = gray.filter(ImageFilter.GaussianBlur(profile.blur_radius))
    pixels = np.asarray(gray, dtype=np.float32)
    pixels = profile.black + pixels * ((profile.white - profile.black) / 255.0)
    pixels = pixels + rng.normal(0.0, profile.noise_sigma, pixels.shape)
    noisy = Image.fromarray(np.clip(np.rint(pixels), 0, 255).astype(np.uint8))
    buffer = io.BytesIO()
    noisy.save(buffer, format="JPEG", quality=profile.jpeg_quality, dpi=(profile.dpi, profile.dpi))
    return buffer.getvalue()


def layout_pages(
    paragraphs: Sequence[Sequence[str]],
    fits: Callable[[str, int], bool],
    count: int,
    rows: int,
) -> list[list[tuple[int, str]]]:
    """Consecutive pages of a book: the row and the text of each line.

    ``fits(line, page)`` says whether the line fits the width in the font of
    that page. A paragraph is followed by an empty row, and it goes on at the
    top of the next page.
    """
    pages = []
    paragraph = word = 0
    for page in range(count):
        lines: list[tuple[int, str]] = []
        row = 0
        while row < rows and paragraph < len(paragraphs):
            words = paragraphs[paragraph]
            line = words[word]
            word += 1
            while word < len(words) and fits(f"{line} {words[word]}", page):
                line = f"{line} {words[word]}"
                word += 1
            lines.append((row, line))
            row += 1
            if word == len(words):
                paragraph, word, row = paragraph + 1, 0, row + 1
        if row < rows:
            raise CompareError("the book has too little text for the pages")
        pages.append(lines)
    return pages


def _glyph(font: ImageFont.FreeTypeFont, character: str) -> bytes:
    image = Image.new("L", (3 * FONT_SIZE, 2 * FONT_SIZE), 0)
    ImageDraw.Draw(image).text((FONT_SIZE, 0), character, fill=255, font=font)
    return image.tobytes()


def _printable(fonts: Sequence[ImageFont.FreeTypeFont]) -> Callable[[str], bool]:
    """Whether every font has a glyph for a character."""
    missing = [_glyph(font, "\U0010fffd") for font in fonts]
    known: dict[str, bool] = {" ": True}

    def has(character: str) -> bool:
        if character not in known:
            known[character] = not unicodedata.category(character).startswith("C") and all(
                _glyph(font, character) != box for font, box in zip(fonts, missing)
            )
        return known[character]

    return has


def _paragraphs(text_path: Path, first: int, has: Callable[[str], bool]) -> list[list[str]]:
    body = strip_gutenberg(text_path.read_text(encoding="utf-8-sig"))
    kept = []
    for paragraph in normalized_paragraphs(body)[first:]:
        paragraph = unicodedata.normalize("NFC", paragraph)
        words = paragraph.split()
        if all(map(has, paragraph)) and max(map(len, words)) <= MAX_WORD:
            kept.append(words)
    return kept


def _fonts(workspace: Path) -> list[ImageFont.FreeTypeFont]:
    fonts = []
    with zipfile.ZipFile(workspace / "downloads" / _FONT_ARCHIVE) as archive:
        for name in FONT_FILES:
            payload = io.BytesIO(archive.read(f"dejavu-fonts-ttf-2.37/ttf/{name}"))
            fonts.append(ImageFont.truetype(payload, FONT_SIZE, layout_engine=ImageFont.Layout.BASIC))
    return fonts


def _print_pages(workspace: Path, out: Path) -> None:
    """The three printed sets: each language has other pages in each of them."""
    fonts = _fonts(workspace)
    has = _printable(fonts)
    measure = ImageDraw.Draw(Image.new("L", (1, 1)))
    width = PAGE_WIDTH - 2 * MARGIN_X
    rows = (PAGE_HEIGHT - MARGIN_TOP - MARGIN_BOTTOM) // LINE_HEIGHT
    truth: dict[str, dict[str, str]] = {name: {} for name in PRINT_SETS}
    for name in PRINT_SETS:
        (out / name).mkdir()
    for language_index, language in enumerate(LANGUAGES):
        paragraphs = _paragraphs(
            workspace / "downloads" / "books" / f"{language}.txt", _BOOKS[language][2], has
        )
        pages = layout_pages(
            paragraphs,
            lambda line, page: measure.textlength(line, font=fonts[page % len(fonts)]) <= width,
            count=PAGES_PER_SET * len(PRINT_SETS),
            rows=rows,
        )
        for number, lines in enumerate(pages):
            set_index, page_index = divmod(number, PAGES_PER_SET)
            set_name = PRINT_SETS[set_index]
            image = Image.new("RGB", (PAGE_WIDTH, PAGE_HEIGHT), "white")
            draw = ImageDraw.Draw(image)
            for row, line in lines:
                position = (MARGIN_X, MARGIN_TOP + row * LINE_HEIGHT)
                draw.text(position, line, fill="black", font=fonts[number % len(fonts)])
            if set_name in PROFILES:
                file = f"{language}-{page_index:02d}.jpg"
                seed = (set_index, language_index, page_index)
                (out / set_name / file).write_bytes(degrade(image, set_name, seed))
            else:
                file = f"{language}-{page_index:02d}.png"
                image.save(out / set_name / file, format="PNG", dpi=(300, 300))
            truth[set_name][file] = "\n".join(line for _, line in lines)
    for name in PRINT_SETS:
        write_json(out / name / "truth.json", truth[name])


def _write_forms(folder: Path, forms: Mapping[str, tuple[bytes, str]]) -> None:
    """Images as they are, named so that the order by name is the ordinal."""
    folder.mkdir()
    truth = {}
    for number, source in enumerate(sorted(forms)):
        payload, text = forms[source]
        name = f"page-{number:03d}{Path(source).suffix.lower()}"
        (folder / name).write_bytes(payload)
        truth[name] = text
    write_json(folder / "truth.json", truth)


def _xfund_forms(images: Path, annotations: Path) -> dict[str, tuple[bytes, str]]:
    documents = load_json(annotations)["documents"]
    with zipfile.ZipFile(images) as archive:
        return {
            document["img"]["fname"]: (
                archive.read(document["img"]["fname"]),
                "\n".join(entity["text"] for entity in document["document"]),
            )
            for document in documents
        }


def _funsd_forms(dataset: Path) -> dict[str, tuple[bytes, str]]:
    prefix = "dataset/testing_data/"
    forms = {}
    with zipfile.ZipFile(dataset) as archive:
        for member in archive.namelist():
            if not (member.startswith(prefix + "images/") and member.endswith(".png")):
                continue
            name = member.rsplit("/", 1)[1]
            annotation = json.loads(archive.read(f"{prefix}annotations/{Path(name).stem}.json"))
            forms[name] = (archive.read(member), "\n".join(entity["text"] for entity in annotation["form"]))
    return forms


def energy_list(pages: Mapping[str, Sequence[str]]) -> list[tuple[str, str]]:
    """Every 14th page in the order of set name and file name."""
    ordered = [(set_name, name) for set_name in sorted(pages) for name in sorted(pages[set_name])]
    return ordered[::ENERGY_STEP]


def build_pages(workspace: Path) -> dict[str, int]:
    """All sets under ``<workspace>/pages``, made anew."""
    for item in DOWNLOADS:
        if item.path.split("/")[0] != "sumo" and not _is_there(workspace, item):
            raise CompareError(f"run fetch first: {item.path} is missing or has another hash")
    out = workspace / "pages"
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    _print_pages(workspace, out)
    downloads = workspace / "downloads"
    for language in FORM_LANGUAGES:
        if language == "en":
            forms = _funsd_forms(downloads / "funsd" / "dataset.zip")
        else:
            forms = _xfund_forms(
                downloads / "xfund" / f"{language}.val.zip",
                downloads / "xfund" / f"{language}.val.json",
            )
        _write_forms(out / f"forms-{language}", forms)
    loaded = load_pages(out)
    (out / "energy").mkdir()
    chosen = energy_list({name: [page.name for page in pages] for name, pages in loaded.items()})
    for number, (set_name, name) in enumerate(chosen):
        shutil.copyfile(out / set_name / name, out / "energy" / f"{number:02d}-{set_name}-{name}")
    return {**{name: len(pages) for name, pages in loaded.items()}, "energy": len(chosen)}


# ---------------------------------------------------------------------------
# score
# ---------------------------------------------------------------------------

DRAWS = 10_000
CER_MARGIN = 0.5
F1_MARGIN = 1.0
STRICT_LANGUAGES = ("pt", "en")
JUDGED_LANGUAGES = ("pt", "en", "es", "fr", "de", "it")
METRICS = ("cer", "cer_no_diacritics", "wer", "wer_no_diacritics", "f1", "f1_no_case")


@dataclass(frozen=True)
class Page:
    """One page of a set and its text."""

    name: str
    language: str
    truth: str


def load_pages(pages: Path) -> dict[str, list[Page]]:
    """Every set, its pages in the order in which ``seeky-bench`` reads them."""
    loaded = {}
    for set_name in SETS:
        folder = pages / set_name
        truth = load_json(folder / "truth.json")
        names = sorted(path.name for path in folder.iterdir() if path.suffix.lower() in IMAGE_SUFFIXES)
        if not names or set(names) != set(truth):
            raise CompareError(f"{set_name}: the pictures and truth.json do not match")
        loaded[set_name] = [
            Page(name, name.split("-")[0] if set_name in PRINT_SETS else set_name.split("-")[1], truth[name])
            for name in names
        ]
    return loaded


def load_run(arm: Path, pages: Mapping[str, Sequence[Page]]) -> dict[str, list[str]]:
    """The texts of one arm: ``image-N.txt`` is the Nth picture of its set."""
    texts = {}
    for set_name, expected in pages.items():
        folder = arm / set_name
        wanted = [f"image-{number}.txt" for number in range(1, len(expected) + 1)]
        found = {path.name for path in folder.iterdir()} if folder.is_dir() else set()
        missing, extra = set(wanted) - found, found - set(wanted)
        if missing or extra:
            raise CompareError(f"{arm.name} {set_name}: {len(missing)} texts missing, {len(extra)} extra")
        texts[set_name] = [(folder / name).read_bytes().decode("utf-8") for name in wanted]
    return texts


def words_of(text: str) -> list[str]:
    """NFC, split at white space, punctuation at both ends removed."""
    words = []
    for token in unicodedata.normalize("NFC", text).split():
        start, end = 0, len(token)
        while start < end and unicodedata.category(token[start]).startswith("P"):
            start += 1
        while end > start and unicodedata.category(token[end - 1]).startswith("P"):
            end -= 1
        if end > start:
            words.append(token[start:end])
    return words


def bag_f1(reference: Sequence[str], hypothesis: Sequence[str]) -> float:
    """F1 of two multisets of words; two empty ones are equal."""
    total = len(reference) + len(hypothesis)
    if not total:
        return 1.0
    return 2 * sum((Counter(reference) & Counter(hypothesis)).values()) / total


def inserted_words(reference: Sequence[str], hypothesis: Sequence[str]) -> int:
    """Insertions of the Levenshtein alignment.

    Of the alignments with the lowest cost, the one with the fewest insertions,
    so that the number does not depend on how ties are broken.
    """
    # (cost, insertions) per prefix of the hypothesis.
    previous = [(column, column) for column in range(len(hypothesis) + 1)]
    for row, expected in enumerate(reference, start=1):
        current = [(row, 0)]
        for column, word in enumerate(hypothesis, start=1):
            diagonal, above, left = previous[column - 1], previous[column], current[-1]
            current.append(
                min(
                    (diagonal[0] + (expected != word), diagonal[1]),
                    (above[0] + 1, above[1]),
                    (left[0] + 1, left[1] + 1),
                )
            )
        previous = current
    return previous[-1][1]


def measure_page(task: tuple[str, str, bool, bool]) -> dict[str, float]:
    """The numbers of one page, in percent: reference, text, printed, clean."""
    reference, hypothesis, printed, clean = task
    expected, found = words_of(reference), words_of(hypothesis)
    measured: dict[str, float] = {
        "f1": 100 * bag_f1(expected, found),
        "f1_no_case": 100 * bag_f1([w.casefold() for w in expected], [w.casefold() for w in found]),
        "empty": int(not hypothesis.strip()),
    }
    if printed:
        bare_reference, bare_hypothesis = strip_diacritics(reference), strip_diacritics(hypothesis)
        measured["cer"] = 100 * character_error_rate(reference, hypothesis)
        measured["wer"] = 100 * word_error_rate(reference, hypothesis)
        measured["cer_no_diacritics"] = 100 * character_error_rate(bare_reference, bare_hypothesis)
        measured["wer_no_diacritics"] = 100 * word_error_rate(bare_reference, bare_hypothesis)
    if clean:
        words = normalize_ocr_text(reference).split()
        measured["words"] = len(words)
        measured["inserted"] = inserted_words(words, normalize_ocr_text(hypothesis).split())
    return measured


def _groups(index: Sequence[tuple[str, str]]) -> dict[str, list[int]]:
    """The pages of each group: a set; a language of a printed set; a language
    over the printed sets; all printed pages."""
    groups: dict[str, list[int]] = {}
    for number, (set_name, language) in enumerate(index):
        names = [set_name]
        if set_name in PRINT_SETS:
            names += [f"{set_name}/{language}", "print", f"print/{language}"]
        for name in names:
            groups.setdefault(name, []).append(number)
    return groups


def _values(rows: Sequence[Mapping[str, float]]) -> dict[str, float]:
    values: dict[str, float] = {"pages": len(rows)}
    for metric in METRICS:
        if metric in rows[0]:
            values[metric] = float(np.mean([row[metric] for row in rows]))
    if all("words" in row for row in rows):
        words = sum(row["words"] for row in rows)
        values["inserted_word_rate"] = 100 * sum(row["inserted"] for row in rows) / max(words, 1)
    values["pages_without_text"] = sum(row["empty"] for row in rows)
    return values


def _draws(strata: Sequence[str], group: str, draws: int) -> np.ndarray:
    """Positions of the drawn pages; each stratum keeps its number of pages.

    The seed depends on the group only, so every arm gets the same draws.
    """
    rng = np.random.default_rng([SEED, zlib.crc32(group.encode())])
    columns = []
    for stratum in sorted(set(strata)):
        members = np.array([number for number, name in enumerate(strata) if name == stratum])
        columns.append(members[rng.integers(0, len(members), size=(draws, len(members)))])
    return np.concatenate(columns, axis=1)


def rule_1(differences: Mapping[str, Mapping[str, Mapping[str, float]]]) -> dict[str, Any]:
    """Quality (rule 1 of the plan): CER of the printed pages and F1 of the
    forms, for each language. Portuguese and English: the interval stays above
    the loss. The others fail only when the whole interval lies beyond it."""
    languages = {}
    for language in JUDGED_LANGUAGES:
        strict = language in STRICT_LANGUAGES
        verdict: dict[str, Any] = {
            "rule": "interval above the loss" if strict else "fails when wholly beyond the loss"
        }
        passes = []
        cer = differences.get(f"print/{language}", {}).get("cer")
        if cer is not None:
            # A higher CER is a loss.
            good = cer["high"] < CER_MARGIN if strict else not cer["low"] > CER_MARGIN
            verdict["cer"] = {**cer, "pass": bool(good)}
            passes.append(good)
        f1 = differences.get(f"forms-{language}", {}).get("f1")
        if f1 is not None:
            good = f1["low"] > -F1_MARGIN if strict else not f1["high"] < -F1_MARGIN
            verdict["f1"] = {**f1, "pass": bool(good)}
            passes.append(good)
        if passes:
            verdict["pass"] = bool(all(passes))
            languages[language] = verdict
    return {"languages": languages, "pass": all(row["pass"] for row in languages.values())}


def score(pages: Path, runs: Path, processes: int, draws: int = DRAWS) -> dict[str, Any]:
    """Every arm under ``runs`` on every set, and its differences to ``current``."""
    loaded = load_pages(pages)
    known = (*ARMS, *FLOAT_ARMS, "authors", *CARD_ARMS)
    arms = sorted(path.name for path in runs.iterdir() if path.is_dir())
    if "current" not in arms or not set(arms) <= set(known):
        raise CompareError(f"the runs need the arm current and only these arms: {', '.join(known)}")
    arms.sort(key=known.index)
    index = [(set_name, page.language) for set_name, members in loaded.items() for page in members]
    tasks = []
    for arm in arms:
        texts = load_run(runs / arm, loaded)
        for set_name, members in loaded.items():
            for page, text in zip(members, texts[set_name]):
                tasks.append((page.truth, text, set_name in PRINT_SETS, set_name == "print-clean"))
    if processes > 1:
        with ProcessPoolExecutor(max_workers=processes) as pool:
            measured = list(pool.map(measure_page, tasks))
    else:
        measured = [measure_page(task) for task in tasks]
    rows = {arm: measured[n * len(index) : (n + 1) * len(index)] for n, arm in enumerate(arms)}

    groups = _groups(index)
    values = {
        arm: {group: _values([rows[arm][n] for n in members]) for group, members in groups.items()}
        for arm in arms
    }
    pairs = [(arm, "current") for arm in arms if arm != "current"]
    if {"sumo-1280", "current-1280"} <= set(arms):
        pairs.append(("sumo-1280", "current-1280"))
    drawn = {group: _draws([index[n][0] for n in members], group, draws) for group, members in groups.items()}
    comparisons = []
    for arm, base in pairs:
        differences: dict[str, dict[str, dict[str, float]]] = {}
        for group, members in groups.items():
            differences[group] = {}
            for metric in METRICS:
                if metric not in values[arm][group]:
                    continue
                delta = np.array([rows[arm][n][metric] - rows[base][n][metric] for n in members])
                low, high = np.percentile(delta[drawn[group]].mean(axis=1), [2.5, 97.5])
                differences[group][metric] = {"diff": float(delta.mean()), "low": float(low), "high": float(high)}
        comparisons.append(
            {"arm": arm, "base": base, "differences": differences, "rule_1": rule_1(differences)}
        )
    return {
        "schema": 1,
        "unit": "percent points",
        "bootstrap": {"draws": draws, "seed": SEED, "interval": 0.95, "paired": True},
        "margins": {"cer_points": CER_MARGIN, "f1_points": F1_MARGIN},
        "values": values,
        "comparisons": comparisons,
    }


def _table(header: Sequence[str], rows: Sequence[Sequence[str]]) -> list[str]:
    return [
        "| " + " | ".join(header) + " |",
        "|" + "---|" * len(header),
        *("| " + " | ".join(row) + " |" for row in rows),
        "",
    ]


def _interval(value: Mapping[str, float] | None) -> str:
    if value is None:
        return ""
    return f"{value['diff']:+.2f} [{value['low']:+.2f}, {value['high']:+.2f}]"


_HEADINGS = {
    "cer": "CER",
    "cer_no_diacritics": "CER, no diacritics",
    "wer": "WER",
    "wer_no_diacritics": "WER, no diacritics",
    "f1": "F1",
    "f1_no_case": "F1, no case",
    "inserted_word_rate": "Inserted words",
}


def render_markdown(report: Mapping[str, Any]) -> str:
    """The report as tables. All values are percent or percent points."""
    values, comparisons = report["values"], report["comparisons"]
    lines = [
        "# OCR comparison: scores",
        "",
        "Percent and percent points. Differences: arm minus base, with the 95 % interval of a paired "
        f"bootstrap over pages ({report['bootstrap']['draws']} draws).",
        "",
        "## Rule 1: quality",
        "",
    ]
    rule_rows = []
    for row in comparisons:
        for language, verdict in row["rule_1"]["languages"].items():
            rule_rows.append(
                [
                    row["arm"],
                    row["base"],
                    language,
                    _interval(verdict.get("cer")),
                    _interval(verdict.get("f1")),
                    "pass" if verdict["pass"] else "fail",
                ]
            )
    lines += _table(["Arm", "Base", "Language", "CER (print)", "F1 (forms)", "Result"], rule_rows)
    lines += ["## Values", ""]
    groups = list(next(iter(values.values())))
    value_rows = []
    for group in groups:
        for arm, per_group in values.items():
            row = per_group[group]
            cells = [f"{row[key]:.2f}" if key in row else "" for key in _HEADINGS]
            value_rows.append([group, arm, str(row["pages"]), *cells, str(row["pages_without_text"])])
    lines += _table(["Group", "Arm", "Pages", *_HEADINGS.values(), "Pages without text"], value_rows)
    lines += ["## Differences", ""]
    difference_rows = [
        [group, row["arm"], row["base"], *(_interval(row["differences"][group].get(m)) for m in METRICS)]
        for group in groups
        for row in comparisons
    ]
    lines += _table(["Group", "Arm", "Base", *(_HEADINGS[m] for m in METRICS)], difference_rows)
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# authors
# ---------------------------------------------------------------------------


def _authors_package(workspace: Path) -> Any:
    """The fetched package of the authors, only with the pinned content."""
    for item in DOWNLOADS:
        if item.path.startswith("sumo/") and not _is_there(workspace, item):
            raise CompareError(f"run fetch first: {item.path} is missing or has another hash")
    folder = workspace / "downloads" / "sumo" / "sumoocr"
    spec = importlib.util.spec_from_file_location(
        "sumoocr", folder / "__init__.py", submodule_search_locations=[str(folder)]
    )
    module = importlib.util.module_from_spec(spec)
    # Compiled files of an earlier import could differ from the pinned sources.
    shutil.rmtree(folder / "__pycache__", ignore_errors=True)
    sys.dont_write_bytecode = True
    sys.modules["sumoocr"] = module
    spec.loader.exec_module(module)
    return module


def run_authors(workspace: Path, runs: Path) -> dict[str, int]:
    """The package of the authors with its defaults over every set."""
    pages = workspace / "pages"
    loaded = load_pages(pages)
    target = ensure_external_workspace(runs) / "authors"
    if target.exists() and any(target.rglob("*.txt")):
        raise CompareError("the runs already hold texts of the arm authors")
    reader = _authors_package(workspace).SumoOCR()
    for set_name, members in loaded.items():
        folder = target / set_name
        folder.mkdir(parents=True, exist_ok=True)
        for ordinal, page in enumerate(members, start=1):
            text = reader.read_text(str(pages / set_name / page.name))
            (folder / f"image-{ordinal}.txt").write_bytes(text.encode("utf-8"))
    return {name: len(members) for name, members in loaded.items()}


# ---------------------------------------------------------------------------
# command line
# ---------------------------------------------------------------------------


def _parser() -> argparse.ArgumentParser:
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--workspace", required=True, help="a folder outside every Git worktree")
    parser = argparse.ArgumentParser(prog="ocr_compare", description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("fetch", parents=[common], help="download models, books, forms, and fonts")
    packs = commands.add_parser("packs", parents=[common], help="the manifests of the arms")
    packs.add_argument("--current", required=True, help="the folder of the shipped OCR pack")
    commands.add_parser("pages", parents=[common], help="the sets and their text")
    scores = commands.add_parser("score", parents=[common], help="the tables with intervals")
    scores.add_argument("--runs", required=True, help="<runs>/<arm>/<set>/image-N.txt")
    scores.add_argument("--output", required=True, help="the JSON file")
    scores.add_argument("--markdown", required=True, help="the Markdown file")
    scores.add_argument("--processes", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    authors = commands.add_parser("authors", parents=[common], help="the package of the authors")
    authors.add_argument("--runs", required=True, help="the texts go to <runs>/authors/<set>")
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        workspace = ensure_external_workspace(args.workspace)
        if args.command == "fetch":
            result: Any = fetch(workspace)
        elif args.command == "packs":
            sumo = workspace / "downloads" / "sumo" / "sumoocr" / "models"
            for item in DOWNLOADS:
                if item.path.startswith("sumo/") and not _is_there(workspace, item):
                    raise CompareError(f"run fetch first: {item.path} is missing or has another hash")
            result = make_packs(Path(args.current), sumo, workspace / "packs")
        elif args.command == "pages":
            result = build_pages(workspace)
        elif args.command == "authors":
            result = run_authors(workspace, Path(args.runs))
        else:
            report = score(workspace / "pages", Path(args.runs), args.processes)
            write_json(args.output, report)
            Path(args.markdown).write_text(render_markdown(report), encoding="utf-8", newline="\n")
            result = {f"{row['arm']} against {row['base']}": row["rule_1"]["pass"] for row in report["comparisons"]}
    except (
        ArtifactError,
        CompareError,
        DataError,
        OcrDataError,
        OSError,
        KeyError,
        ValueError,
        zipfile.BadZipFile,
    ) as error:
        print(failure_reason(error), file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
