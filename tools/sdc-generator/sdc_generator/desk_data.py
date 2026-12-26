"""Data files and pictures of the desk corpus (SPEC-0004-R28).

The text of a data file is its canonical text: the application indexes the raw
text of these files, tags and keys included. Field names are the schema of a
format and stand here. The words of the values come from the pools of the
template ``syn-desk-data-v1``. Every choice comes from the seed and the key.

A file holds one language, ``data_language(seed, key)``. A caller that supplies
``texts`` asks for it first. Lines are short enough (1,200 characters) that a
passage never cuts one, so blank lines between passages keep a file valid.
"""

from __future__ import annotations

import csv
import io
import json
import re
import unicodedata
from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from html import escape as _html_escape

from . import derive
from .errors import PROFILE_COUNT_MISMATCH, SCHEMA_INVALID, UNSUPPORTED, SdcError
from .jsonio import nfc
from .layout import wrap_text
from .renderers.scan import Bitmap, encode_png

LANGUAGES = ("pt", "en")

# The names of the fields in Portuguese. The English name is the key.
_PT = {
    "account": "conta", "amount": "valor", "articles": "artigos",
    "battery": "bateria", "birth_date": "nascimento", "build": "compilacao",
    "camera": "camera", "city": "cidade", "class": "turma", "code": "codigo",
    "configuration": "configuracao", "cost": "custo", "customer": "destinatario",
    "data": "dados", "date": "data", "dependencies": "dependencias",
    "device": "dispositivo", "duration_s": "duracao_s", "enrollment": "matricula",
    "export": "exportacao", "export of": "exportação de", "exposure": "exposicao",
    "fields": "campos", "grade": "nota", "height": "altura", "humidity": "umidade",
    "id": "id", "instance": "instancia", "invoice": "nota_fiscal", "item": "item",
    "latitude": "latitude", "locale": "idioma", "longitude": "longitude",
    "map_point": "ponto_mapa", "messages": "mensagens", "name": "nome",
    "nearby": "proximo", "number": "numero", "order": "pedido",
    "photo_metadata": "metadados_foto", "point": "ponto", "posts": "publicacoes",
    "pressure": "pressao", "price": "preco", "product": "produto",
    "profile": "perfil", "program": "programa", "qty": "qtd", "quantity": "quantidade",
    "rate": "aliquota", "reading": "leitura", "records": "registros",
    "revision": "revisao", "samples": "amostras", "school": "escola",
    "sensor": "sensor", "sensor_reading": "leitura_sensor", "series": "serie",
    "session": "sessao", "site": "local", "sku": "sku", "status": "situacao",
    "strings": "textos", "student": "aluno", "student_record": "ficha_aluno",
    "subject": "materia", "supplier": "emitente", "tag": "marcador", "tax": "imposto",
    "tax_id": "cnpj", "temperature": "temperatura", "text": "texto", "time": "hora",
    "title": "titulo", "total": "total", "type": "tipo", "unit": "unitario",
    "unit_name": "unidade", "updated": "atualizado", "user": "usuario",
    "version": "versao", "width": "largura",
}  # fmt: skip

_DECLARATION = '<?xml version="1.0" encoding="UTF-8"?>'
_CONTROL = re.compile("[\x00-\x1f\x7f-\x9f\ud800-\udfff\ufffe\uffff]")
_PLACEHOLDER = re.compile(r"\{(\w+)\}")
_DOCUMENTATION_NETWORKS = ("192.0.2", "198.51.100", "203.0.113")
_FIRST_MOMENT = datetime(2019, 1, 1, tzinfo=UTC)
# Wrap widths of the texts of an export. An escape makes a character twice (JSON)
# or five times (XML) as long, and a line stays below 1,200.
_JSON_WIDTH = 590
_XML_WIDTH = 220
_TITLE_LIMIT = 200


@dataclass(frozen=True)
class DataFile:
    title: str
    format: str
    text: str


def data_language(seed: str, key: str) -> str:
    """``pt`` or ``en``: the one language of the data file with this key."""

    return derive.choose(LANGUAGES, seed, "desk-data-language", key)


def data_file(
    form: str,
    characters: int,
    *,
    seed: str,
    key: str,
    words: dict,
    texts: Iterator[tuple[str, str]] | None = None,
) -> DataFile:
    """A data file of about this many characters.

    ``words`` is the content of the template. ``texts`` gives (title, text) for
    the records of an export; without it they come from the pools.
    """

    build = _FORMS.get(form)
    if build is None:
        raise SdcError(UNSUPPORTED, f"unknown form of data file {form!r}")
    maker = _Maker(form, seed=seed, key=key, words=words, texts=texts)
    title, fmt, text = build(maker, characters)
    return DataFile(title=nfc(title), format=fmt, text=nfc(text))


def picture_bytes(seed: str, key: str) -> bytes:
    """A small PNG: 8 by 8 black and white cells that depend on the key."""

    width = derive.uniform_int(seed, "desk-picture-width", key, 16, 120)
    height = derive.uniform_int(seed, "desk-picture-height", key, 16, 120)
    cells = int.from_bytes(derive.digest(seed, "desk-picture", key)[:8], "big")
    bitmap = Bitmap(width, height)
    for y in range(height):
        bits = cells >> (y * 8 // height * 8)
        bitmap.pixels[y * width : (y + 1) * width] = bytes(
            (bits >> (x * 8 // width)) & 1 for x in range(width)
        )
    return encode_png(bitmap)


# `xml.sax.saxutils` would load `ssl`, and the build runs with sockets closed.
def escape(text: str) -> str:
    """The text of an XML element."""

    return _html_escape(text, quote=False)


def _clean(text: str) -> str:
    """One line of a supplied text that every format can hold."""

    return nfc(" ".join(_CONTROL.sub(" ", text).split()))


def _money(cents: int) -> str:
    return f"{cents // 100}.{cents % 100:02d}"


def _csv_line(values: Sequence[object]) -> str:
    out = io.StringIO()
    csv.writer(out, lineterminator="\n").writerow(values)
    return out.getvalue().rstrip("\n")


def _pair(name: str, value: object, separator: str = ": ") -> str:
    """A key and its value. A JSON string is a string in YAML and TOML too."""

    return f"{name}{separator}{json.dumps(value, ensure_ascii=False)}"


def _rows(characters: int, used: int, make: Callable[[int, int], str]) -> list[str]:
    """Rows until the file has about ``characters``, at least one.

    ``used`` is the size of what stands around the rows. ``make`` gets the
    number of the row and the room that is left.
    """

    rows: list[str] = []
    while not rows or used < characters:
        row = make(len(rows) + 1, characters - used)
        if rows and used + len(row) // 2 >= characters:
            break
        rows.append(row)
        used += len(row) + 1
    return rows


class _Maker:
    """The choices of one file, and the identifiers that only it has."""

    def __init__(
        self,
        form: str,
        *,
        seed: str,
        key: str,
        words: dict,
        texts: Iterator[tuple[str, str]] | None,
    ) -> None:
        self.language = data_language(seed, key)
        self.texts = texts
        self._words = words
        stable = f"{form}/{key}"
        digest = derive.digest_hex(seed, "desk-data-id", stable)
        # 48 bits and 12 digits: two files of a corpus do not get the same.
        self.identifier = digest[:12].upper()
        self.number = f"{int(digest[12:28], 16) % 10**12:012d}"
        self._stream = derive.XorShift64(derive.stream_u64(seed, "desk-data", stable, 0))

    def t(self, name: str) -> str:
        return _PT[name] if self.language == "pt" else name

    def between(self, low: int, high: int) -> int:
        return low + self._stream.random_below(high - low + 1)

    def pick(self, values: Sequence):
        return values[self._stream.random_below(len(values))]

    def sample(self, values: Sequence, count: int) -> list:
        chosen = list(values)
        count = min(count, len(chosen))
        for index in range(count):
            other = self.between(index, len(chosen) - 1)
            chosen[index], chosen[other] = chosen[other], chosen[index]
        return chosen[:count]

    def pool(self, name: str) -> list[str]:
        try:
            values = self._words["pools"][name][self.language]
        except (KeyError, TypeError):
            values = None
        if not values:
            raise SdcError(
                SCHEMA_INVALID,
                f"the words have no pool {name!r} for {self.language!r}",
                field=f"pools.{name}",
            )
        return values

    def word(self, name: str) -> str:
        return self.pick(self.pool(name))

    def moment(self) -> datetime:
        return _FIRST_MOMENT + timedelta(seconds=self.between(0, 6 * 365 * 86_400))

    def date(self) -> str:
        return derive.iso_utc(self.moment())[:10]

    def clock(self) -> str:
        return derive.iso_utc(self.moment())[:19].replace("T", " ")

    def person(self) -> str:
        return f"{self.word('first_names')} {self.word('surnames')}"

    def user(self) -> str:
        name = f"{self.word('first_names')}.{self.word('surnames')}{self.between(1, 999)}"
        plain = unicodedata.normalize("NFKD", name).encode("ascii", "ignore")
        return plain.decode("ascii").lower()

    def ip(self) -> str:
        return f"{self.pick(_DOCUMENTATION_NETWORKS)}.{self.between(1, 254)}"

    def phone(self) -> str:
        # No area code 00 exists, and 555-01xx is kept for fiction.
        if self.language == "pt":
            return f"(00) 9{self.between(1000, 9999)}-{self.between(0, 9999):04d}"
        return f"555-01{self.between(0, 99):02d}"

    def tax_id(self) -> str:
        # No company has the branch 0000 or the prefix 00.
        if self.language == "pt":
            return (
                f"{self.between(10, 99)}.{self.between(0, 999):03d}."
                f"{self.between(0, 999):03d}/0000-{self.between(0, 99):02d}"
            )
        return f"00-{self.between(0, 9_999_999):07d}"

    def version(self) -> str:
        return f"{self.between(1, 9)}.{self.between(0, 20)}.{self.between(0, 99)}"

    def decimal(self, low: int, high: int) -> float:
        return self.between(low * 10, high * 10) / 10

    def sentence(self) -> str:
        return self.fill(self.word("sentences"))

    def fill(self, template: str) -> str:
        """Put a value in each place of a message."""

        values: dict[str, Callable[[], object]] = {
            "city": lambda: self.word("cities"),
            "code": lambda: self.between(100, 999),
            "date": self.date,
            "id": lambda: f"{self.between(0, 0xFFFFFFFF):08x}",
            "ip": self.ip,
            "max": lambda: self.between(3, 9999),
            "mb": lambda: self.between(1, 8192),
            "ms": lambda: self.between(1, 90_000),
            "n": lambda: self.between(1, 99_999),
            "pct": lambda: self.between(1, 99),
            "port": lambda: self.between(1024, 65_535),
            "product": lambda: self.word("products"),
            "status": lambda: self.pick((200, 201, 304, 404, 409, 500, 503)),
            "temp": lambda: self.decimal(10, 90),
            "user": self.user,
            "ver": self.version,
        }

        def value(match: re.Match[str]) -> str:
            make = values.get(match.group(1))
            if make is None:
                raise SdcError(SCHEMA_INVALID, f"unknown place {match.group(0)!r}", field="pools")
            return str(make())

        return _PLACEHOLDER.sub(value, template)

    # XML

    def element(self, name: str, text: object | None = None, /, **attributes: object) -> str:
        opening = self.t(name) + "".join(
            f' {self.t(key)}="{escape(str(value)).replace(chr(34), "&quot;")}"' for key, value in attributes.items()
        )
        if text is None:
            return f"<{opening}/>"
        return f"<{opening}>{escape(str(text))}</{self.t(name)}>"

    def xml(self, root: str, rows: Sequence[str], **attributes: object) -> str:
        head = self.element(root, **attributes)[:-2] + ">"
        return "\n".join((_DECLARATION, head, *rows, f"</{self.t(root)}>"))

    def settings(self) -> list[tuple[str, object]]:
        """A few different settings with their values."""

        return [
            (name, self.setting_value())
            for name in self.sample(self.pool("setting_keys"), self.between(2, 5))
        ]

    def setting_value(self) -> object:
        kind = self.between(0, 9)
        if kind < 3:
            return self.between(0, 9999)
        if kind < 6:
            return [self.between(1, 500) for _ in range(self.between(3, 6))]
        if kind == 6:
            return f"{self.between(640, 3840)} x {self.between(480, 2160)}"
        if kind == 7:
            return self.ip()
        if kind == 8:
            return f"{self.word('programs')} {self.version()}"
        return self.word("cities")


# Small forms


def _settings_xml(m: _Maker, characters: int) -> tuple[str, str, str]:
    program = m.word("programs")
    profile = m.identifier

    def section(number: int, _room: int) -> str:
        name = f"{m.word('sections')}_{number}"
        lines = [f"<{name}>"]
        for key, value in m.settings():
            if isinstance(value, list):
                value = ",".join(map(str, value))
            lines.append(f"  <{key}>{escape(str(value))}</{key}>")
        lines.append(f"</{name}>")
        return "\n".join(lines)

    attributes = {"program": program, "version": m.version(), "profile": profile}
    rows = _rows(characters, len(m.xml("configuration", (), **attributes)), section)
    title = f"{m.t('configuration')} {program} {profile}"
    return title, "xml", m.xml("configuration", rows, **attributes)


def _student(m: _Maker, characters: int) -> tuple[str, str, str]:
    name = m.person()
    head = [
        m.element("student", name),
        m.element("enrollment", m.number),
        m.element("birth_date", m.date()),
        m.element("school", m.word("cities")),
        m.element("class", f"{m.between(1, 9)}{m.pick('ABCD')}"),
    ]

    def grade(_number: int, _room: int) -> str:
        return m.element(
            "grade", m.decimal(0, 10), date=m.date(), subject=m.word("subjects")
        )

    rows = _rows(characters, len(m.xml("student_record", head)), grade)
    return f"{m.t('student_record').replace('_', ' ')} {name}", "xml", m.xml(
        "student_record", [*head, *rows]
    )


def _order(m: _Maker, characters: int) -> tuple[str, str, str]:
    number = f"{'PED' if m.language == 'pt' else 'ORD'}-{m.identifier}"
    customer = m.person()
    head = [m.element("date", m.date()), m.element("customer", customer, city=m.word("cities"))]

    def item(_number: int, _room: int) -> str:
        return m.element(
            "item",
            m.word("products"),
            sku=f"SKU-{m.between(0, 999_999):06d}",
            qty=m.between(1, 40),
            price=_money(m.between(50, 90_000)),
        )

    rows = _rows(characters, len(m.xml("order", head, number=number)), item)
    return f"{m.t('order')} {number} {customer}", "xml", m.xml(
        "order", [*head, *rows], number=number
    )


def _sensor_reading(m: _Maker, characters: int) -> tuple[str, str, str]:
    device = f"SNS-{m.identifier}"
    head = [m.element("site", m.word("cities"))]

    def reading(number: int, _room: int) -> str:
        return m.element(
            "reading",
            time=derive.iso_utc(m.moment()),
            number=number,
            amount=m.decimal(-5, 80),
            unit_name=m.pick(("C", "%", "hPa", "V")),
        )

    rows = _rows(characters, len(m.xml("sensor_reading", head, device=device)), reading)
    title = f"{m.t('sensor_reading').replace('_', ' ')} {device}"
    return title, "xml", m.xml("sensor_reading", [*head, *rows], device=device)


def _map_point(m: _Maker, characters: int) -> tuple[str, str, str]:
    city = m.word("cities")

    def position() -> dict[str, str]:
        return {
            "latitude": f"{m.between(-890_000, 890_000) / 10_000:.4f}",
            "longitude": f"{m.between(-1_790_000, 1_790_000) / 10_000:.4f}",
        }

    head = [m.element("name", city), m.element("point", id=m.number, **position())]

    def nearby(_number: int, _room: int) -> str:
        return m.element("nearby", m.word("products"), id=m.between(1, 99_999), **position())

    rows = _rows(characters, len(m.xml("map_point", head)), nearby)
    title = f"{m.t('map_point').replace('_', ' ')} {city} {m.identifier[:6]}"
    return title, "xml", m.xml("map_point", [*head, *rows])


def _photo_metadata(m: _Maker, characters: int) -> tuple[str, str, str]:
    name = f"IMG_{m.number}"
    head = [
        m.element("name", name),
        m.element("camera", m.word("cameras")),
        m.element("date", m.clock()),
        m.element("width", m.pick((1920, 3000, 4000, 6000))),
        m.element("height", m.pick((1080, 2000, 3000, 4000))),
        m.element("exposure", f"1/{m.between(30, 4000)} ISO {m.pick((100, 200, 400, 800))}"),
    ]

    def tag(number: int, _room: int) -> str:
        return m.element("tag", m.word("cities"), number=number, date=m.date())

    rows = _rows(characters, len(m.xml("photo_metadata", head)), tag)
    title = f"{m.t('photo_metadata').replace('_', ' ')} {name}"
    return title, "xml", m.xml("photo_metadata", [*head, *rows])


_RECORDS = (_student, _order, _sensor_reading, _map_point, _photo_metadata)


def _record_xml(m: _Maker, characters: int) -> tuple[str, str, str]:
    return m.pick(_RECORDS)(m, characters)


def _invoice_xml(m: _Maker, characters: int) -> tuple[str, str, str]:
    supplier = m.word("suppliers")
    head = [
        m.element("supplier", supplier, tax_id=m.tax_id()),
        m.element(
            "customer", m.person(), code=f"CLI-{m.between(0, 99_999):05d}", city=m.word("cities")
        ),
    ]
    attributes = {"number": m.number, "series": m.between(1, 9), "date": m.date()}
    totals: list[int] = []

    def item(number: int, _room: int) -> str:
        quantity, unit = m.between(1, 40), m.between(50, 90_000)
        totals.append(quantity * unit)
        return m.element(
            "item",
            m.word("products"),
            number=number,
            code=f"{m.between(0, 999_999):06d}",
            qty=quantity,
            unit=_money(unit),
            total=_money(quantity * unit),
        )

    around = len(m.xml("invoice", head, **attributes)) + 80  # tax and total
    rows = _rows(characters, around, item)
    lines = sum(totals[: len(rows)])
    rate = m.pick((3, 5, 7, 12, 18))
    tax = lines * rate // 100
    tail = [m.element("tax", rate=rate, amount=_money(tax)), m.element("total", _money(lines + tax))]
    kind = "nota fiscal" if m.language == "pt" else "invoice"
    return (
        f"{kind} {m.number} {supplier}",
        "xml",
        m.xml("invoice", [*head, *rows, *tail], **attributes),
    )


def _json_object(members: Sequence[str]) -> str:
    return "{\n" + ",\n".join(members) + "\n}"


def _json_list(name: str, rows: Sequence[str]) -> str:
    return f'"{name}": [\n' + ",\n".join(rows) + "\n]"


def _json_map(name: str, members: Sequence[str]) -> str:
    return f'"{name}": {{\n' + ",\n".join(members) + "\n}"


def _program_settings(m: _Maker, characters: int) -> tuple[str, str, str]:
    program = m.word("programs")
    head = [
        _pair(f'"{m.t("program")}"', program),
        _pair(f'"{m.t("profile")}"', m.identifier),
        _pair(f'"{m.t("version")}"', m.version()),
    ]

    def section(number: int, _room: int) -> str:
        members = [_pair(f'  "{key}"', value) for key, value in m.settings()]
        return _json_map(f"{m.word('sections')}_{number}", members)

    rows = _rows(characters, len(_json_object(head)), section)
    title = f"{m.t('configuration')} {program} {m.identifier}"
    return title, "json", _json_object([*head, *rows])


def _service_answer(m: _Maker, characters: int) -> tuple[str, str, str]:
    head = [
        _pair(f'"{m.t("status")}"', 200),
        _pair(f'"{m.t("session")}"', m.identifier),
    ]

    def record(number: int, _room: int) -> str:
        return json.dumps(
            {
                m.t("id"): number,
                m.t("product"): m.word("products"),
                m.t("sku"): f"SKU-{m.between(0, 999_999):06d}",
                m.t("qty"): m.between(1, 500),
                m.t("price"): m.between(50, 90_000) / 100,
                m.t("updated"): m.clock(),
            },
            ensure_ascii=False,
        )

    around = len(_json_object([*head, _json_list(m.t("data"), ())]))
    rows = _rows(characters, around, record)
    title = f"{m.t('data')} {m.word('cities')} {m.identifier}"
    return title, "json", _json_object([*head, _json_list(m.t("data"), rows)])


def _package(m: _Maker, characters: int) -> tuple[str, str, str]:
    name = f"{m.word('modules')}-{m.word('modules')}"
    head = [
        _pair(f'"{m.t("name")}"', name),
        _pair(f'"{m.t("version")}"', m.version()),
        _pair(f'"{m.t("build")}"', m.identifier),
    ]

    def dependency(number: int, _room: int) -> str:
        package = f"{m.word('modules')}-{m.word('setting_keys')}-{number}"
        return _pair(f'  "{package}"', f"^{m.version()}")

    around = len(_json_object([*head, _json_map(m.t("dependencies"), ())]))
    rows = _rows(characters, around, dependency)
    title = f"{m.t('dependencies').replace('_', ' ')} {name} {m.identifier}"
    return title, "json", _json_object([*head, _json_map(m.t("dependencies"), rows)])


def _translation(m: _Maker, characters: int) -> tuple[str, str, str]:
    head = [
        _pair(f'"{m.t("locale")}"', "pt-BR" if m.language == "pt" else "en-US"),
        _pair(f'"{m.t("revision")}"', m.identifier),
    ]

    def string(number: int, _room: int) -> str:
        code = f"{m.t('item')}.{number:04d}.E{m.between(1000, 9999)}"
        return _pair(f'  "{code}"', f"{m.word('products')} ({m.between(1, 999)})")

    around = len(_json_object([*head, _json_map(m.t("strings"), ())]))
    rows = _rows(characters, around, string)
    title = f"{m.t('strings')} {m.word('programs')} {m.identifier}"
    return title, "json", _json_object([*head, _json_map(m.t("strings"), rows)])


_JSON_RECORDS = (_program_settings, _service_answer, _package, _translation)


def _record_json(m: _Maker, characters: int) -> tuple[str, str, str]:
    return m.pick(_JSON_RECORDS)(m, characters)


def _measurements(m: _Maker) -> tuple[str, tuple[str, ...], Callable[[int], list[object]]]:
    device = f"SNS-{m.identifier}"
    start = m.moment()

    def row(number: int) -> list[object]:
        return [
            number,
            derive.iso_utc(start + timedelta(minutes=5 * number))[:19].replace("T", " "),
            device,
            m.decimal(-5, 45),
            m.decimal(20, 99),
            m.decimal(960, 1040),
            m.pick(("ok", "ok", "ok", "alarm")),
        ]

    fields = ("id", "time", "sensor", "temperature", "humidity", "pressure", "status")
    return f"{m.t('reading')} {m.word('cities')} {device}", fields, row


def _products(m: _Maker) -> tuple[str, tuple[str, ...], Callable[[int], list[object]]]:
    supplier = m.word("suppliers")

    def row(number: int) -> list[object]:
        return [
            f"{m.identifier[:6]}-{number:06d}",
            m.word("products"),
            supplier,
            m.between(0, 900),
            _money(m.between(50, 90_000)),
            m.date(),
        ]

    fields = ("sku", "product", "supplier", "quantity", "price", "updated")
    return f"{m.t('product')} {supplier} {m.identifier}", fields, row


def _phone_bill(m: _Maker) -> tuple[str, tuple[str, ...], Callable[[int], list[object]]]:
    account = m.number

    def row(_number: int) -> list[object]:
        return [
            account,
            m.clock(),
            m.phone(),
            m.word("cities"),
            m.between(1, 3600),
            _money(m.between(0, 4000)),
        ]

    fields = ("account", "time", "number", "city", "duration_s", "cost")
    return f"{m.t('account')} {account} {m.date()[:7]}", fields, row


_TABLES = (_measurements, _products, _phone_bill)


def _table_csv(m: _Maker, characters: int) -> tuple[str, str, str]:
    title, fields, row = m.pick(_TABLES)(m)
    header = _csv_line([m.t(field) for field in fields])
    rows = _rows(characters, len(header), lambda number, _room: _csv_line(row(number)))
    return title, "csv", "\n".join((header, *rows))


def _config(m: _Maker, characters: int, fmt: str) -> tuple[str, str, str]:
    program = m.word("programs")
    separator, indent = (": ", "  ") if fmt == "yaml" else (" = ", "")
    head = [
        f"# {program} {m.version()}",
        _pair(m.t("instance"), m.identifier, separator),
    ]

    def section(number: int, _room: int) -> str:
        name = f"{m.word('sections')}_{number}"
        lines = [f"{name}:" if fmt == "yaml" else f"\n[{name}]"]
        lines.extend(indent + _pair(key, value, separator) for key, value in m.settings())
        return "\n".join(lines)

    rows = _rows(characters, len("\n".join(head)), section)
    title = f"{m.t('configuration')} {program} {m.identifier}"
    return title, fmt, "\n".join((*head, *rows))


def _config_yaml(m: _Maker, characters: int) -> tuple[str, str, str]:
    return _config(m, characters, "yaml")


def _config_toml(m: _Maker, characters: int) -> tuple[str, str, str]:
    return _config(m, characters, "toml")


def _program_log(m: _Maker, characters: int) -> tuple[str, str, str]:
    program = m.word("programs")
    moment = m.moment()
    process = m.between(100, 65_000)
    title = f"log {program} {derive.iso_utc(moment)[:10]}"

    def line(level: str, message: str) -> str:
        nonlocal moment
        moment += timedelta(seconds=m.between(0, 40))
        return f"{derive.iso_utc(moment)} {level} {m.word('modules')}[{process}] {message}"

    head = line("INFO", f"{m.t('session')}={m.identifier} {m.t('version')}={m.version()}")

    def entry(_number: int, _room: int) -> str:
        level = m.pick(("DEBUG", "INFO", "INFO", "INFO", "INFO", "WARN", "ERROR"))
        return line(level, m.fill(m.word("log_messages")))

    rows = _rows(characters, len(head), entry)
    return title, "log", "\n".join((head, *rows))


# Long forms


def _exported(
    m: _Maker,
    characters: int,
    used: int,
    width: int,
    record: Callable[[str, str, str, str, list[str]], str],
) -> list[str]:
    """Records of an export. The last one is cut where the file is full."""

    def next_record(number: int, room: int) -> str:
        if m.texts is None:
            title = m.sentence()
            text = "\n".join(
                " ".join(m.sentence() for _ in range(m.between(1, 5)))
                for _ in range(m.between(1, 6))
            )
        else:
            supplied = next(m.texts, None)
            if supplied is None:
                raise SdcError(
                    PROFILE_COUNT_MISMATCH,
                    f"the texts ended {room} characters before an export was full",
                )
            title, text = supplied
        fields = (
            f"{m.identifier}-{number:06d}",
            derive.iso_utc(m.moment()),
            m.user(),
            _clean(title)[:_TITLE_LIMIT],
        )
        lines: list[str] = []
        room -= len(record(*fields, []))
        for paragraph in text.splitlines():
            for wrapped in wrap_text(_clean(paragraph), width):
                if wrapped and (not lines or room > 0):
                    lines.append(wrapped)
                    room -= len(wrapped) + 4
        return record(*fields, lines)

    return _rows(characters, used, next_record)


def _export_json(m: _Maker, characters: int) -> tuple[str, str, str]:
    kind = m.t(m.pick(("messages", "posts", "articles")))
    export = f"EXP-{m.identifier}"
    head = [_pair(f'"{m.t("export")}"', export), _pair(f'"{m.t("type")}"', kind)]

    def record(ident: str, date: str, user: str, title: str, lines: list[str]) -> str:
        opening = json.dumps(
            {m.t("id"): ident, m.t("date"): date, m.t("user"): user, m.t("title"): title},
            ensure_ascii=False,
        )[:-1]
        body = ",\n".join(json.dumps(line, ensure_ascii=False) for line in lines)
        return f'{opening}, "{m.t("text")}": [\n{body}\n]}}'

    around = len(_json_object([*head, _json_list(m.t("records"), ())]))
    rows = _exported(m, characters, around, _JSON_WIDTH, record)
    title = f"{m.t('export of')} {kind} {export}"
    return title, "json", _json_object([*head, _json_list(m.t("records"), rows)])


def _export_xml(m: _Maker, characters: int) -> tuple[str, str, str]:
    kind = m.t(m.pick(("messages", "posts", "articles")))
    export = f"EXP-{m.identifier}"
    attributes = {"id": export, "type": kind}

    def record(ident: str, date: str, user: str, title: str, lines: list[str]) -> str:
        return "\n".join(
            (
                m.element("item", id=ident)[:-2] + ">",
                m.element("date", date),
                m.element("user", user),
                m.element("title", title),
                f"<{m.t('text')}>",
                *map(escape, lines),
                f"</{m.t('text')}>",
                f"</{m.t('item')}>",
            )
        )

    around = len(m.xml("export", (), **attributes))
    rows = _exported(m, characters, around, _XML_WIDTH, record)
    title = f"{m.t('export of')} {kind} {export}"
    return title, "xml", m.xml("export", rows, **attributes)


def _telemetry_json(m: _Maker, characters: int) -> tuple[str, str, str]:
    device = f"SNS-{m.identifier}"
    site = m.word("cities")
    fields = ("time", "temperature", "humidity", "pressure", "battery")
    head = [
        _pair(f'"{m.t("device")}"', device),
        _pair(f'"{m.t("site")}"', site),
        _pair(f'"{m.t("fields")}"', [m.t(field) for field in fields]),
    ]
    first = int(m.moment().timestamp())

    def sample(number: int, _room: int) -> str:
        return json.dumps(
            [
                first + 60 * number,
                m.decimal(-5, 45),
                m.decimal(20, 99),
                m.decimal(960, 1040),
                m.between(0, 100),
            ]
        )

    around = len(_json_object([*head, _json_list(m.t("samples"), ())]))
    rows = _rows(characters, around, sample)
    title = f"{m.t('samples')} {site} {device}"
    return title, "json", _json_object([*head, _json_list(m.t("samples"), rows)])


_FORMS: dict[str, Callable[[_Maker, int], tuple[str, str, str]]] = {
    "settings_xml": _settings_xml,
    "record_xml": _record_xml,
    "invoice_xml": _invoice_xml,
    "record_json": _record_json,
    "table_csv": _table_csv,
    "config_yaml": _config_yaml,
    "config_toml": _config_toml,
    "program_log": _program_log,
    "export_json": _export_json,
    "export_xml": _export_xml,
    "telemetry_json": _telemetry_json,
}

SMALL_FORMS = (
    "settings_xml",
    "record_xml",
    "invoice_xml",
    "record_json",
    "table_csv",
    "config_yaml",
    "config_toml",
    "program_log",
)
LONG_FORMS = ("export_json", "export_xml", "table_csv", "program_log", "telemetry_json")
