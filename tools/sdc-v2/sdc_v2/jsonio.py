"""Strict JSON/JSONL readers and the canonical encoders of SPEC-0004 4.3.

The encoders follow ``tools/sdc-generator/sdc_generator/jsonio.py`` byte for
byte (sorted keys, compact separators, ``ensure_ascii=False``, one LF per JSONL
row, two-space indented manifests). The assembler cannot import that package --
it must stay a standalone development tool -- so the few lines that matter for
hash compatibility are repeated here and pinned by tests
(``test_canonical_encoding_matches_the_generator``).
"""

from __future__ import annotations

import hashlib
import json
import os
from collections.abc import Iterable
from pathlib import Path
from typing import Any

from .errors import IO_ERROR, SCHEMA_INVALID, fail


def _reject_duplicate_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate object key: {key!r}")
        result[key] = value
    return result


def _reject_constant(value: str) -> Any:
    raise ValueError(f"non-finite JSON number: {value}")


def loads_strict(text: str, *, file: str | None = None, line: int | None = None) -> Any:
    """Parse JSON, rejecting duplicate keys, NaN/Infinity, and trailing data."""

    try:
        return json.loads(
            text,
            object_pairs_hook=_reject_duplicate_keys,
            parse_constant=_reject_constant,
        )
    except ValueError as exc:
        raise fail(SCHEMA_INVALID, f"invalid JSON: {exc}", file=file, line=line) from exc


def _read_bytes(path: Path, name: str) -> bytes:
    try:
        return path.read_bytes()
    except OSError as exc:
        raise fail(IO_ERROR, f"cannot read: {exc}", file=name) from exc


def _decode(data: bytes, name: str) -> str:
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise fail(
            SCHEMA_INVALID, f"invalid UTF-8 at byte {exc.start}", file=name
        ) from exc


def read_json(path: Path, name: str | None = None) -> Any:
    display = name or path.name
    return loads_strict(_decode(_read_bytes(path, display), display), file=display)


def read_jsonl(path: Path, name: str | None = None, *, required: bool = True) -> list[dict[str, Any]]:
    """Rows of a JSONL file, with the strict framing rules of SPEC-0004 4.3."""

    display = name or path.name
    if not path.is_file():
        if required:
            raise fail(IO_ERROR, "required file is missing", file=display)
        return []
    text = _decode(_read_bytes(path, display), display)
    if text and not text.endswith("\n"):
        raise fail(
            SCHEMA_INVALID, "JSONL must end with exactly one LF newline", file=display
        )
    if "\r" in text:
        raise fail(SCHEMA_INVALID, "JSONL must use LF newlines", file=display)
    rows: list[dict[str, Any]] = []
    for number, line in enumerate(text.split("\n")[:-1], start=1):
        if not line:
            raise fail(SCHEMA_INVALID, "blank JSONL line", file=display, line=number)
        value = loads_strict(line, file=display, line=number)
        if not isinstance(value, dict):
            raise fail(SCHEMA_INVALID, "JSONL row must be an object", file=display, line=number)
        rows.append(value)
    return rows


def jsonl_bytes(rows: Iterable[dict[str, Any]]) -> bytes:
    chunks: list[bytes] = []
    for row in rows:
        line = json.dumps(
            row, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False
        )
        chunks.append(line.encode("utf-8") + b"\n")
    return b"".join(chunks)


def pretty_json_bytes(value: Any) -> bytes:
    text = json.dumps(value, sort_keys=True, indent=2, ensure_ascii=False, allow_nan=False)
    return (text + "\n").encode("utf-8")


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path, name: str) -> str:
    try:
        return sha256_bytes(path.read_bytes())
    except OSError as exc:
        raise fail(IO_ERROR, f"cannot read: {exc}", file=name) from exc


def write_bytes(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    try:
        with open(tmp, "wb") as handle:
            handle.write(data)
        os.replace(tmp, path)
    except OSError as exc:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise fail(IO_ERROR, f"cannot write {path.name}: {exc}", file=path.name) from exc
