"""Candidate specification for the v2 export, quantization, parity, and manifest stages.

One JSON document describes a candidate model once, and every stage reads it:
``export`` builds the ONNX graphs, ``quantize`` derives deployment variants,
``parity`` compares them with the fp32 reference, and ``emit-manifest`` writes
the Model Manifest v1 (SPEC-0005 section 4.1).

The module named by the spec is offline candidate code in the external
workspace. It exposes one factory returning a bundle object with the methods a
stage needs:

* ``export(context)`` -> :class:`ExportBundle` (``export``)
* ``tokenize(texts)`` -> ``dict[str, numpy.ndarray]`` (``parity``, ``screen``)
* ``preprocess_image(data)`` -> ``dict[str, numpy.ndarray]`` (vision parity)
* ``decode(outputs)`` -> ``str`` (OCR parity)
* ``rank(queries, documents)`` -> ranked hits (``screen``)

A stage raises :class:`CandidateError` when a method it needs is missing, so a
partial candidate never produces a silent empty artifact.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import re
from dataclasses import dataclass, field
from pathlib import Path
from types import ModuleType
from typing import Any

ROLES = (
    "embedding",
    "rerank",
    "sparse",
    "snippet",
    "ocr_detect",
    "ocr_recognize",
    "ocr_transcribe",
)
MODALITIES = ("text", "image")
PRECISIONS = (
    "fp32",
    "fp16",
    "int8_dynamic",
    "int8_static_qdq",
    "int8_weight_only",
    "int4_matmul_nbits",
    "published_mixed",
)
ATTENTION_MODES = ("eager", "sdpa")
_GRAPH_NAME = re.compile(r"^[a-z][a-z0-9_]{0,63}$")
_TENSOR_DTYPES = ("i64", "i32", "f32", "f16", "bool")
_TENSOR_ROLES = (
    "input_ids",
    "attention_mask",
    "token_type_ids",
    "position_ids",
    "pixel_values",
    "encoder_hidden_states",
    "past_key_values",
    "embeddings",
    "last_hidden_state",
    "logits",
    "sparse_logits",
    "boxes",
    "recognition_logits",
    "present_key_values",
)
_POOLING = ("in_graph", "cls", "mean", "last_token", "none")
_ACTIVATIONS = ("none", "sigmoid", "relu", "log1p_relu")
_PADDING_SIDES = ("right", "left")
_PAIR_FORMATS = ("tokenizer_pair", "concat_with_separator")
_METRICS = ("cosine", "kendall_tau_b", "logit_delta", "exact_text", "cer_delta")


class CandidateError(RuntimeError):
    """A malformed candidate specification or candidate module."""


def _mapping(value: Any, name: str, allowed: tuple[str, ...] | set[str]) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise CandidateError(f"{name} must be an object")
    unknown = sorted(set(value) - set(allowed))
    if unknown:
        raise CandidateError(f"{name} has unknown keys: {', '.join(unknown)}")
    return value


def _string(value: Any, name: str) -> str:
    if not isinstance(value, str) or not value or any(char.isspace() for char in value):
        raise CandidateError(f"{name} must be a non-empty string without whitespace")
    return value


def _optional_string(value: Any, name: str) -> str | None:
    if value is None:
        return None
    if not isinstance(value, str):
        raise CandidateError(f"{name} must be a string or null")
    return value


def _integer(value: Any, name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int):
        raise CandidateError(f"{name} must be an integer")
    return value


def _positive(value: Any, name: str) -> int:
    result = _integer(value, name)
    if result <= 0:
        raise CandidateError(f"{name} must be positive")
    return result


def _boolean(value: Any, name: str) -> bool:
    if not isinstance(value, bool):
        raise CandidateError(f"{name} must be a boolean")
    return value


def _choice(value: Any, name: str, options: tuple[str, ...]) -> str:
    if value not in options:
        raise CandidateError(f"{name} must be one of: {', '.join(options)}")
    return value


def _sequence(value: Any, name: str) -> list[Any]:
    if not isinstance(value, list):
        raise CandidateError(f"{name} must be a list")
    return value


@dataclass(frozen=True)
class TensorSpec:
    """One ONNX graph input or output."""

    name: str
    dtype: str
    role: str

    @staticmethod
    def parse(value: Any, name: str) -> TensorSpec:
        raw = _mapping(value, name, ("name", "dtype", "role"))
        return TensorSpec(
            name=_string(raw.get("name"), f"{name}.name"),
            dtype=_choice(raw.get("dtype"), f"{name}.dtype", _TENSOR_DTYPES),
            role=_choice(raw.get("role"), f"{name}.role", _TENSOR_ROLES),
        )

    def as_manifest(self) -> dict[str, str]:
        return {"name": self.name, "dtype": self.dtype, "role": self.role}


@dataclass(frozen=True)
class TokenizerSpec:
    """Tokenizer metadata copied into the manifest (SPEC-0005 R5)."""

    revision: str
    files: tuple[str, ...]
    padding_side: str
    pad_id: int
    bos_id: int | None
    eos_id: int | None
    max_tokens: int
    add_special_tokens: bool
    pair_format: str | None

    @staticmethod
    def parse(value: Any, name: str) -> TokenizerSpec:
        raw = _mapping(
            value,
            name,
            (
                "revision",
                "files",
                "padding_side",
                "pad_id",
                "bos_id",
                "eos_id",
                "max_tokens",
                "add_special_tokens",
                "pair_format",
            ),
        )
        files = tuple(_string(item, f"{name}.files") for item in _sequence(raw.get("files"), f"{name}.files"))
        if not files:
            raise CandidateError(f"{name}.files must not be empty")
        bos = raw.get("bos_id")
        eos = raw.get("eos_id")
        pair_format = raw.get("pair_format")
        return TokenizerSpec(
            revision=_string(raw.get("revision"), f"{name}.revision"),
            files=files,
            padding_side=_choice(raw.get("padding_side"), f"{name}.padding_side", _PADDING_SIDES),
            pad_id=_integer(raw.get("pad_id"), f"{name}.pad_id"),
            bos_id=None if bos is None else _integer(bos, f"{name}.bos_id"),
            eos_id=None if eos is None else _integer(eos, f"{name}.eos_id"),
            max_tokens=_positive(raw.get("max_tokens"), f"{name}.max_tokens"),
            add_special_tokens=_boolean(raw.get("add_special_tokens"), f"{name}.add_special_tokens"),
            pair_format=None
            if pair_format is None
            else _choice(pair_format, f"{name}.pair_format", _PAIR_FORMATS),
        )

    def as_manifest(self, artifacts: list[dict[str, Any]]) -> dict[str, Any]:
        return {
            "revision": self.revision,
            "files": artifacts,
            "padding_side": self.padding_side,
            "pad_id": self.pad_id,
            "bos_id": self.bos_id,
            "eos_id": self.eos_id,
            "max_tokens": self.max_tokens,
            "add_special_tokens": self.add_special_tokens,
            "pair_format": self.pair_format,
        }


@dataclass(frozen=True)
class ParityThresholds:
    """Methodology section 8.4 tolerances for one component."""

    min_mean_cosine: float | None = None
    min_neighbor_recall_at_100: float | None = None
    max_ndcg10_drop_points: float | None = None
    min_kendall_tau_b: float | None = None
    max_cer_delta_points: float | None = None
    min_cross_modal_recall_at_10: float | None = None

    @staticmethod
    def parse(value: Any, name: str) -> ParityThresholds:
        raw = _mapping(
            value,
            name,
            (
                "min_mean_cosine",
                "min_neighbor_recall_at_100",
                "max_ndcg10_drop_points",
                "min_kendall_tau_b",
                "max_cer_delta_points",
                "min_cross_modal_recall_at_10",
            ),
        )
        parsed: dict[str, float | None] = {}
        for key in (
            "min_mean_cosine",
            "min_neighbor_recall_at_100",
            "max_ndcg10_drop_points",
            "min_kendall_tau_b",
            "max_cer_delta_points",
            "min_cross_modal_recall_at_10",
        ):
            item = raw.get(key)
            if item is None:
                parsed[key] = None
            elif isinstance(item, bool) or not isinstance(item, (int, float)):
                raise CandidateError(f"{name}.{key} must be a number or null")
            else:
                parsed[key] = float(item)
        return ParityThresholds(**parsed)

    def as_manifest(self) -> dict[str, Any]:
        return {
            "min_mean_cosine": self.min_mean_cosine,
            "min_neighbor_recall_at_100": self.min_neighbor_recall_at_100,
            "max_ndcg10_drop_points": self.max_ndcg10_drop_points,
            "min_kendall_tau_b": self.min_kendall_tau_b,
            "max_cer_delta_points": self.max_cer_delta_points,
            "min_cross_modal_recall_at_10": self.min_cross_modal_recall_at_10,
        }


@dataclass(frozen=True)
class ParitySpec:
    """Parity reference and tolerances for one component."""

    reference_precision: str
    metric: str
    load_check_tolerance: float
    thresholds: ParityThresholds

    @staticmethod
    def parse(value: Any, name: str) -> ParitySpec:
        raw = _mapping(
            value,
            name,
            ("reference_precision", "metric", "load_check_tolerance", "thresholds"),
        )
        tolerance = raw.get("load_check_tolerance")
        if isinstance(tolerance, bool) or not isinstance(tolerance, (int, float)):
            raise CandidateError(f"{name}.load_check_tolerance must be a number")
        if not float(tolerance) > 0:
            raise CandidateError(f"{name}.load_check_tolerance must be positive")
        return ParitySpec(
            reference_precision=_choice(
                raw.get("reference_precision"), f"{name}.reference_precision", PRECISIONS
            ),
            metric=_choice(raw.get("metric"), f"{name}.metric", _METRICS),
            load_check_tolerance=float(tolerance),
            thresholds=ParityThresholds.parse(raw.get("thresholds", {}), f"{name}.thresholds"),
        )

    def as_manifest(self, vectors_file: dict[str, Any]) -> dict[str, Any]:
        return {
            "vectors_file": vectors_file,
            "reference_precision": self.reference_precision,
            "metric": self.metric,
            "load_check_tolerance": self.load_check_tolerance,
            "thresholds": self.thresholds.as_manifest(),
        }


@dataclass(frozen=True)
class ComponentSpec:
    """One model component: its graphs, I/O contract, and parity tolerances."""

    name: str
    modality: str
    graphs: tuple[str, ...]
    inputs: tuple[TensorSpec, ...]
    outputs: tuple[TensorSpec, ...]
    pooling: str
    normalize: bool
    metric: str | None
    dimension: int | None
    truncatable_to: tuple[int, ...]
    output_activation: str
    tokenizer: TokenizerSpec | None
    prompts: dict[str, str | None] | None
    image_preprocessing: dict[str, Any] | None
    decode: dict[str, Any] | None
    parity: ParitySpec

    @staticmethod
    def parse(value: Any, name: str) -> ComponentSpec:
        raw = _mapping(
            value,
            name,
            (
                "name",
                "modality",
                "graphs",
                "inputs",
                "outputs",
                "pooling",
                "normalize",
                "metric",
                "dimension",
                "truncatable_to",
                "output_activation",
                "tokenizer",
                "prompts",
                "image_preprocessing",
                "decode",
                "parity",
            ),
        )
        graphs = tuple(
            _string(item, f"{name}.graphs") for item in _sequence(raw.get("graphs"), f"{name}.graphs")
        )
        if not graphs:
            raise CandidateError(f"{name}.graphs must not be empty")
        for graph in graphs:
            if not _GRAPH_NAME.match(graph):
                raise CandidateError(f"{name}.graphs has an invalid graph name {graph!r}")
        inputs = tuple(
            TensorSpec.parse(item, f"{name}.inputs[{index}]")
            for index, item in enumerate(_sequence(raw.get("inputs"), f"{name}.inputs"))
        )
        outputs = tuple(
            TensorSpec.parse(item, f"{name}.outputs[{index}]")
            for index, item in enumerate(_sequence(raw.get("outputs"), f"{name}.outputs"))
        )
        if not inputs or not outputs:
            raise CandidateError(f"{name} must declare inputs and outputs")
        truncatable = tuple(
            _positive(item, f"{name}.truncatable_to")
            for item in _sequence(raw.get("truncatable_to", []), f"{name}.truncatable_to")
        )
        dimension = raw.get("dimension")
        metric = raw.get("metric")
        tokenizer = raw.get("tokenizer")
        prompts = raw.get("prompts")
        preprocessing = raw.get("image_preprocessing")
        decode = raw.get("decode")
        component = ComponentSpec(
            name=_string(raw.get("name"), f"{name}.name"),
            modality=_choice(raw.get("modality"), f"{name}.modality", MODALITIES),
            graphs=graphs,
            inputs=inputs,
            outputs=outputs,
            pooling=_choice(raw.get("pooling"), f"{name}.pooling", _POOLING),
            normalize=_boolean(raw.get("normalize"), f"{name}.normalize"),
            metric=None if metric is None else _choice(metric, f"{name}.metric", _METRICS),
            dimension=None if dimension is None else _positive(dimension, f"{name}.dimension"),
            truncatable_to=truncatable,
            output_activation=_choice(
                raw.get("output_activation", "none"), f"{name}.output_activation", _ACTIVATIONS
            ),
            tokenizer=None if tokenizer is None else TokenizerSpec.parse(tokenizer, f"{name}.tokenizer"),
            prompts=None if prompts is None else dict(_mapping(prompts, f"{name}.prompts", tuple(_PROMPT_KEYS))),
            image_preprocessing=preprocessing,
            decode=decode,
            parity=ParitySpec.parse(raw.get("parity"), f"{name}.parity"),
        )
        component.validate()
        return component

    def validate(self) -> None:
        if len(self.graphs) != 1:
            # One manifest component carries one ONNX graph; a split OCR
            # transcription is a vision component plus a decoder component.
            raise CandidateError(
                f"component {self.name}: exactly one graph per component is required"
            )
        if self.modality == "text" and self.tokenizer is None:
            raise CandidateError(f"component {self.name}: a text component needs a tokenizer")
        if self.modality == "image" and self.image_preprocessing is None:
            raise CandidateError(
                f"component {self.name}: an image component needs image_preprocessing"
            )
        if self.dimension is not None:
            for value in self.truncatable_to:
                if value >= self.dimension:
                    raise CandidateError(
                        f"component {self.name}: truncatable_to values must be below the dimension"
                    )
            if list(self.truncatable_to) != sorted(self.truncatable_to, reverse=True):
                raise CandidateError(
                    f"component {self.name}: truncatable_to must be strictly descending"
                )

    def as_manifest_io(self) -> dict[str, Any]:
        return {
            "inputs": [tensor.as_manifest() for tensor in self.inputs],
            "outputs": [tensor.as_manifest() for tensor in self.outputs],
            "pooling": self.pooling,
            "normalize": self.normalize,
            "metric": self.metric,
            "dimension": self.dimension,
            "truncatable_to": list(self.truncatable_to),
            "output_activation": self.output_activation,
        }


_PROMPT_KEYS = ("query", "passage", "instruction", "fixed_transcription_prompt")


@dataclass(frozen=True)
class CandidateSpec:
    """The authored candidate document, validated and path-resolved."""

    schema_version: int
    id: str
    revision: str
    role: str
    modalities: tuple[str, ...]
    space_id: str | None
    languages: tuple[str, ...]
    module: Path
    factory: str
    opset: int
    attention: str
    static_buckets: tuple[int, ...]
    components: tuple[ComponentSpec, ...]
    source_path: Path
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @staticmethod
    def load(path: str | Path) -> CandidateSpec:
        source = Path(path).expanduser().resolve()
        try:
            document = json.loads(source.read_text(encoding="utf-8"))
        except (OSError, UnicodeError, json.JSONDecodeError) as error:
            raise CandidateError("candidate spec cannot be read as JSON") from error
        raw = _mapping(
            document,
            "candidate spec",
            (
                "schema_version",
                "id",
                "revision",
                "role",
                "modalities",
                "space_id",
                "languages",
                "module",
                "factory",
                "opset",
                "attention",
                "static_buckets",
                "components",
            ),
        )
        if _integer(raw.get("schema_version"), "schema_version") != 1:
            raise CandidateError("candidate spec schema_version must be 1")
        role = _choice(raw.get("role"), "role", ROLES)
        modalities = tuple(_choice(item, "modalities", MODALITIES) for item in _sequence(raw.get("modalities"), "modalities"))
        if not modalities or len(set(modalities)) != len(modalities):
            raise CandidateError("modalities must be non-empty and unique")
        space_id = _optional_string(raw.get("space_id"), "space_id")
        if role == "embedding" and not space_id:
            raise CandidateError("an embedding candidate needs a space_id")
        components = tuple(
            ComponentSpec.parse(item, f"components[{index}]")
            for index, item in enumerate(_sequence(raw.get("components"), "components"))
        )
        if not components:
            raise CandidateError("components must not be empty")
        names = [component.name for component in components]
        if len(set(names)) != len(names):
            raise CandidateError("component names must be unique")
        if "image" in modalities and not any(
            component.modality == "image" for component in components
        ):
            raise CandidateError("an image modality needs an image component")
        decoders = [component for component in components if component.decode is not None]
        if role == "ocr_transcribe" and not decoders:
            raise CandidateError("an ocr_transcribe candidate needs a decode component")
        if role not in ("ocr_detect", "ocr_recognize", "ocr_transcribe") and decoders:
            raise CandidateError("only an OCR candidate may declare decode")
        for component in components:
            if component.prompts and component.prompts.get("fixed_transcription_prompt"):
                if role != "ocr_transcribe":
                    raise CandidateError(
                        "fixed_transcription_prompt is allowed only for ocr_transcribe"
                    )
        graphs = [graph for component in components for graph in component.graphs]
        if len(set(graphs)) != len(graphs):
            raise CandidateError("graph names must be unique across components")
        module = (source.parent / _string(raw.get("module"), "module")).resolve()
        if not module.is_file():
            raise CandidateError("candidate module file is missing next to the spec")
        buckets = tuple(
            _positive(item, "static_buckets")
            for item in _sequence(raw.get("static_buckets", []), "static_buckets")
        )
        if list(buckets) != sorted(set(buckets)):
            raise CandidateError("static_buckets must be unique and ascending")
        return CandidateSpec(
            schema_version=1,
            id=_string(raw.get("id"), "id"),
            revision=_string(raw.get("revision"), "revision"),
            role=role,
            modalities=modalities,
            space_id=space_id,
            languages=tuple(_string(item, "languages") for item in _sequence(raw.get("languages"), "languages")),
            module=module,
            factory=_string(raw.get("factory"), "factory"),
            opset=_positive(raw.get("opset", 17), "opset"),
            attention=_choice(raw.get("attention", "eager"), "attention", ATTENTION_MODES),
            static_buckets=buckets,
            components=components,
            source_path=source,
            raw=dict(raw),
        )

    def component(self, name: str) -> ComponentSpec:
        for component in self.components:
            if component.name == name:
                return component
        raise CandidateError(f"unknown component {name}")

    def load_bundle(self) -> Any:
        """Import the candidate module and call its factory."""
        module = _load_module(self.module, f"seeky_candidate_{_slug(self.id)}")
        factory = getattr(module, self.factory, None)
        if not callable(factory):
            raise CandidateError("candidate module has no callable factory")
        bundle = factory()
        if bundle is None:
            raise CandidateError("candidate factory returned nothing")
        return bundle

    def digest(self) -> str:
        """Stable digest of the spec document, used in provenance and cache keys."""
        canonical = json.dumps(self.raw, sort_keys=True, separators=(",", ":"), ensure_ascii=True)
        return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def _slug(value: str) -> str:
    return re.sub(r"[^a-z0-9_]", "_", value.lower())[:48]


def _load_module(path: Path, name: str) -> ModuleType:
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise CandidateError("candidate module cannot be loaded")
    module = importlib.util.module_from_spec(spec)
    try:
        spec.loader.exec_module(module)
    except Exception as error:  # candidate code is untrusted offline tooling input
        raise CandidateError("candidate module raised during import") from error
    return module


@dataclass(frozen=True)
class ExportContext:
    """Export knobs handed to a candidate factory's ``export`` method."""

    attention: str
    static_buckets: tuple[int, ...]
    opset: int
    seed: int = 0

    def __post_init__(self) -> None:
        if self.attention not in ATTENTION_MODES:
            raise CandidateError(f"attention must be one of: {', '.join(ATTENTION_MODES)}")
        if self.opset <= 0:
            raise CandidateError("opset must be positive")


@dataclass(frozen=True)
class ExportGraph:
    """One ONNX graph a candidate wants exported.

    ``static_args(batch, sequence)`` supplies fresh example inputs for a static
    bucket; without it a graph is exported with dynamic axes only.
    """

    name: str
    module: Any
    args: tuple[Any, ...]
    input_names: tuple[str, ...]
    output_names: tuple[str, ...]
    dynamic_axes: dict[str, dict[int, str]] | None = None
    static_args: Any = None


@dataclass(frozen=True)
class ExportBundle:
    """The graphs one candidate exports in one run."""

    graphs: tuple[ExportGraph, ...]

    def by_name(self, name: str) -> ExportGraph:
        for graph in self.graphs:
            if graph.name == name:
                return graph
        raise CandidateError(f"candidate bundle has no graph {name}")
