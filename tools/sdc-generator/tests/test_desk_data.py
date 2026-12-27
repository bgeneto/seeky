"""Data files and pictures of the desk corpus (SPEC-0004-R28)."""

from __future__ import annotations

import csv
import io
import json
import re
import tomllib
import unicodedata
import unittest
import zlib
from itertools import repeat
from xml.etree import ElementTree

from support import SOURCES_DIR

from sdc_generator import desk_data
from sdc_generator.desk_data import (
    LONG_FORMS,
    SMALL_FORMS,
    DataFile,
    data_file,
    data_language,
    picture_bytes,
)
from sdc_generator.errors import SdcError

SEED = "desk-test"
WORDS = json.loads(
    (SOURCES_DIR / "templates" / "syn-desk-data-v1.json").read_text(encoding="utf-8")
)
FORMATS = {
    "settings_xml": {"xml"},
    "record_xml": {"xml"},
    "invoice_xml": {"xml"},
    "record_json": {"json"},
    "table_csv": {"csv"},
    "config_yaml": {"yaml"},
    "config_toml": {"toml"},
    "program_log": {"log"},
    "export_json": {"json"},
    "export_xml": {"xml"},
    "telemetry_json": {"json"},
}
_LOG_LINE = re.compile(
    r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ (DEBUG|INFO|WARN|ERROR) [a-z]+\[\d+\] \S"
)
_YAML_SCALAR = r'("(?:[^"\\]|\\.)*"|-?\d+(\.\d+)?|\[\s*(-?\d+(, -?\d+)*)?\])'
_YAML_LINE = re.compile(rf"^(#.*|[a-z][a-z0-9_]*:( {_YAML_SCALAR})?|  [a-z][a-z0-9_]*: {_YAML_SCALAR})$")


def make(form: str, characters: int, key: str = "data/1", **kwargs) -> DataFile:
    return data_file(form, characters, seed=SEED, key=key, words=WORDS, **kwargs)


def key_of(language: str, index: int = 0) -> str:
    """The key of the `index`-th file of this language."""

    found = [
        key
        for key in (f"lang/{number}" for number in range(200))
        if data_language(SEED, key) == language
    ]
    return found[index]


def blocks_rejoined(text: str, size: int = 1200) -> str:
    """The text as the corpus stores it: blocks of whole lines with a blank line between."""

    blocks = [""]
    for line in text.split("\n"):
        if blocks[-1] and len(blocks[-1]) + len(line) + 1 > size:
            blocks.append(line)
        else:
            blocks[-1] = f"{blocks[-1]}\n{line}" if blocks[-1] else line
    return "\n\n".join(blocks)


class Validity(unittest.TestCase):
    def assert_valid(self, made: DataFile) -> None:
        text = made.text
        if made.format == "json":
            json.loads(text)
        elif made.format == "xml":
            ElementTree.fromstring((text + "\n").encode("utf-8"))
        elif made.format == "csv":
            rows = [row for row in csv.reader(io.StringIO(text), strict=True) if row]
            self.assertGreater(len(rows), 1)
            self.assertEqual({len(row) for row in rows}, {len(rows[0])})
        elif made.format == "toml":
            tomllib.loads(text)
        elif made.format == "yaml":
            names: set[str] = set()
            inside: set[str] = set()
            for line in filter(None, text.split("\n")):
                self.assertRegex(line, _YAML_LINE)
                if line.startswith("#"):
                    continue
                name = line.strip().split(":")[0]
                scope = inside if line.startswith("  ") else names
                self.assertNotIn(name, scope, line)
                scope.add(name)
                if not line.startswith("  "):
                    inside = set()
        else:
            self.assertEqual(made.format, "log")
            for line in filter(None, text.split("\n")):
                self.assertRegex(line, _LOG_LINE)

    def assert_text_rules(self, made: DataFile) -> None:
        self.assertEqual(made.text, unicodedata.normalize("NFC", made.text))
        self.assertNotIn("\r", made.text)
        self.assertEqual(made.text, made.text.strip("\n"))
        self.assertLessEqual(max(map(len, made.text.split("\n"))), 2000)
        self.assertTrue(made.title.strip())
        self.assertNotIn("\n", made.title)

    def test_the_forms_are_the_ones_of_the_design(self) -> None:
        self.assertEqual(set(SMALL_FORMS) | set(LONG_FORMS), set(FORMATS))

    def test_every_small_form_is_valid_in_its_format(self) -> None:
        for form in SMALL_FORMS:
            for index in range(60):
                with self.subTest(form=form, index=index):
                    made = make(form, 300 + 20 * index, key=f"valid/{index}")
                    self.assertIn(made.format, FORMATS[form])
                    self.assert_text_rules(made)
                    self.assert_valid(made)
                    self.assert_valid(DataFile(made.title, made.format, blocks_rejoined(made.text, 200)))

    def test_every_long_form_is_valid_in_its_format(self) -> None:
        for form in LONG_FORMS:
            for index in range(4):
                with self.subTest(form=form, index=index):
                    made = make(form, 60_000, key=f"long/{index}")
                    self.assertIn(made.format, FORMATS[form])
                    self.assert_text_rules(made)
                    self.assert_valid(made)
                    self.assert_valid(DataFile(made.title, made.format, blocks_rejoined(made.text)))

    def test_a_long_form_stays_short_enough_for_whole_passages(self) -> None:
        # A longer line would be cut inside a value, and the file would break.
        for form in LONG_FORMS:
            made = make(form, 60_000)
            self.assertLessEqual(max(map(len, made.text.split("\n"))), 1200, form)

    def test_a_record_of_every_kind_appears(self) -> None:
        roots = {
            ElementTree.fromstring(make("record_xml", 600, key=key_of("en", index)).text.encode()).tag
            for index in range(40)
        }
        self.assertEqual(
            roots, {"student_record", "order", "sensor_reading", "map_point", "photo_metadata"}
        )
        names = {
            tuple(json.loads(make("record_json", 600, key=key_of("en", index)).text))[0]
            for index in range(40)
        }
        self.assertEqual(names, {"program", "status", "name", "locale"})

    def test_a_table_of_every_kind_appears(self) -> None:
        headers = {
            make("table_csv", 600, key=key_of("en", index)).text.split("\n")[0]
            for index in range(30)
        }
        self.assertEqual(len(headers), 3, headers)


class Sizes(unittest.TestCase):
    def test_a_small_file_has_about_the_asked_size(self) -> None:
        for form in SMALL_FORMS:
            for index in range(20):
                for characters in (600, 1000, 1500):
                    with self.subTest(form=form, characters=characters, index=index):
                        length = len(make(form, characters, key=f"size/{index}").text)
                        self.assertGreater(length, 0.75 * characters)
                        self.assertLess(length, 1.3 * characters)
                with self.subTest(form=form, characters=300, index=index):
                    length = len(make(form, 300, key=f"size/{index}").text)
                    self.assertGreater(length, 200)
                    self.assertLess(length, 700)

    def test_a_long_file_has_about_the_asked_size(self) -> None:
        for form in LONG_FORMS:
            for characters in (60_000, 400_000):
                with self.subTest(form=form, characters=characters):
                    length = len(make(form, characters).text)
                    self.assertGreater(length, 0.98 * characters)
                    self.assertLess(length, 1.05 * characters)

    def test_a_long_export_of_long_texts_has_about_the_asked_size(self) -> None:
        paragraph = "Um parágrafo comum sobre a obra e o prazo combinado. " * 40
        texts = repeat(("Relato", "\n".join([paragraph] * 100)))
        length = len(make("export_json", 60_000, texts=texts).text)
        self.assertLess(length, 66_000)


class Content(unittest.TestCase):
    def test_the_same_arguments_give_the_same_file(self) -> None:
        for form in FORMATS:
            self.assertEqual(make(form, 2000), make(form, 2000), form)
            other = data_file(form, 2000, seed="other-seed", key="data/1", words=WORDS)
            self.assertNotEqual(make(form, 2000).text, other.text, form)

    def test_two_thousand_files_of_a_form_have_two_thousand_contents(self) -> None:
        for form in SMALL_FORMS:
            texts = {make(form, 300, key=f"many/{index}").text for index in range(2000)}
            self.assertEqual(len(texts), 2000, form)

    def test_an_identifier_occurs_in_one_family_only(self) -> None:
        identifier = re.compile(
            r"\b(?:ORD|PED|SNS)-[0-9A-F]{8,}\b|(?:numero|number)=\"(\d{12})\""
        )
        seen: dict[str, str] = {}
        kinds: set[str] = set()
        for form in ("record_xml", "invoice_xml", "table_csv", "telemetry_json"):
            for index in range(2000):
                key = f"id/{form}/{index}"
                text = make(form, 600, key=key).text
                for match in identifier.finditer(text):
                    value = match.group(1) or match.group(0)
                    kinds.add(value.split("-")[0] if "-" in value else "invoice")
                    self.assertEqual(seen.setdefault(value, key), key, value)
        self.assertEqual(kinds, {"ORD", "PED", "SNS", "invoice"})

    def test_an_invoice_is_named_by_its_number_and_supplier(self) -> None:
        for language, word, root in (("pt", "nota fiscal", "nota_fiscal"), ("en", "invoice", "invoice")):
            made = make("invoice_xml", 900, key=key_of(language))
            tree = ElementTree.fromstring(made.text.encode("utf-8"))
            self.assertEqual(tree.tag, root)
            number = tree.get("numero" if language == "pt" else "number")
            supplier = tree.find("emitente" if language == "pt" else "supplier").text
            self.assertEqual(made.title, f"{word} {number} {supplier}")
            self.assertIn(supplier, WORDS["pools"]["suppliers"][language])

    def test_the_total_of_an_invoice_is_the_sum_of_its_lines(self) -> None:
        made = make("invoice_xml", 1500, key=key_of("en"))
        tree = ElementTree.fromstring(made.text.encode("utf-8"))
        cents = lambda value: round(float(value) * 100)
        items = tree.findall("item")
        self.assertGreater(len(items), 3)
        for item in items:
            self.assertEqual(cents(item.get("total")), int(item.get("qty")) * cents(item.get("unit")))
        lines = sum(cents(item.get("total")) for item in items)
        tax = cents(tree.find("tax").get("amount"))
        self.assertEqual(cents(tree.find("total").text), lines + tax)

    def test_about_six_words_in_ten_of_a_small_file_have_digits(self) -> None:
        shares = []
        for form in SMALL_FORMS:
            words = [
                word
                for index in range(200)
                for word in make(form, 900, key=f"digits/{index}").text.split()
            ]
            share = sum(any(char.isdigit() for char in word) for word in words) / len(words)
            with self.subTest(form=form, share=round(share, 3)):
                self.assertGreater(share, 0.45)
                self.assertLess(share, 0.8)
            shares.append(share)
        self.assertAlmostEqual(sum(shares) / len(shares), 0.6, delta=0.06)

    def test_each_language_has_about_half_of_the_files(self) -> None:
        portuguese = sum(data_language(SEED, f"half/{index}") == "pt" for index in range(2000))
        self.assertAlmostEqual(portuguese / 2000, 0.5, delta=0.05)

    def test_a_file_has_the_words_of_one_language(self) -> None:
        for language, other in (("pt", "en"), ("en", "pt")):
            foreign = {
                name
                for pool in ("products", "suppliers", "cities")
                for name in WORDS["pools"][pool][other]
                if len(name) > 12 and name not in " ".join(WORDS["pools"][pool][language])
            }
            for form in FORMATS:
                text = make(form, 1500, key=key_of(language, 1)).text
                self.assertEqual([name for name in foreign if name in text], [], form)

    def test_no_name_of_the_outside_world(self) -> None:
        # SPEC-0004-R6: example hosts, documentation addresses, numbers that nobody has.
        texts = [
            make(form, 1500, key=f"safe/{index}").text
            for form in FORMATS
            for index in range(40)
        ]
        joined = "\n".join(texts)
        for domain in re.findall(r"[\w.+-]+@([\w.-]+)", joined):
            self.assertEqual(domain, "example.org")
        for host in re.findall(r"https?://([\w.-]+)", joined):
            self.assertTrue(host == "example.org" or host.endswith(".example.org"), host)
        for address in re.findall(r"\b(\d+\.\d+\.\d+)\.\d+\b", joined):
            self.assertIn(address, {"192.0.2", "198.51.100", "203.0.113"})
        for branch in re.findall(r"\d\d\.\d{3}\.\d{3}/(\d{4})-\d\d", joined):
            self.assertEqual(branch, "0000")
        phones = [
            match
            for match in re.findall(r"\(\d\d\) \d{4,5}-\d{4}|\b\d{3}-\d{4}\b", joined)
        ]
        self.assertTrue(phones)
        for phone in phones:
            self.assertRegex(phone, r"^(\(00\) 9|555-01)")


class Exports(unittest.TestCase):
    HOSTILE = "a <b> & \"c\" \\ \x00\x0b\x0c\x1b\u2028\ufffe e\u0301 fim\r\nsegunda linha"

    def test_an_export_holds_the_texts_that_it_is_given(self) -> None:
        for form in ("export_json", "export_xml"):
            texts = ((f"Título {number}", f"corpo número {number}. " * 30) for number in range(10**6))
            made = make(form, 60_000, texts=texts)
            self.assertIn("Título 0", made.text)
            self.assertIn("corpo número 0.", made.text)
            self.assertIn("Título 20", made.text)

    def test_an_export_of_hostile_text_stays_valid(self) -> None:
        for form in ("export_json", "export_xml"):
            made = make(form, 60_000, texts=repeat((self.HOSTILE, self.HOSTILE * 200)))
            Validity().assert_valid(made)
            Validity().assert_text_rules(made)
            self.assertNotRegex(made.text, "[\x00-\x09\x0b-\x1f\u2028\ufffe]")
            self.assertIn("é fim", made.text)
            self.assertIn("segunda linha", made.text)

    def test_an_export_of_marks_that_need_escapes_stays_in_short_lines(self) -> None:
        for form, mark in (("export_json", '"'), ("export_xml", "&")):
            made = make(form, 60_000, texts=repeat((mark * 300, mark * 5000)))
            Validity().assert_valid(made)
            self.assertLessEqual(max(map(len, made.text.split("\n"))), 1200, form)

    def test_an_export_without_texts_takes_them_from_the_pools(self) -> None:
        made = make("export_json", 60_000, key=key_of("en"))
        record = json.loads(made.text)["records"][0]
        self.assertTrue(record["title"])
        self.assertTrue(record["text"])

    def test_a_supply_that_ends_too_early_is_an_error(self) -> None:
        with self.assertRaises(SdcError) as caught:
            make("export_json", 60_000, texts=iter([("um", "texto curto")]))
        self.assertEqual(caught.exception.code, "PROFILE_COUNT_MISMATCH")


class Errors(unittest.TestCase):
    def test_an_unknown_form_is_refused(self) -> None:
        with self.assertRaises(SdcError) as caught:
            make("record_ini", 600)
        self.assertEqual(caught.exception.code, "UNSUPPORTED")

    def test_words_without_a_pool_are_refused(self) -> None:
        pools = {name: value for name, value in WORDS["pools"].items() if name != "suppliers"}
        with self.assertRaises(SdcError) as caught:
            data_file("invoice_xml", 600, seed=SEED, key="k", words={"pools": pools})
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")
        self.assertEqual(caught.exception.field, "pools.suppliers")


class Pools(unittest.TestCase):
    def test_the_pools_are_large_enough(self) -> None:
        pools = WORDS["pools"]
        minima = {
            "products": 250,
            "suppliers": 120,
            "first_names": 200,
            "surnames": 200,
            "cities": 80,
            "log_messages": 60,
            "setting_keys": 60,
        }
        for name, minimum in minima.items():
            values = set(pools[name]["pt"]) | set(pools[name]["en"])
            self.assertGreaterEqual(len(values), minimum, name)

    def test_the_pools_are_clean(self) -> None:
        self.assertEqual(
            (WORDS["schema_version"], WORDS["template_id"], WORDS["kind"]),
            (1, "syn-desk-data-v1", "words"),
        )
        for name, by_language in WORDS["pools"].items():
            self.assertEqual(set(by_language), {"en", "pt"}, name)
            for values in by_language.values():
                self.assertEqual(len(values), len(set(values)), name)
                for value in values:
                    self.assertEqual(value, unicodedata.normalize("NFC", value).strip())
        for name in ("setting_keys", "sections", "modules"):
            for value in WORDS["pools"][name]["pt"] + WORDS["pools"][name]["en"]:
                self.assertRegex(value, r"^[a-z][a-z0-9_]*$")
        for message in WORDS["pools"]["log_messages"]["pt"] + WORDS["pools"]["log_messages"]["en"]:
            self.assertIn("{", message)


class Pictures(unittest.TestCase):
    def test_a_picture_is_a_small_png(self) -> None:
        sizes = set()
        for index in range(300):
            data = picture_bytes(SEED, f"picture/{index}")
            self.assertLess(len(data), 4096)
            self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
            width, height = (int.from_bytes(data[at : at + 4], "big") for at in (16, 20))
            sizes.add((width, height))
            self.assertTrue(16 <= width <= 120 and 16 <= height <= 120, (width, height))
            length = int.from_bytes(data[33:37], "big")
            self.assertEqual(data[37:41], b"IDAT")
            rows = zlib.decompress(data[41 : 41 + length])
            self.assertEqual(len(rows), height * ((width + 7) // 8 + 1))
        self.assertGreater(len(sizes), 100)

    def test_different_keys_give_different_pictures(self) -> None:
        pictures = {picture_bytes(SEED, f"picture/{index}") for index in range(3000)}
        self.assertEqual(len(pictures), 3000)
        self.assertEqual(picture_bytes(SEED, "a"), picture_bytes(SEED, "a"))
        self.assertNotEqual(picture_bytes(SEED, "a"), picture_bytes("other", "a"))


if __name__ == "__main__":
    unittest.main()
