"""What a release may contain (SPEC-0015 R2, R11, R20, R30)."""

from __future__ import annotations

import re

# `SEEKY_LOG` and `SEEKY_STARTUP_LOG` are for everybody. In the program file nothing separates a
# name from the text after it.
DEVELOPMENT_VARIABLE = re.compile(rb"SEEKY_(?!LOG|STARTUP_LOG)[A-Z0-9_]*")


def development_variables(program: bytes) -> list[str]:
    """Names of environment variables that change what the program does, for developers only."""

    return sorted({name.decode() for name in DEVELOPMENT_VARIABLE.findall(program)})
