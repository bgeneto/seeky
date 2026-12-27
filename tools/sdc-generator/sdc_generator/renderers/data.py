"""Data files: JSON, XML, CSV, YAML, TOML, and logs."""

from __future__ import annotations

from ..canonical import Document
from .text import render_txt


def render_data(doc: Document) -> bytes:
    """The file is its canonical text: the application indexes the raw text."""

    return render_txt(doc)
