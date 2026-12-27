"""What the tests of this folder share. Import it first: it makes the scripts importable."""

from __future__ import annotations

import sys
from pathlib import Path

TOOL_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = TOOL_DIR.parents[1]
COMMIT = "0123456789abcdef0123456789abcdef01234567"

if str(TOOL_DIR) not in sys.path:
    sys.path.insert(0, str(TOOL_DIR))
