"""Formats of the desk corpus and files without text (SPEC-0004-R28)."""

from __future__ import annotations

import copy
import hashlib
import importlib
import json
import re
import shutil
import tempfile
import unittest
from pathlib import Path

from support import SDC_ROOT, build_mini, refresh_manifest, sidecar_rows
from test_judgments import _draft_root, _read_jsonl, _write_jsonl, _write_smoke_draft

from sdc_generator.canonical import (
    EXTENSIONS,
    FORMATS,
    MEDIA_TYPES,
    TEXTLESS_FORMATS,
    Block,
    Document,
)
from sdc_generator.errors import SdcError
from sdc_generator.jsonio import load_json_file, write_json_file, write_jsonl_file
from sdc_generator.judgments import freeze_split, publish, validate_judgment_set
from sdc_generator.layout import apply_layout
from sdc_generator.profiles import DESK_RENDERERS, RENDERERS
from sdc_generator.renderers import render
from sdc_generator.renderlock import load_renderer_lock
from sdc_generator.verify import verify_corpus

DATA_FORMATS = ("json", "xml", "csv", "yaml", "toml", "log")
EMPTY_SHA256 = hashlib.sha256(b"").hexdigest()


def document(fmt: str, doc_id: str = "doc-desk-0001", blocks: tuple[str, ...] = ()) -> Document:
    made = Document(
        doc_id=doc_id,
        title="A file of the desk",
        language="en-US",
        languages=("en-US",),
        format=fmt,
        file_class="document",
        relative_path=f"files/documents/{doc_id}{EXTENSIONS[fmt]}",
        source_set_id="synthetic-office-v1",
        source_item_id="item",
        source_sha256="a" * 64,
        render_recipe_id=f"{fmt}-v1",
        modified_at="2024-01-01T00:00:00Z",
        blocks=[Block(f"b-{number:04d}", "paragraph", text) for number, text in enumerate(blocks)],
    )
    apply_layout(made)
    return made


class Formats(unittest.TestCase):
    def test_the_other_profiles_keep_their_renderers(self) -> None:
        self.assertEqual(
            RENDERERS,
            (
                "pdf", "scanned-pdf", "scanned-image", "docx", "xlsx", "pptx", "odt",
                "rtf", "html", "epub", "eml", "md", "txt", "code",
            ),
        )
        self.assertEqual(set(DESK_RENDERERS), {*DATA_FORMATS, "picture", "empty-pdf"})
        self.assertEqual(set(FORMATS), {*RENDERERS, *DESK_RENDERERS})
        self.assertEqual(TEXTLESS_FORMATS, ("picture", "empty-pdf"))

    def test_the_desk_formats_have_a_media_type_and_an_extension(self) -> None:
        expected = {
            "json": (".json", "application/json"),
            "xml": (".xml", "application/xml"),
            "csv": (".csv", "text/csv"),
            "yaml": (".yaml", "application/yaml"),
            "toml": (".toml", "application/toml"),
            "log": (".log", "text/plain"),
            "picture": (".png", "image/png"),
            "empty-pdf": (".pdf", "application/pdf"),
        }
        self.assertEqual(
            {fmt: (EXTENSIONS[fmt], MEDIA_TYPES[fmt]) for fmt in DESK_RENDERERS}, expected
        )

    def test_the_desk_lock_pins_the_desk_renderers(self) -> None:
        lock, digest = load_renderer_lock(SDC_ROOT / "renderers.desk.lock.json")
        first, first_digest = load_renderer_lock(SDC_ROOT / "renderers.lock.json")
        self.assertNotEqual(digest, first_digest)
        self.assertEqual(tuple(row["format"] for row in lock["formats"]), DESK_RENDERERS)
        for row in lock["formats"]:
            importlib.import_module(row["writer"])
        self.assertEqual(lock["scan_recipes"], first["scan_recipes"])

    def test_a_data_file_is_its_canonical_text(self) -> None:
        for fmt in DATA_FORMATS:
            made = document(fmt, blocks=("primeira linha\n  segunda", "terceira é"))
            self.assertEqual(render(made), "primeira linha\n  segunda\n\nterceira é\n".encode())
            self.assertEqual([row["text"] for row in made.extraction_units()], [b.text for b in made.blocks])

    def test_a_file_without_text_has_no_passage_and_no_truth_row(self) -> None:
        for fmt in TEXTLESS_FORMATS:
            made = document(fmt)
            self.assertEqual((made.text, made.passages(), made.extraction_units()), ("", [], []))

    def test_pictures_of_two_documents_differ(self) -> None:
        first = render(document("picture"))
        self.assertEqual(first[:8], b"\x89PNG\r\n\x1a\n")
        self.assertEqual(first, render(document("picture")))
        self.assertNotEqual(first, render(document("picture", "doc-desk-0002")))

    def test_an_empty_pdf_has_one_page_and_no_text(self) -> None:
        data = render(document("empty-pdf"))
        self.assertTrue(data.startswith(b"%PDF-1.4\n"))
        self.assertIn(b"/Count 1 ", data)
        self.assertEqual(len(re.findall(rb"/Type /Page\b", data)), 1)
        self.assertNotIn(b"Tj", data)
        offset = int(re.search(rb"startxref\n(\d+)\n%%EOF\n$", data).group(1))
        self.assertEqual(data[offset : offset + 4], b"xref")
        # Only planned copies may be equal: the /ID comes from the document.
        self.assertEqual(data, render(document("empty-pdf")))
        self.assertNotEqual(data, render(document("empty-pdf", "doc-desk-0002")))


def add_document(
    root: Path, fmt: str, text: str, *, passage: str | None = None, truth: str | None = None
) -> str:
    """Put one more document into a built corpus, with hashes that agree."""

    doc_id = f"doc-zz-{fmt}"
    relative = f"files/documents/desk/{doc_id}{EXTENSIONS[fmt]}"
    data = f"bytes of {doc_id}".encode()
    (root / relative).parent.mkdir(parents=True, exist_ok=True)
    (root / relative).write_bytes(data)
    rows = sidecar_rows(root, "corpus.jsonl")
    row = copy.deepcopy(rows[0])
    row.update(_id=doc_id, title=doc_id, text=text)
    row["metadata"].update(
        relative_path=relative,
        format=fmt,
        media_type=MEDIA_TYPES[fmt],
        file_class="document",
        content_sha256=hashlib.sha256(data).hexdigest(),
        byte_count=len(data),
        text_sha256=hashlib.sha256(text.encode()).hexdigest(),
        duplicate_cluster_ids=[],
        version_group_id=None,
        version_number=None,
        is_latest=None,
        boilerplate_family_ids=[],
    )
    write_jsonl_file(root / "corpus.jsonl", sorted([*rows, row], key=lambda item: item["_id"]))
    passages = sidecar_rows(root, "passages.jsonl")
    if passage is not None:
        passages.append(
            {
                "_id": f"{doc_id}:p:b-0000",
                "document_id": doc_id,
                "text": passage,
                "start_utf8": 0,
                "end_utf8": len(passage.encode()),
                "text_sha256": hashlib.sha256(passage.encode()).hexdigest(),
                "kind": "paragraph",
                "locator": {"block_id": "b-0000"},
                "boilerplate_family_id": None,
            }
        )
        write_jsonl_file(root / "passages.jsonl", sorted(passages, key=lambda item: item["_id"]))
    if truth is not None:
        units = sidecar_rows(root, "extraction-truth.jsonl")
        units.append(
            {
                "document_id": doc_id,
                "locator": {"block_id": "b-0000"},
                "text": truth,
                "text_sha256": hashlib.sha256(truth.encode()).hexdigest(),
                "truth_origin": "generator-known",
            }
        )
        units.sort(key=lambda item: (item["document_id"], json.dumps(item["locator"], sort_keys=True, separators=(",", ":"))))
        write_jsonl_file(root / "extraction-truth.jsonl", units)
    manifest = load_json_file(root / "manifest.json")
    manifest["files"] = sorted(
        [
            *manifest["files"],
            {"path": relative, "byte_count": len(data), "sha256": hashlib.sha256(data).hexdigest()},
        ],
        key=lambda item: item["path"],
    )
    manifest["document_count"] += 1
    manifest["passage_count"] = len(passages)
    write_json_file(root / "manifest.json", manifest)
    refresh_manifest(root)
    return doc_id


class MiniCorpus(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = Path(tempfile.mkdtemp(prefix="sdc-desk-formats-"))
        cls.built = cls.tmp / "built"
        build_mini(cls.built)

    @classmethod
    def tearDownClass(cls) -> None:
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def corpus(self) -> Path:
        target = Path(tempfile.mkdtemp(prefix="corpus-", dir=self.tmp)) / "corpus"
        shutil.copytree(self.built, target)
        return target


class VerifyTextlessFiles(MiniCorpus):
    def assert_refused(self, root: Path, file: str) -> None:
        with self.assertRaises(SdcError) as caught:
            verify_corpus(root)
        self.assertEqual((caught.exception.code, caught.exception.file), ("SCHEMA_INVALID", file))

    def test_a_picture_and_an_empty_pdf_may_have_no_text(self) -> None:
        for fmt in TEXTLESS_FORMATS:
            root = self.corpus()
            add_document(root, fmt, "")
            verify_corpus(root)

    def test_no_other_format_may_have_an_empty_text(self) -> None:
        for fmt in ("txt", "pdf", "json"):
            with self.subTest(fmt=fmt):
                root = self.corpus()
                add_document(root, fmt, "")
                self.assert_refused(root, "corpus.jsonl")

    def test_a_file_without_text_may_have_no_text_passage_or_truth(self) -> None:
        for fmt in TEXTLESS_FORMATS:
            for name, file, extra in (
                ("text", "corpus.jsonl", {"text": "words"}),
                ("passage", "passages.jsonl", {"text": "", "passage": "words"}),
                ("truth", "extraction-truth.jsonl", {"text": "", "truth": "words"}),
            ):
                with self.subTest(fmt=fmt, name=name):
                    root = self.corpus()
                    add_document(root, fmt, **extra)
                    self.assert_refused(root, file)


class JudgeTextlessFiles(MiniCorpus):
    def draft(self, name: str, root: Path, change: dict) -> Path:
        """A smoke draft whose first judgment is changed."""

        draft = _draft_root(Path(tempfile.mkdtemp(dir=self.tmp)), name)
        _write_smoke_draft(draft, corpus_root=root)
        path = draft / "qrels.draft.documents.jsonl"
        rows = _read_jsonl(path)
        rows[0].update(change)
        _write_jsonl(path, rows)
        return draft

    def test_a_judgment_of_a_file_without_text_cites_nothing(self) -> None:
        root = self.corpus()
        doc_id = add_document(root, "picture", "")
        target = {"document_id": doc_id, "document_text_sha256": EMPTY_SHA256}
        for grade in (0, 1, 2, 3):
            draft = self.draft("textless", root, {**target, "grade": grade, "evidence_passage_ids": []})
            validate_judgment_set(draft, root, allow_draft=True)
        passage = sidecar_rows(root, "passages.jsonl")[0]["_id"]
        for grade in (1, 2, 3):
            draft = self.draft("textless", root, {**target, "grade": grade, "evidence_passage_ids": [passage]})
            with self.assertRaises(SdcError) as caught:
                validate_judgment_set(draft, root, allow_draft=True)
            self.assertEqual(caught.exception.field, "evidence_passage_ids")
            self.assertIn("without text", caught.exception.message)

    def test_publishing_accepts_a_file_without_text_without_evidence(self) -> None:
        draft = _draft_root(self.tmp / "publish", "textless")
        _write_smoke_draft(draft, corpus_root=self.built)
        freeze_split(draft)
        path = draft / "qrels.draft.documents.jsonl"
        rows = _read_jsonl(path)
        rows[0].update(document_text_sha256=EMPTY_SHA256, evidence_passage_ids=[])
        _write_jsonl(path, rows)
        publish(draft, self.tmp / "published")

        rows[0].update(document_text_sha256="b" * 64)
        _write_jsonl(path, rows)
        with self.assertRaises(SdcError) as caught:
            publish(draft, self.tmp / "published-2")
        self.assertEqual(caught.exception.field, "evidence_passage_ids")


if __name__ == "__main__":
    unittest.main()
