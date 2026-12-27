"""SPEC-0004-R28: names of files, names of copies, and folders of `sdc-desk`."""

from __future__ import annotations

import collections
import copy
import os
import re
import subprocess
import sys
import unicodedata
import unittest

from support import SOURCES_DIR, TOOL_ROOT

from sdc_generator.desk_names import TOPICS, copy_stem, file_stem, folders
from sdc_generator.errors import SCHEMA_INVALID, SdcError
from sdc_generator.jsonio import load_json_file

SEED = "desk-names-test"
WORDS = load_json_file(SOURCES_DIR / "templates" / "syn-desk-names-v1.json")

TITLES = (
    "Contrato de Aluguel",
    "Relatório anual de vendas",
    "Annual sales report",
    "Meeting notes of the team",
    "Ata da reunião de condomínio do Edifício Aurora",
    "Manual de instalação da bomba de água",
    "User guide for the pressure washer",
    "Orçamento da reforma da cozinha",
    "Study on the effect of sleep in the memory of university students",
    "Planilha de gastos da viagem",
    "Política de segurança da informação para os colaboradores da empresa",
    "Invoice for consulting services",
    "Proposta comercial para o projeto de energia solar",
    "Lecture notes on linear algebra",
    "Laudo técnico de vistoria do apartamento",
    "Minutes of the board meeting",
    "Receita de bolo de cenoura",
    "Plan of the garden with a list of plants",
    "Resumo da aula de direito civil",
    "Termo de garantia do veículo",
    "A short history of the lighthouses of the southern coast and of their keepers",
)

_WORD = re.compile(r"[^\W_]+")
_RESERVED = {"con", "prn", "aux", "nul"} | {
    f"{device}{digit}" for device in ("com", "lpt") for digit in range(10)
}

# Per cent of the names of each kind, measured on a real disk.
SHARES = {
    "document": {
        "space": 29, "underscore": 40, "hyphen": 36, "glued": 10,
        "letters_and_digits": 18, "digit": 52, "only_hexadecimal": 9,
    },
    "data": {
        "space": 1, "underscore": 83, "hyphen": 6, "glued": 2,
        "letters_and_digits": 8, "digit": 26, "only_hexadecimal": 1.5,
    },
    "image": {
        "space": 3, "underscore": 28, "hyphen": 13, "glued": 3,
        "letters_and_digits": 22, "digit": 37, "only_hexadecimal": 14,
    },
    "code": {
        "space": 1, "underscore": 19, "hyphen": 14, "glued": 14,
        "letters_and_digits": 13, "digit": 17, "only_hexadecimal": 1,
    },
}
# Per cent of the names with 1, 2, ... 7, and 8 or more words.
WORD_COUNTS = {
    "document": (23, 14, 20, 11, 9, 7, 6, 10),
    "data": (12, 46, 31, 8, 2, 0, 0, 1),
    "image": (63, 16, 13, 2, 1, 1, 2, 2),
    "code": (69, 21, 7, 2, 1, 0, 0, 0),
}


def _properties(name: str) -> dict[str, bool]:
    words = _WORD.findall(name)
    digit = any(char.isdigit() for char in name)
    return {
        "space": " " in name,
        "underscore": "_" in name,
        "hyphen": "-" in name,
        "glued": any(a.islower() and b.isupper() for a, b in zip(name, name[1:])),
        "letters_and_digits": any(
            any(c.isalpha() for c in word) and any(c.isdigit() for c in word)
            for word in words
        ),
        "digit": digit,
        "only_hexadecimal": digit
        and re.fullmatch("[0-9a-fA-F]+", "".join(words)) is not None,
    }


def _names(kind: str, count: int, *, seed: str = SEED, words: dict = WORDS) -> list[str]:
    return [
        file_stem(
            kind,
            TITLES[index % len(TITLES)],
            seed=seed,
            key=f"{kind}-{index}",
            words=words,
        )
        for index in range(count)
    ]


def _plain(text: str) -> str:
    decomposed = unicodedata.normalize("NFD", text)
    return "".join(c for c in decomposed if not unicodedata.combining(c)).lower()


class ShapeTests(unittest.TestCase):
    def assert_shape_of_a_desk(self, kind: str) -> None:
        names = _names(kind, 5000)
        found: collections.Counter[str] = collections.Counter()
        for name in names:
            found.update(key for key, value in _properties(name).items() if value)
        for key, expected in SHARES[kind].items():
            with self.subTest(share=key):
                self.assertAlmostEqual(100 * found[key] / len(names), expected, delta=2)
        counts = collections.Counter(min(len(_WORD.findall(name)), 8) for name in names)
        for number, expected in enumerate(WORD_COUNTS[kind], start=1):
            with self.subTest(words=number):
                self.assertAlmostEqual(100 * counts[number] / len(names), expected, delta=3)

    def test_names_of_documents_have_the_shares_of_a_desk(self) -> None:
        self.assert_shape_of_a_desk("document")

    def test_names_of_data_files_have_the_shares_of_a_desk(self) -> None:
        self.assert_shape_of_a_desk("data")

    def test_names_of_images_have_the_shares_of_a_desk(self) -> None:
        self.assert_shape_of_a_desk("image")

    def test_names_of_code_files_have_the_shares_of_a_desk(self) -> None:
        self.assert_shape_of_a_desk("code")

    def test_half_of_the_document_names_say_the_title_and_a_quarter_nothing(self) -> None:
        function_words = {
            word
            for language in WORDS["pools"]["function_words"].values()
            for word in language
        }
        names = _names("document", 5000)
        whole = nothing = 0
        for index, name in enumerate(names):
            said = _plain("".join(_WORD.findall(name)))
            content = [
                _plain(word)
                for word in _WORD.findall(TITLES[index % len(TITLES)])
                if word.lower() not in function_words
            ]
            found = sum(word in said for word in content)
            whole += found == len(content)
            nothing += found == 0
        self.assertAlmostEqual(whole / len(names), 0.50, delta=0.05)
        self.assertAlmostEqual(nothing / len(names), 0.25, delta=0.05)

    def test_names_repeat_no_more_than_the_names_of_a_desk(self) -> None:
        names = []
        for kind, count in (("document", 1680), ("code", 540), ("data", 2040), ("image", 1740)):
            names.extend(name.casefold() for name in _names(kind, count))
        repeats = collections.Counter(names)
        alone = sum(1 for count in repeats.values() if count == 1) / len(names)
        # Without copies; on a real disk 45 % stay alone with them.
        self.assertGreater(alone, 0.65)


class NameTests(unittest.TestCase):
    def assert_valid_on_windows(self, name: str) -> None:
        self.assertTrue(name)
        self.assertLessEqual(len(name), 90, name)
        self.assertEqual(unicodedata.normalize("NFC", name), name)
        self.assertFalse(set(name) & set('<>:"/\\|?*'), name)
        self.assertFalse(
            [c for c in name if unicodedata.category(c).startswith("C")], repr(name)
        )
        self.assertFalse(name.endswith((" ", ".")), name)
        self.assertNotIn(name.split(".")[0].rstrip().casefold(), _RESERVED)

    def test_a_name_is_valid_on_windows(self) -> None:
        titles = (
            "",
            "CON",
            "aux",
            'a<b>:c"d/e\\f|g?h*i',
            "tab\there\x00and\x7fthere",
            "ends with dot. ",
            unicodedata.normalize("NFD", "Relatório de ações"),
            " ".join(["extraordinariamente"] * 20),
        )
        for kind in SHARES:
            for index in range(600):
                name = file_stem(
                    kind,
                    titles[index % len(titles)],
                    seed=SEED,
                    key=f"hostile-{index}",
                    words=WORDS,
                )
                self.assert_valid_on_windows(name)

    def test_a_reserved_word_is_never_a_whole_name(self) -> None:
        words = copy.deepcopy(WORDS)
        words["pools"]["code_modules"] = ["aux", "con", "nul"]
        for name in _names("code", 300, words=words):
            self.assert_valid_on_windows(name)

    def test_a_copy_in_the_same_folder_has_another_name(self) -> None:
        seen = []
        for stem in ("notas", "Relatorio_final (2)", "a" * 90, "b" * 80 + " . tail"):
            for index in range(200):
                name = copy_stem(stem, seed=SEED, key=f"copy-{index}")
                self.assertNotEqual(name.casefold(), stem.casefold())
                self.assert_valid_on_windows(name)
                seen.append(name)
        for expected in ("notas (1)", "notas - Copia", "Copy of notas"):
            self.assertIn(expected, seen)

    def test_names_and_folders_are_deterministic(self) -> None:
        program = (
            "from test_desk_names import _names, SEED, WORDS\n"
            "from sdc_generator.desk_names import copy_stem, folders\n"
            "for kind in ('document', 'code', 'data', 'image'):\n"
            "    print(ascii(_names(kind, 100)))\n"
            "print(ascii([copy_stem('x', seed=SEED, key=str(i)) for i in range(20)]))\n"
            "print(ascii(folders(200, seed=SEED, words=WORDS)))\n"
        )
        outputs = []
        for hash_seed in ("1", "2"):
            environment = dict(
                os.environ,
                PYTHONHASHSEED=hash_seed,
                PYTHONPATH=os.pathsep.join([str(TOOL_ROOT), str(TOOL_ROOT / "tests")]),
            )
            outputs.append(
                subprocess.run(
                    [sys.executable, "-c", program],
                    env=environment,
                    capture_output=True,
                    check=True,
                ).stdout
            )
        self.assertEqual(outputs[0], outputs[1])
        self.assertNotEqual(_names("document", 100), _names("document", 100, seed="other"))

    def test_words_without_a_pool_are_a_typed_error(self) -> None:
        words = copy.deepcopy(WORDS)
        del words["pools"]["data_subjects"]
        with self.assertRaises(SdcError) as raised:
            _names("data", 50, words=words)
        self.assertEqual(raised.exception.code, SCHEMA_INVALID)
        self.assertEqual(raised.exception.field, "pools.data_subjects")

    def test_each_word_of_a_name_is_one_word_without_digits(self) -> None:
        # The shapes count words and digits, so a pool must not add its own.
        pools = (
            "details", "vague_one", "vague_pair", "data_subjects", "data_words",
            "code_words", "code_roles", "code_modules", "code_kinds",
            "picture_subjects", "picture_words", "icons", "directions", "sizes",
        )
        for name in pools:
            pool = WORDS["pools"][name]
            for items in pool.values() if isinstance(pool, dict) else [pool]:
                for item in items:
                    words = 2 if name == "vague_pair" else 1
                    self.assertEqual(len(_WORD.findall(item)), words, (name, item))
                    self.assertFalse(any(c.isdigit() for c in item), (name, item))


class FolderTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.folders = folders(950, seed=SEED, words=WORDS)

    def test_the_folders_are_one_tree(self) -> None:
        self.assertEqual(len(self.folders), 950)
        paths = {folder.path for folder in self.folders}
        self.assertEqual(len({path.casefold() for path in paths}), 950)
        for folder in self.folders:
            parent, _, _ = folder.path.rpartition("/")
            if parent:
                self.assertIn(parent, paths)
        self.assertEqual({folder.topic for folder in self.folders}, set(TOPICS))

    def test_folders_have_the_depths_of_a_desk(self) -> None:
        depths = [folder.path.count("/") + 1 for folder in self.folders]
        self.assertEqual(min(depths), 1)
        self.assertGreaterEqual(max(depths), 10)
        self.assertLessEqual(max(depths), 11)
        self.assertGreater(sum(3 <= depth <= 9 for depth in depths) / len(depths), 0.75)

    def test_a_folder_path_is_valid_on_windows(self) -> None:
        for folder in self.folders:
            for part in folder.path.split("/"):
                NameTests.assert_valid_on_windows(self, part)

    def test_no_folder_path_is_longer_than_150_characters(self) -> None:
        words = copy.deepcopy(WORDS)
        words["pools"]["proper"] = [f"{letter}{'a' * 44}" for letter in "bcdfghjklm"]
        words["pools"]["proper"] += [f"{letter}{'e' * 44}" for letter in "bcdfghjklm"]
        long = folders(300, seed=SEED, words=words)
        self.assertEqual(len(long), 300)
        self.assertLessEqual(max(len(folder.path) for folder in long), 150)
        self.assertGreater(max(len(folder.path) for folder in long), 100)

    def test_folders_say_words_that_only_a_folder_says(self) -> None:
        proper = set(WORDS["pools"]["proper"])
        self.assertEqual(len(proper), len(WORDS["pools"]["proper"]))
        said = {
            word
            for folder in self.folders
            for word in _WORD.findall(folder.path)
            if word in proper
        }
        self.assertGreaterEqual(len(said), 150)

    def test_a_backup_repeats_a_part_of_the_tree(self) -> None:
        originals = {f.path for f in self.folders if f.topic != "backup"}
        repeated = [
            path
            for path in (f.path for f in self.folders if f.topic == "backup")
            if any(path.endswith("/" + original) for original in originals if "/" in original)
        ]
        self.assertGreater(len(repeated), 10)

    def test_words_that_give_too_few_folders_are_a_typed_error(self) -> None:
        words = copy.deepcopy(WORDS)
        for name, pool in words["pools"].items():
            if name.startswith("folders_"):
                words["pools"][name] = {language: ["Downloads"] for language in pool}
        with self.assertRaises(SdcError) as raised:
            folders(2, seed=SEED, words=words)
        self.assertEqual(raised.exception.code, SCHEMA_INVALID)


if __name__ == "__main__":
    unittest.main()
