"""Names of files, names of copies, and folders of the corpus `sdc-desk`.

SPEC-0004-R28. A search engine finds a file by its name, so the names are as
untidy as the names of a real disk. Words come from a template of kind
`words`; the shapes and their weights are here. Every choice comes from
:mod:`sdc_generator.derive`.
"""

from __future__ import annotations

import re
import unicodedata
from collections.abc import Callable
from dataclasses import dataclass
from typing import Literal

from . import derive
from .errors import SCHEMA_INVALID, SdcError
from .jsonio import nfc
from .plan import _safe_filename

FileKind = Literal["document", "code", "data", "image"]

_MAX_STEM = 90
_MAX_FOLDER_PATH = 150
_RESERVED = frozenset(
    ["con", "prn", "aux", "nul"]
    + [f"{device}{digit}" for device in ("com", "lpt") for digit in "0123456789¹²³"]
)
_WORD = re.compile(r"[^\W_]+")
_SLOT = re.compile(r"\{([a-z0-9_]+)((?::[^{}:]*)*)\}")

# The shape of a name, per thousand names of its kind. The weights give the
# shares of a real disk: separators, number of words, glued words, letters
# with digits, digits, and names that are only digits or hexadecimal. The
# number after `title` is the number of words that the slot gives; then come
# the separator and, optionally, another one before the last word.
_SHAPES: dict[str, tuple[tuple[int, str], ...]] = {
    "document": (
        # one word
        (50, "{glued}"),
        (15, "{squash}"),
        (10, "{vague_one}"),
        (10, "{title:1: }{n:2}"),
        (45, "scan{n:4}"),
        (35, "{hex32}"),
        (35, "{day}{month}{year}"),
        (30, "{glued}{year}"),
        # two words
        (10, "{vague_pair}"),
        (10, "{title:2: }"),
        (10, "{vague_one} {digit}"),
        (20, "{title:2:_}"),
        (15, "{vague_one}_{vague_one}"),
        (5, "{title:2:-}"),
        (10, "{title:2: - }"),
        (15, "{glued}_v{digit}"),
        (20, "doc_{year}{month}{day}"),
        (15, "{n:4}.{n:5}v{digit}"),
        (10, "{year}{month}{day}_{time}"),
        # three words
        (35, "{title:3: }"),
        (15, "{title:3:_:-}"),
        (35, "{title:3:_}"),
        (15, "{title:3:-}"),
        (20, "{title:3: : - }"),
        (10, "{title:2:_}_v{digit}"),
        (10, "{title:2:_}_{n:2}"),
        (20, "{vague_pair} ({digit})"),
        (15, "{title:2:_}_{year}"),
        (10, "{year}-{month}-{day}"),
        (15, "{title:2:-}_{n:4}"),
        # four words
        (10, "{title:4: }"),
        (10, "{title:4: : - }"),
        (5, "{title:4:_}"),
        (10, "{title:3:_}_{n:4}"),
        (20, "{title:4:-}"),
        (20, "{year}-{month}-{day} {title:1: }"),
        (15, "{title:3:-}_rev{digit}"),
        (20, "{title:3: } {year}"),
        # five words
        (5, "{title:5: }"),
        (15, "{title:5:_:-}"),
        (20, "{title:5:_}"),
        (15, "{title:5: : - }"),
        (25, "{title:2:_}_{year}-{month}-{day}"),
        (10, "{title:3: } - {year} ({digit})"),
        # six words
        (20, "{title:6: }"),
        (10, "{title:6:_}"),
        (20, "{title:3:_}_{year}-{month}-{day}"),
        (10, "{title:5: } - v{digit}"),
        (10, "{title:6: : - }"),
        # seven words
        (15, "{title:7: }"),
        (10, "{title:7:_}"),
        (20, "{title:4:_}_{day}-{month}-{year}"),
        (15, "{title:6: } {year}"),
        # eight words or more
        (5, "{title:8: }"),
        (15, "{title:8:_:-}"),
        (30, "{title:5:_}_{year}-{month}-{day}"),
        (10, "{title:9:_}"),
        (25, "{title:6: } - {day}-{month}-{year}"),
        (15, "{title:8:-}"),
    ),
    "data": (
        (90, "{data_subjects}"),
        (10, "{camel:data_subjects:data_words}"),
        (15, "{data_subjects}{n:2}"),
        (5, "{hex32}"),
        (315, "{data_subjects}_{data_words}"),
        (100, "{data_subjects}_{n:3}"),
        (15, "{data_subjects}-{data_words}"),
        (10, "{data_subjects} {data_words}"),
        (10, "{year}{month}{day}_{time}"),
        (10, "{data_subjects}_v{digit}"),
        (230, "{data_subjects}_{data_words}_{data_words}"),
        (20, "{data_subjects}_{data_words}_{n:4}"),
        (40, "{data_subjects}_{data_words}_v{digit}"),
        (10, "{camel:data_subjects:data_words}_{data_words}_{data_words}"),
        (10, "{data_subjects}-{data_words}-{data_words}"),
        (60, "{data_subjects}_{data_words}_{data_words}_{data_words}"),
        (20, "{data_subjects}_{year}-{month}-{day}"),
        (20, "{data_subjects}_{data_words}_{year}-{month}-{day}"),
        (
            10,
            "{data_subjects}_{data_words}_{year}_{month}_{day}_{time}"
            "_{data_words}_{n:2}",
        ),
    ),
    "code": (
        (450, "{code_modules}"),
        (130, "{camel:code_words:code_roles}"),
        (100, "{code_modules}{digit}"),
        (10, "{hex8}"),
        (100, "{code_words}_{code_modules}"),
        (70, "{code_words}-{code_modules}"),
        (10, "{code_words} {code_modules}"),
        (10, "{code_modules}.{code_kinds}"),
        (10, "{camel:code_words:code_roles}_v{digit}"),
        (10, "{code_modules}_{n:2}"),
        (25, "{code_words}-{code_words}_{code_modules}"),
        (20, "{code_words}-{code_words}-{code_modules}"),
        (10, "test_{code_words}_v{digit}"),
        (15, "{n:4}_{code_words}_{code_modules}"),
        (10, "{year}_{month}_{code_words}_{code_modules}"),
        (10, "{code_words}-{code_words}-{code_words}-{code_modules}"),
        (10, "{code_words}-{code_words}-{code_words}-{code_modules}-{digit}"),
    ),
    "image": (
        (390, "{image_word}"),
        (30, "{camel:picture_subjects:picture_words}"),
        (90, "DSC{n:5}"),
        (80, "{hex32}"),
        (30, "{year}{month}{day}"),
        (10, "image{n:3}"),
        (55, "{icons}-{directions}"),
        (35, "{icons}_{sizes}"),
        (20, "{icons}_{directions}"),
        (30, "{year}{month}{day}_{time}"),
        (10, "{picture_subjects} {digit}"),
        (10, "{icons}_{n:2}px"),
        (40, "IMG_{year}{month}{day}_{time}"),
        (25, "IMG-{year}{month}{day}-WA{n:4}"),
        (35, "{picture_subjects}_{picture_subjects}_{picture_words}"),
        (10, "{picture_subjects} {picture_words} {year}"),
        (20, "{icons}-{directions}_{sizes}"),
        (10, "{picture_subjects}_{picture_subjects}_{picture_words}_{picture_words}"),
        (10, "{icons}-{icons}_{directions}_{sizes}"),
        (10, "{picture_subjects}_{year}-{month}-{day}_{n:2}"),
        (10, "Screenshot_{year}-{month}-{day}-{time}_{icons}"),
        (20, "{picture_subjects}_{picture_words}_{year}_{month}_{day}_{time}_{n:2}"),
        (
            20,
            "{picture_subjects}_{picture_words}_{picture_subjects}_{picture_words}"
            "_{picture_subjects}_{picture_words}_{icons}_{sizes}",
        ),
    ),
}

_COPY_SHAPES = (
    "{} (1)",
    "{} (2)",
    "{} - Copia",
    "{} - Cópia",
    "{} - Copy",
    "{} (copy)",
    "{}_copy",
    "{}_copia",
    "Copy of {}",
    "Cópia de {}",
)

# Paths drawn for each topic, per hundred. A deep path brings the folders above
# it, so a topic with deep paths gets more folders than its share.
_TOPIC_SHARES = (
    (19, "work"),
    (13, "study"),
    (11, "finance"),
    (8, "home"),
    (4, "health"),
    (5, "travel"),
    (12, "photos"),
    (4, "books"),
    (4, "downloads"),
    (5, "programs"),
    (8, "source"),
    (7, "backup"),
)
# A folder that holds only the folder of the documents belongs to no subject.
_CONTAINERS = ("Documentos", "Documents")
TOPICS = tuple(topic for _, topic in _TOPIC_SHARES) + ("documents",)


@dataclass(frozen=True)
class Folder:
    path: str
    topic: str


def _pool(words: dict, name: str, language: str) -> list[str]:
    value = words.get("pools", {}).get(name)
    if isinstance(value, dict):
        value = value.get(language)
    if not isinstance(value, list) or not value:
        raise SdcError(
            SCHEMA_INVALID,
            f"the words have no pool {name!r} for {language!r}",
            field=f"pools.{name}",
        )
    return value


def _unaccented(text: str) -> str:
    decomposed = unicodedata.normalize("NFD", text)
    return nfc("".join(c for c in decomposed if not unicodedata.combining(c)))


def _valid_name(text: str) -> str:
    name = _safe_filename(nfc(text), "")
    if name.split(".")[0].rstrip(" ").casefold() in _RESERVED:
        name = _safe_filename("_" + name, "")
    return name


def _weighted(
    choices: tuple[tuple[int, str], ...], seed: str, purpose: str, key: str
) -> str:
    """One value of `(weight, value)` pairs, as often as its weight says."""

    total = sum(weight for weight, _ in choices)
    point = derive.uniform_int(seed, purpose, key, 0, total - 1)
    for weight, value in choices:
        if point < weight:
            break
        point -= weight
    return value


def _language(title_words: list[str], words: dict, seed: str, key: str) -> str:
    """The language of a title, by its function words and accents."""

    lowered = [word.lower() for word in title_words]
    score = {}
    for language in ("pt", "en"):
        function_words = set(_pool(words, "function_words", language))
        score[language] = sum(word in function_words for word in lowered)
    score["pt"] += any(_unaccented(word) != word for word in lowered)
    if score["pt"] != score["en"]:
        return max(score, key=score.__getitem__)
    return derive.choose(("pt", "en"), seed, "desk-name-language", key)


class _Name:
    """Fills the slots of one shape for one file."""

    def __init__(self, title: str, words: dict, seed: str, key: str) -> None:
        self.words = words
        self.seed = seed
        self.key = key
        self.title = _WORD.findall(nfc(title))
        self.language = _language(self.title, words, seed, key)
        function_words = set(_pool(words, "function_words", self.language))
        self.content = [w for w in self.title if w.lower() not in function_words]
        self.slot = 0

    def _int(self, purpose: str, lo: int, hi: int) -> int:
        return derive.uniform_int(
            self.seed, f"desk-name-{purpose}:{self.slot}", self.key, lo, hi
        )

    def _word(self, pool: str, purpose: str = "word") -> str:
        items = _pool(self.words, pool, self.language)
        return items[self._int(purpose, 0, len(items) - 1)]

    def _styled(self, words: list[str]) -> list[str]:
        """Accents and capital letters, the same way for all words of a slot."""

        if self._int("accents", 0, 99) < 60:
            words = [_unaccented(word) for word in words]
        case = self._int("case", 0, 99)
        if case < 55:
            return words
        return [word.lower() if case < 90 else word.upper() for word in words]

    def _title_words(self, count: int) -> list[str]:
        """`count` words: the title when it fits, then details of real life."""

        if len(self.title) == count:
            words = list(self.title)
        elif len(self.content) >= count:
            words = self.content[:count]
        elif len(self.title) < count:
            words = list(self.title)
        else:
            words = list(self.content)
        details = _pool(self.words, "details", self.language)
        # Ordered by position: a stable key must be ASCII, and a word need not be.
        order = derive.ordered(
            range(len(details)), self.seed, f"desk-name-details:{self.key}"
        )
        missing = max(0, count - len(words))
        return self._styled(words + [details[index] for index in order[:missing]])

    def _capitalized(self, words: list[str]) -> str:
        return "".join(_unaccented(word).capitalize() for word in words)

    def fill(self, name: str, arguments: list[str]) -> str:
        self.slot += 1
        if name == "title":
            parts = self._title_words(int(arguments[0]))
            joined = arguments[1].join(parts)
            if len(arguments) == 3 and len(parts) > 1:
                joined = arguments[1].join(parts[:-1]) + arguments[2] + parts[-1]
            return joined
        if name in ("glued", "squash"):
            words = [w for w in self.content if w.isalpha()][:6]
            extras = [self._word("vague_one"), self._word("details")]
            words = words + extras[: max(0, 2 - len(words))]
            if name == "glued":
                return self._capitalized(words)
            return "".join(_unaccented(word).lower() for word in words)
        if name == "camel":
            return self._capitalized(
                [self._word(arguments[0], "first"), self._word(arguments[1], "second")]
            )
        if name == "image_word":
            pool = ("icons", "picture_subjects")[self._int("image-pool", 0, 1)]
            return _unaccented(self._word(pool))
        if name == "year":
            return str(self._int("year", 2012, 2025))
        if name == "month":
            return f"{self._int('month', 1, 12):02d}"
        if name == "day":
            return f"{self._int('day', 1, 28):02d}"
        if name == "time":
            return (
                f"{self._int('hour', 6, 23):02d}{self._int('minute', 0, 59):02d}"
                f"{self._int('second', 0, 59):02d}"
            )
        if name == "digit":
            return str(self._int("digit", 2, 9))
        if name == "n":
            width = int(arguments[0])
            return f"{self._int('number', 1, 10**width - 1):0{width}d}"
        if name in ("hex8", "hex32"):
            digest = derive.digest_hex(self.seed, f"desk-name-{name}", self.key)
            return digest[: int(name[3:])]
        word = self._word(name)
        if name.startswith("vague_"):
            return " ".join(self._styled(word.split()))
        return _unaccented(word)


def file_stem(
    kind: FileKind, title: str, *, seed: str, key: str, words: dict
) -> str:
    """A name without extension for a file with this title."""

    shape = _weighted(_SHAPES[kind], seed, "desk-name-shape", f"{kind}/{key}")
    name = _Name(title, words, seed, key)
    return _valid_name(
        _SLOT.sub(
            lambda match: name.fill(match[1], match[2].split(":")[1:]), shape
        )
    )


def copy_stem(stem: str, *, seed: str, key: str) -> str:
    """The name of a copy that lies in the same folder."""

    shape = derive.choose(_COPY_SHAPES, seed, "desk-copy-name", key)
    room = _MAX_STEM - len(shape.format(""))
    return _valid_name(shape.format(stem[:room].rstrip(" .")))


def _folder_path(
    topic: str,
    attempt: int,
    *,
    seed: str,
    words: dict,
    existing: Callable[[str], str | None],
) -> str | None:
    """One path of this topic, or None when a slot has nothing to take."""

    key = str(attempt)
    language = derive.choose(("pt", "en"), seed, "desk-folder-language", key)
    shape = derive.choose(
        _pool(words, f"folders_{topic}", language), seed, "desk-folder-shape", key
    )
    slot = 0
    empty = False

    def fill(match: re.Match[str]) -> str:
        nonlocal slot, empty
        slot += 1
        name = match[1]
        purpose = f"desk-folder-slot:{slot}"
        if name == "existing":
            path = existing(f"{purpose}/{key}")
            empty = path is None
            return path or ""
        if name == "year":
            return str(derive.uniform_int(seed, purpose, key, 2014, 2025))
        if name == "month":
            return f"{derive.uniform_int(seed, purpose, key, 1, 12):02d}"
        if name in ("small", "semester"):
            top = 2 if name == "semester" else 9
            return str(derive.uniform_int(seed, purpose, key, 1, top))
        return derive.choose(_pool(words, name, language), seed, purpose, key)

    path = _SLOT.sub(fill, shape)
    if empty:
        return None
    return "/".join(_valid_name(part) for part in path.split("/"))


def folders(count: int, *, seed: str, words: dict) -> list[Folder]:
    """Folders of a person, with `/`, relative, at most 150 characters.

    Each path comes with all folders above it, so the result is one tree.
    """

    result: list[Folder] = []
    taken: set[str] = set()
    originals: list[str] = []

    def existing(key: str) -> str | None:
        return derive.choose(originals, seed, "desk-folder-backup", key) if originals else None

    attempt = 0
    while len(result) < count:
        attempt += 1
        if attempt > 100 * count:
            raise SdcError(
                SCHEMA_INVALID,
                f"the words give only {len(result)} of {count} folders",
                field="pools",
            )
        topic = _weighted(_TOPIC_SHARES, seed, "desk-folder-topic", str(attempt))
        path = _folder_path(topic, attempt, seed=seed, words=words, existing=existing)
        if path is None or len(path) > _MAX_FOLDER_PATH:
            continue
        parts = path.split("/")
        for depth in range(1, len(parts) + 1):
            prefix = "/".join(parts[:depth])
            if prefix.casefold() in taken or len(result) >= count:
                continue
            taken.add(prefix.casefold())
            label = "documents" if prefix in _CONTAINERS else topic
            result.append(Folder(prefix, label))
            if depth > 1 and topic not in ("backup", "programs", "downloads"):
                originals.append(prefix)
    return result
