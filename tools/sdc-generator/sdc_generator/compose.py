"""Compose canonical works from pinned synthetic templates.

The templates are the only document-content source in this version. They are
committed, MIT-licensed, and pinned by SHA-256 in the source manifest. Every
name, company, domain, identifier, and date is fictitious.
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from pathlib import PurePosixPath
from typing import Any

from . import derive
from .canonical import Block
from .errors import SCHEMA_INVALID, SdcError
from .jsonio import assert_relative_posix, nfc
from .sources import TemplateSource

_PLACEHOLDER = re.compile(r"\{([a-z_]+)(?::([0-9]*d))?\}")

_TEMPLATE_KEYS = {
    "template_id",
    "schema_version",
    "kind",
    "language",
    "domain",
    "folder",
    "title_forms",
    "identifier",
    "entity_pools",
    "identifier_sentence",
    "headings",
    "paragraphs",
    "list_items",
    "table_columns",
    "table_rows",
    "long_paragraphs",
    "needle",
    "code_languages",
    "notes",
}
_IDENTIFIER_KEYS = {"kind", "pattern"}

# Kinds that hold material of the desk corpus. Their schema is their own: they
# have no language, title forms, or entities.
DESK_KINDS = ("words", "texts", "source_files")
KINDS = ("text", "long", "code", "boilerplate", *DESK_KINDS)
_DESK_HEAD_KEYS = ("schema_version", "template_id", "kind", "domain")


@dataclass(frozen=True)
class Work:
    work_index: int
    template: TemplateSource
    title: str
    language: str
    folder: str
    year: int
    blocks: list[Block]
    code_language: str | None = None
    code_extension: str | None = None

    @property
    def domain(self) -> str:
        return str(self.template.data["domain"])


def _require(condition: bool, message: str, *, file: str, field: str) -> None:
    if not condition:
        raise SdcError(SCHEMA_INVALID, message, file=file, field=field)


def validate_template(template: TemplateSource) -> None:
    data = template.data
    display = f"sources/templates/{template.template_id}.json"
    _require(isinstance(data, dict), "template must be a JSON object", file=display, field="")
    _require(
        data.get("schema_version") == 1,
        "unsupported template schema_version",
        file=display,
        field="schema_version",
    )
    _require(
        data.get("template_id") == template.template_id,
        "template_id must match the manifest pin",
        file=display,
        field="template_id",
    )
    kind = data.get("kind")
    _require(kind in KINDS, f"template kind must be one of {KINDS}", file=display, field="kind")
    if kind in DESK_KINDS:
        _validate_desk_template(data, display)
        return
    for key, expected in (
        ("language", str),
        ("domain", str),
        ("folder", str),
        ("title_forms", list),
        ("entity_pools", dict),
        ("identifier", dict),
        ("identifier_sentence", str),
    ):
        _require(
            isinstance(data.get(key), expected),
            f"template field {key} must be {expected.__name__}",
            file=display,
            field=key,
        )
    _require(len(data["title_forms"]) >= 1, "title_forms must not be empty", file=display, field="title_forms")
    identifier = data["identifier"]
    _require(
        set(identifier) == _IDENTIFIER_KEYS,
        "identifier must contain exactly kind and pattern",
        file=display,
        field="identifier",
    )
    _require(
        isinstance(identifier["kind"], str) and isinstance(identifier["pattern"], str),
        "identifier kind and pattern must be strings",
        file=display,
        field="identifier",
    )
    for name, values in data["entity_pools"].items():
        _require(
            isinstance(name, str)
            and isinstance(values, list)
            and values
            and all(isinstance(value, str) and value for value in values),
            f"entity pool {name!r} must be a nonempty string array",
            file=display,
            field="entity_pools",
        )
    if kind in ("text", "long"):
        for key in ("headings", "paragraphs", "list_items"):
            _require(
                isinstance(data.get(key), list)
                and data[key]
                and all(isinstance(value, str) and value for value in data[key]),
                f"{key} must be a nonempty string array",
                file=display,
                field=key,
            )
        _require(
            isinstance(data.get("table_columns"), list)
            and isinstance(data.get("table_rows"), list)
            and all(isinstance(row, list) for row in data["table_rows"]),
            "table_columns and table_rows must be arrays",
            file=display,
            field="table_rows",
        )
    if kind == "long":
        _require(
            isinstance(data.get("long_paragraphs"), list)
            and len(data["long_paragraphs"]) >= 20,
            "long templates need at least 20 long_paragraphs",
            file=display,
            field="long_paragraphs",
        )
        _require(
            isinstance(data.get("needle"), str) and data["needle"],
            "long templates need a needle paragraph",
            file=display,
            field="needle",
        )
    if kind == "code":
        languages = data.get("code_languages")
        _require(
            isinstance(languages, list) and len(languages) >= 1,
            "code templates need code_languages",
            file=display,
            field="code_languages",
        )
        for language in languages:
            _require(
                isinstance(language, dict)
                and isinstance(language.get("name"), str)
                and isinstance(language.get("extension"), str)
                and isinstance(language.get("units"), list)
                and language["units"]
                and all(isinstance(unit, str) and unit for unit in language["units"]),
                "each code language needs name, extension, and units",
                file=display,
                field="code_languages",
            )
    if kind == "boilerplate":
        families = data.get("families")
        _require(
            isinstance(families, dict) and families,
            "boilerplate templates need a families object",
            file=display,
            field="families",
        )
        for name, blocks in families.items():
            _require(
                isinstance(name, str)
                and isinstance(blocks, list)
                and blocks
                and all(isinstance(block, str) and block for block in blocks),
                f"boilerplate family {name!r} must be a nonempty string array",
                file=display,
                field="families",
            )


def _require_keys(value: Any, keys: tuple[str, ...], *, file: str, field: str) -> None:
    _require(isinstance(value, dict), f"{field or 'template'} must be an object", file=file, field=field)
    prefix = f"{field}." if field else ""
    for key in keys:
        _require(key in value, f"{prefix}{key} is missing", file=file, field=prefix + key)
    for key in sorted(set(value) - set(keys)):
        _require(False, f"{prefix}{key} is not a field of this kind", file=file, field=prefix + key)


def _is_word_list(value: Any) -> bool:
    return isinstance(value, list) and bool(value) and all(isinstance(word, str) and word for word in value)


def _require_string(value: Any, *, file: str, field: str) -> None:
    _require(isinstance(value, str) and bool(value), f"{field} must be a nonempty string", file=file, field=field)


def _require_text(value: Any, *, file: str, field: str) -> None:
    _require_string(value, file=file, field=field)
    _require(value == nfc(value) and "\r" not in value, f"{field} must be NFC without CR", file=file, field=field)


def _require_entries(data: dict[str, Any], name: str, keys: tuple[str, ...], *, file: str) -> None:
    """A nonempty array of objects with exactly these fields and unique IDs."""

    entries = data[name]
    _require(isinstance(entries, list) and bool(entries), f"{name} must be a nonempty array", file=file, field=name)
    seen: set[str] = set()
    for index, entry in enumerate(entries):
        field = f"{name}[{index}]"
        _require_keys(entry, keys, file=file, field=field)
        _require_string(entry["id"], file=file, field=f"{field}.id")
        _require(entry["id"] not in seen, f"{field}.id is not unique", file=file, field=f"{field}.id")
        seen.add(entry["id"])


def _validate_desk_template(data: dict[str, Any], display: str) -> None:
    content = {"words": "pools", "texts": "texts", "source_files": "files"}[data["kind"]]
    _require_keys(data, (*_DESK_HEAD_KEYS, content), file=display, field="")
    _require_string(data["domain"], file=display, field="domain")
    if content == "pools":
        _validate_pools(data["pools"], display)
    elif content == "texts":
        _validate_texts(data, display)
    else:
        _validate_source_files(data, display)


def _validate_pools(pools: Any, display: str) -> None:
    _require(isinstance(pools, dict) and bool(pools), "pools must be a nonempty object", file=display, field="pools")
    for name, pool in pools.items():
        field = f"pools.{name}"
        if isinstance(pool, dict) and pool:
            lists = [(f"{field}.{language}", words) for language, words in pool.items()]
        else:
            lists = [(field, pool)]
        for list_field, words in lists:
            _require(
                _is_word_list(words),
                f"{list_field} must be a nonempty string array",
                file=display,
                field=list_field,
            )


def _validate_texts(data: dict[str, Any], display: str) -> None:
    _require_entries(data, "texts", ("id", "language", "title", "topic", "paragraphs"), file=display)
    for index, entry in enumerate(data["texts"]):
        field = f"texts[{index}]"
        for key in ("language", "topic"):
            _require_string(entry[key], file=display, field=f"{field}.{key}")
        _require_text(entry["title"], file=display, field=f"{field}.title")
        paragraphs = entry["paragraphs"]
        _require(
            isinstance(paragraphs, list) and bool(paragraphs),
            f"{field}.paragraphs must be a nonempty array",
            file=display,
            field=f"{field}.paragraphs",
        )
        for paragraph in paragraphs:
            _require_text(paragraph, file=display, field=f"{field}.paragraphs")


def _validate_source_files(data: dict[str, Any], display: str) -> None:
    _require_entries(data, "files", ("id", "name", "folder", "language_name", "text"), file=display)
    for index, entry in enumerate(data["files"]):
        field = f"files[{index}]"
        name = entry["name"]
        _require(
            isinstance(name, str) and not set("/\\") & set(name) and bool(PurePosixPath(name).suffix),
            f"{field}.name must be a file name with an extension",
            file=display,
            field=f"{field}.name",
        )
        _require_string(entry["folder"], file=display, field=f"{field}.folder")
        assert_relative_posix(entry["folder"], field=f"{field}.folder", file=display)
        _require_string(entry["language_name"], file=display, field=f"{field}.language_name")
        _require_text(entry["text"], file=display, field=f"{field}.text")


def validate_templates(templates: dict[str, TemplateSource]) -> None:
    if not templates:
        raise SdcError(
            SCHEMA_INVALID,
            "the selected source sets contain no synthetic templates",
            file="sources/",
        )
    for template in templates.values():
        validate_template(template)


def _fill(text: str, values: dict[str, str], *, file: str) -> str:
    def replace(match: re.Match[str]) -> str:
        name = match.group(1)
        spec = match.group(2)
        if name not in values:
            raise SdcError(
                SCHEMA_INVALID,
                f"unknown template placeholder {{{name}}}",
                file=file,
                field="paragraphs",
            )
        value = values[name]
        if spec is not None and spec.endswith("d"):
            width = int(spec[:-1] or "0")
            return str(int(value)).zfill(width)
        return value

    return nfc(_PLACEHOLDER.sub(replace, text))


def _values_for(
    template: TemplateSource, work_index: int, seed: str
) -> dict[str, str]:
    data = template.data
    file = f"sources/templates/{template.template_id}.json"
    key_root = f"{template.template_id}/{work_index}"
    values: dict[str, str] = {"seq": str(work_index + 1)}
    values["year"] = str(
        derive.uniform_int(seed, "work-year", key_root, 2018, 2025)
    )
    values["month"] = f"{derive.uniform_int(seed, 'work-month', key_root, 1, 12):02d}"
    values["day"] = f"{derive.uniform_int(seed, 'work-day', key_root, 1, 28):02d}"
    values["date"] = f"{values['year']}-{values['month']}-{values['day']}"
    values["uuid"] = derive.uuid4_like(seed + ":uuid", key_root)
    values["amount"] = (
        f"{derive.uniform_int(seed, 'work-amount', key_root, 1000, 999999) / 100:.2f}"
    )
    values["currency"] = "EUR"
    values["error_code"] = f"E-{derive.uniform_int(seed, 'work-error', key_root, 1000, 9999)}"
    for name, pool in data["entity_pools"].items():
        values[name] = derive.choose(pool, seed, f"entity-{name}", key_root)
    identifier = data["identifier"]
    values["id"] = _fill(identifier["pattern"], values, file=file)
    return values


def _order_texts(
    items: list[str], seed: str, purpose: str, key_root: str
) -> list[str]:
    indexed = list(enumerate(items))
    ordered = derive.ordered(
        indexed,
        seed,
        purpose,
        key=lambda entry: f"{key_root}/{entry[0]}",
    )
    return [text for _, text in ordered]


def compose_work(
    template: TemplateSource,
    work_index: int,
    seed: str,
    *,
    format_hint: str,
    needle_mode: str = "shared",
) -> Work:
    """Compose one canonical work, deterministic in (template, index, seed)."""

    validate_template(template)
    data = template.data
    file = f"sources/templates/{template.template_id}.json"
    kind = data["kind"]
    values = _values_for(template, work_index, seed)
    key_root = f"{template.template_id}/{work_index}"

    title = _fill(
        derive.choose(data["title_forms"], seed, "work-title", key_root),
        values,
        file=file,
    )
    year = int(values["year"])
    folder = str(data["folder"])

    if kind == "code":
        return _compose_code(template, work_index, seed, values, title, folder, year)

    blocks: list[Block] = []

    def add(text: str, block_kind: str) -> None:
        blocks.append(
            Block(
                block_id=f"b-{len(blocks) + 1:04d}",
                kind=block_kind,
                text=_fill(text, values, file=file),
            )
        )

    if format_hint == "xlsx":
        columns = [
            _fill(column, values, file=file) for column in data["table_columns"]
        ]
        sheet = _sheet_name(str(data["domain"]))
        rows = data["table_rows"]
        chosen_rows = derive.ordered(
            list(enumerate(rows)), seed, "table-rows", key=lambda entry: str(entry[0])
        )
        row_count = derive.uniform_int(seed, "table-row-count", key_root, 5, 7)
        for column_index, column in enumerate(columns, start=1):
            blocks.append(
                Block(
                    block_id=f"b-{len(blocks) + 1:04d}",
                    kind="table_cell",
                    text=column,
                    locator={"sheet": sheet, "row": 1, "column": column_index},
                )
            )
        for row_number, (_, row) in enumerate(chosen_rows[:row_count], start=2):
            for column_index, cell in enumerate(row, start=1):
                text = _fill(str(cell), values, file=file)
                if not text:
                    continue
                blocks.append(
                    Block(
                        block_id=f"b-{len(blocks) + 1:04d}",
                        kind="table_cell",
                        text=text,
                        locator={
                            "sheet": sheet,
                            "row": row_number,
                            "column": column_index,
                        },
                    )
                )
        return Work(work_index, template, title, str(data["language"]), folder, year, blocks)

    heading_pool = _order_texts(data["headings"], seed, "headings", key_root)
    paragraph_pool = _order_texts(data["paragraphs"], seed, "paragraphs", key_root)
    list_pool = _order_texts(data["list_items"], seed, "list-items", key_root)

    if format_hint == "pptx":
        add(heading_pool[0], "heading")
        add(data["identifier_sentence"], "paragraph")
        slides = 2
        for slide in range(slides):
            add(heading_pool[(slide + 1) % len(heading_pool)], "heading")
            count = derive.uniform_int(
                seed, "slide-bullets", f"{key_root}/{slide}", 2, 3
            )
            start = (slide * 3) % len(list_pool)
            for offset in range(count):
                add(list_pool[(start + offset) % len(list_pool)], "list_item")
        return Work(work_index, template, title, str(data["language"]), folder, year, blocks)

    if kind == "long":
        needle = str(data["needle"])
        if needle_mode == "per_document":
            needle = _document_needle(needle, work_index, file=file)
        add(heading_pool[0], "heading")
        pool = _order_texts(
            data["long_paragraphs"], seed, "long-paragraphs", key_root
        )
        target = derive.uniform_int(seed, "long-block-count", key_root, 55, 65)
        needle_index = max(2, target // 2)
        inserted = False
        for index in range(target):
            if index == needle_index:
                add(needle, "paragraph")
                inserted = True
            add(pool[index % len(pool)], "paragraph")
            if index in (needle_index // 2, target - 3):
                add(
                    heading_pool[(index + 1) % len(heading_pool)],
                    "heading",
                )
        if not inserted:
            add(needle, "paragraph")
        return Work(work_index, template, title, str(data["language"]), folder, year, blocks)

    add(heading_pool[0], "heading")
    add(data["identifier_sentence"], "paragraph")
    paragraph_count = derive.uniform_int(seed, "paragraph-count", key_root, 4, 6)
    list_count = derive.uniform_int(seed, "list-count", key_root, 1, 3)
    for index in range(paragraph_count):
        add(paragraph_pool[index % len(paragraph_pool)], "paragraph")
        if index == 2:
            add(heading_pool[1 % len(heading_pool)], "heading")
    for index in range(list_count):
        add(list_pool[index % len(list_pool)], "list_item")
    return Work(work_index, template, title, str(data["language"]), folder, year, blocks)


_NEEDLE_CODE = re.compile(r"\b([A-Z]{2})-(\d{4})\b")


def _document_needle(needle: str, work_index: int, *, file: str) -> str:
    """The template needle with a code unique to this work (WP-1.4 C3).

    Work indices are unique per template, so ``XT-4471`` becomes
    ``XT-<4471 + index>``: one report holds each needle sentence.
    """

    match = _NEEDLE_CODE.search(needle)
    if match is None:
        raise SdcError(
            SCHEMA_INVALID,
            "a per-document needle needs a code like XT-4471 in the template needle",
            file=file,
            field="needle",
        )
    code = f"{match.group(1)}-{int(match.group(2)) + work_index}"
    return needle[: match.start()] + code + needle[match.end() :]


def _compose_code(
    template: TemplateSource,
    work_index: int,
    seed: str,
    values: dict[str, str],
    title: str,
    folder: str,
    year: int,
) -> Work:
    data = template.data
    file = f"sources/templates/{template.template_id}.json"
    key_root = f"{template.template_id}/{work_index}"
    languages = data["code_languages"]
    language = derive.choose(
        languages, seed, "code-language", key_root
    )
    values = dict(values)
    values["fn"] = derive.slugify(title).replace("-", "_")[:40] + f"_{work_index + 1:03d}"
    values["class_name"] = "".join(
        part.capitalize() for part in derive.slugify(title).split("-")[:3]
    ) or "Module"
    units = _order_texts(language["units"], seed, "code-units", key_root)
    unit_count = derive.uniform_int(seed, "code-unit-count", key_root, 2, 4)
    blocks: list[Block] = []
    for unit in units[:unit_count]:
        text = _fill(unit, values, file=file).strip("\n")
        blocks.append(
            Block(
                block_id=f"b-{len(blocks) + 1:04d}",
                kind="code",
                text=text,
            )
        )
    return Work(
        work_index,
        template,
        title,
        str(data["language"]),
        folder,
        year,
        blocks,
        code_language=str(language["name"]),
        code_extension=str(language["extension"]),
    )


def _sheet_name(domain: str) -> str:
    cleaned = "".join(char for char in domain.title() if char.isascii() and char.isalnum())
    return (cleaned or "Dados")[:31]
