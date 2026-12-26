"""What a release may contain (SPEC-0015 R2, R11, R20, R30)."""

from __future__ import annotations

import re
import unittest
from collections.abc import Iterator
from pathlib import Path

import support  # first: it adds the folder of the tool
import payload

SOURCES = [
    *sorted((support.REPO_ROOT / "crates").glob("*/src")),
    support.REPO_ROOT / "apps" / "desktop" / "src-tauri" / "src",
]
TEST_MODULE = re.compile(
    r"^#\[cfg\((?:test|(?:any|all)\(test[^\n]*)\)\]\n(?:#\[[^\n]*\]\n)*"
    r"(?:pub(?:\(crate\))? )?mod (\w+)(?:;| \{\n.*?^\})",
    re.MULTILINE | re.DOTALL,
)


def shipped_code() -> Iterator[tuple[str, str]]:
    """The code of the released program, without its tests."""

    for source in SOURCES:
        files = {path: path.read_text(encoding="utf-8") for path in source.rglob("*.rs")}
        tests = set()
        for path, text in files.items():
            folder = path.parent
            if path.name not in ("lib.rs", "main.rs", "mod.rs"):
                folder /= path.stem
            tests.update(folder / name for name in TEST_MODULE.findall(text))
        for path, text in files.items():
            if not tests.intersection([path.with_suffix(""), *path.parents]):
                name = path.relative_to(support.REPO_ROOT).as_posix()
                yield name, TEST_MODULE.sub("", text)


class PayloadTest(unittest.TestCase):
    def test_dev_overrides_absent_from_release(self) -> None:
        """R30: no variable for developers in the program file, and one place that reads them."""

        program = b"seeky=infoSEEKY_STARTUP_LOGSEEKY_LOGseeky: no log file"
        self.assertEqual(payload.development_variables(program), [])
        for name in ("SEEKY_MODEL_DIR", "SEEKY_STORE_FAIL_POINT", "SEEKY_X"):
            found = payload.development_variables(b"open" + name.encode() + b"close" + program)
            self.assertEqual(found, [name])

        readers = {
            ("crates/seeky-core/src/environment.rs", "name"),
            ("apps/desktop/src-tauri/src/logging.rs", "LOG_ENV"),
            ("apps/desktop/src-tauri/src/logging.rs", '"SEEKY_STARTUP_LOG"'),
        }
        found = set()
        for path, code in shipped_code():
            code = re.sub(r"#\[cfg\(debug_assertions\)\]\n[^\n]*\n", "", code)
            for name in re.findall(r"\benv::vars?(?:_os)?\b(?:\(([^)]*)\))?", code):
                if not re.fullmatch(r'"(?!SEEKY_)\w+"', name):
                    found.add((path, name))
        # The language of the computer: `LC_ALL`, `LC_MESSAGES`, `LANG`.
        readers.add(("apps/desktop/src-tauri/src/tray.rs", "key"))
        self.assertEqual(found, readers)


if __name__ == "__main__":
    unittest.main()
