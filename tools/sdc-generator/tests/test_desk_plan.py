"""The plan of the corpus `sdc-desk` and its build (SPEC-0004-R28, R29).

The plan of the real profile runs with a fake supply of texts and fake files of
a repository. The build runs a small profile with small sources of its own: a
toy dataset, a toy repository, and a few of the committed texts. No test needs
the network, a public dataset, or the history of Git.
"""

from __future__ import annotations

import csv
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from collections import Counter
from pathlib import Path, PurePosixPath
from types import SimpleNamespace
from typing import Any
from xml.etree import ElementTree

from support import (
    PROFILES_DIR,
    REPO_ROOT,
    SDC_ROOT,
    SOURCES_DIR,
    TOOL_ROOT,
    corpus_rows,
    manifest,
    sidecar_rows,
    temporary_directory,
    tree_digests,
)
from test_desk_sources import _digest_of, _git

from sdc_generator.build import build_corpus
from sdc_generator.desk import (
    _assign_rows,
    _Family,
    _relative_path,
    line_passages,
    measure_proportions,
    plan_desk,
)
from sdc_generator.desk_sources import SourceFile, TextPiece, passages, template_files, template_texts
from sdc_generator.errors import CACHE_MISS, PROFILE_INVALID, SCHEMA_INVALID, SdcError
from sdc_generator.jsonio import (
    jsonl_bytes,
    load_json_file,
    normalize_extracted,
    sha256_bytes,
    write_json_file,
)
from sdc_generator.profiles import DESK_RENDERERS, RENDERERS, LengthRow, load_profile
from sdc_generator.readers import read_rendered
from sdc_generator.sources import load_source_sets, load_templates
from sdc_generator.verify import verify_corpus

_READ_FORMATS = ("txt", "md", "html", "docx", "odt", "rtf", "epub", "eml", "pptx", "xlsx")
_EXPORT_TITLES = ("export of ", "exportação de ")


def _template(name: str) -> dict[str, Any]:
    return load_json_file(SOURCES_DIR / "templates" / f"{name}.json")


def _paragraph_pool(language: str) -> list[str]:
    articles = _template(f"syn-desk-articles-{language}-v1")["texts"]
    return [paragraph for article in articles for paragraph in article["paragraphs"]]


class FakeTexts:
    """Texts put together from the committed articles, all different."""

    def __init__(self) -> None:
        self.pools = {language: _paragraph_pool(language) for language in ("pt", "en")}
        self.titles = {
            language: [a["title"] for a in _template(f"syn-desk-articles-{language}-v1")["texts"]]
            for language in ("pt", "en")
        }
        self.taken: Counter[str] = Counter()

    def take(self, language: str, *, minimum: int) -> TextPiece:
        number = self.taken[language]
        self.taken[language] += 1
        pool, titles = self.pools[language], self.titles[language]
        paragraphs = [f"Entry {number} of {language}."]
        length = 0
        while length < max(minimum, 1500):
            paragraphs.append(pool[(number + len(paragraphs)) % len(pool)])
            length += len(paragraphs[-1])
        return TextPiece(
            source_item_id=f"fake-{language}",
            source_set_id="desk-public-v1",
            source_sha256="f" * 64,
            key=f"fake-{language}/{number}",
            language=language,
            title=titles[number % len(titles)],
            paragraphs=tuple(paragraphs),
        )


def _source_text(number: int, passage_count: int) -> str:
    # Lines of 100 characters: eleven of them are one passage.
    lines = [f"let value_{number}_{line} = {line};".ljust(100, "/") for line in range(11 * passage_count)]
    return "\n".join(lines) + "\n"


def fake_repository() -> list[SourceFile]:
    counts = [1] * 120 + [2, 3, 4, 5, 6, 7] * 80 + [8, 12, 21] * 45 + [22, 33, 50] * 20 + [51, 90, 200] * 15
    return [
        SourceFile(
            source_item_id="fake-code",
            source_set_id="desk-repository-v1",
            source_sha256="e" * 64,
            key=f"fake-code/{number}",
            name=f"module_{number}.rs",
            folder="src",
            extension=".rs",
            text=_source_text(number, count),
        )
        for number, count in enumerate(counts)
    ]


def _body_passages(document: Any) -> int:
    return sum(block.kind != "heading" for block in document.blocks)


class DeskPlanTests(unittest.TestCase):
    """The real profile, planned once."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.profile = load_profile(PROFILES_DIR / "sdc-desk.json")
        cls.source_sets = load_source_sets(SOURCES_DIR)
        cls.templates = load_templates(SOURCES_DIR, cls.source_sets)
        cls.plan = plan_desk(
            profile=cls.profile,
            seed=cls.profile.default_seed,
            source_sets=cls.source_sets,
            templates=cls.templates,
            sdc_root=SDC_ROOT,
            texts=FakeTexts(),
            repository=fake_repository(),
        )
        cls.originals = {d.doc_id: d for d in cls.plan.documents if d.byte_copy_of is None}

    def test_the_desk_profile_has_the_proportions_of_a_desk(self) -> None:
        # SPEC-0004-R28: the shares of the spec, within 2 points.
        wanted = {
            "documents": 0.28,
            "code": 0.09,
            "data": 0.34,
            "images": 0.29,
            "with_an_exact_copy": 0.34,
            "with_the_text_of_another_file": 0.26,
            "without_text": 0.26,
            "passages_in_long_files": 0.79,
            "document_names_glued": 0.10,
            "document_names_letters_and_digits": 0.18,
        }
        measured = measure_proportions(self.plan.documents)
        for name, share in wanted.items():
            with self.subTest(name=name):
                self.assertAlmostEqual(measured[name], share, delta=0.02)
        self.assertEqual(len(self.plan.documents), 6000)

    def test_each_format_has_exactly_the_files_of_the_profile(self) -> None:
        wanted = {fmt: count for counts in self.profile.desk.formats.values() for fmt, count in counts.items()}
        self.assertEqual(Counter(d.format for d in self.plan.documents), Counter(wanted))

    def test_each_row_of_lengths_has_exactly_its_files(self) -> None:
        kinds = {fmt: kind for kind, counts in self.profile.desk.formats.items() for fmt in counts}
        lengths: dict[str, list[int]] = {kind: [] for kind in self.profile.desk.lengths}
        for document in self.plan.documents:
            if document.blocks:
                lengths[kinds[document.format]].append(_body_passages(document))
        for kind, rows in self.profile.desk.lengths.items():
            self.assertEqual(len(lengths[kind]), sum(row.files for row in rows), kind)
            for row in rows:
                with self.subTest(kind=kind, row=row):
                    self.assertEqual(sum(row.low <= n <= row.high for n in lengths[kind]), row.files)

    def test_no_format_has_more_passages_than_it_may(self) -> None:
        most = {"eml": 8, "pptx": 28, "xlsx": 50, "rtf": 84, "md": 230, "odt": 230, "docx": 600, "html": 600}
        most.update({"scanned-pdf": 1, "scanned-image": 1, "epub": 1500, "yaml": 17, "toml": 17})
        for document in self.plan.documents:
            if document.format in most:
                self.assertLessEqual(_body_passages(document), most[document.format], document.doc_id)
            if document.format == "epub":
                self.assertGreaterEqual(_body_passages(document), 9, document.doc_id)

    def test_the_families_have_the_sizes_of_the_profile_and_no_long_crowd(self) -> None:
        kind_of = {fmt: kind for kind, counts in self.profile.desk.formats.items() for fmt in counts}
        sizes: dict[str, Counter[int]] = {kind: Counter() for kind in self.profile.desk.copies}
        for cluster in self.plan.clusters:
            original = self.originals[cluster["canonical_document_id"]]
            size = len(cluster["member_document_ids"])
            sizes[kind_of[original.format]][size] += 1
            if size > 3:
                self.assertLessEqual(_body_passages(original), 50, original.doc_id)
        for kind, wanted in self.profile.desk.copies.items():
            self.assertEqual(sizes[kind], Counter({s: n for s, n in wanted.items() if n}), kind)

    def test_copies_keep_the_name_lie_beside_or_move_and_change_as_often_as_wanted(self) -> None:
        by_id = {d.doc_id: d for d in self.plan.documents}
        shapes: Counter[str] = Counter()
        for cluster in self.plan.clusters:
            members = [by_id[i] for i in cluster["member_document_ids"]]
            paths = [PurePosixPath(d.relative_path) for d in members]
            if len({p.parent for p in paths}) == 1:
                shapes["same folder"] += 1
            elif len({p.name for p in paths}) == 1:
                shapes["same name"] += 1
            else:
                shapes["both differ"] += 1
        total = sum(shapes.values())
        self.assertAlmostEqual(shapes["same name"] / total, 0.67, delta=0.04)
        self.assertAlmostEqual(shapes["same folder"] / total, 0.15, delta=0.04)

    def test_no_two_families_share_a_text(self) -> None:
        texts = [d.text for d in self.originals.values() if d.blocks]
        self.assertEqual(len(texts), len(set(texts)))

    def test_each_committed_text_is_one_document_with_its_passages(self) -> None:
        pieces = [
            piece
            for template in self.plan.templates.values()
            if template.data["kind"] == "texts"
            for piece in template_texts(template)
        ]
        self.assertEqual(len(pieces), 260)
        documents = {d.text: d for d in self.originals.values() if d.blocks}
        for piece in pieces:
            text = "\n\n".join([piece.title, *passages(piece.paragraphs)])
            self.assertIn(text, documents, piece.key)
            self.assertNotIn(documents[text].format, ("scanned-pdf", "scanned-image", "xlsx", "epub"))

    def test_each_committed_code_file_is_in_the_corpus_under_its_name(self) -> None:
        files = [
            file
            for template in self.plan.templates.values()
            if template.data["kind"] == "source_files"
            for file in template_files(template)
        ]
        self.assertEqual(len(files), 110)
        own = {
            (PurePosixPath(d.relative_path).suffix, d.title): d
            for d in self.originals.values()
            if d.source_item_id == "syn-desk-code-v1"
        }
        self.assertEqual(len(own), 110)
        for file in files:
            document = own[(file.extension, file.name)]
            self.assertTrue(PurePosixPath(document.relative_path).stem.startswith(PurePosixPath(file.name).stem))
            self.assertEqual(document.text.split(), file.text.split())

    def test_every_path_is_a_windows_path_of_its_root(self) -> None:
        seen = set()
        for document in self.plan.documents:
            path = document.relative_path
            root = "files/code/" if document.is_code else "files/documents/"
            self.assertTrue(path.startswith(root), path)
            self.assertLessEqual(len(path), 180, path)
            for part in path.split("/"):
                self.assertTrue(part, path)
                self.assertFalse(set(part) & set('<>:"\\|?*'), path)
                self.assertFalse(part.endswith((".", " ")), path)
                self.assertNotRegex(part.split(".")[0].casefold(), r"^(con|prn|aux|nul|com\d|lpt\d)$")
            seen.add(path.casefold())
        self.assertEqual(len(seen), len(self.plan.documents))

    def test_a_scan_is_one_page(self) -> None:
        from sdc_generator.layout import apply_layout

        for document in self.plan.documents:
            if document.format in ("scanned-pdf", "scanned-image"):
                apply_layout(document)


class RowTests(unittest.TestCase):
    def test_a_file_with_many_copies_is_not_a_long_one(self) -> None:
        # The family of four comes first, and its size fits the long row.
        families = [_Family("data", "data/1", 4), *(_Family("data", f"data/{n}", 1) for n in range(2, 8))]
        rows = (LengthRow(5, 60, 70), LengthRow(5, 40, 90))
        spec = SimpleNamespace(lengths={"data": rows}, formats={"data": {"xml": 10}})
        _assign_rows(SimpleNamespace(desk=spec), "data", families)
        self.assertEqual((families[0].row, families[0].low, families[0].high), (1, 40, 50))


class PathTests(unittest.TestCase):
    def test_a_name_that_would_make_the_path_too_long_is_cut_at_a_word(self) -> None:
        folder = "Documentos/" + "pasta " * 10
        path = _relative_path("files/documents", folder, "relatório " * 20, ".docx")
        # Room is left for the `-2` of a taken path.
        self.assertLessEqual(len(path), 180 - 4)
        self.assertTrue(path.endswith("relatório.docx"), path)


class LinePassageTests(unittest.TestCase):
    def test_passages_are_whole_lines_with_their_indentation(self) -> None:
        text = "def a():\n    return 1\n\n\ndef b():\n    return 2\n"
        self.assertEqual(
            line_passages(text, characters=25),
            ["def a():\n    return 1", "def b():\n    return 2"],
        )

    def test_a_line_longer_than_a_passage_stays_whole(self) -> None:
        long = "x" * 50
        self.assertEqual(line_passages(f"a\n{long}\nb", characters=10), ["a", long, "b"])

    def test_a_file_of_blank_lines_has_no_passage(self) -> None:
        self.assertEqual(line_passages("\n   \n"), [])


# ---------------------------------------------------------------------------
# a small desk, built
# ---------------------------------------------------------------------------

_SMALL_DESK = {
    "measured_on": "2026-12-25",
    "proportions": {
        "documents": 0.28,
        "code": 0.093,
        "data": 0.34,
        "images": 0.287,
        "with_an_exact_copy": 0.313,
        "with_the_text_of_another_file": 0.227,
        "without_text": 0.26,
        "passages_in_long_files": 0.406,
        "document_names_glued": 0.1,
        "document_names_letters_and_digits": 0.18,
    },
    "folders": 40,
    "formats": {
        "documents": {"pdf": 6, "scanned-pdf": 2, "empty-pdf": 4, "txt": 8, "html": 4, "md": 4, "docx": 3,
                      "odt": 2, "rtf": 2, "xlsx": 2, "pptx": 1, "epub": 2, "eml": 2},
        "code": {"code": 14},
        "data": {"xml": 34, "json": 10, "csv": 3, "yaml": 1, "toml": 1, "log": 2},
        "images": {"picture": 35, "scanned-image": 8},
    },
    "lengths": {
        "documents": [[18, 1, 1], [12, 2, 7], [6, 9, 28], [2, 60, 60]],
        "code": [[5, 1, 1], [7, 2, 7], [2, 8, 21]],
        "data": [[36, 1, 1], [9, 2, 3], [4, 4, 14], [2, 60, 70]],
        "images": [[8, 1, 1]],
    },
    "copies": {
        "documents": {"2": 3},
        "code": {"2": 1},
        "data": {"2": 6, "4": 2, "8": 1},
        "images": {"2": 4, "3": 1},
    },
    "copies_that_keep_the_name": 0.67,
    "copies_in_the_same_folder": 0.15,
}  # fmt: skip


def small_profile() -> dict[str, Any]:
    return {
        "schema_version": 1,
        "corpus_id": "testdesk",
        "source_set_ids": ["desk-synthetic-v1", "desk-public-v1", "desk-repository-v1"],
        "default_seed": "testdesk-v1",
        "extends": None,
        "target_documents": 150,
        "target_passages": 795,
        "max_committed_bytes": None,
        "renderers": [*RENDERERS, *DESK_RENDERERS],
        "injection": {
            "exact_byte_copies": 29,
            "exact_text_copies": 0,
            "scanned_variants": 0,
            "near_duplicate_documents": 0,
            "version_groups": 0,
            "boilerplate_documents": 0,
        },
        "scan_recipes": ["clean-150dpi-bilevel-png", "noise-skew-150dpi-bilevel-png"],
        "clock_start": "2009-01-01T00:00:00Z",
        "clock_end": "2025-12-31T23:59:59Z",
        "desk": json.loads(json.dumps(_SMALL_DESK)),
    }


class SmallSources:
    """Sources of a small desk: a toy dataset, a toy repository, a few texts."""

    def __init__(self, root: Path) -> None:
        self.repo = root / "repository"
        self.sources = root / "sdc" / "sources"
        self.datasets = root / "datasets"
        self.profile = root / "testdesk.json"
        (self.sources / "templates").mkdir(parents=True)
        for lock in ("renderers.lock.json", "renderers.desk.lock.json"):
            shutil.copyfile(SDC_ROOT / lock, root / "sdc" / lock)
        shutil.copytree(SOURCES_DIR / "notices", self.sources / "notices")
        commit, digest = self._repository()
        self._synthetic()
        self._datasets()
        self._repository_set(commit, digest)
        write_json_file(self.profile, small_profile())

    def _license(self, set_name: str) -> dict[str, str]:
        items = load_json_file(SOURCES_DIR / f"{set_name}.json")["items"]
        return items[0]["license"]

    def _repository(self) -> tuple[str, str]:
        files = {
            f"src/part_{number}.rs": _source_text(number, count).encode()
            for number, count in enumerate([1] * 8 + [2, 3, 4, 5, 6, 7] * 2 + [8, 13, 21] * 2)
        }
        (self.repo / "src").mkdir(parents=True)
        for path, data in files.items():
            (self.repo / path).write_bytes(data)
        shutil.copyfile(REPO_ROOT / "LICENSE", self.repo / "LICENSE")
        _git(self.repo, "init", "--quiet")
        _git(self.repo, "add", "src", "LICENSE")
        _git(self.repo, "commit", "--quiet", "-m", "files")
        return _git(self.repo, "rev-parse", "HEAD"), _digest_of(files, list(files))

    def _synthetic(self) -> None:
        manifest_value = load_json_file(SOURCES_DIR / "desk-synthetic-v1.json")
        keep = {
            "syn-desk-articles-pt-v1": ("texts", 2),
            "syn-desk-articles-en-v1": ("texts", 2),
            "syn-desk-notes-v1": ("texts", 3),
            "syn-desk-code-v1": ("files", 4),
        }
        for item in manifest_value["items"]:
            template = _template(item["template_id"])
            if item["template_id"] in keep:
                field, count = keep[item["template_id"]]
                template[field] = template[field][:count]
            path = self.sources / "templates" / f"{item['template_id']}.json"
            write_json_file(path, template)
            item["template_sha256"] = sha256_bytes(path.read_bytes())
        write_json_file(self.sources / "desk-synthetic-v1.json", manifest_value)

    def _datasets(self) -> None:
        items = []
        for language in ("pt", "en"):
            pool = _paragraph_pool(language)
            rows = [
                {
                    "_id": f"{language}-{number}",
                    "title": f"Toy {language} text {number}",
                    "text": "\n\n".join(
                        [f"Entry {number} of the toy set.", *(pool[(number + step) % len(pool)] for step in range(5))]
                    ),
                }
                for number in range(400)
            ]
            folder = self.datasets / f"toy-{language}"
            (folder / "data").mkdir(parents=True)
            data = jsonl_bytes(rows)
            (folder / "data" / "corpus.jsonl").write_bytes(data)
            (folder / "dataset-lock.json").write_text(json.dumps({"fingerprint": "a" * 64}), encoding="utf-8")
            items.append(
                {
                    "source_item_id": f"toy-{language}-v1",
                    "origin": "dataset",
                    "dataset_id": f"toy-{language}",
                    "language": language,
                    "fingerprint": "a" * 64,
                    "corpus_sha256": sha256_bytes(data),
                    "license": self._license("desk-public-v1"),
                }
            )
        write_json_file(
            self.sources / "desk-public-v1.json",
            {
                "schema_version": 1,
                "source_set_id": "desk-public-v1",
                "redistribution_class": "sharealike-extension",
                "items": items,
            },
        )

    def _repository_set(self, commit: str, digest: str) -> None:
        value = load_json_file(SOURCES_DIR / "desk-repository-v1.json")
        value["items"][0].update(commit=commit, include=["src/**/*.rs"], exclude=[], files_sha256=digest)
        write_json_file(self.sources / "desk-repository-v1.json", value)

    def arguments(self, output: Path) -> dict[str, Any]:
        return {
            "profile_path": self.profile,
            "seed": "testdesk-v1",
            "sources_dir": self.sources,
            "cache": output.parent / "cache",
            "output": output,
            "repo_root": self.repo,
            "datasets_dir": self.datasets,
        }


def _family_key(row: dict[str, Any]) -> tuple[str, ...]:
    return tuple(row["metadata"]["duplicate_cluster_ids"]) or (row["_id"],)


class DeskBuildTests(unittest.TestCase):
    """A small desk, built once."""

    @classmethod
    def setUpClass(cls) -> None:
        cls._tmp = Path(tempfile.mkdtemp(prefix="sdc-desk-"))
        cls.small = SmallSources(cls._tmp)
        cls.corpus = cls._tmp / "out" / "testdesk"
        build_corpus(**cls.small.arguments(cls.corpus))
        cls.rows = corpus_rows(cls.corpus)
        cls.passages: dict[str, list[dict[str, Any]]] = {}
        for passage in sidecar_rows(cls.corpus, "passages.jsonl"):
            cls.passages.setdefault(passage["document_id"], []).append(passage)

    @classmethod
    def tearDownClass(cls) -> None:
        def writable(function: Any, path: str, _error: Any) -> None:
            # Git makes its objects read-only, and Windows then keeps them.
            os.chmod(path, 0o700)
            function(path)

        shutil.rmtree(cls._tmp, onexc=writable)

    def _path(self, row: dict[str, Any]) -> Path:
        return self.corpus / row["metadata"]["relative_path"]

    def _of_format(self, fmt: str) -> list[dict[str, Any]]:
        return [row for row in self.rows.values() if row["metadata"]["format"] == fmt]

    def test_the_small_desk_renders_every_format_and_verifies(self) -> None:
        self.assertEqual(verify_corpus(self.corpus)["documents"], 150)
        self.assertEqual(
            {row["metadata"]["format"] for row in self.rows.values()}, {*RENDERERS, *DESK_RENDERERS}
        )

    def test_the_desk_profile_is_deterministic(self) -> None:
        # SPEC-0004-R28: a second process with another hash seed and another
        # folder builds the same bytes.
        with temporary_directory() as directory:
            output = directory / "testdesk"
            arguments = self.small.arguments(output)
            environment = {**os.environ, "PYTHONHASHSEED": "7", "PYTHONPATH": str(TOOL_ROOT)}
            command = [
                sys.executable, "-m", "sdc_generator", "build",
                "--profile", str(arguments["profile_path"]),
                "--sources", str(arguments["sources_dir"]),
                "--cache", str(arguments["cache"]),
                "--output", str(output),
                "--repo-root", str(arguments["repo_root"]),
                "--datasets", str(arguments["datasets_dir"]),
            ]  # fmt: skip
            result = subprocess.run(command, env=environment, capture_output=True, text=True, check=False)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.strip(), manifest(self.corpus)["corpus_hash"])
            self.assertEqual(tree_digests(output), tree_digests(self.corpus))

    def test_copies_have_equal_bytes_different_paths_and_one_cluster(self) -> None:
        clusters = sidecar_rows(self.corpus, "duplicate-clusters.jsonl")
        self.assertEqual(sum(len(c["member_document_ids"]) - 1 for c in clusters), 29)
        for cluster in clusters:
            members = [self.rows[i] for i in cluster["member_document_ids"]]
            self.assertEqual(cluster["kind"], "exact_byte")
            self.assertEqual(len({self._path(m).read_bytes() for m in members}), 1)
            self.assertEqual(len({m["metadata"]["relative_path"].casefold() for m in members}), len(members))
            for member in members:
                self.assertEqual(member["metadata"]["duplicate_cluster_ids"], [cluster["cluster_id"]])

    def test_files_of_two_families_differ_in_bytes_and_text(self) -> None:
        for field in ("content_sha256", "text_sha256"):
            families: dict[str, set[tuple[str, ...]]] = {}
            for row in self.rows.values():
                if row["text"]:
                    families.setdefault(row["metadata"][field], set()).add(_family_key(row))
            self.assertEqual([keys for keys in families.values() if len(keys) > 1], [], field)

    def test_every_data_file_still_parses_in_its_format(self) -> None:
        def table(text: str) -> None:
            rows = [row for row in csv.reader(io.StringIO(text), strict=True) if row]
            self.assertEqual(len({len(row) for row in rows}), 1)

        def yaml(text: str) -> None:
            for line in filter(None, text.splitlines()):
                self.assertRegex(line, r'^(#.*|[\w-]+:|( {2})?[\w-]+: ("[^"]*"|\d+|\[[\d, ]+\]))$')

        def log(text: str) -> None:
            for line in filter(None, text.splitlines()):
                self.assertRegex(line, r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ (DEBUG|INFO|WARN|ERROR) ")

        parsers = {
            "json": json.loads,
            "xml": lambda text: ElementTree.fromstring(text.encode()),
            "csv": table,
            "yaml": yaml,
            "toml": tomllib.loads,
            "log": log,
        }
        for fmt, parse in parsers.items():
            rows = self._of_format(fmt)
            self.assertTrue(rows, fmt)
            for row in rows:
                with self.subTest(path=row["metadata"]["relative_path"]):
                    parse(self._path(row).read_text(encoding="utf-8"))

    def test_every_word_of_a_document_is_found_again_in_its_file(self) -> None:
        for fmt in _READ_FORMATS:
            rows = self._of_format(fmt)
            self.assertTrue(rows, fmt)
            for row in rows:
                found = normalize_extracted(read_rendered(fmt, self._path(row)))
                for passage in self.passages[row["_id"]]:
                    with self.subTest(fmt=fmt, passage=passage["_id"]):
                        self.assertIn(normalize_extracted(passage["text"]), found)

    def test_an_export_with_public_texts_names_their_dataset(self) -> None:
        data = [r for r in self.rows.values() if r["metadata"]["format"] in ("json", "xml")]
        exports = [r for r in data if r["title"].startswith(_EXPORT_TITLES)]
        self.assertTrue(exports)
        for row in exports:
            self.assertIn(row["metadata"]["source_item_id"], ("toy-pt-v1", "toy-en-v1"))
            self.assertEqual(row["metadata"]["source_set_id"], "desk-public-v1")
            self.assertIn("of the toy set", row["text"])
        for row in data:
            if row not in exports:
                self.assertEqual(row["metadata"]["source_item_id"], "syn-desk-data-v1")

    def test_a_missing_dataset_names_the_command_that_makes_it(self) -> None:
        with temporary_directory() as directory:
            arguments = self.small.arguments(directory / "testdesk")
            arguments["datasets_dir"] = directory / "nowhere"
            with self.assertRaises(SdcError) as caught:
                build_corpus(**arguments)
        self.assertEqual(caught.exception.code, CACHE_MISS)
        self.assertIn("python -m dataset_fetch prepare --dataset toy-pt", caught.exception.message)

    def _refused(self, change: Any) -> SdcError:
        value = small_profile()
        change(value)
        with temporary_directory() as directory:
            path = directory / "testdesk.json"
            write_json_file(path, value)
            arguments = self.small.arguments(directory / "testdesk")
            arguments["profile_path"] = path
            with self.assertRaises(SdcError) as caught:
                build_corpus(**arguments)
        return caught.exception

    def test_a_desk_that_misses_a_proportion_is_refused(self) -> None:
        error = self._refused(lambda p: p["desk"]["proportions"].update(without_text=0.3))
        self.assertEqual((error.code, error.field), (PROFILE_INVALID, "desk.proportions.without_text"))
        self.assertIn("0.260", error.message)
        self.assertIn("0.300", error.message)

    def test_a_desk_with_more_or_fewer_passages_than_wanted_is_refused(self) -> None:
        # 795 passages are more than 5 percent below 880.
        error = self._refused(lambda p: p.update(target_passages=880))
        self.assertEqual((error.code, error.field), (PROFILE_INVALID, "target_passages"))
        self.assertIn("got 795", error.message)

    def test_a_row_that_no_format_can_take_is_refused_by_its_name(self) -> None:
        def change(profile: dict[str, Any]) -> None:
            # No row of 9 passages or more is left for an EPUB.
            profile["desk"]["lengths"]["documents"] = [[20, 1, 1], [18, 2, 7]]

        error = self._refused(change)
        self.assertEqual(error.code, PROFILE_INVALID)
        self.assertIn("epub", error.message)

    def test_wrong_counts_of_the_desk_name_the_wrong_field(self) -> None:
        def rows(profile: dict[str, Any]) -> None:
            profile["desk"]["lengths"]["code"][0][0] += 1

        def formats(profile: dict[str, Any]) -> None:
            profile["desk"]["formats"]["images"]["picture"] += 1

        def family(profile: dict[str, Any]) -> None:
            profile["desk"]["copies"]["code"] = {"1": 2}

        def injection(profile: dict[str, Any]) -> None:
            profile["injection"]["exact_byte_copies"] = 28

        def proportion(profile: dict[str, Any]) -> None:
            del profile["desk"]["proportions"]["code"]

        def renderers(profile: dict[str, Any]) -> None:
            profile["renderers"] = list(RENDERERS)

        def no_desk(profile: dict[str, Any]) -> None:
            del profile["desk"]

        cases = {
            "desk.lengths.code": rows,
            "desk.formats": formats,
            "desk.copies.code.1": family,
            "injection.exact_byte_copies": injection,
            "desk.proportions.code": proportion,
            "renderers": renderers,
        }
        for field, change in (*cases.items(), ("renderers", no_desk)):
            with self.subTest(change=change.__name__):
                error = self._refused(change)
                self.assertEqual((error.code, error.field), (SCHEMA_INVALID, field), error.message)


if __name__ == "__main__":
    unittest.main()
