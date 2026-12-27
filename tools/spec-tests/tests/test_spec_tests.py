"""spec_tests enforces that a spec-named test of an Implemented requirement exists."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import spec_tests  # noqa: E402

SPEC = """# SPEC-9999 — Fixture

## 3. Requirements (EARS)

| ID | Requirement | Test | Status |
|---|---|---|---|
| SPEC-9999-R1 | A requirement that is implemented. | unit `written_test` | Implemented (WP-1.1) |
| SPEC-9999-R2 | A requirement whose test is missing. | unit `missing_test` | Implemented (WP-1.1) |
| SPEC-9999-R3 | A requirement nobody implemented. | unit `unimplemented_test` | Open |

## 6. Acceptance

### 6.1 Tests

| Test | Kind | Verifies |
|---|---|---|
| `written_test` | unit | R1 |
| `missing_test` | unit | R2 |
| `unimplemented_test` | unit | R3 |
"""


class SpecTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = Path(self.dir.name)
        (self.root / "docs" / "specs").mkdir(parents=True)
        (self.root / "docs" / "specs" / "SPEC-9999-fixture.md").write_text(SPEC, encoding="utf-8")
        (self.root / "crates").mkdir()
        (self.root / "crates" / "lib.rs").write_text(
            "#[test]\nfn written_test() {}\n", encoding="utf-8"
        )
        self.allow = self.root / "known-missing.txt"
        self.allow.write_text("", encoding="utf-8")

    def tearDown(self):
        self.dir.cleanup()

    def _result(self):
        cases, _ = spec_tests.evaluate(self.root / "docs" / "specs", self.root)
        return spec_tests.report(cases, spec_tests.allow_entries(self.allow))

    def test_an_existing_test_satisfies_an_implemented_requirement(self):
        result = self._result()
        self.assertEqual([entry["name"] for entry in result["missing"]], ["missing_test"])

    def test_a_missing_test_of_an_unimplemented_requirement_is_ignored(self):
        self.assertNotIn("unimplemented_test", [entry["name"] for entry in self._result()["missing"]])

    def test_tests_under_a_subheading_of_section_6_1_are_enforced(self):
        # A §6.1 table under a `####` subheading belongs to §6.1; the section
        # ends only at the next `##` or `###` heading.
        spec = SPEC + (
            "\n#### v2 tests\n\n"
            "| Test | Kind | Verifies |\n|---|---|---|\n"
            "| `nested_missing_test` | unit | R1 |\n"
            "\n### 6.2 Benchmark gates\n\n"
            "| Test | Kind | Verifies |\n|---|---|---|\n"
            "| `outside_section_test` | unit | R1 |\n"
        )
        (self.root / "docs" / "specs" / "SPEC-9999-fixture.md").write_text(spec, encoding="utf-8")
        missing = [entry["name"] for entry in self._result()["missing"]]
        self.assertIn("nested_missing_test", missing)
        self.assertNotIn("outside_section_test", missing)

    def test_annotations_around_test_names_do_not_hide_them(self):
        # A parenthesised note, a `†` marker, a `; gate ...` tail, or a
        # `+ inspection` segment annotates the names; it does not make the row
        # prose. Backticked tokens inside the note are not test names.
        rows = [
            "| `parenthesised_test` (shell unit, `src-tauri`) | R1 |",
            "| `daggered_test`† | R1 |",
            "| `gated_test`; gate S5 | R1 |",
            "| `plus_segment_test` + `cargo tree -p seeky-core` + public API inspection | R1 |",
            "| `noted_test` (asserts `set_var_is_absent`) | R1 |",
            "| `prose_token` is banned in the tree | R1 |",
        ]
        spec = SPEC + "\n".join(rows) + "\n"
        (self.root / "docs" / "specs" / "SPEC-9999-fixture.md").write_text(spec, encoding="utf-8")
        missing = [entry["name"] for entry in self._result()["missing"]]
        for name in ("parenthesised_test", "daggered_test", "gated_test", "plus_segment_test", "noted_test"):
            self.assertIn(name, missing)
        self.assertNotIn("set_var_is_absent", missing)
        self.assertNotIn("prose_token", missing)

    def test_requirement_ids_come_only_from_their_column(self):
        # The `R1` of "gate (R1, §6.2)" is a budget of the methodology, not
        # requirement R1 of the spec. A header with a title in place of the
        # column names tells nothing, so every column of that table is read.
        spec = SPEC + (
            "\n| Test | Kind | Verifies |\n|---|---|---|\n"
            "| `budget_gate_test` | gate (R1, §6.2) | R3 |\n"
            "\n| Test | Requirement IDs | Layer |\n|---|---|---|\n"
            "| `second_column_test` | R1 | unit (R3) |\n"
            "\n| **A title in the header** | |\n|---|---|\n"
            "| `titled_table_test` | R1 |\n"
        )
        (self.root / "docs" / "specs" / "SPEC-9999-fixture.md").write_text(spec, encoding="utf-8")
        missing = {entry["name"]: entry["requirements"] for entry in self._result()["missing"]}
        self.assertNotIn("budget_gate_test", missing)
        self.assertEqual(missing.get("second_column_test"), ["SPEC-9999-R1"])
        self.assertEqual(missing.get("titled_table_test"), ["SPEC-9999-R1"])

    def _missing_with(self, rows: str = "", tests: str = "") -> list[str]:
        # `rows` go to the requirement table of §3, `tests` after the table of §6.1.
        spec = SPEC.replace("\n## 6. Acceptance", rows + "\n## 6. Acceptance") + tests
        (self.root / "docs" / "specs" / "SPEC-9999-fixture.md").write_text(spec, encoding="utf-8")
        return [entry["name"] for entry in self._result()["missing"]]

    def test_names_in_the_verification_column_are_enforced(self):
        # A requirement can name its test only in its own row. Kinds and prose
        # stand around the name there, and a pipe in the requirement's text
        # moves the cells, so the column is counted from the end.
        missing = self._missing_with(rows=(
            "| SPEC-9999-R4 | Reads `a_config_key_here`. | unit with fake clock `promised_by_the_row`; "
            "Python `pytest`: `promised_after_a_colon`; `promised_in_a_sentence` stays green; "
            "unit `with_a_note_beside` (`not_a_test_name`) | Implemented (WP-1.1) |\n"
            "| SPEC-9999-R5 | Accepts `a|b` and `c\\|d`. | unit `promised_after_a_pipe` | Implemented |\n"
            "| SPEC-9999-R6 | Nobody did this. | unit `promised_by_an_open_row` | Open |\n"
        ))
        self.assertEqual(
            [name for name in missing if name != "missing_test"],
            ["promised_after_a_colon", "promised_after_a_pipe", "promised_by_the_row",
             "promised_in_a_sentence", "with_a_note_beside"],
        )

    def test_a_manual_check_in_the_verification_column_is_not_enforced(self):
        missing = self._missing_with(rows=(
            "| SPEC-9999-R4 | A person looks. | manual `walk_through_every_page`; "
            "inspection: the default is `some_default_value` | Implemented |\n"
        ))
        self.assertEqual(missing, ["missing_test"])

    def test_the_test_tables_of_an_extension_are_enforced(self):
        # An extension of a spec repeats its structure: 9.6.1 is the 6.1 of section 9.
        missing = self._missing_with(tests=(
            "\n## 9. Extension\n\n### 9.6 Acceptance\n\n#### 9.6.1 Tests\n\n"
            "| Test | Requirement IDs |\n|---|---|\n| `extension_test` | R1 |\n"
            "\n#### 9.6.2 Benchmark gates\n\n"
            "| Test | Requirement IDs |\n|---|---|\n| `extension_gate` | R1 |\n"
        ))
        self.assertIn("extension_test", missing)
        self.assertNotIn("extension_gate", missing)

    def test_a_name_of_three_words_counts_inside_a_sentence(self):
        missing = self._missing_with(tests=(
            "| `same_seed_is_identical` on two paths | R1 |\n"
            "| Property: `order_does_not_matter` | R1 |\n"
            "| `first_long_test_name`, fuzz corpus | R1 |\n"
        ))
        for name in ("same_seed_is_identical", "order_does_not_matter", "first_long_test_name"):
            self.assertIn(name, missing)

    def test_a_title_with_a_variable_names_every_variant(self):
        (self.root / "apps").mkdir()
        (self.root / "apps" / "view.test.ts").write_text(
            "test(`renders_the_page_${locale}`, async () => {});\n", encoding="utf-8"
        )
        missing = self._missing_with(tests=(
            "| `renders_the_page_en`, `renders_the_page_pt`, `renders_the_menu_en` | R1 |\n"
        ))
        self.assertEqual(missing, ["missing_test", "renders_the_menu_en"])

    def test_a_manual_check_table_names_no_code_test(self):
        spec = SPEC + (
            "\n| Manual check | Requirement IDs |\n|---|---|\n"
            "| `manual_walkthrough`: every surface in both themes | R1 |\n"
            "\n| Test | Verifies |\n|---|---|\n"
            "| `after_manual_table_test` | R1 |\n"
        )
        (self.root / "docs" / "specs" / "SPEC-9999-fixture.md").write_text(spec, encoding="utf-8")
        missing = [entry["name"] for entry in self._result()["missing"]]
        self.assertNotIn("manual_walkthrough", missing)
        self.assertIn("after_manual_table_test", missing)

    def test_a_rust_integration_test_target_counts_by_its_file_stem(self):
        # `cargo test --test missing_test` runs crates/<crate>/tests/missing_test.rs.
        (self.root / "crates" / "tests").mkdir()
        (self.root / "crates" / "tests" / "missing_test.rs").write_text(
            "#[test]\nfn one_case() {}\n", encoding="utf-8"
        )
        (self.root / "crates" / "unimplemented_test.rs").write_text("", encoding="utf-8")
        index = spec_tests.source_index(self.root)
        self.assertIn("missing_test", index)
        self.assertNotIn("unimplemented_test", index)

    def _fuzz_folder(self, bins):
        targets = self.root / "crates" / "fuzz" / "fuzz_targets"
        targets.mkdir(parents=True)
        (targets / "missing_test.rs").write_text("fuzz_target!(|data: &[u8]| {});\n", encoding="utf-8")
        manifest = "".join(f'[[bin]]\nname = "{name}"\n' for name in bins)
        (targets.parent / "Cargo.toml").write_text(manifest, encoding="utf-8")

    def test_a_fuzz_target_with_its_bin_counts(self):
        self._fuzz_folder(["missing_test"])
        self.assertEqual(self._result()["missing"], [])

    def test_a_fuzz_target_without_its_bin_does_not_count(self):
        self._fuzz_folder(["another_target"])
        missing = [entry["name"] for entry in self._result()["missing"]]
        self.assertEqual(missing, ["missing_test"])

    def test_check_fails_on_a_missing_test(self):
        code = spec_tests.main([
            "--specs", str(self.root / "docs" / "specs"),
            "--root", str(self.root),
            "--allow", str(self.allow),
            "--check",
        ])
        self.assertEqual(code, 1)

    def test_an_allow_entry_with_a_reason_lets_the_check_pass(self):
        self.allow.write_text(
            "SPEC-9999-R2 missing_test  # C-S4: not written yet\n", encoding="utf-8"
        )
        code = spec_tests.main([
            "--specs", str(self.root / "docs" / "specs"),
            "--root", str(self.root),
            "--allow", str(self.allow),
            "--check",
        ])
        self.assertEqual(code, 0)

    def test_a_stale_allow_entry_fails_so_the_file_shrinks(self):
        self.allow.write_text(
            "SPEC-9999-R1 written_test  # this test exists now\n", encoding="utf-8"
        )
        result = self._result()
        self.assertEqual(result["stale_allow_entries"], ["written_test"])
        code = spec_tests.main([
            "--specs", str(self.root / "docs" / "specs"),
            "--root", str(self.root),
            "--allow", str(self.allow),
            "--check",
        ])
        self.assertEqual(code, 1)

    def test_an_allow_entry_without_a_reason_is_refused(self):
        self.allow.write_text("SPEC-9999-R2 missing_test\n", encoding="utf-8")
        with self.assertRaises(SystemExit):
            spec_tests.allow_entries(self.allow)

    def test_a_name_mentioned_only_in_a_comment_is_not_a_test(self):
        (self.root / "crates" / "lib.rs").write_text(
            "// TODO: missing_test is not written\n#[test]\nfn written_test() {}\n", encoding="utf-8"
        )
        self.assertEqual([e["name"] for e in self._result()["missing"]], ["missing_test"])

    def test_a_named_typescript_test_counts(self):
        (self.root / "apps").mkdir()
        (self.root / "apps" / "view.test.ts").write_text(
            "test('missing_test', () => {});\n", encoding="utf-8"
        )
        self.assertEqual([e["name"] for e in self._result()["missing"]], [])

    def test_a_unittest_method_with_the_test_prefix_counts(self):
        (self.root / "tools").mkdir()
        (self.root / "tools" / "test_tool.py").write_text(
            "class T:\n    def test_missing_test(self):\n        pass\n", encoding="utf-8"
        )
        self.assertEqual([e["name"] for e in self._result()["missing"]], [])

    def test_a_python_test_prefix_in_rust_does_not_count(self):
        (self.root / "crates" / "lib.rs").write_text(
            "#[test]\nfn written_test() {}\nfn test_missing_test() {}\n", encoding="utf-8"
        )
        self.assertEqual([e["name"] for e in self._result()["missing"]], ["missing_test"])

    def test_a_root_under_a_skipped_directory_name_is_still_scanned(self):
        # `.claude`, `target`, `bench` and friends are skipped *inside* the tree;
        # a checkout that lives under one of those names must still be scanned,
        # or every lane worktree and every nested checkout reports every
        # enforced name as missing.
        nested = self.root / ".claude" / "worktrees" / "lane"
        (nested / "docs" / "specs").mkdir(parents=True)
        (nested / "docs" / "specs" / "SPEC-9999-fixture.md").write_text(SPEC, encoding="utf-8")
        (nested / "crates").mkdir()
        (nested / "crates" / "lib.rs").write_text(
            "#[test]\nfn written_test() {}\n", encoding="utf-8"
        )
        (nested / "target").mkdir()
        (nested / "target" / "generated.rs").write_text(
            "#[test]\nfn missing_test() {}\n", encoding="utf-8"
        )
        cases, _ = spec_tests.evaluate(nested / "docs" / "specs", nested)
        result = spec_tests.report(cases, spec_tests.allow_entries(self.allow))
        self.assertEqual(
            [entry["name"] for entry in result["missing"]],
            ["missing_test"],
            "a test under the root counts, one under a skipped directory does not",
        )

    def test_the_committed_tree_reports_no_unlisted_gap(self):
        cases, _ = spec_tests.evaluate()
        allow = spec_tests.allow_entries(spec_tests.DEFAULT_ALLOW)
        result = spec_tests.report(cases, allow)
        self.assertEqual(result["missing"], [], "a spec names a test that does not exist; write it or list it with a reason")
        self.assertEqual(result["stale_allow_entries"], [], "the allow file lists a test that now exists; remove it")
        self.assertEqual(result["unknown_allow_entries"], [], "the allow file lists a test no spec names")


if __name__ == "__main__":
    unittest.main()
