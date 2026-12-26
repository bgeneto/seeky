"""Text as the checks compare it: without regard to case and accents."""

from __future__ import annotations

import re
import unicodedata

_LETTERS_AND_DIGITS = re.compile(r"[^\W_]+")


def fold(text: str) -> str:
    decomposed = unicodedata.normalize("NFKD", text.casefold())
    return "".join(char for char in decomposed if not unicodedata.combining(char))


def words(text: str) -> list[str]:
    return _LETTERS_AND_DIGITS.findall(fold(text))
