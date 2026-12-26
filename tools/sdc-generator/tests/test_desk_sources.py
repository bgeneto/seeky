"""Pinned local sources of the desk corpus and its supply of texts (SPEC-0004-R29)."""

from __future__ import annotations

import json
import os
import random
import subprocess
import unicodedata
import unittest
from pathlib import Path
from typing import Any

from support import REPO_ROOT, SOURCES_DIR, temporary_directory

from sdc_generator.compose import validate_template
from sdc_generator.desk_sources import (
    DatasetTexts,
    RepositoryFiles,
    SourceFile,
    TextPiece,
    passages,
    template_files,
    template_texts,
)
from sdc_generator.errors import (
    CACHE_MISS,
    LICENSE_INELIGIBLE,
    LICENSE_NOTICE_MISSING,
    PROFILE_COUNT_MISMATCH,
    SCHEMA_INVALID,
    SOURCE_HASH_MISMATCH,
    SOURCE_PIN_MISSING,
    SdcError,
)
from sdc_generator.jsonio import jsonl_bytes, load_json_file, sha256_bytes
from sdc_generator.sources import (
    License,
    SourceItem,
    TemplateSource,
    load_source_sets,
    load_templates,
    validate_source_set,
)

DATASETS_DIR = REPO_ROOT / "bench" / "datasets"
FINGERPRINT = "a" * 64

# Five documents: one for each way a title is found, one that is not Latin.
DOCUMENTS = [
    {"_id": "d1", "title": "Field title", "text": "Field title\n\nFirst body line.\n\nSecond body line."},
    {"_id": "d2", "title": "", "text": "Heading line\n\n" + "A sentence of the body. " * 20},
    {
        "_id": "d3",
        "title": "",
        "text": '"One two three four five six seven eight nine ten eleven twelve thirteen. Next one.',
    },
    {"_id": "d4", "title": "Greek", "text": "Greek\n\n" + "αβγδε words " * 10},
    {"_id": "d5", "title": "Short", "text": "Short\n\nTiny."},
]


def _license(license_id: str = "CC-BY-SA-4.0") -> dict[str, str]:
    return {
        "id": license_id,
        "text_url": "https://example.org/terms",
        "text_sha256": "b" * 64,
        "attribution": "Synthetic test source",
        "notice_path": "notices/local.txt",
    }


def _dataset_raw(corpus_sha256: str, *, language: str = "en", dataset_id: str = "toy") -> dict[str, Any]:
    return {
        "source_item_id": f"{dataset_id}-v1",
        "origin": "dataset",
        "dataset_id": dataset_id,
        "language": language,
        "fingerprint": FINGERPRINT,
        "corpus_sha256": corpus_sha256,
        "license": _license(),
    }


def _repository_raw(commit: str, digest: str, **changes: Any) -> dict[str, Any]:
    raw = {
        "source_item_id": "repo-v1",
        "origin": "repository",
        "commit": commit,
        "include": ["src/**/*.rs", "src/**/*.py"],
        "exclude": ["**/fixtures/**", "src/generated.rs"],
        "files_sha256": digest,
        "license": _license("MIT"),
    }
    raw.update(changes)
    return raw


def _load(
    root: Path,
    items: list[dict[str, Any]],
    redistribution_class: str,
    *,
    notice: str = "CC-BY-SA-4.0 and MIT notice",
):
    (root / "notices").mkdir(parents=True, exist_ok=True)
    (root / "notices" / "local.txt").write_text(notice, encoding="utf-8")
    manifest = {
        "schema_version": 1,
        "source_set_id": "local-v1",
        "redistribution_class": redistribution_class,
        "items": items,
    }
    (root / "local-v1.json").write_text(json.dumps(manifest), encoding="utf-8")
    return load_source_sets(root)["local-v1"]


def _write_dataset(
    datasets: Path,
    documents: list[dict[str, Any]],
    *,
    dataset_id: str = "toy",
    language: str = "en",
) -> dict[str, Any]:
    """Write a prepared dataset and return the raw source item that pins it."""

    folder = datasets / dataset_id
    (folder / "data").mkdir(parents=True)
    data = jsonl_bytes(documents)
    (folder / "data" / "corpus.jsonl").write_bytes(data)
    (folder / "dataset-lock.json").write_text(json.dumps({"fingerprint": FINGERPRINT}), encoding="utf-8")
    return _dataset_raw(sha256_bytes(data), language=language, dataset_id=dataset_id)


def _items(root: Path, raws: list[dict[str, Any]], redistribution_class: str = "sharealike-extension"):
    return _load(root / "sources", raws, redistribution_class).items


def _supply(root: Path, documents: list[dict[str, Any]] = DOCUMENTS, seed: str = "seed-1") -> DatasetTexts:
    raw = _write_dataset(root / "datasets", documents)
    return DatasetTexts(_items(root, [raw]), root / "datasets", seed)


def _take_all(supply: DatasetTexts, language: str = "en", minimum: int = 1) -> list[TextPiece]:
    pieces = []
    # No test dataset has 100 texts: a supply that gives a text twice never ends.
    for _ in range(100):
        try:
            pieces.append(supply.take(language, minimum=minimum))
        except SdcError as error:
            if error.code != PROFILE_COUNT_MISMATCH:
                raise
            return pieces
    raise AssertionError("the supply never ran out")


def _git(repository: Path, *arguments: str) -> str:
    # A GIT_DIR of the caller would send these commands to another repository.
    environment = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    environment.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
    command = [
        "git",
        "-C",
        str(repository),
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.org",
        "-c",
        "core.autocrlf=false",
        "-c",
        "commit.gpgsign=false",
        *arguments,
    ]
    result = subprocess.run(command, env=environment, capture_output=True, check=True)
    return result.stdout.decode("ascii").strip()


REPOSITORY_FILES = {
    "src/b.py": b"print('b')\n",
    "src/a/lib.rs": b"pub fn a() {}\n",
    "src/a/notes.md": b"not code\n",
    "src/a/fixtures/data.rs": b"fixture\n",
    "src/generated.rs": b"generated\n",
    "src/large.rs": b"x" * 400_001,
    "src/limit.rs": b"y" * 400_000,
    "other/c.rs": b"outside\n",
}
CHOSEN = ["src/a/lib.rs", "src/b.py", "src/limit.rs"]


def _digest_of(files: dict[str, bytes], chosen: list[str]) -> str:
    joined = b"".join(
        path.encode() + b"\0" + str(len(files[path])).encode() + b"\0" + files[path] for path in sorted(chosen)
    )
    return sha256_bytes(joined)


def _make_repository(root: Path) -> tuple[Path, str]:
    repository = root / "repository"
    for name, data in REPOSITORY_FILES.items():
        path = repository / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    _git(repository, "init", "--quiet")
    _git(repository, "add", "--all")
    _git(repository, "commit", "--quiet", "-m", "files")
    return repository, _git(repository, "rev-parse", "HEAD")


class DatasetSourceTests(unittest.TestCase):
    def test_a_dataset_source_is_refused_when_its_hash_differs(self) -> None:
        # SPEC-0004-R29.
        with temporary_directory() as root:
            raw = _write_dataset(root / "datasets", DOCUMENTS)
            items = _items(root, [raw])
            corpus = root / "datasets" / "toy" / "data" / "corpus.jsonl"
            original = corpus.read_bytes()
            corpus.write_bytes(original.replace(b"Tiny.", b"Tinz."))
            with self.assertRaises(SdcError) as caught:
                DatasetTexts(items, root / "datasets", "seed-1")
            self.assertEqual(caught.exception.code, SOURCE_HASH_MISMATCH)

            corpus.write_bytes(original)
            lock = root / "datasets" / "toy" / "dataset-lock.json"
            lock.write_text(json.dumps({"fingerprint": "c" * 64}), encoding="utf-8")
            with self.assertRaises(SdcError) as caught:
                DatasetTexts(items, root / "datasets", "seed-1")
            self.assertEqual(caught.exception.code, SOURCE_HASH_MISMATCH)

    def test_a_missing_copy_names_the_command_that_makes_it(self) -> None:
        with temporary_directory() as root:
            items = _items(root, [_dataset_raw("d" * 64)])
            with self.assertRaises(SdcError) as caught:
                DatasetTexts(items, root / "datasets", "seed-1")
            self.assertEqual(caught.exception.code, CACHE_MISS)
            self.assertIn("python -m dataset_fetch prepare --dataset toy", caught.exception.message)
            self.assertNotIn(str(root), caught.exception.as_json())

    def test_a_dataset_item_needs_every_pin_in_the_right_form(self) -> None:
        cases = {
            "fingerprint": "abc",
            "corpus_sha256": "E" * 64,
            "dataset_id": "../toy",
            "language": "de",
        }
        with temporary_directory() as root:
            for index, (field, value) in enumerate(cases.items()):
                raw = _dataset_raw("d" * 64)
                raw[field] = value
                with self.assertRaises(SdcError) as caught:
                    _load(root / str(index), [raw], "sharealike-extension")
                self.assertEqual(caught.exception.field, field)
            raw = _dataset_raw("d" * 64)
            del raw["corpus_sha256"]
            with self.assertRaises(SdcError) as caught:
                _load(root / "missing", [raw], "sharealike-extension")
            self.assertEqual(caught.exception.code, SOURCE_PIN_MISSING)


class CorpusClassTests(unittest.TestCase):
    def test_a_committed_corpus_refuses_a_dataset_source(self) -> None:
        # SPEC-0004-R29. The permissive set with a permissive license leaves
        # the origin as the only reason to refuse.
        dataset = _dataset_raw("d" * 64)
        dataset["license"] = _license("MIT")
        repository = _repository_raw("e" * 40, "d" * 64)
        with temporary_directory() as root:
            for index, raw in enumerate((dataset, repository)):
                directory = root / str(index)
                source_set = _load(directory, [raw], "permissive-core")
                with self.assertRaises(SdcError) as caught:
                    validate_source_set(directory, source_set, repo_root=REPO_ROOT)
                self.assertEqual(caught.exception.code, LICENSE_INELIGIBLE, raw["origin"])

    def test_a_committed_corpus_refuses_the_desk_source_sets(self) -> None:
        sets = load_source_sets(SOURCES_DIR)
        for set_id in ("desk-public-v1", "desk-repository-v1"):
            with self.assertRaises(SdcError) as caught:
                validate_source_set(SOURCES_DIR, sets[set_id], repo_root=REPO_ROOT)
            self.assertEqual(caught.exception.code, LICENSE_INELIGIBLE, set_id)

    def test_a_corpus_that_is_never_committed_accepts_both_classes_but_not_local_only(self) -> None:
        raw = _dataset_raw("d" * 64)
        raw["license"] = _license("MIT")
        with temporary_directory() as root:
            for redistribution in ("permissive-core", "sharealike-extension", "local-only"):
                directory = root / redistribution
                source_set = _load(directory, [raw], redistribution)
                if redistribution != "local-only":
                    validate_source_set(directory, source_set, repo_root=REPO_ROOT, require_permissive_core=False)
                    continue
                with self.assertRaises(SdcError) as caught:
                    validate_source_set(directory, source_set, repo_root=REPO_ROOT, require_permissive_core=False)
                self.assertEqual(caught.exception.code, LICENSE_INELIGIBLE)

    def test_a_sharealike_license_needs_the_sharealike_class(self) -> None:
        with temporary_directory() as root:
            source_set = _load(root / "share", [_dataset_raw("d" * 64)], "sharealike-extension")
            validate_source_set(root / "share", source_set, repo_root=REPO_ROOT, require_permissive_core=False)

            source_set = _load(root / "core", [_dataset_raw("d" * 64)], "permissive-core")
            with self.assertRaises(SdcError) as caught:
                validate_source_set(root / "core", source_set, repo_root=REPO_ROOT, require_permissive_core=False)
            self.assertEqual(caught.exception.code, LICENSE_INELIGIBLE)

            raw = _dataset_raw("d" * 64)
            raw["license"] = _license("CC-BY-NC-SA-4.0")
            source_set = _load(root / "nc", [raw], "sharealike-extension", notice="CC-BY-NC-SA-4.0")
            with self.assertRaises(SdcError) as caught:
                validate_source_set(root / "nc", source_set, repo_root=REPO_ROOT, require_permissive_core=False)
            self.assertEqual(caught.exception.code, LICENSE_INELIGIBLE)

    def test_a_local_source_needs_its_notice(self) -> None:
        with temporary_directory() as root:
            source_set = _load(root, [_dataset_raw("d" * 64)], "sharealike-extension", notice="no license named")
            with self.assertRaises(SdcError) as caught:
                validate_source_set(root, source_set, repo_root=REPO_ROOT, require_permissive_core=False)
            self.assertEqual(caught.exception.code, LICENSE_NOTICE_MISSING)

    def test_a_repository_source_pins_the_license_of_the_repository(self) -> None:
        with temporary_directory() as root:
            source_set = _load(root, [_repository_raw("e" * 40, "d" * 64)], "permissive-core")
            with self.assertRaises(SdcError) as caught:
                validate_source_set(root, source_set, repo_root=REPO_ROOT, require_permissive_core=False)
            self.assertEqual(caught.exception.code, SOURCE_HASH_MISMATCH)
            self.assertEqual(caught.exception.file, "LICENSE")


class DesksManifestTests(unittest.TestCase):
    def test_the_desk_source_sets_validate(self) -> None:
        sets = load_source_sets(SOURCES_DIR)
        for set_id in ("desk-public-v1", "desk-repository-v1"):
            validate_source_set(SOURCES_DIR, sets[set_id], repo_root=REPO_ROOT, require_permissive_core=False)
        self.assertEqual(sets["desk-public-v1"].redistribution_class, "sharealike-extension")
        self.assertEqual(sets["desk-repository-v1"].redistribution_class, "permissive-core")

    def test_the_desk_datasets_are_pinned_as_the_datasets_pin_themselves(self) -> None:
        items = load_source_sets(SOURCES_DIR)["desk-public-v1"].items
        self.assertEqual(
            [(item.dataset_id, item.language) for item in items],
            [("mldr-pt", "pt"), ("mldr-en", "en")],
        )
        for item in items:
            folder = DATASETS_DIR / item.dataset_id
            manifest = load_json_file(folder / "manifest.json")
            lock = load_json_file(folder / "dataset-lock.json")
            self.assertEqual(item.fingerprint, lock["fingerprint"])
            self.assertEqual(item.corpus_sha256, manifest["local_file_sha256"]["data/corpus.jsonl"])
            self.assertEqual(item.license.text_url, manifest["license"]["terms_url"])
            self.assertEqual(item.license.text_sha256, manifest["terms_sha256"])
            self.assertEqual(item.license.id, "CC-BY-SA-4.0")

    def test_a_dataset_source_names_the_terms_of_its_authors(self) -> None:
        # The card of a copy can state a wider license than the authors do.
        for item in load_source_sets(SOURCES_DIR)["desk-public-v1"].items:
            notice = (SOURCES_DIR / item.license.notice_path).read_text(encoding="utf-8")
            _, found, section = notice.partition(f"\n{item.source_item_id} (")
            self.assertTrue(found, item.source_item_id)
            self.assertRegex(section.partition("\n\n")[0], r"(?m)^Terms of the authors: https://\S+$")

    def test_the_desk_sources_add_no_template_to_the_other_profiles(self) -> None:
        sets = load_source_sets(SOURCES_DIR)
        templates = load_templates(SOURCES_DIR, sets)
        used = {template.source_set_id for template in templates.values()}
        self.assertFalse(used & {"desk-public-v1", "desk-repository-v1"})


class TextSupplyTests(unittest.TestCase):
    def test_a_text_that_opens_with_a_sentence_is_named_by_its_subject_and_stays_whole(self) -> None:
        body = "A sentence of the body. " * 20
        for opening, title in (
            ("Ada Lovelace (1815\u20131852) was an English mathematician.", "Ada Lovelace"),
            ("The 1991 election was held on 13 January.", "The 1991 election"),
            ("Tern, a small seabird of the coast, nests on sand and feeds its young with fish.", "Tern"),
            ("This is a list of the lakes of a county.", "This is a list of the lakes of a county"),
            ("is a painter whose name the text has lost.", "is a painter whose name the text has lost"),
            ("One two three four five six seven eight nine ten eleven twelve thirteen",
             "One two three four five six seven eight nine ten eleven twelve"),
        ):
            with self.subTest(opening=opening), temporary_directory() as root:
                text = f"{opening}\n\n{body}"
                (piece,) = _take_all(_supply(root, [{"_id": "d1", "title": "", "text": text}]))
                self.assertEqual(piece.title, title)
                self.assertEqual(piece.paragraphs, (opening, body.strip()))

    def test_titles_and_paragraphs_come_from_each_kind_of_text(self) -> None:
        with temporary_directory() as root:
            pieces = {piece.key: piece for piece in _take_all(_supply(root))}
        field = pieces["toy-v1/d1"]
        self.assertEqual(field.title, "Field title")
        self.assertEqual(field.paragraphs, ("First body line.", "Second body line."))
        first_line = pieces["toy-v1/d2"]
        self.assertEqual(first_line.title, "Heading line")
        self.assertEqual(len(first_line.paragraphs), 1)
        self.assertTrue(first_line.paragraphs[0].startswith("A sentence"))
        post = pieces["toy-v1/d3"]
        self.assertEqual(post.title, "One two three four five six seven eight nine ten eleven twelve")
        self.assertTrue(post.paragraphs[0].startswith('"One two'))
        self.assertEqual(
            (field.source_item_id, field.source_set_id, field.language), ("toy-v1", "local-v1", "en")
        )
        self.assertEqual(len(field.source_sha256), 64)

    def test_a_text_in_another_script_is_left_out(self) -> None:
        with temporary_directory() as root:
            keys = [piece.key for piece in _take_all(_supply(root))]
        self.assertNotIn("toy-v1/d4", keys)
        self.assertEqual(len(keys), 4)

    def test_portuguese_and_punctuation_count_as_latin(self) -> None:
        text = "Título\n\nAção, coração e 1º lugar: “preço” – R$ 10 € 50 % a 5 °C …"
        with temporary_directory() as root:
            pieces = _take_all(_supply(root, [{"_id": "d1", "title": "", "text": text}]))
        self.assertEqual([piece.title for piece in pieces], ["Título"])

    def test_text_is_nfc_with_lf_and_without_control_characters(self) -> None:
        body = unicodedata.normalize("NFD", "ação ") * 20 + "\x00\r\nsecond line"
        with temporary_directory() as root:
            (piece,) = _take_all(_supply(root, [{"_id": "d1", "title": "T", "text": body}]))
        self.assertEqual(piece.paragraphs, (("ação " * 20).strip(), "second line"))

    def test_each_text_is_used_at_most_once(self) -> None:
        documents = [
            {"_id": f"d{index}", "title": f"Title {index}", "text": f"Body number {index}."} for index in range(8)
        ]
        documents.append({"_id": "same", "title": "Again", "text": "Body number 0."})
        with temporary_directory() as root:
            pieces = _take_all(_supply(root, documents))
        bodies = [piece.paragraphs for piece in pieces]
        self.assertEqual(len(bodies), 8)
        self.assertEqual(len(set(bodies)), 8)

    def test_the_list_of_texts_is_unchanged_for_the_same_seed(self) -> None:
        documents = [
            {"_id": f"d{index}", "title": f"Title {index}", "text": f"Body number {index}."} for index in range(20)
        ]
        orders = []
        for seed in ("seed-1", "seed-1", "seed-2"):
            with temporary_directory() as root:
                orders.append([piece.key for piece in _take_all(_supply(root, documents, seed))])
        self.assertEqual(orders[0], orders[1])
        self.assertNotEqual(orders[0], orders[2])
        self.assertNotEqual(orders[0], sorted(orders[0]))

    def test_take_gives_only_texts_with_the_minimum_length(self) -> None:
        with temporary_directory() as root:
            supply = _supply(root)
            long = supply.take("en", minimum=200)
            self.assertEqual(long.key, "toy-v1/d2")
            with self.assertRaises(SdcError) as caught:
                supply.take("en", minimum=200)
            self.assertEqual(caught.exception.code, PROFILE_COUNT_MISMATCH)
            # A text that was too short for one request stays unused.
            self.assertEqual(len(_take_all(supply)), 3)

    def test_each_language_has_the_texts_of_all_its_datasets(self) -> None:
        with temporary_directory() as root:
            datasets = root / "datasets"
            raws = [
                _write_dataset(datasets, [{"_id": "1", "title": title, "text": text}], dataset_id=name, language=language)
                for name, language, title, text in (
                    ("um", "pt", "A", "Primeiro."),
                    ("one", "en", "B", "First."),
                    ("two", "en", "C", "Second."),
                )
            ]
            supply = DatasetTexts(_items(root, raws), datasets, "seed-1")
            self.assertEqual(sorted(piece.title for piece in _take_all(supply, "en")), ["B", "C"])
            self.assertEqual([piece.title for piece in _take_all(supply, "pt")], ["A"])

    def test_a_key_is_ascii_whatever_the_id_is(self) -> None:
        # The derivation takes ASCII keys only.
        documents = [{"_id": name, "title": name, "text": f"Body of {name}."} for name in ("ação", "nação")]
        with temporary_directory() as root:
            keys = [piece.key for piece in _take_all(_supply(root, documents))]
        self.assertTrue(all(key.isascii() for key in keys), keys)
        self.assertEqual(len(set(keys)), 2)

    def test_a_row_without_text_is_a_typed_error(self) -> None:
        with temporary_directory() as root:
            with self.assertRaises(SdcError) as caught:
                _supply(root, [{"_id": "d1", "title": "T"}])
        self.assertEqual(caught.exception.code, SCHEMA_INVALID)
        self.assertEqual(caught.exception.line, 1)


class RepositoryFilesTests(unittest.TestCase):
    def _files(self, root: Path, **changes: Any) -> RepositoryFiles:
        repository, commit = _make_repository(root)
        raw = _repository_raw(commit, _digest_of(REPOSITORY_FILES, CHOSEN), **changes)
        item = _items(root, [raw], "permissive-core")[0]
        # The working tree is not the source: a change there changes nothing.
        (repository / "src" / "b.py").write_bytes(b"changed\n")
        return RepositoryFiles(item, repository)

    def test_the_chosen_files_are_read_from_the_commit_and_sorted(self) -> None:
        with temporary_directory() as root:
            files = list(self._files(root))
        self.assertEqual([f"{file.folder}/{file.name}" for file in files], CHOSEN)
        first = files[0]
        self.assertEqual(
            first,
            SourceFile(
                source_item_id="repo-v1",
                source_set_id="local-v1",
                source_sha256=_digest_of(REPOSITORY_FILES, CHOSEN),
                key="repo-v1/src/a/lib.rs",
                name="lib.rs",
                folder="src/a",
                extension=".rs",
                text="pub fn a() {}\n",
            ),
        )
        self.assertEqual(files[1].text, "print('b')\n")

    def test_a_repository_source_is_refused_when_its_hash_differs(self) -> None:
        with temporary_directory() as root:
            with self.assertRaises(SdcError) as caught:
                self._files(root, exclude=[])
        self.assertEqual(caught.exception.code, SOURCE_HASH_MISMATCH)

    def test_a_missing_commit_says_how_to_get_it(self) -> None:
        with temporary_directory() as root:
            repository, _ = _make_repository(root)
            item = _items(root, [_repository_raw("0" * 40, "d" * 64)], "permissive-core")[0]
            with self.assertRaises(SdcError) as caught:
                RepositoryFiles(item, repository)
        self.assertEqual(caught.exception.code, CACHE_MISS)
        self.assertIn("git fetch --unshallow", caught.exception.message)

    def test_a_commit_must_be_a_full_hash(self) -> None:
        with temporary_directory() as root:
            with self.assertRaises(SdcError) as caught:
                _load(root, [_repository_raw("e064e169", "d" * 64)], "permissive-core")
        self.assertEqual(caught.exception.field, "commit")


class PassageTests(unittest.TestCase):
    def test_short_paragraphs_are_joined_whole_up_to_the_limit(self) -> None:
        self.assertEqual(passages(["aaaa", "bbbb", "cccc"], characters=9), ["aaaa\nbbbb", "cccc"])

    def test_a_long_paragraph_is_cut_at_sentences(self) -> None:
        self.assertEqual(
            passages(["One two. Three four! Five?"], characters=12), ["One two.", "Three four!", "Five?"]
        )

    def test_a_sentence_longer_than_the_limit_stays_whole(self) -> None:
        self.assertEqual(passages(["a" * 30, "b"], characters=10), ["a" * 30, "b"])

    def test_passages_lose_only_white_space_and_keep_the_limit(self) -> None:
        generator = random.Random(29)
        for _ in range(200):
            limit = generator.randint(20, 120)
            paragraphs = []
            sentences = []
            for _ in range(generator.randint(1, 8)):
                own = [
                    " ".join("x" * generator.randint(1, 9) for _ in range(generator.randint(1, 8)))
                    + generator.choice(".!?")
                    for _ in range(generator.randint(1, 6))
                ]
                sentences.extend(own)
                paragraphs.append(" ".join(own))
            result = passages(paragraphs, characters=limit)
            self.assertEqual("".join("".join(result).split()), "".join("".join(paragraphs).split()))
            for passage in result:
                self.assertTrue(len(passage) <= limit or passage in sentences, passage)


def _template(data: dict[str, Any]) -> TemplateSource:
    return TemplateSource(
        source_item_id="syn-desk-test-v1",
        source_set_id="local-v1",
        template_id="syn-desk-test-v1",
        template_sha256="f" * 64,
        data=data,
        license=License("MIT", "https://example.org", "b" * 64, "", "notices/local.txt"),
    )


def _data(kind: str, **fields: Any) -> dict[str, Any]:
    return {"schema_version": 1, "template_id": "syn-desk-test-v1", "kind": kind, "domain": "desk", **fields}


def _texts() -> dict[str, Any]:
    return _data(
        "texts",
        texts=[
            {"id": "b", "language": "pt", "title": "Segundo", "topic": "obra", "paragraphs": ["Um.", "Dois."]},
            {"id": "a", "language": "en", "title": "First", "topic": "work", "paragraphs": ["One."]},
        ],
    )


def _source_files() -> dict[str, Any]:
    return _data(
        "source_files",
        files=[
            {"id": "z", "name": "main.rs", "folder": "app/src", "language_name": "Rust", "text": "fn main() {}\n"},
            {"id": "a", "name": "run.py", "folder": "tools", "language_name": "Python", "text": "print(1)\n"},
        ],
    )


class TemplateTests(unittest.TestCase):
    def test_the_new_kinds_of_templates_are_accepted(self) -> None:
        for data in (
            _data("words", pools={"nouns": ["obra"], "verbs": {"pt": ["ler"], "en": ["read"]}}),
            _texts(),
            _source_files(),
        ):
            validate_template(_template(data))

    def test_a_wrong_template_names_the_wrong_field(self) -> None:
        cases: list[tuple[dict[str, Any], str]] = [
            (_data("words"), "pools"),
            (_data("words", pools={}), "pools"),
            (_data("words", pools={"nouns": []}), "pools.nouns"),
            (_data("words", pools={"nouns": {"pt": [""]}}), "pools.nouns.pt"),
            (_data("words", pools={"nouns": ["a"]}, extra=1), "extra"),
            (_data("texts", texts=[]), "texts"),
            (_data("source_files", files=[]), "files"),
        ]
        for field, value in (
            ("id", "a"),
            ("title", ""),
            ("topic", None),
            ("paragraphs", []),
            ("paragraphs", ["a\r\nb"]),
            ("paragraphs", [unicodedata.normalize("NFD", "ação")]),
        ):
            data = _texts()
            data["texts"][0][field] = value
            cases.append((data, "texts[1].id" if field == "id" else f"texts[0].{field}"))
        for field, value in (
            ("name", "Makefile"),
            ("name", "a/b.rs"),
            ("folder", "../up"),
            ("language_name", ""),
            ("text", "a\r\n"),
        ):
            data = _source_files()
            data["files"][0][field] = value
            cases.append((data, f"files[0].{field}"))
        data = _source_files()
        del data["files"][1]["text"]
        cases.append((data, "files[1].text"))
        for data, field in cases:
            with self.assertRaises(SdcError) as caught:
                validate_template(_template(data))
            self.assertEqual((caught.exception.code, caught.exception.field), (SCHEMA_INVALID, field))

    def test_the_pieces_of_a_template_keep_the_order_of_the_file(self) -> None:
        pieces = template_texts(_template(_texts()))
        self.assertEqual([piece.key for piece in pieces], ["syn-desk-test-v1/b", "syn-desk-test-v1/a"])
        self.assertEqual(pieces[0].paragraphs, ("Um.", "Dois."))
        self.assertEqual((pieces[0].language, pieces[0].title, pieces[0].source_sha256), ("pt", "Segundo", "f" * 64))
        files = template_files(_template(_source_files()))
        self.assertEqual([file.name for file in files], ["main.rs", "run.py"])
        self.assertEqual((files[0].folder, files[0].extension, files[0].text), ("app/src", ".rs", "fn main() {}\n"))

    def test_a_template_of_another_kind_is_refused(self) -> None:
        for function, data in ((template_texts, _source_files()), (template_files, _texts())):
            with self.assertRaises(SdcError) as caught:
                function(_template(data))
            self.assertEqual(caught.exception.field, "kind")


if __name__ == "__main__":
    unittest.main()
