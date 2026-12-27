"""The plan of the corpus `sdc-desk`: which file gets which text, name, folder, and copies.

SPEC-0004-R28, R29. The profile counts files. Files with the same bytes are a
family: the plan gives each family a row of lengths, a format, and a content,
and then one name and folder to each of its files. Every choice comes from
:mod:`sdc_generator.derive`.
"""

from __future__ import annotations

import dataclasses
import hashlib
import re
from collections import Counter
from collections.abc import Iterator, Sequence
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Any

from . import derive
from .canonical import EXTENSIONS, SEPARATOR, TEXTLESS_FORMATS, Block, Document
from .derive import parse_iso_utc, timestamp_between
from .desk_data import data_file, data_language
from .desk_names import TOPICS, Folder, _weighted, copy_stem, file_stem, folders
from .desk_sources import (
    SourceFile,
    TextPiece,
    TextSupply,
    passages,
    template_files,
    template_texts,
)
from .errors import PROFILE_INVALID, SCHEMA_INVALID, SdcError
from .jsonio import canonical_json_sha256, nfc
from .plan import Plan, _fits_one_page, _PathPool
from .profiles import DESK_FILE_KINDS, INJECTION_KEYS, Desk, LengthRow, Profile
from .renderlock import load_renderer_lock
from .sources import SourceSet, TemplateSource

# A file with more passages than this is a long one.
LONG_FILE_PASSAGES = 50
PASSAGE_CHARACTERS = 1200
# The longest relative path of a file.
_PATH_LIMIT = 180
# Room for the `-2` that a taken path gets.
_PATH_SPARE = 4
# A proportion may be this far from the wanted one.
_TOLERANCE = 0.02
# Below this number of documents, chance moves the shares of names further.
_NAMES_FROM_DOCUMENTS = 1000
_DOCUMENT_TEXT_MINIMUM = 600
_ATTEMPTS = 200

_DATA_FORMATS = DESK_FILE_KINDS["data"]
_SCANS = ("scanned-pdf", "scanned-image")
# A written text is used whole, with exactly its passages, and as text.
_NOT_FOR_WRITTEN_TEXTS = (*_SCANS, "xlsx", "epub")
_MOST_PASSAGES = {
    "scanned-pdf": 1,
    "scanned-image": 1,
    "eml": 8,
    "pptx": 28,
    "xlsx": 50,
    "rtf": 84,
    "md": 230,
    "odt": 230,
    "docx": 600,
    "html": 600,
    "epub": 1500,
    "yaml": 17,
    "toml": 17,
}
_FEWEST_PASSAGES = {"epub": 9}
# The share of each format in the passages of the long data files of a desk.
_LONG_DATA_SHARES = {"json": 46, "log": 26, "xml": 23, "csv": 4}
_SMALL_XML_FORMS = ((25, "settings_xml"), (45, "record_xml"), (30, "invoice_xml"))
_SMALL_FORMS = {
    "json": "record_json",
    "csv": "table_csv",
    "yaml": "config_yaml",
    "toml": "config_toml",
    "log": "program_log",
}
_LONG_FORMS = {"xml": "export_xml", "csv": "table_csv", "log": "program_log"}
# About how many characters one passage of a long file of this form has.
_CHARACTERS_PER_PASSAGE = {
    "settings_xml": 1170,
    "record_xml": 1150,
    "invoice_xml": 1130,
    "record_json": 1160,
    "table_csv": 1150,
    "config_yaml": 1175,
    "config_toml": 1175,
    "program_log": 1155,
    "export_json": 1025,
    "export_xml": 1100,
    "telemetry_json": 1185,
}
# Where a person keeps each kind of file. All have some in downloads and backup.
_TOPIC_WEIGHTS = {
    "document": (
        (28, "work"), (22, "study"), (18, "finance"), (14, "home"), (4, "health"),
        (3, "travel"), (3, "books"), (1, "documents"), (5, "downloads"), (2, "backup"),
    ),
    "data": ((35, "programs"), (25, "source"), (16, "finance"), (16, "work"), (5, "downloads"), (3, "backup")),
    "code": ((90, "source"), (5, "downloads"), (5, "backup")),
    "image": ((55, "photos"), (35, "programs"), (7, "downloads"), (3, "backup")),
}  # fmt: skip
_NAME_KINDS = {"documents": "document", "code": "code", "data": "data", "images": "image"}
_LANGUAGE_TAGS = {"pt": "pt-BR", "en": "en-US"}
_SHEET_NAMES = {"pt": "Dados", "en": "Data"}
_GLUED_SEPARATORS = re.compile(r"[ _\-]")
_WORD = re.compile(r"[^\W_]+")


def _invalid(message: str, *, profile: Profile, field: str) -> SdcError:
    return SdcError(PROFILE_INVALID, message, file=profile.path.name, field=field)


def line_passages(text: str, *, characters: int = PASSAGE_CHARACTERS) -> list[str]:
    """Whole lines up to this size, with their indentation; a longer line stays whole.

    Blank lines at the border of a passage fall away, because the separator
    between passages adds one.
    """

    result: list[str] = []
    chunk: list[str] = []
    size = 0

    def close() -> None:
        while chunk and not chunk[-1].strip():
            chunk.pop()
        if chunk:
            result.append("\n".join(chunk))
        chunk.clear()

    for line in text.split("\n"):
        if chunk and size + 1 + len(line) > characters:
            close()
        if not chunk and not line.strip():
            continue
        size = size + 1 + len(line) if chunk else len(line)
        chunk.append(line)
    close()
    return result


# ---------------------------------------------------------------------------
# committed templates
# ---------------------------------------------------------------------------


@dataclass
class _Material:
    """What the committed templates of the profile hold."""

    words: dict[str, Any]
    texts: list[TextPiece]
    files: list[SourceFile]
    # The words template that has each pool: the origin of what is made of it.
    pools: dict[str, TemplateSource]
    templates: dict[str, TemplateSource]


def _material(profile: Profile, source_sets: dict[str, SourceSet], templates: dict[str, TemplateSource]) -> _Material:
    material = _Material(words={"pools": {}}, texts=[], files=[], pools={}, templates={})
    for set_id in profile.source_set_ids:
        if set_id not in source_sets:
            raise SdcError(
                SCHEMA_INVALID,
                f"profile names unknown source set {set_id!r}",
                file=profile.path.name,
                field="source_set_ids",
            )
        for item in source_sets[set_id].items:
            if item.origin != "synthetic":
                continue
            template = templates.get(item.source_item_id)
            if template is None:
                raise SdcError(
                    SCHEMA_INVALID,
                    f"source item {item.source_item_id!r} has no synthetic template",
                    file=profile.path.name,
                    field="source_set_ids",
                )
            material.templates[item.source_item_id] = template
            kind = template.data.get("kind")
            if kind == "texts":
                material.texts.extend(template_texts(template))
            elif kind == "source_files":
                material.files.extend(template_files(template))
            elif kind == "words":
                for name, pool in template.data["pools"].items():
                    if name in material.words["pools"]:
                        raise SdcError(
                            SCHEMA_INVALID,
                            f"two templates have the pool {name!r}",
                            file=f"sources/templates/{template.template_id}.json",
                            field=f"pools.{name}",
                        )
                    material.words["pools"][name] = pool
                    material.pools[name] = template
            else:
                raise SdcError(
                    SCHEMA_INVALID,
                    f"the desk corpus has no use for a template of kind {kind!r}",
                    file=f"sources/templates/{template.template_id}.json",
                    field="kind",
                )
    return material


def _words_template(material: _Material, pool: str) -> TemplateSource:
    template = material.pools.get(pool)
    if template is None:
        raise SdcError(SCHEMA_INVALID, f"no template has the pool {pool!r}", field=f"pools.{pool}")
    return template


# ---------------------------------------------------------------------------
# families, rows, formats
# ---------------------------------------------------------------------------


@dataclass
class _Content:
    title: str
    language: str
    blocks: list[Block]
    source_set_id: str
    source_item_id: str
    source_sha256: str
    # The own name of a code file.
    name: str | None = None


@dataclass
class _Family:
    """The files that have the same bytes. ``low == 0``: they have no text."""

    kind: str
    key: str
    size: int
    low: int = 0
    high: int = 0
    row: int | None = None
    format: str = ""
    passages: int = 0
    written: TextPiece | SourceFile | None = None
    content: _Content | None = None


def _families(spec: Desk, kind: str, seed: str) -> list[_Family]:
    """One family for each content, in an order of the seed."""

    sizes = [size for size, count in sorted(spec.copies[kind].items(), reverse=True) for _ in range(count)]
    sizes.extend([1] * (sum(spec.formats[kind].values()) - sum(sizes)))
    order = derive.ordered(range(len(sizes)), seed, f"desk-family-order:{kind}")
    return [
        _Family(kind=kind, key=f"{kind}/{number:05d}", size=sizes[index])
        for number, index in enumerate(order, start=1)
    ]


def _rows_longest_first(rows: Sequence[LengthRow]) -> list[int]:
    return sorted(range(len(rows)), key=lambda index: (rows[index].low, rows[index].high), reverse=True)


def _assign_rows(profile: Profile, kind: str, families: list[_Family]) -> None:
    """Give each family its row, so that each row has exactly its files."""

    spec = profile.desk
    assert spec is not None
    rows = spec.lengths[kind]
    textless = sum(count for fmt, count in spec.formats[kind].items() if fmt in TEXTLESS_FORMATS)
    wanted = [(index, rows[index]) for index in _rows_longest_first(rows)]
    free = families
    for index, row in [*wanted, (None, LengthRow(textless, 0, 0))]:
        need = row.files
        rest: list[_Family] = []
        for family in free:
            # A file with many copies is not a long one.
            fits = family.size <= need and (family.size <= 3 or row.low <= LONG_FILE_PASSAGES)
            if not fits:
                rest.append(family)
                continue
            need -= family.size
            family.row, family.low, family.high = index, row.low, row.high
            if family.size > 3:
                family.high = min(row.high, LONG_FILE_PASSAGES)
        if need:
            field_name = f"desk.lengths.{kind}[{index}]" if index is not None else f"desk.formats.{kind}"
            raise _invalid(
                f"{need} files of the row {[row.files, row.low, row.high]} of {kind} "
                "have no family of copies that fits",
                profile=profile,
                field=field_name,
            )
        free = rest


def _weighted_order(families: Sequence[_Family], seed: str, purpose: str) -> list[_Family]:
    """Families in an order of the seed, a family of n files n times as early."""

    slots = [(family, number) for family in families for number in range(family.size)]
    ordered = derive.ordered(slots, seed, purpose, key=lambda slot: f"{slot[0].key}/{slot[1]}")
    return list({family.key: family for family, _ in ordered}.values())


def _place_written(
    profile: Profile,
    seed: str,
    families: Sequence[_Family],
    pieces: Sequence[TextPiece] | Sequence[SourceFile],
    *,
    lengths: Sequence[int],
) -> None:
    """Give each committed text or file a family of a row that has its length."""

    if not pieces:
        return
    order = _weighted_order(families, seed, f"desk-written:{families[0].kind}")
    for piece, count in zip(pieces, lengths, strict=True):
        chosen = next(
            (
                family
                for family in order
                if family.written is None and 0 < family.low <= count <= family.high
            ),
            None,
        )
        if chosen is None:
            raise _invalid(
                f"no row has a free place for the text {piece.key!r} with {count} passages",
                profile=profile,
                field=f"desk.lengths.{families[0].kind}",
            )
        chosen.written = piece
        chosen.low = chosen.high = chosen.passages = count


def _may_have(fmt: str, family: _Family, low: int, high: int) -> bool:
    if family.written is not None and fmt in _NOT_FOR_WRITTEN_TEXTS:
        return False
    return _FEWEST_PASSAGES.get(fmt, 1) <= high and _MOST_PASSAGES.get(fmt, high) >= low


def _assign_formats(profile: Profile, seed: str, kind: str, families: list[_Family]) -> None:
    """Give each family a format and its number of passages, longest rows first."""

    spec = profile.desk
    assert spec is not None
    free = {fmt: count for fmt, count in spec.formats[kind].items() if fmt not in TEXTLESS_FORMATS}
    textless = next((fmt for fmt in spec.formats[kind] if fmt in TEXTLESS_FORMATS), "")
    rows = spec.lengths[kind]
    order = _rows_longest_first(rows)
    long_passages: Counter[str] = Counter()

    for family in families:
        if family.row is None:
            family.format = textless

    def give(family: _Family, fmt: str) -> None:
        family.format = fmt
        free[fmt] -= family.size
        if not family.passages:
            family.passages = derive.uniform_int(
                seed,
                "desk-length",
                family.key,
                max(family.low, _FEWEST_PASSAGES.get(fmt, 1)),
                min(family.high, _MOST_PASSAGES.get(fmt, family.high)),
            )

    for position, index in enumerate(order):
        row = rows[index]
        field_name = f"desk.lengths.{kind}[{index}]"
        members = sorted((f for f in families if f.row == index), key=lambda f: -f.size)
        later = [rows[other] for other in order[position + 1 :]]
        # A format that no shorter row may have takes its files now. The last
        # row has all that is left, by chance like the others.
        for fmt in sorted(free, key=lambda name: (free[name], name)):
            if not later or any(_may_have(fmt, _Family(kind, "", 1), r.low, r.high) for r in later):
                continue
            for family in members:
                if not family.format and family.size <= free[fmt] and _may_have(fmt, family, family.low, family.high):
                    give(family, fmt)
            if free[fmt]:
                raise _invalid(
                    f"{free[fmt]} files of format {fmt!r} find no place in the row "
                    f"{[row.files, row.low, row.high]} or a shorter one",
                    profile=profile,
                    field=field_name,
                )
        for family in members:
            if family.format:
                continue
            choices = [
                fmt
                for fmt, count in free.items()
                if count >= family.size and _may_have(fmt, family, family.low, family.high)
            ]
            if not choices:
                raise _invalid(
                    f"no format is free for a family of {family.size} files in the row "
                    f"{[row.files, row.low, row.high]}",
                    profile=profile,
                    field=field_name,
                )
            if kind == "data" and row.low > LONG_FILE_PASSAGES:
                family.passages = derive.uniform_int(seed, "desk-length", family.key, family.low, family.high)
                added = family.passages * family.size
                total = sum(long_passages.values()) + added
                chosen = max(
                    choices,
                    key=lambda name: _LONG_DATA_SHARES.get(name, 0) * total - 100 * long_passages[name],
                )
                long_passages[chosen] += added
            else:
                chosen = _weighted(tuple((free[name], name) for name in choices), seed, "desk-format", family.key)
            give(family, chosen)


# ---------------------------------------------------------------------------
# contents
# ---------------------------------------------------------------------------


def _blocks(parts: Sequence[tuple[str, str]], *, sheet: str | None = None) -> list[Block]:
    return [
        Block(
            # Passages sort by their ID, so the number needs one width.
            block_id=f"b-{number:06d}",
            kind=kind,
            text=text,
            locator={} if sheet is None else {"sheet": sheet, "row": number, "column": 1},
        )
        for number, (kind, text) in enumerate(parts, start=1)
    ]


def _digest(blocks: Sequence[Block]) -> bytes:
    return hashlib.sha256(SEPARATOR.join(block.text for block in blocks).encode("utf-8")).digest()


def _sheet(family: _Family, language: str) -> str | None:
    return _SHEET_NAMES[language] if family.format == "xlsx" else None


def _written_document(family: _Family) -> _Content:
    piece = family.written
    assert isinstance(piece, TextPiece)
    parts = [("heading", piece.title), *(("paragraph", part) for part in passages(piece.paragraphs))]
    return _Content(
        title=piece.title,
        language=piece.language,
        blocks=_blocks(parts),
        source_set_id=piece.source_set_id,
        source_item_id=piece.source_item_id,
        source_sha256=piece.source_sha256,
    )


def _public_document(
    profile: Profile, family: _Family, language: str, texts: TextSupply, seen: set[bytes]
) -> _Content:
    """Texts one after the other until the document has its passages; the last one is cut."""

    for _ in range(_ATTEMPTS):
        parts: list[tuple[str, str]] = []
        first: TextPiece | None = None
        count = 0
        while count < family.passages:
            piece = texts.take(language, minimum=_DOCUMENT_TEXT_MINIMUM)
            first = first or piece
            chunk = passages(piece.paragraphs)[: family.passages - count]
            parts.append(("heading", piece.title))
            parts.extend(("paragraph", part) for part in chunk)
            count += len(chunk)
        assert first is not None
        blocks = _blocks(parts, sheet=_sheet(family, language))
        if family.format in _SCANS and not _fits_one_page(blocks):
            continue
        digest = _digest(blocks)
        if digest in seen:
            continue
        seen.add(digest)
        return _Content(
            title=first.title,
            language=_LANGUAGE_TAGS[language],
            blocks=blocks,
            source_set_id=first.source_set_id,
            source_item_id=first.source_item_id,
            source_sha256=first.source_sha256,
        )
    raise _invalid(
        f"no text gives the document {family.key} a content of its own",
        profile=profile,
        field=f"desk.lengths.{family.kind}[{family.row}]",
    )


def _compose_documents(profile: Profile, seed: str, families: Sequence[_Family], texts: TextSupply) -> None:
    seen: set[bytes] = set()
    public = []
    for family in families:
        if family.kind == "documents" and family.written is not None:
            family.content = _written_document(family)
            seen.add(_digest(family.content.blocks))
        elif family.format in _SCANS or (family.kind == "documents" and family.low):
            public.append(family)
    # Every second document of an order of the seed is Portuguese.
    order = derive.ordered(public, seed, "desk-document-language", key=lambda family: family.key)
    languages = {family.key: ("pt", "en")[number % 2] for number, family in enumerate(order)}
    for family in public:
        family.content = _public_document(profile, family, languages[family.key], texts, seen)


def _code_content(file: SourceFile, chunks: Sequence[str]) -> _Content:
    return _Content(
        title=file.name,
        language="en",
        blocks=_blocks([("code", chunk) for chunk in chunks]),
        source_set_id=file.source_set_id,
        source_item_id=file.source_item_id,
        source_sha256=file.source_sha256,
        name=file.name,
    )


def _compose_code(
    profile: Profile, seed: str, families: Sequence[_Family], repository: Sequence[SourceFile]
) -> None:
    """A code family holds one whole file: a committed one, or one of the repository."""

    seen: set[bytes] = set()
    for family in families:
        if family.written is not None:
            assert isinstance(family.written, SourceFile)
            family.content = _code_content(family.written, line_passages(family.written.text))
            seen.add(_digest(family.content.blocks))
    order = derive.ordered(range(len(repository)), seed, "desk-code-order")
    pool = [(repository[index], line_passages(repository[index].text)) for index in order]
    rows = profile.desk.lengths["code"]  # type: ignore[union-attr]
    rest = sorted(
        (family for family in families if family.written is None),
        key=lambda family: (-rows[family.row].low, -rows[family.row].high),
    )
    for family in rest:
        for index, (file, chunks) in enumerate(pool):
            if family.low <= len(chunks) <= family.high:
                del pool[index]
                content = _code_content(file, chunks)
                digest = _digest(content.blocks)
                if digest in seen:
                    continue
                seen.add(digest)
                family.content, family.passages = content, len(chunks)
                break
        if family.content is None:
            raise _invalid(
                f"the repository has no free file with {family.low} to {family.high} passages",
                profile=profile,
                field=f"desk.lengths.code[{family.row}]",
            )


def _data_form(fmt: str, passage_count: int, seed: str, key: str) -> str:
    if passage_count > LONG_FILE_PASSAGES:
        if fmt == "json":
            quarter = derive.uniform_int(seed, "desk-data-telemetry", key, 0, 3) == 0
            return "telemetry_json" if quarter else "export_json"
        return _LONG_FORMS[fmt]
    if fmt == "xml":
        return _weighted(_SMALL_XML_FORMS, seed, "desk-data-form", key)
    return _SMALL_FORMS[fmt]


class _Supplied:
    """The texts of one export. A second attempt reads the same ones again."""

    def __init__(self, texts: TextSupply, language: str) -> None:
        self.texts = texts
        self.language = language
        self.taken: list[TextPiece] = []

    def __iter__(self) -> Iterator[tuple[str, str]]:
        index = 0
        while True:
            if index == len(self.taken):
                self.taken.append(self.texts.take(self.language, minimum=1))
            piece = self.taken[index]
            index += 1
            yield piece.title, "\n".join(piece.paragraphs)


def _data_content(
    profile: Profile, seed: str, family: _Family, material: _Material, texts: TextSupply
) -> _Content:
    """A data file with the passages of its row, checked and not assumed."""

    key = family.key
    language = data_language(seed, key)
    form = _data_form(family.format, family.passages, seed, key)
    low = max(family.low, _FEWEST_PASSAGES.get(family.format, 1))
    high = min(family.high, _MOST_PASSAGES.get(family.format, family.high))
    if family.passages == 1:
        characters = derive.uniform_int(seed, "desk-data-size", key, 300, 1150)
    else:
        characters = int((family.passages - 0.5) * _CHARACTERS_PER_PASSAGE[form])
    supplied = _Supplied(texts, language) if form.startswith("export_") else None
    for _ in range(_ATTEMPTS):
        made = data_file(
            form,
            characters,
            seed=seed,
            key=key,
            words=material.words,
            texts=iter(supplied) if supplied else None,
        )
        chunks = line_passages(made.text)
        if low <= len(chunks) <= high:
            break
        if family.passages == 1:
            characters = characters * 4 // 5
        else:
            characters = int(characters * (family.passages - 0.5) / (len(chunks) - 0.5))
    else:
        raise _invalid(
            f"no {form} of {low} to {high} passages can be made for {key}",
            profile=profile,
            field=f"desk.lengths.data[{family.row}]",
        )
    family.passages = len(chunks)
    if supplied and supplied.taken:
        # Texts of a dataset: the file must not pass as synthetic.
        first = supplied.taken[0]
        origin = (first.source_set_id, first.source_item_id, first.source_sha256)
    else:
        template = _words_template(material, "sentences")
        origin = (template.source_set_id, template.source_item_id, template.template_sha256)
    return _Content(
        made.title,
        _LANGUAGE_TAGS[language],
        _blocks([("paragraph", chunk) for chunk in chunks]),
        *origin,
    )


def _textless_content(seed: str, family: _Family, material: _Material) -> _Content:
    """A file without text has a subject for its name, and nothing else."""

    language = derive.choose(("pt", "en"), seed, "desk-textless-language", family.key)
    pools = material.words["pools"]
    names = ("picture_subjects", "picture_words") if family.format == "picture" else ("vague_pair",)
    title = " ".join(derive.choose(pools[name][language], seed, f"desk-textless-{name}", family.key) for name in names)
    template = _words_template(material, names[0])
    return _Content(
        nfc(title), "und", [], template.source_set_id, template.source_item_id, template.template_sha256
    )


# ---------------------------------------------------------------------------
# names, folders, copies
# ---------------------------------------------------------------------------


class _FolderPicker:
    """A folder of a topic by the kind of the file; few folders have most files."""

    def __init__(self, tree: Sequence[Folder], seed: str) -> None:
        self.seed = seed
        self.all = [folder.path for folder in tree]
        self.topics: dict[str, list[str]] = {}
        for topic in TOPICS:
            paths = [folder.path for folder in tree if folder.topic == topic]
            order = derive.ordered(range(len(paths)), seed, f"desk-folder-rank:{topic}")
            if paths:
                self.topics[topic] = [paths[index] for index in order]

    def _draw(self, kind: str, key: str) -> str:
        choices = tuple((weight, topic) for weight, topic in _TOPIC_WEIGHTS[kind] if topic in self.topics)
        if not choices:
            return derive.choose(self.all, self.seed, "desk-file-folder", key)
        paths = self.topics[_weighted(choices, self.seed, "desk-file-topic", key)]
        u = derive.unit_float(self.seed, "desk-file-folder", key)
        return paths[int(len(paths) * u * u * u)]

    def pick(self, kind: str, key: str, *, used: set[str] = frozenset()) -> str:
        """A folder that is none of ``used``, while there is one."""

        for attempt in range(_ATTEMPTS):
            path = self._draw(kind, f"{key}/{attempt}")
            if path not in used:
                return path
        return next((path for path in self.all if path not in used), path)


def _relative_path(root: str, folder: str, stem: str, extension: str) -> str:
    """The path of a file; a stem that would make it too long is cut at a word."""

    room = _PATH_LIMIT - len(f"{root}/{folder}/{extension}") - _PATH_SPARE
    if len(stem) > room:
        cut = stem[: room + 1]
        breaks = [match.start() for match in _GLUED_SEPARATORS.finditer(cut)]
        stem = (cut[: breaks[-1]] if breaks else cut[:room]).strip(" .-_") or cut[:room]
    return f"{root}/{folder}/{stem}{extension}"


def _files(
    profile: Profile,
    seed: str,
    families: Sequence[_Family],
    material: _Material,
    recipes: dict[str, str],
    scan_options: dict[str, dict[str, Any]],
) -> tuple[list[Document], list[dict[str, Any]]]:
    """One document for each file, with its name and folder, and the clusters of copies."""

    spec = profile.desk
    assert spec is not None
    start, end = parse_iso_utc(profile.clock_start), parse_iso_utc(profile.clock_end)
    picker = _FolderPicker(folders(spec.folders, seed=seed, words=material.words), seed)
    paths = _PathPool()
    documents: list[Document] = []
    clusters: list[dict[str, Any]] = []
    numbers: Counter[str] = Counter()
    for family in families:
        content = family.content
        assert content is not None
        name_kind = _NAME_KINDS[family.kind]
        root = "files/code" if family.kind == "code" else "files/documents"
        if content.name is None:
            extension = EXTENSIONS[family.format]
            stem = file_stem(name_kind, content.title, seed=seed, key=family.key, words=material.words)
        else:
            extension = PurePosixPath(content.name).suffix
            stem = content.name[: -len(extension)] if extension else content.name
        folder = picker.pick(name_kind, family.key)
        used = {folder}
        numbers[family.kind] += 1
        doc_id = f"doc-desk-{family.kind}-{numbers[family.kind]:05d}"
        recipe = None
        if family.format in _SCANS:
            recipe = derive.choose(profile.scan_recipes, seed, "desk-scan-recipe", family.key)
        original = Document(
            doc_id=doc_id,
            # A file without text is known by its name only.
            title=content.title if content.blocks else stem,
            language=content.language,
            languages=(content.language,),
            format=family.format,
            file_class="source_code" if family.kind == "code" else "document",
            relative_path=paths.take(_relative_path(root, folder, stem, extension)),
            source_set_id=content.source_set_id,
            source_item_id=content.source_item_id,
            source_sha256=content.source_sha256,
            render_recipe_id=f"{recipes[family.format]}:{recipe}" if recipe else recipes[family.format],
            modified_at=timestamp_between(seed, "modified-at", doc_id, start, end),
            blocks=content.blocks,
            scan_recipe=recipe,
            scan_options=dict(scan_options[recipe]) if recipe else None,
        )
        documents.append(original)
        if family.size == 1:
            continue

        cluster = f"dup-byte-{len(clusters) + 1:05d}"
        original.duplicate_cluster_ids = [cluster]
        members = [doc_id]
        u = derive.unit_float(seed, "desk-copy-mode", family.key)
        keeps_name = u < spec.copies_that_keep_the_name
        same_folder = not keeps_name and u < spec.copies_that_keep_the_name + spec.copies_in_the_same_folder
        for number in range(1, family.size):
            key = f"{family.key}/{number}"
            copy_folder, copy_name = folder, stem
            if not same_folder:
                copy_folder = picker.pick(name_kind, key, used=used)
                used.add(copy_folder)
            if not keeps_name:
                if same_folder or derive.unit_float(seed, "desk-copy-name-kind", key) < 0.5:
                    copy_name = copy_stem(stem, seed=seed, key=key)
                else:
                    copy_name = file_stem(name_kind, content.title, seed=seed, key=key, words=material.words)
            copy = dataclasses.replace(
                original,
                doc_id=f"{doc_id}-copy-{number:02d}",
                relative_path=paths.take(_relative_path(root, copy_folder, copy_name, extension)),
                duplicate_cluster_ids=[cluster],
                byte_copy_of=doc_id,
                block_pages={},
                block_slides={},
            )
            documents.append(copy)
            members.append(copy.doc_id)
        clusters.append(
            {
                "cluster_id": cluster,
                "kind": "exact_byte",
                "canonical_document_id": doc_id,
                "member_document_ids": sorted(members),
            }
        )
    return documents, clusters


# ---------------------------------------------------------------------------
# the proportions
# ---------------------------------------------------------------------------


def _kind_of(document: Document) -> str:
    if document.is_code:
        return "code"
    if document.format in _DATA_FORMATS:
        return "data"
    if document.format in DESK_FILE_KINDS["images"]:
        return "images"
    return "documents"


def _has_glued_words(stem: str) -> bool:
    return any(left.islower() and right.isupper() for left, right in zip(stem, stem[1:]))


def _has_letters_and_digits(stem: str) -> bool:
    return any(
        any(char.isalpha() for char in word) and any(char.isdigit() for char in word)
        for word in _WORD.findall(stem)
    )


def measure_proportions(documents: Sequence[Document]) -> dict[str, float]:
    """The proportions of a list of files, by the names of the profile."""

    total = len(documents)
    kinds = Counter(_kind_of(document) for document in documents)
    copied = {d.doc_id for d in documents if d.byte_copy_of} | {d.byte_copy_of for d in documents if d.byte_copy_of}
    texts = Counter(d.text_sha256 for d in documents if d.blocks)
    lengths = [sum(block.kind != "heading" for block in d.blocks) for d in documents]
    stems = [
        PurePosixPath(d.relative_path).stem for d in documents if _kind_of(d) == "documents"
    ]

    def share(part: int, whole: int) -> float:
        return part / whole if whole else 0.0

    return {
        **{kind: share(kinds[kind], total) for kind in DESK_FILE_KINDS},
        "with_an_exact_copy": share(len(copied), total),
        "with_the_text_of_another_file": share(sum(n for n in texts.values() if n > 1), total),
        "without_text": share(sum(not d.blocks for d in documents), total),
        "passages_in_long_files": share(sum(n for n in lengths if n > LONG_FILE_PASSAGES), sum(lengths)),
        "document_names_glued": share(sum(map(_has_glued_words, stems)), len(stems)),
        "document_names_letters_and_digits": share(sum(map(_has_letters_and_digits, stems)), len(stems)),
    }


def _check_proportions(profile: Profile, documents: Sequence[Document]) -> None:
    measured = measure_proportions(documents)
    few = sum(_kind_of(d) == "documents" for d in documents) < _NAMES_FROM_DOCUMENTS
    for name, wanted in profile.desk.proportions.items():  # type: ignore[union-attr]
        if few and name.startswith("document_names_"):
            continue
        if abs(measured[name] - wanted) > _TOLERANCE:
            raise _invalid(
                f"the proportion {name} is {measured[name]:.3f}, the profile wants {wanted:.3f}",
                profile=profile,
                field=f"desk.proportions.{name}",
            )


# ---------------------------------------------------------------------------
# the plan
# ---------------------------------------------------------------------------


def _renderer_locks(profile: Profile, sdc_root: Path) -> tuple[dict[str, str], dict[str, Any], str]:
    """The recipe of each format, the scan recipes, and one hash of both locks."""

    recipes: dict[str, str] = {}
    hashes: dict[str, str] = {}
    scans: dict[str, Any] = {}
    for name in ("renderers.lock.json", "renderers.desk.lock.json"):
        lock, hashes[name] = load_renderer_lock(sdc_root / name)
        recipes.update({row["format"]: row["recipe"] for row in lock["formats"]})
        scans.update(lock["scan_recipes"])
    for recipe in profile.scan_recipes:
        if recipe not in scans:
            raise _invalid(
                f"profile scan recipe {recipe!r} is not in the renderer lock",
                profile=profile,
                field="scan_recipes",
            )
    return recipes, {key: scans[key] for key in profile.scan_recipes}, canonical_json_sha256(hashes)


def plan_desk(
    *,
    profile: Profile,
    seed: str,
    source_sets: dict[str, SourceSet],
    templates: dict[str, TemplateSource],
    sdc_root: Path,
    texts: TextSupply,
    repository: Sequence[SourceFile],
) -> Plan:
    """The files of a desk, with the counts and the proportions of the profile."""

    spec = profile.desk
    if spec is None:
        raise _invalid("the profile has no desk", profile=profile, field="desk")
    material = _material(profile, source_sets, templates)
    recipes, scan_options, lock_sha = _renderer_locks(profile, sdc_root)

    kinds = {kind: _families(spec, kind, seed) for kind in DESK_FILE_KINDS}
    for kind, members in kinds.items():
        _assign_rows(profile, kind, members)
    _place_written(
        profile,
        seed,
        kinds["documents"],
        material.texts,
        lengths=[len(passages(piece.paragraphs)) for piece in material.texts],
    )
    _place_written(
        profile,
        seed,
        kinds["code"],
        material.files,
        lengths=[len(line_passages(file.text)) for file in material.files],
    )
    for kind, members in kinds.items():
        _assign_formats(profile, seed, kind, members)

    families = [family for members in kinds.values() for family in members]
    _compose_documents(profile, seed, families, texts)
    _compose_code(profile, seed, kinds["code"], repository)
    for family in kinds["data"]:
        family.content = _data_content(profile, seed, family, material, texts)
    for family in families:
        if family.content is None:
            family.content = _textless_content(seed, family, material)

    documents, clusters = _files(profile, seed, families, material, recipes, scan_options)
    _check_one_text_per_family(profile, documents)
    _check_proportions(profile, documents)

    counts = {key: 0 for key in INJECTION_KEYS}
    counts["exact_byte_copies"] = sum(d.byte_copy_of is not None for d in documents)
    return Plan(
        profile=profile,
        seed=seed,
        documents=documents,
        clusters=clusters,
        versions=[],
        source_sets={key: source_sets[key] for key in profile.source_set_ids},
        templates=material.templates,
        boilerplate_families={},
        scan_recipes=scan_options,
        renderer_lock_sha256=lock_sha,
        injection_counts=counts,
        code_documents=sum(d.is_code for d in documents),
    )


def _check_one_text_per_family(profile: Profile, documents: Sequence[Document]) -> None:
    """A text that two families have would be a copy that the plan did not make."""

    seen: dict[bytes, str] = {}
    for document in documents:
        if document.byte_copy_of is not None or not document.blocks:
            continue
        other = seen.setdefault(_digest(document.blocks), document.doc_id)
        if other != document.doc_id:
            raise _invalid(
                f"{other} and {document.doc_id} have the same text",
                profile=profile,
                field="desk",
            )
