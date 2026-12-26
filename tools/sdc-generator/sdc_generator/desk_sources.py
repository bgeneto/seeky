"""The supply of texts of the desk corpus (SPEC-0004-R29).

Three kinds of material: texts of prepared public datasets, files of this
repository at a pinned commit, and committed templates. The datasets and the
repository are read from the local copy, never from the network, and only when
their bytes have the pinned hash.
"""

from __future__ import annotations

import hashlib
import re
import subprocess
from collections.abc import Iterable, Sequence
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Any, Protocol, overload

from . import derive
from .compose import validate_template
from .errors import (
    CACHE_MISS,
    IO_ERROR,
    PROFILE_COUNT_MISMATCH,
    SCHEMA_INVALID,
    SOURCE_HASH_MISMATCH,
    SdcError,
)
from .jsonio import load_json_bytes, load_json_file, nfc, sha256_file
from .sources import SourceItem, TemplateSource

# A larger file of the repository is not the source code of a person's desk.
REPOSITORY_FILE_LIMIT = 400_000
_TITLE_WORDS = 12
# "Ada Lovelace (1815–1852) was an English mathematician": a line with such a
# verb is a sentence, and what stands before one of these marks is its subject.
_VERB = re.compile(r"(?:^| )(?:is|are|was|were) ")
_AFTER_THE_SUBJECT = re.compile(r" \(|[,;:] | (?:is|are|was|were) ")
_NAMES_NOTHING = {"", "This", "These", "It", "There", "He", "She", "They"}
_FOREIGN_SHARE = 0.01
# White space, ASCII, Latin letters with their supplements, general
# punctuation, and currency signs. Every other character is foreign.
_FOREIGN = re.compile(r"[^\s -~\u00a0-\u024f\u1e00-\u1eff\u2010-\u205e\u20a0-\u20cf]")
# Controls and lone surrogates: no renderer can write them.
_UNPRINTABLE = re.compile(r"[\x00-\x08\x0e-\x1b\x7f-\x84\x86-\x9f\ud800-\udfff\ufffe\uffff]")
_SENTENCE_END = re.compile(r"(?<=[.!?…])\s+")


@dataclass(frozen=True)
class TextPiece:
    source_item_id: str
    source_set_id: str
    source_sha256: str
    key: str
    language: str
    title: str
    paragraphs: tuple[str, ...]


class TextSupply(Protocol):
    def take(self, language: str, *, minimum: int) -> TextPiece:
        """The next unused text of this language with at least ``minimum`` characters."""
        ...


@dataclass(frozen=True)
class SourceFile:
    source_item_id: str
    source_set_id: str
    source_sha256: str
    key: str
    name: str
    folder: str
    extension: str
    text: str


def passages(paragraphs: Iterable[str], *, characters: int = 1200) -> list[str]:
    """Whole paragraphs joined with a newline up to this size; a longer one is cut at sentences."""

    result: list[str] = []
    current = ""
    for paragraph in paragraphs:
        paragraph = paragraph.strip()
        units = [paragraph] if len(paragraph) <= characters else _SENTENCE_END.split(paragraph)
        joiner = "\n"
        for unit in units:
            if not unit:
                continue
            if current and len(current) + len(joiner) + len(unit) <= characters:
                current += joiner + unit
            else:
                if current:
                    result.append(current)
                current = unit
            joiner = " "
    if current:
        result.append(current)
    return result


def _key(source_item_id: str, name: str) -> str:
    # Keys go into the derivation, which takes ASCII only.
    if not name.isascii() or "\0" in name:
        name = "sha256:" + hashlib.sha256(name.encode("utf-8", "surrogatepass")).hexdigest()
    return f"{source_item_id}/{name}"


# ---------------------------------------------------------------------------
# prepared datasets
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Entry:
    """Where one text of a dataset is; the text itself stays on disk."""

    key: str
    item: SourceItem
    path: Path
    offset: int
    size: int
    characters: int


def _title_and_paragraphs(title: str, text: str) -> tuple[str, tuple[str, ...]]:
    lines = _UNPRINTABLE.sub("", nfc(text)).splitlines()
    paragraphs = [line.strip() for line in lines if line.strip()]
    if not paragraphs:
        return "", ()
    title = " ".join(_UNPRINTABLE.sub("", nfc(title)).split())
    # A short first line that a blank line follows is the title of an untitled text.
    if not title and len(paragraphs) > 1 and lines[0].strip() and not lines[1].strip():
        if len(paragraphs[0].split()) <= _TITLE_WORDS and not _VERB.search(paragraphs[0]):
            title = paragraphs[0]
    if title:
        if " ".join(paragraphs[0].split()) == title:
            del paragraphs[0]
    else:
        # Any other text is named by the subject of its first sentence, or by how it starts; it stays whole.
        sentence = _SENTENCE_END.split(paragraphs[0], maxsplit=1)[0]
        start = " ".join(sentence.split()[:_TITLE_WORDS])
        subject = _AFTER_THE_SUBJECT.split(start, maxsplit=1)[0]
        title = (start if subject in _NAMES_NOTHING else subject).strip(" \"'.,;:!?")
    return title, tuple(paragraphs)


def _read_row(data: bytes, *, file: str, line: int) -> tuple[str, str, tuple[str, ...]]:
    row = load_json_bytes(data, file=file)
    if not (
        isinstance(row, dict)
        and isinstance(row.get("_id"), str)
        and isinstance(row.get("text"), str)
        and isinstance(row.get("title", ""), str)
    ):
        raise SdcError(SCHEMA_INVALID, "a row needs the strings _id and text", file=file, line=line)
    title, paragraphs = _title_and_paragraphs(row.get("title", ""), row["text"])
    return row["_id"], title, paragraphs


def _prepared_corpus(item: SourceItem, datasets_dir: Path) -> Path:
    """The corpus file of a dataset item, after its hashes were checked."""

    folder = datasets_dir / str(item.dataset_id)
    corpus = folder / "data" / "corpus.jsonl"
    lock = folder / "dataset-lock.json"
    display = f"datasets/{item.dataset_id}"
    if not corpus.is_file() or not lock.is_file():
        raise SdcError(
            CACHE_MISS,
            f"the prepared copy of {item.dataset_id} is missing; make it with "
            f"`python -m dataset_fetch prepare --dataset {item.dataset_id}`",
            file=display,
        )
    value = load_json_file(lock, display=f"{display}/dataset-lock.json")
    if not isinstance(value, dict) or value.get("fingerprint") != item.fingerprint:
        raise SdcError(
            SOURCE_HASH_MISMATCH,
            "the fingerprint of the prepared copy does not match the pin",
            file=f"{display}/dataset-lock.json",
            field="fingerprint",
        )
    digest = sha256_file(corpus)[0]
    if digest != item.corpus_sha256:
        raise SdcError(
            SOURCE_HASH_MISMATCH,
            f"corpus digest {digest} does not match the pin",
            file=f"{display}/data/corpus.jsonl",
            field="corpus_sha256",
        )
    return corpus


class DatasetTexts:
    """The texts of pinned datasets, each given once, in an order of the seed."""

    def __init__(self, items: Iterable[SourceItem], datasets_dir: Path, seed: str) -> None:
        entries: dict[str, list[_Entry]] = {}
        seen: set[bytes] = set()
        for item in items:
            path = _prepared_corpus(item, datasets_dir)
            for entry, digest in self._index(item, path):
                # The same body twice would be a copy that the plan did not make.
                if digest not in seen:
                    seen.add(digest)
                    entries.setdefault(str(item.language), []).append(entry)
        self._unused = {
            language: derive.ordered(found, seed, "desk-text-order", key=lambda entry: entry.key)
            for language, found in entries.items()
        }

    @staticmethod
    def _index(item: SourceItem, path: Path) -> Iterable[tuple[_Entry, bytes]]:
        file = f"datasets/{item.dataset_id}/data/corpus.jsonl"
        offset = 0
        try:
            with open(path, "rb") as handle:
                for number, data in enumerate(handle, start=1):
                    start, offset = offset, offset + len(data)
                    identifier, title, paragraphs = _read_row(data, file=file, line=number)
                    body = "\n".join(paragraphs)
                    foreign = len(_FOREIGN.findall(title)) + len(_FOREIGN.findall(body))
                    if not title or not body or foreign > _FOREIGN_SHARE * (len(title) + len(body)):
                        continue
                    entry = _Entry(
                        _key(item.source_item_id, identifier), item, path, start, len(data), len(body)
                    )
                    yield entry, hashlib.sha256(body.encode("utf-8")).digest()
        except OSError as exc:
            raise SdcError(IO_ERROR, f"cannot read: {exc.strerror}", file=file) from exc

    def take(self, language: str, *, minimum: int) -> TextPiece:
        unused = self._unused.get(language, [])
        index = next((index for index, entry in enumerate(unused) if entry.characters >= minimum), None)
        if index is None:
            raise SdcError(
                PROFILE_COUNT_MISMATCH,
                f"no unused {language!r} text has at least {minimum} characters",
                file="sources/",
            )
        entry = unused.pop(index)
        item = entry.item
        file = f"datasets/{item.dataset_id}/data/corpus.jsonl"
        try:
            with open(entry.path, "rb") as handle:
                handle.seek(entry.offset)
                data = handle.read(entry.size)
        except OSError as exc:
            raise SdcError(IO_ERROR, f"cannot read: {exc.strerror}", file=file) from exc
        _, title, paragraphs = _read_row(data, file=file, line=0)
        return TextPiece(
            source_item_id=item.source_item_id,
            source_set_id=item.source_set_id,
            source_sha256=str(item.corpus_sha256),
            key=entry.key,
            language=language,
            title=title,
            paragraphs=paragraphs,
        )


# ---------------------------------------------------------------------------
# files of this repository
# ---------------------------------------------------------------------------


def _pattern(pattern: str) -> re.Pattern[str]:
    """``**/`` is any number of folders, ``**`` anything, ``*`` stays in one name."""

    parts = re.split(r"(\*\*/|\*\*|\*)", pattern)
    wildcards = {"**/": "(?:[^/]*/)*", "**": ".*", "*": "[^/]*"}
    return re.compile("".join(wildcards.get(part, re.escape(part)) for part in parts))


def _git(repo_root: Path, *arguments: str, data: bytes | None = None) -> subprocess.CompletedProcess[bytes]:
    try:
        return subprocess.run(
            ["git", "--no-replace-objects", "-C", str(repo_root), *arguments],
            input=data,
            capture_output=True,
            check=False,
        )
    except OSError as exc:
        raise SdcError(IO_ERROR, f"cannot run git: {exc.strerror}") from exc


def _git_output(repo_root: Path, *arguments: str, data: bytes | None = None) -> bytes:
    result = _git(repo_root, *arguments, data=data)
    if result.returncode != 0:
        raise SdcError(IO_ERROR, f"git {arguments[0]} failed with status {result.returncode}")
    return result.stdout


def _chosen_blobs(item: SourceItem, repo_root: Path) -> list[tuple[str, str]]:
    """``(path, object)`` of the files that the item chooses, sorted by path."""

    commit = str(item.commit)
    if _git(repo_root, "cat-file", "-e", f"{commit}^{{commit}}").returncode != 0:
        raise SdcError(
            CACHE_MISS,
            f"commit {commit} is not in this clone; get it with `git fetch --unshallow`",
            file=f"sources/{item.source_set_id}.json",
            field="commit",
        )
    include = [_pattern(pattern) for pattern in item.include]
    exclude = [_pattern(pattern) for pattern in item.exclude]
    chosen = []
    listing = _git_output(repo_root, "ls-tree", "-r", "-l", "-z", "--full-tree", commit)
    for record in listing.split(b"\0")[:-1]:
        head, _, name = record.partition(b"\t")
        mode, _, blob, size = head.split()
        path = name.decode("utf-8", "surrogateescape")
        if (
            mode in (b"100644", b"100755")
            and int(size) <= REPOSITORY_FILE_LIMIT
            and any(pattern.fullmatch(path) for pattern in include)
            and not any(pattern.fullmatch(path) for pattern in exclude)
        ):
            chosen.append((path, blob.decode("ascii")))
    return sorted(chosen)


def _read_blobs(repo_root: Path, objects: list[str]) -> list[bytes]:
    request = "".join(f"{name}\n" for name in objects).encode("ascii")
    output = _git_output(repo_root, "cat-file", "--batch", data=request)
    blobs, offset = [], 0
    for _ in objects:
        end = output.index(b"\n", offset)
        header = output[offset:end].split()
        if len(header) != 3:
            raise SdcError(CACHE_MISS, "a file of the commit is not in this clone; get it with `git fetch`")
        size = int(header[2])
        blobs.append(output[end + 1 : end + 1 + size])
        offset = end + 1 + size + 1
    return blobs


class RepositoryFiles(Sequence[SourceFile]):
    """The files that a repository item pins, read from its commit, sorted by path."""

    def __init__(self, item: SourceItem, repo_root: Path) -> None:
        chosen = _chosen_blobs(item, repo_root)
        blobs = _read_blobs(repo_root, [blob for _, blob in chosen])
        digest = hashlib.sha256()
        for (path, _), data in zip(chosen, blobs, strict=True):
            digest.update(path.encode("utf-8", "surrogateescape") + b"\0" + str(len(data)).encode("ascii") + b"\0")
            digest.update(data)
        if digest.hexdigest() != item.files_sha256:
            raise SdcError(
                SOURCE_HASH_MISMATCH,
                f"files digest {digest.hexdigest()} does not match the pin",
                file=f"sources/{item.source_set_id}.json",
                field="files_sha256",
            )
        self._files = tuple(self._file(item, path, data) for (path, _), data in zip(chosen, blobs, strict=True))

    @staticmethod
    def _file(item: SourceItem, path: str, data: bytes) -> SourceFile:
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise SdcError(SCHEMA_INVALID, "a source file must be UTF-8", file=path) from exc
        folder, _, name = path.rpartition("/")
        return SourceFile(
            source_item_id=item.source_item_id,
            source_set_id=item.source_set_id,
            source_sha256=str(item.files_sha256),
            key=_key(item.source_item_id, path),
            name=name,
            folder=folder,
            extension=PurePosixPath(name).suffix,
            text=nfc(text.replace("\r\n", "\n").replace("\r", "\n")),
        )

    @overload
    def __getitem__(self, index: int) -> SourceFile: ...
    @overload
    def __getitem__(self, index: slice) -> tuple[SourceFile, ...]: ...
    def __getitem__(self, index: int | slice) -> SourceFile | tuple[SourceFile, ...]:
        return self._files[index]

    def __len__(self) -> int:
        return len(self._files)


# ---------------------------------------------------------------------------
# committed templates
# ---------------------------------------------------------------------------


def _entries(template: TemplateSource, kind: str, name: str) -> list[dict[str, Any]]:
    validate_template(template)
    if template.data["kind"] != kind:
        raise SdcError(
            SCHEMA_INVALID,
            f"template kind must be {kind!r}",
            file=f"sources/templates/{template.template_id}.json",
            field="kind",
        )
    return template.data[name]


def template_texts(template: TemplateSource) -> list[TextPiece]:
    """The pieces of a ``texts`` template, in the order of the file."""

    return [
        TextPiece(
            source_item_id=template.source_item_id,
            source_set_id=template.source_set_id,
            source_sha256=template.template_sha256,
            key=_key(template.source_item_id, entry["id"]),
            language=entry["language"],
            title=entry["title"],
            paragraphs=tuple(entry["paragraphs"]),
        )
        for entry in _entries(template, "texts", "texts")
    ]


def template_files(template: TemplateSource) -> list[SourceFile]:
    """The files of a ``source_files`` template, in the order of the file."""

    return [
        SourceFile(
            source_item_id=template.source_item_id,
            source_set_id=template.source_set_id,
            source_sha256=template.template_sha256,
            key=_key(template.source_item_id, entry["id"]),
            name=entry["name"],
            folder=entry["folder"],
            extension=PurePosixPath(entry["name"]).suffix,
            text=entry["text"],
        )
        for entry in _entries(template, "source_files", "files")
    ]
