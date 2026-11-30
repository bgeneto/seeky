"""Typed, location-bearing errors for the assembler.

Every structural failure raises :class:`AssemblyError` with a stable code, the
repository-relative (or set-relative) file, an optional line and field, and a
message. The CLI prints one machine-readable JSON object on stderr and never a
traceback unless ``SDC_V2_DEBUG`` is set.
"""

from __future__ import annotations

import json
from typing import Any

SCHEMA_INVALID = "SCHEMA_INVALID"
PROVENANCE_INCOMPLETE = "PROVENANCE_INCOMPLETE"
INELIGIBLE = "INELIGIBLE"
STALE_TARGET = "STALE_TARGET"
DUPLICATE = "DUPLICATE"
POOL_INVALID = "POOL_INVALID"
OUTPUT_EXISTS = "OUTPUT_EXISTS"
IO_ERROR = "IO_ERROR"
VALIDATION_FAILED = "VALIDATION_FAILED"
INTERNAL_ERROR = "INTERNAL_ERROR"


class AssemblyError(Exception):
    """A structural assembler error carrying a machine-readable location."""

    def __init__(
        self,
        code: str,
        message: str,
        *,
        file: str | None = None,
        line: int | None = None,
        field: str | None = None,
    ) -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.file = file
        self.line = line
        self.field = field

    def as_dict(self) -> dict[str, Any]:
        return {
            "code": self.code,
            "file": self.file,
            "line": self.line,
            "field": self.field,
            "message": self.message,
        }

    def as_json(self) -> str:
        return json.dumps(
            self.as_dict(), sort_keys=True, separators=(",", ":"), ensure_ascii=False
        )


def fail(
    code: str,
    message: str,
    *,
    file: str | None = None,
    line: int | None = None,
    field: str | None = None,
) -> AssemblyError:
    return AssemblyError(code, message, file=file, line=line, field=field)
