"""Deterministic Model Manifest v1 emission (SPEC-0005 R28, section 4.1).

``emit-manifest`` turns one verified candidate directory into the exact artifact
set ``seeky-infer`` loads: ``model.json``, one parity vector file per component,
the declared tokenizer files, the deployment variants, the license files, and
the offline export provenance. The JSON is canonical (sorted keys, no
timestamps), so two emissions over the same inputs are byte-identical.

The manifest's parity file is a fixed-size **load-check subset** of the full
``parity-<component>.jsonl`` evidence (``DEFAULT_LOAD_CHECK_RECORDS`` records),
because ``seeky-infer`` encodes every record parity-on-load before it can answer
a semantic query (B0 report section 3 item 2). ``N`` is split evenly across
every workload kind the fixture declares (query/passage, pair, image, ...), and
each kind contributes its first records in the fixture's stored order -- never
sampled by clock or hashed index. A kind that would go unchecked fails the
emission. The full ``parity.json`` report and full ``parity-<component>.jsonl``
stay in the model directory untouched as bake-off evidence.
"""

from __future__ import annotations

import json
import re
import shutil
from pathlib import Path
from typing import Any

from .artifacts import failure_reason, sha256_file, write_json
from .candidates import CandidateSpec, ComponentSpec
from .deadline import Deadline
from .export_run import load_model_spec, provenance_summary
from .parity_run import load_parity_report

ALLOWED_SPDX = (
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "MPL-2.0",
    "CC0-1.0",
    "CC-BY-4.0",
)
FORBIDDEN_SPDX_PREFIXES = ("GPL", "AGPL", "LGPL", "CC-BY-NC", "CC-BY-ND", "CC-BY-SA")
FORBIDDEN_SPDX = ("research-only", "proprietary", "")
#: Parity records the deployed manifest carries for the parity-on-load check.
#: Sixteen keeps the check meaningful without the full 1,100-record evidence
#: cost; the per-kind split gives eight query and eight passage records for a
#: text embedding fixture, so both prompt paths stay verified.
DEFAULT_LOAD_CHECK_RECORDS = 16
_SHA256 = re.compile(r"^[0-9a-f]{64}$")
_IDENTIFIER = re.compile(r"^[a-zA-Z0-9][a-zA-Z0-9._/-]{0,127}$")


class ManifestError(RuntimeError):
    """A typed manifest emission or validation failure."""


def _license_allowed(spdx: str) -> bool:
    if spdx in FORBIDDEN_SPDX or spdx.startswith(FORBIDDEN_SPDX_PREFIXES):
        return False
    return spdx in ALLOWED_SPDX


def load_license(license_dir: str | Path) -> dict[str, Any]:
    directory = Path(license_dir)
    path = directory / "license.json"
    try:
        document = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ManifestError("license.json cannot be read") from error
    if not isinstance(document, dict):
        raise ManifestError("license.json must be an object")
    required = ("spdx", "status", "license_file", "notice_file")
    for key in required:
        if not isinstance(document.get(key), str) or not document.get(key):
            raise ManifestError(f"license.json needs a string {key}")
    if not _license_allowed(document["spdx"]):
        raise ManifestError(f"license {document['spdx']} is not allowed by ADR-0022")
    if document["status"] not in ("allowed", "review_required"):
        raise ManifestError("license status must be allowed or review_required")
    for key in ("license_file", "notice_file"):
        name = document[key]
        if "/" in name or "\\" in name or name in (".", ".."):
            raise ManifestError(f"license.json {key} must be a plain file name")
        if not (directory / name).is_file():
            raise ManifestError(f"license.json {key} is missing")
    return document


def _artifact(path: Path) -> dict[str, Any]:
    return {"path": path.name, "bytes": path.stat().st_size, "sha256": sha256_file(path)}


def _copy_artifact(source: Path, destination: Path) -> list[dict[str, Any]]:
    """Copy one ONNX file, rewriting external data to its new location."""
    data = source.with_name(source.name + ".data")
    destination.parent.mkdir(parents=True, exist_ok=True)
    if data.is_file():
        import onnx
        from onnx.external_data_helper import convert_model_to_external_data

        model = onnx.load(source)
        convert_model_to_external_data(
            model,
            all_tensors_to_one_file=True,
            location=destination.name + ".data",
            size_threshold=0,
        )
        onnx.save_model(model, str(destination))
        return [_artifact(destination), _artifact(destination.with_name(destination.name + ".data"))]
    shutil.copyfile(source, destination)
    return [_artifact(destination)]


def _variant_precisions(model_dir: Path, graph: str) -> list[str]:
    found = []
    if (model_dir / f"{graph}.onnx").is_file():
        found.append("fp32")
    for precision in (
        "fp16",
        "int8_dynamic",
        "int8_static_qdq",
        "int8_weight_only",
        "int4_matmul_nbits",
        "published_mixed",
    ):
        if (model_dir / f"{graph}.{precision}.onnx").is_file():
            found.append(precision)
    return found


def _static_buckets(model_dir: Path, graph: str, precision: str) -> list[int]:
    prefix = f"{graph}" if precision == "fp32" else f"{graph}.{precision}"
    buckets = []
    for path in model_dir.glob(f"{prefix}.b1s*.onnx"):
        match = re.search(r"\.b1s(\d+)\.onnx$", path.name)
        if match:
            buckets.append(int(match.group(1)))
    return sorted(buckets)


def _manifest_components(spec: CandidateSpec) -> list[dict[str, Any]]:
    """One manifest component per authored component (one graph each)."""
    return [
        {
            "name": component.name,
            "modality": component.modality,
            "graph": component.graphs[0],
            "component": component,
            "tokenizer": component.tokenizer,
            "prompts": component.prompts,
            "decode": component.decode,
            "image_preprocessing": component.image_preprocessing,
            "io": component.as_manifest_io(),
            "parity": component.parity,
        }
        for component in spec.components
    ]


def _parity_group(parity: dict[str, Any], component_name: str, graph: str, precision: str) -> str | None:
    for component in parity.get("components", []):
        if component.get("name") != component_name:
            continue
        for variant in component.get("variants", []):
            if (
                variant.get("graph") == graph
                and variant.get("precision") == precision
                and variant.get("passed")
            ):
                return variant.get("parity_group")
    return None


def _validate_load_check_records(count: Any) -> int:
    if isinstance(count, bool) or not isinstance(count, int):
        raise ManifestError("load check record count must be an integer")
    if count < 1:
        raise ManifestError("load check record count must be at least 1")
    return count


def _write_load_check_subset(
    source: Path, destination: Path, count: int, component: str
) -> None:
    """Copy a deterministic per-kind sample of one parity fixture.

    The manifest's check must exercise every workload the fixture declares, so
    ``count`` is split evenly across the kinds present, in the fixture's stored
    order (the file is sorted by id, never sampled by clock or randomness). The
    first kind of an odd remainder takes the extra record, and a surplus from a
    kind that runs short flows to the kinds that still have rows. When a kind
    would end up with no record -- ``count`` smaller than the number of kinds --
    the emission fails closed instead of deploying a check that skips it. The
    selected rows keep the fixture's stored order, and ``count`` must not exceed
    the file's rows: a shorter fixture would silently weaken the check.
    """
    rows: list[tuple[str, str]] = []
    try:
        with source.open("r", encoding="utf-8", newline="") as handle:
            for line in handle:
                record = line.strip()
                if not record:
                    continue
                try:
                    parsed = json.loads(record)
                except json.JSONDecodeError as error:
                    raise ManifestError(
                        f"parity record {len(rows) + 1} of {component} is not valid JSON"
                    ) from error
                if not isinstance(parsed, dict):
                    raise ManifestError(
                        f"parity record {len(rows) + 1} of {component} is not an object"
                    )
                kind = parsed.get("kind")
                if not isinstance(kind, str) or not kind:
                    raise ManifestError(
                        f"parity record {len(rows) + 1} of {component} has no kind"
                    )
                rows.append((kind, record))
    except (OSError, UnicodeError) as error:
        raise ManifestError(f"parity vectors for {component} cannot be read") from error
    if not rows:
        raise ManifestError(f"parity vectors for {component} are empty")
    if count > len(rows):
        raise ManifestError(
            f"load check records {count} exceed the {len(rows)} parity records of {component}"
        )

    kinds: list[str] = []
    available: dict[str, int] = {}
    for kind, _ in rows:
        if kind not in available:
            kinds.append(kind)
            available[kind] = 0
        available[kind] += 1
    base, remainder = divmod(count, len(kinds))
    quotas = {
        kind: min(base + (1 if position < remainder else 0), available[kind])
        for position, kind in enumerate(kinds)
    }
    leftover = count - sum(quotas.values())
    while leftover > 0:
        for kind in kinds:
            if leftover == 0:
                break
            if quotas[kind] < available[kind]:
                quotas[kind] += 1
                leftover -= 1
    uncovered = [kind for kind in kinds if quotas[kind] == 0]
    if uncovered:
        raise ManifestError(
            f"load check records {count} cannot cover the {len(kinds)} parity kinds of "
            f"{component} ({', '.join(kinds)}); request at least {len(kinds)}"
        )

    selected: list[str] = []
    taken = dict.fromkeys(kinds, 0)
    for kind, record in rows:
        if taken[kind] < quotas[kind]:
            selected.append(record)
            taken[kind] += 1
    text = "\n".join(selected) + "\n"
    temporary = destination.with_name(destination.name + ".tmp")
    try:
        temporary.write_text(text, encoding="utf-8", newline="\n")
        temporary.replace(destination)
    except OSError as error:
        temporary.unlink(missing_ok=True)
        raise ManifestError(f"parity vectors for {component} cannot be written") from error


def build_manifest(
    *,
    model_dir: Path,
    parity: dict[str, Any],
    license_info: dict[str, Any],
    license_dir: Path,
    out_dir: Path,
    deadline: Deadline,
    load_check_records: int = DEFAULT_LOAD_CHECK_RECORDS,
) -> dict[str, Any]:
    """Construct the manifest and copy every referenced artifact into ``out_dir``."""
    load_check_records = _validate_load_check_records(load_check_records)
    spec = load_model_spec(model_dir)
    deadline.check("emit-manifest:plan")
    provenance = provenance_summary(model_dir)
    if provenance.get("status") != "ok":
        raise ManifestError("export provenance is not successful")
    components = []
    vectors_copied: set[str] = set()
    for entry in _manifest_components(spec):
        deadline.check(f"emit-manifest:{entry['name']}")
        component: ComponentSpec = entry["component"]
        variants = []
        for precision in _variant_precisions(model_dir, entry["graph"]):
            source = (
                model_dir / f"{entry['graph']}.onnx"
                if precision == "fp32"
                else model_dir / f"{entry['graph']}.{precision}.onnx"
            )
            files = _copy_artifact(source, out_dir / f"{entry['graph']}_{precision}.onnx")
            variants.append(
                {
                    "variant_id": f"{entry['graph']}-{precision}",
                    "precision": precision,
                    "providers": ["cpu"],
                    "shape_mode": {"kind": "dynamic"},
                    "files": files,
                    "parity_group": _parity_group(parity, component.name, entry["graph"], precision),
                    "ep_hints": None,
                }
            )
            buckets = _static_buckets(model_dir, entry["graph"], precision)
            if buckets:
                static_files = []
                for bucket in buckets:
                    prefix = (
                        entry["graph"] if precision == "fp32" else f"{entry['graph']}.{precision}"
                    )
                    static_source = model_dir / f"{prefix}.b1s{bucket}.onnx"
                    static_files.extend(
                        _copy_artifact(
                            static_source,
                            out_dir / f"{entry['graph']}_{precision}_b1s{bucket}.onnx",
                        )
                    )
                variants.append(
                    {
                        "variant_id": f"{entry['graph']}-{precision}-static",
                        "precision": precision,
                        "providers": ["cpu"],
                        "shape_mode": {"kind": "static_buckets", "batch_sizes": [1], "seq_lengths": buckets},
                        "files": static_files,
                        "parity_group": _parity_group(
                            parity, component.name, entry["graph"], precision
                        ),
                        "ep_hints": None,
                    }
                )
        if not variants:
            raise ManifestError(f"component {entry['name']} has no deployment variant")

        tokenizer = None
        if entry["tokenizer"] is not None:
            tokenizer_artifacts = []
            for name in entry["tokenizer"].files:
                source = model_dir / name
                if not source.is_file():
                    raise ManifestError(f"tokenizer file {name} is missing from the model directory")
                if name not in vectors_copied:
                    shutil.copyfile(source, out_dir / name)
                    vectors_copied.add(name)
                tokenizer_artifacts.append(_artifact(out_dir / name))
            tokenizer = entry["tokenizer"].as_manifest(tokenizer_artifacts)

        vectors_source = model_dir / f"parity-{component.name}.jsonl"
        if not vectors_source.is_file():
            raise ManifestError(f"parity vectors for {component.name} are missing")
        vectors_name = f"parity_{entry['name']}.jsonl"
        if vectors_name not in vectors_copied:
            _write_load_check_subset(
                vectors_source, out_dir / vectors_name, load_check_records, component.name
            )
            vectors_copied.add(vectors_name)
        components.append(
            {
                "name": entry["name"],
                "modality": entry["modality"],
                "io": entry["io"],
                "tokenizer": tokenizer,
                "prompts": entry["prompts"],
                "image_preprocessing": entry["image_preprocessing"],
                "decode": entry["decode"] if spec.role == "ocr_transcribe" else None,
                "variants": variants,
                "parity": component.parity.as_manifest(_artifact(out_dir / vectors_name)),
            }
        )

    for name in (license_info["license_file"], license_info["notice_file"]):
        shutil.copyfile(license_dir / name, out_dir / name)
    license_manifest = {
        "spdx": license_info["spdx"],
        "status": license_info["status"],
        "license_file": license_info["license_file"],
        "notice_file": license_info["notice_file"],
        "upstream_url": license_info.get("upstream_url"),
        "use_policy_note": license_info.get("use_policy_note"),
    }
    default_channel = None
    if spec.role == "embedding":
        default_channel = "text" if any(item["modality"] == "text" for item in components) else "visual"
    manifest = {
        "schema_version": 1,
        "id": spec.id,
        "revision": spec.revision,
        "role": spec.role,
        "modalities": list(spec.modalities),
        "space_id": spec.space_id,
        "default_channel": default_channel,
        "languages": list(spec.languages),
        "license": license_manifest,
        "components": components,
    }
    return manifest


def _load_parity(parity_path: str | Path, model_dir: Path) -> dict[str, Any]:
    path = Path(parity_path)
    if path.is_dir():
        path = path / "parity.json"
    if not path.is_file():
        return load_parity_report(model_dir)
    try:
        document = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ManifestError("parity report cannot be read") from error
    if not isinstance(document, dict):
        raise ManifestError("parity report must be an object")
    return document


def emit_manifest(
    *,
    model_dir: Path,
    parity_path: str | Path,
    license_dir: str | Path,
    out_dir: Path,
    deadline: Deadline,
    load_check_records: int = DEFAULT_LOAD_CHECK_RECORDS,
) -> dict[str, Any]:
    """Write the complete, self-contained model directory atomically."""
    model_dir = Path(model_dir)
    out = Path(out_dir)
    load_check_records = _validate_load_check_records(load_check_records)
    parity = _load_parity(parity_path, model_dir)
    if parity.get("status") != "ok":
        raise ManifestError("parity report is not successful")
    license_info = load_license(license_dir)
    temporary = out.with_name(out.name + ".tmp-emit")
    if temporary.exists():
        shutil.rmtree(temporary)
    temporary.mkdir(parents=True)
    try:
        manifest = build_manifest(
            model_dir=model_dir,
            parity=parity,
            license_info=license_info,
            license_dir=Path(license_dir),
            out_dir=temporary,
            deadline=deadline,
            load_check_records=load_check_records,
        )
        shutil.copyfile(model_dir / "export-provenance.json", temporary / "export-provenance.json")
        validate_manifest(manifest, temporary)
        write_json(temporary / "model.json", manifest)
        if out.exists():
            shutil.rmtree(out)
        temporary.replace(out)
    except BaseException:
        shutil.rmtree(temporary, ignore_errors=True)
        raise
    return manifest


def validate_manifest(manifest: dict[str, Any], directory: Path) -> None:
    """Fail-closed validation of the emitted document (SPEC-0005 section 5.1)."""
    if not isinstance(manifest, dict):
        raise ManifestError("manifest must be an object")
    if manifest.get("schema_version") != 1:
        raise ManifestError("manifest schema_version must be 1")
    for key in ("id", "revision"):
        value = manifest.get(key)
        if not isinstance(value, str) or not _IDENTIFIER.match(value) or ".." in value:
            raise ManifestError(f"manifest {key} is not a valid identifier")
    if manifest.get("role") not in (
        "embedding",
        "rerank",
        "sparse",
        "snippet",
        "ocr_detect",
        "ocr_recognize",
        "ocr_transcribe",
    ):
        raise ManifestError("manifest role is not a known role")
    modalities = manifest.get("modalities")
    if not isinstance(modalities, list) or not modalities or len(set(modalities)) != len(modalities):
        raise ManifestError("manifest modalities must be non-empty and unique")
    if manifest["role"] == "embedding" and not manifest.get("space_id"):
        raise ManifestError("an embedding manifest needs a space_id")
    license_info = manifest.get("license")
    if not isinstance(license_info, dict) or not _license_allowed(license_info.get("spdx", "")):
        raise ManifestError("manifest license is missing or forbidden")
    components = manifest.get("components")
    if not isinstance(components, list) or not components:
        raise ManifestError("manifest components must not be empty")
    names = set()
    for component in components:
        _validate_component(component, directory)
        name = component["name"]
        if name in names:
            raise ManifestError("manifest component names must be unique")
        names.add(name)


def _validate_component(component: Any, directory: Path) -> None:
    if not isinstance(component, dict):
        raise ManifestError("manifest component must be an object")
    name = component.get("name")
    if not isinstance(name, str) or not _IDENTIFIER.match(name):
        raise ManifestError("manifest component name is not a valid identifier")
    if component.get("modality") not in ("text", "image"):
        raise ManifestError("manifest component modality must be text or image")
    io = component.get("io")
    if not isinstance(io, dict) or not io.get("inputs") or not io.get("outputs"):
        raise ManifestError("manifest component needs io inputs and outputs")
    if component["modality"] == "text" and component.get("tokenizer") is None:
        raise ManifestError("a text component needs a tokenizer")
    if component["modality"] == "image" and component.get("image_preprocessing") is None:
        raise ManifestError("an image component needs image_preprocessing")
    truncatable = io.get("truncatable_to", [])
    dimension = io.get("dimension")
    if dimension is not None:
        if not isinstance(dimension, int) or dimension < 1:
            raise ManifestError("component dimension must be positive")
        if any(value >= dimension for value in truncatable):
            raise ManifestError("truncatable_to values must be below the dimension")
        if list(truncatable) != sorted(truncatable, reverse=True) or len(set(truncatable)) != len(
            truncatable
        ):
            raise ManifestError("truncatable_to must be strictly descending")
    variants = component.get("variants")
    if not isinstance(variants, list) or not variants:
        raise ManifestError("a component needs at least one variant")
    variant_ids = set()
    for variant in variants:
        if variant.get("variant_id") in variant_ids:
            raise ManifestError("variant IDs must be unique")
        variant_ids.add(variant.get("variant_id"))
        files = variant.get("files")
        if not isinstance(files, list) or not files:
            raise ManifestError("a variant needs files")
        for artifact in files:
            _validate_artifact(artifact, directory)
        group = variant.get("parity_group")
        if group is not None and not isinstance(group, str):
            raise ManifestError("parity_group must be a string or null")
    parity = component.get("parity")
    if not isinstance(parity, dict):
        raise ManifestError("a component needs a parity spec")
    _validate_artifact(parity.get("vectors_file"), directory)
    tolerance = parity.get("load_check_tolerance")
    if not isinstance(tolerance, (int, float)) or not 0 < float(tolerance) <= 1.0:
        raise ManifestError("parity load_check_tolerance must be in (0, 1]")
    for value in parity.get("thresholds", {}).values():
        if value is not None and (isinstance(value, bool) or not isinstance(value, (int, float))):
            raise ManifestError("parity thresholds must be numbers or null")
    tokenizer = component.get("tokenizer")
    if tokenizer is not None:
        if tokenizer.get("max_tokens", 0) <= 0:
            raise ManifestError("tokenizer max_tokens must be positive")
        if not any(item["path"].endswith("tokenizer.json") for item in tokenizer.get("files", [])):
            raise ManifestError("tokenizer files must include tokenizer.json")
        for artifact in tokenizer["files"]:
            _validate_artifact(artifact, directory)


def _validate_artifact(artifact: Any, directory: Path) -> None:
    if not isinstance(artifact, dict):
        raise ManifestError("an artifact reference must be an object")
    name = artifact.get("path")
    if not isinstance(name, str) or not name or "/" in name or "\\" in name or name in (".", ".."):
        raise ManifestError("artifact paths must be plain relative POSIX file names")
    digest = artifact.get("sha256")
    if not isinstance(digest, str) or not _SHA256.match(digest):
        raise ManifestError("artifact sha256 must be 64 lowercase hex characters")
    expected_bytes = artifact.get("bytes")
    path = Path(directory) / name
    if not path.is_file():
        raise ManifestError(f"artifact {name} is missing from the emitted directory")
    if path.stat().st_size != expected_bytes:
        raise ManifestError(f"artifact {name} byte count does not match")
    if sha256_file(path) != digest:
        raise ManifestError(f"artifact {name} digest does not match")


__all__ = [
    "ALLOWED_SPDX",
    "DEFAULT_LOAD_CHECK_RECORDS",
    "ManifestError",
    "build_manifest",
    "emit_manifest",
    "load_license",
    "validate_manifest",
    "failure_reason",
]
