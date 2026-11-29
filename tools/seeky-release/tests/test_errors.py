"""Typed, path-free failures and malformed-input robustness (SPEC-0015 R32)."""

from __future__ import annotations

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path

import support

M = support.release


class ErrorTaxonomyTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="seeky-errors-")
        self.addCleanup(self._tmp.cleanup)
        self.fixture = support.build_fixture(Path(self._tmp.name) / "tree")

    def run_cli(self, arguments: list[str]) -> tuple[int, str]:
        stderr = io.StringIO()
        stdout = io.StringIO()
        with contextlib.redirect_stderr(stderr), contextlib.redirect_stdout(stdout):
            code = M.main(arguments)
        return code, stderr.getvalue()

    def assert_path_free(self, message: str) -> None:
        self.assertNotIn("C:\\", message)
        self.assertNotIn("\\\\", message)
        self.assertNotIn("/home/", message)
        self.assertNotIn("/Users/", message)
        self.assertNotIn(str(self.fixture.root), message)
        self.assertNotIn(str(self.fixture.out), message)

    # -- R32 --------------------------------------------------------------

    def test_release_errors_are_typed_and_path_free(self) -> None:
        """R32: every failure is a known code with one actionable line."""

        arguments = support.record_arguments(self.fixture)
        cases: list[tuple[list[str], str]] = []

        missing_artifacts = list(arguments)
        missing_artifacts[missing_artifacts.index("--artifacts") + 1] = str(
            self.fixture.extra / "no-artifacts"
        )
        cases.append((missing_artifacts, M.ARTIFACT_MISSING))

        bad_version = list(arguments)
        bad_version[bad_version.index("--version") + 1] = "9.9.9"
        cases.append((bad_version, M.VERSION_MISMATCH))

        zero_budget_config = json.loads(
            (support.TOOL_DIR / "release.config.json").read_text(encoding="utf-8")
        )
        zero_budget_config["installer_budget_bytes"] = 0
        config_path = self.fixture.extra / "bad-config.json"
        support.replace_json(config_path, zero_budget_config)
        bad_config = list(arguments) + ["--config", str(config_path)]
        cases.append((bad_config, M.PROVENANCE_INCOMPLETE))

        for cli_arguments, expected in cases:
            with self.subTest(code=expected):
                code, stderr = self.run_cli(cli_arguments)
                self.assertEqual(code, M.EXIT_INPUT)
                self.assertIn(expected, stderr)
                self.assert_path_free(stderr)

        typed = M.ReleaseError(M.ARTIFACT_MISSING, "artifact X is missing")
        self.assertEqual(json.loads(typed.as_json())["code"], M.ARTIFACT_MISSING)
        with self.assertRaises(ValueError):
            M.ReleaseError("E_NOT_A_CODE", "invented")

    def test_release_tool_never_panics_on_malformed_input(self) -> None:
        """R32: malformed JSON, TOML, and bytes return a typed failure."""

        arguments = support.record_arguments(self.fixture)
        malformed = {
            "--builds": b'{"schema": 1, "builds": [}}',
            "--config-snapshot": b"\xff\xfe not json",
            "--trust": b"[]",
            "--asset-trust": b"{\"channel\": }",
            "--signatures": b"",
        }
        for flag, payload in malformed.items():
            with self.subTest(flag=flag):
                path = self.fixture.extra / f"bad{flag.replace('--', '-')}.json"
                path.write_bytes(payload)
                cli_arguments = list(arguments)
                cli_arguments[cli_arguments.index(flag) + 1] = str(path)
                code, stderr = self.run_cli(cli_arguments)
                self.assertEqual(code, M.EXIT_INPUT)
                self.assertTrue(stderr.strip())
                self.assert_path_free(stderr)

        # A directory where a file is expected, and a missing required input.
        directory = self.fixture.extra / "a-directory"
        directory.mkdir()
        cli_arguments = list(arguments)
        cli_arguments[cli_arguments.index("--notices") + 1] = str(directory)
        code, stderr = self.run_cli(cli_arguments)
        self.assertEqual(code, M.EXIT_INPUT)
        self.assert_path_free(stderr)

        cli_arguments = list(arguments)
        cli_arguments[cli_arguments.index("--checklist") + 1] = str(
            self.fixture.extra / "absent.json"
        )
        code, stderr = self.run_cli(cli_arguments)
        self.assertEqual(code, M.EXIT_INPUT)
        self.assertIn(M.EVIDENCE_MISSING, stderr)

        with self.assertRaises(SystemExit) as caught:
            self.run_cli(["record"])
        self.assertEqual(caught.exception.code, M.EXIT_USAGE)

    def test_a_record_that_fails_validation_is_never_written(self) -> None:
        """R32: a rejected record leaves the output directory unchanged."""

        (self.fixture.artifacts / "linux-x86_64" / "pdfium" / "libpdfium.so").unlink()
        support.commit_all(self.fixture.root)
        code, stderr = self.run_cli(support.record_arguments(self.fixture))
        self.assertEqual(code, M.EXIT_INPUT)
        self.assertFalse((self.fixture.out / "release.json").exists())
        self.assert_path_free(stderr)


if __name__ == "__main__":
    unittest.main()
