"""Build pipeline: render, emit sidecars, verify, atomically replace output.

SPEC-0004 section 5.1. Nothing is written into an existing output tree before a
complete, verified sibling build succeeds.
"""

from __future__ import annotations

import json
import os
import shutil
from datetime import UTC, datetime
from pathlib import Path, PurePosixPath
from typing import Any, Callable

from . import GENERATOR_VERSION
from .canonical import Document, sort_key_truth
from .derive import parse_iso_utc
from .desk import plan_desk
from .desk_sources import DatasetTexts, RepositoryFiles
from .errors import IO_ERROR, PROFILE_INVALID, SCHEMA_INVALID, SdcError
from .jsonio import (
    canonical_json_sha256,
    load_json_file,
    pretty_json_bytes,
    sha256_bytes,
    sha256_file,
    write_json_file,
    write_jsonl_file,
    write_bytes,
)
from .layout import apply_layout
from .plan import Plan, plan_corpus
from .profiles import Profile
from .renderers import render as default_render
from .sources import (
    SourceSet,
    load_source_sets,
    load_templates,
    require_cached,
    validate_source_set,
    verify_cached,
)

SIDECARS = (
    "corpus.jsonl",
    "passages.jsonl",
    "extraction-truth.jsonl",
    "duplicate-clusters.jsonl",
    "versions.jsonl",
)
DEFAULT_ROOTS = ["files/documents"]
CODE_ENABLED_ROOTS = ["files/documents", "files/code"]
_EPOCH = datetime(1970, 1, 1, tzinfo=UTC)


def _epoch_ns(modified_at: str) -> int:
    """Return the declared UTC instant as integer epoch nanoseconds."""

    delta = parse_iso_utc(modified_at) - _EPOCH
    seconds = delta.days * 86_400 + delta.seconds
    return (seconds * 1_000_000 + delta.microseconds) * 1_000


def materialize_modified_at(path: Path, modified_at: str) -> None:
    """Stamp the declared instant on a rendered file (SPEC-0004-R4, D-0095).

    The engine indexes the filesystem mtime for date filters, so the declared
    ``metadata.modified_at`` must be the file's date; otherwise every
    date-windowed query is unanswerable. The value derives from the seed, never
    from a clock, so a rebuild is repeatable. Access and modification times are
    set to the same instant.
    """

    stamp = _epoch_ns(modified_at)
    try:
        os.utime(path, ns=(stamp, stamp))
    except OSError as exc:
        raise SdcError(
            IO_ERROR,
            f"cannot set the declared mtime: {exc}",
            file=path.name,
        ) from exc


def stamp_mtimes(output: Path) -> dict[str, Any]:
    """Restore every document's declared ``modified_at`` on an existing tree.

    Git and plain copies do not keep mtimes, so a checked-out or copied SDC
    tree carries the checkout clock (or a pinned instant), and every
    date-windowed query becomes unanswerable (SPEC-0003-R40, D-0095). Every
    ``corpus.jsonl`` row is validated before any file is touched; a malformed
    row raises ``SCHEMA_INVALID`` and leaves the tree unchanged. A row whose
    file is missing is reported in ``missing`` and never created.
    """

    try:
        text = (output / "corpus.jsonl").read_text(encoding="utf-8")
    except OSError as exc:
        raise SdcError(
            IO_ERROR, f"cannot read corpus.jsonl: {exc}", file="corpus.jsonl"
        ) from exc

    def invalid(message: str, number: int, field: str) -> SdcError:
        return SdcError(
            SCHEMA_INVALID, message, file="corpus.jsonl", line=number, field=field
        )

    planned: list[tuple[str, int]] = []
    for number, line in enumerate(text.splitlines(), start=1):
        if not line.strip():
            continue
        try:
            metadata = json.loads(line)["metadata"]
            relative = metadata["relative_path"]
            modified_at = metadata["modified_at"]
        except (ValueError, KeyError, TypeError) as exc:
            raise invalid(
                f"row lacks metadata.relative_path or metadata.modified_at: {exc}",
                number,
                "metadata.modified_at",
            ) from exc
        parts = PurePosixPath(relative).parts if isinstance(relative, str) else ()
        if (
            not parts
            or relative.startswith("/")
            or "\\" in relative
            or ":" in parts[0]
            or ".." in parts
        ):
            raise invalid(
                "metadata.relative_path must be a relative POSIX path inside the tree",
                number,
                "metadata.relative_path",
            )
        if not isinstance(modified_at, str):
            raise invalid(
                "metadata.modified_at must be a string", number, "metadata.modified_at"
            )
        try:
            stamp = _epoch_ns(modified_at)
        except SdcError as exc:
            raise invalid(exc.message, number, "metadata.modified_at") from exc
        planned.append((relative, stamp))

    stamped = already = 0
    missing: list[str] = []
    for relative, stamp in planned:
        path = output.joinpath(*PurePosixPath(relative).parts)
        try:
            current = os.stat(path).st_mtime_ns
        except FileNotFoundError:
            missing.append(relative)
            continue
        except OSError as exc:
            raise SdcError(
                IO_ERROR, f"cannot stat a corpus file: {exc}", file=relative
            ) from exc
        if current == stamp:
            already += 1
            continue
        try:
            os.utime(path, ns=(stamp, stamp))
        except OSError as exc:
            raise SdcError(
                IO_ERROR, f"cannot set the declared mtime: {exc}", file=relative
            ) from exc
        stamped += 1
    return {
        "rows": len(planned),
        "stamped": stamped,
        "already_declared": already,
        "missing": sorted(missing),
    }


def source_set_sha256(source_sets: dict[str, SourceSet]) -> str:
    payload = [
        {"source_set_id": key, "file_sha256": value.file_sha256}
        for key, value in sorted(source_sets.items())
    ]
    import json

    return sha256_bytes(
        json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    )


def _check_cache(plan: Plan, cache: Path) -> None:
    """Require every external source and license text in the cache."""

    for source_set in plan.source_sets.values():
        for item in source_set.items:
            if item.origin != "external":
                continue
            assert item.sha256 is not None
            verify_cached(cache, item.sha256, item.byte_length, what=f"source {item.source_item_id}")
            require_cached(cache, item.license.text_sha256, what=f"license {item.source_item_id}")


def _render_documents(
    plan: Plan,
    *,
    render_fn: Callable[[Document], bytes],
) -> dict[str, bytes]:
    rendered: dict[str, bytes] = {}
    for document in plan.documents:
        apply_layout(document)
        if document.byte_copy_of is not None:
            if document.byte_copy_of not in rendered:
                raise SdcError(
                    "RENDER_FAILED",
                    f"byte copy source {document.byte_copy_of} was not rendered first",
                    file=document.relative_path,
                )
            continue
        try:
            rendered[document.doc_id] = render_fn(document)
        except SdcError:
            raise
        except Exception as exc:  # noqa: BLE001 - convert renderer bugs to typed errors
            raise SdcError(
                "RENDER_FAILED",
                f"renderer failed: {exc}",
                file=document.relative_path,
            ) from exc
    # Byte copies reuse the exact source bytes, never a re-render.
    for document in plan.documents:
        if document.byte_copy_of is not None:
            rendered[document.doc_id] = rendered[document.byte_copy_of]
    return rendered


def _manifest(
    plan: Plan,
    *,
    files: list[dict[str, Any]],
    sidecars: dict[str, str],
    document_count: int,
    passage_count: int,
) -> dict[str, Any]:
    corpus_payload = {
        "files": files,
        "sidecars": sidecars,
        "default_roots": DEFAULT_ROOTS,
        "code_enabled_roots": CODE_ENABLED_ROOTS,
    }
    return {
        "schema_version": 1,
        "corpus_id": plan.profile.corpus_id,
        "profile_sha256": plan.profile.file_sha256,
        "source_set_sha256": source_set_sha256(plan.source_sets),
        "seed": plan.seed,
        "generator_version": GENERATOR_VERSION,
        "renderer_lock_sha256": plan.renderer_lock_sha256,
        "document_count": document_count,
        "passage_count": passage_count,
        "default_roots": DEFAULT_ROOTS,
        "code_enabled_roots": CODE_ENABLED_ROOTS,
        "injection_counts": plan.injection_counts,
        "files": files,
        "sidecars": sidecars,
        "corpus_hash": canonical_json_sha256(corpus_payload),
    }


def build_corpus(
    *,
    profile_path: Path,
    seed: str,
    sources_dir: Path,
    cache: Path,
    output: Path,
    repo_root: Path,
    datasets_dir: Path | None = None,
    render_fn: Callable[[Document], bytes] | None = None,
    verify_build: bool = True,
) -> dict[str, Any]:
    """Build a corpus atomically and return its manifest.

    ``datasets_dir`` holds the prepared datasets that a profile with a desk
    reads; the default is ``bench/datasets`` of the repository.
    """

    if seed != seed.strip() or not seed or not seed.isascii():
        raise SdcError(
            PROFILE_INVALID, "seed must be a nonempty ASCII string without spaces"
        )
    from .profiles import load_profile

    profile = load_profile(profile_path)
    source_sets = load_source_sets(sources_dir)
    for set_id in profile.source_set_ids:
        if set_id not in source_sets:
            raise SdcError(
                PROFILE_INVALID,
                f"unknown source set {set_id!r}",
                file=profile_path.name,
                field="source_set_ids",
            )
        validate_source_set(
            sources_dir,
            source_sets[set_id],
            repo_root=repo_root,
            # Only a corpus with a size limit is committed (R29).
            require_permissive_core=profile.max_committed_bytes is not None,
        )
    templates = load_templates(sources_dir, source_sets)
    inputs = {
        "profile": profile,
        "seed": seed,
        "source_sets": source_sets,
        "templates": templates,
        "sdc_root": sources_dir.parent,
    }
    if profile.desk is None:
        plan = plan_corpus(**inputs)
    else:
        items = [item for set_id in profile.source_set_ids for item in source_sets[set_id].items]
        plan = plan_desk(
            **inputs,
            texts=DatasetTexts(
                (item for item in items if item.origin == "dataset"),
                datasets_dir or repo_root / "bench" / "datasets",
                seed,
            ),
            repository=[
                file
                for item in items
                if item.origin == "repository"
                for file in RepositoryFiles(item, repo_root)
            ],
        )
    _check_cache(plan, cache)
    renderer = render_fn or default_render

    parent = output.parent
    parent.mkdir(parents=True, exist_ok=True)
    temporary = parent / f".{output.name}.tmp"
    backup = parent / f".{output.name}.old"
    for path in (temporary, backup):
        if path.exists():
            shutil.rmtree(path)

    try:
        _build_into(
            plan,
            destination=temporary,
            render_fn=renderer,
        )
        if verify_build:
            from .verify import verify_corpus

            verify_corpus(temporary)
        if output.exists():
            os.rename(output, backup)
            try:
                os.rename(temporary, output)
            except OSError:
                os.rename(backup, output)
                raise
            shutil.rmtree(backup, ignore_errors=True)
        else:
            os.rename(temporary, output)
    except Exception:
        if temporary.exists():
            shutil.rmtree(temporary, ignore_errors=True)
        if backup.exists() and not output.exists():
            os.rename(backup, output)
        raise
    return load_json_file(output / "manifest.json", display="manifest.json")


def _build_into(
    plan: Plan,
    *,
    destination: Path,
    render_fn: Callable[[Document], bytes],
) -> None:
    destination.mkdir(parents=True, exist_ok=True)
    rendered = _render_documents(plan, render_fn=render_fn)

    files: list[dict[str, Any]] = []
    for document in sorted(plan.documents, key=lambda doc: doc.relative_path):
        data = rendered[document.doc_id]
        path = destination / Path(document.relative_path)
        write_bytes(path, data)
        materialize_modified_at(path, document.modified_at)

    documents_by_id = {document.doc_id: document for document in plan.documents}
    for document in sorted(plan.documents, key=lambda doc: doc.doc_id):
        data = rendered[document.doc_id]
        digest = sha256_bytes(data)
        record = document.corpus_record()
        record["metadata"]["content_sha256"] = digest
        record["metadata"]["byte_count"] = len(data)
        # Byte copies are verified to be literally identical.
        if document.byte_copy_of is not None:
            source_digest = sha256_bytes(rendered[document.byte_copy_of])
            if source_digest != digest:
                raise SdcError(
                    "OUTPUT_HASH_MISMATCH",
                    f"byte copy {document.doc_id} differs from {document.byte_copy_of}",
                    file=document.relative_path,
                )
        document._record = record  # type: ignore[attr-defined]
    # Write corpus.jsonl from the prepared records.
    corpus_rows = [doc._record for doc in sorted(plan.documents, key=lambda doc: doc.doc_id)]  # type: ignore[attr-defined]
    write_jsonl_file(destination / "corpus.jsonl", corpus_rows)

    passages = []
    truth = []
    for document in plan.documents:
        passages.extend(document.passages())
        truth.extend(document.extraction_units())
    passages.sort(key=lambda item: item.passage_id)
    truth.sort(key=sort_key_truth)
    write_jsonl_file(destination / "passages.jsonl", (item.as_record() for item in passages))
    write_jsonl_file(destination / "extraction-truth.jsonl", truth)
    write_jsonl_file(destination / "duplicate-clusters.jsonl", plan.clusters)
    write_jsonl_file(destination / "versions.jsonl", plan.versions)

    sidecars = {
        name: sha256_file(destination / name)[0] for name in SIDECARS
    }
    for document in sorted(plan.documents, key=lambda doc: doc.relative_path):
        data = rendered[document.doc_id]
        files.append(
            {
                "path": document.relative_path,
                "byte_count": len(data),
                "sha256": sha256_bytes(data),
            }
        )
    manifest = _manifest(
        plan,
        files=sorted(files, key=lambda row: row["path"]),
        sidecars=sidecars,
        document_count=len(plan.documents),
        passage_count=len(passages),
    )
    total_bytes = sum(path.stat().st_size for path in destination.rglob("*") if path.is_file())
    total_bytes += len(pretty_json_bytes(manifest))
    plan.profile.validate_generated_counts(
        rendered_files=len(files),
        passages=len(passages),
        total_bytes=total_bytes,
    )
    write_json_file(destination / "manifest.json", manifest)
