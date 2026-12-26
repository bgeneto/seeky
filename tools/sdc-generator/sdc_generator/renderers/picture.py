"""Files without text: a picture and a PDF with one empty page (SPEC-0004-R28).

The bytes depend on the document ID, so only planned copies are equal.
"""

from __future__ import annotations

from ..canonical import Document
from ..desk_data import picture_bytes
from .pdf import render_pdf


def render_picture(doc: Document) -> bytes:
    return picture_bytes("sdc-picture", doc.doc_id)


def render_empty_pdf(doc: Document) -> bytes:
    # A document without blocks has no page text. The /ID of the file comes
    # from the document ID.
    return render_pdf(doc)
