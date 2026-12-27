"""Check that every spec-named test of an Implemented requirement exists.

Reads docs/specs/SPEC-*.md (stdlib only, offline, read-only):

- section 6.1, and its copy in an extension of the spec (`9.6.1`), list test
  names and the requirement IDs each one verifies;
- the requirement rows of section 3 give each requirement's status, and their
  Verification column names tests too.

A test name is *enforced* when at least one requirement it verifies is
Implemented. The name must then appear as code: a Rust `fn name`, a fuzz target
(`fuzz/fuzz_targets/name.rs` with its `[[bin]]`), or a named test (a quoted
title, a call, or a definition) in TypeScript, JavaScript, or Python.

Two failures are reported, and both are errors:

- a missing test: an enforced name that exists nowhere in the tree, unless the
  name is listed in the allow file with a reason;
- a stale allow-file entry: a name the allow file excuses that now exists, so
  the file can only shrink. Never add an entry without a reason.

Usage:
  python tools/spec-tests/spec_tests.py [--report] [--allow PATH] [--json]
  python tools/spec-tests/spec_tests.py --check    exits 1 on a missing test or
                                                   a stale allow entry
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SPECS = ROOT / "docs" / "specs"
DEFAULT_ALLOW = Path(__file__).resolve().parent / "known-missing.txt"
SOURCE_SUFFIXES = (".rs", ".ts", ".tsx", ".js", ".mjs", ".py")
SKIP_DIRS = {".git", "node_modules", "target", "__pycache__", ".claude", "bench"}

_SPEC_FILE = re.compile(r"^SPEC-(\d+)-.*\.md$")
_REQ_ROW = re.compile(r"^\| (SPEC-\d+-R\d+) \|")
_REQ_REF = re.compile(r"\bR(\d+)\b")
_BACKTICKED = re.compile(r"`([a-z][a-z0-9_]{3,}[a-z0-9])`")
# A §6.1 row names tests only when its first cell is nothing but backticked
# tokens and the words below; prose cells (`\`set_var\` is banned`) are skipped.
_CELL_WORDS = {
    "unit", "integration", "property", "fuzz", "inspection", "script", "store",
    "engine", "component", "bench", "e2e", "manual", "golden", "test", "and",
    "or", "hw", "hw-tests", "release", "two", "plus", "x",
}
_RESIDUAL = re.compile(r"[`,;/()\[\]\s+&-]+")
_HEADING = re.compile(r"^(#{1,6}) ")
# Section 6.1, or the 6.1 of an extension: `### 6.1`, `#### 9.6.1`.
_TESTS_HEADING = re.compile(r"^#{3,4} (?:\d+\.)?6\.1\b")
# The end of a table cell; `\|` is a pipe inside one.
_CELL_END = re.compile(r"(?<!\\)\|")
# A part of a Verification cell that says what a person checks.
_BY_A_PERSON = re.compile(r"\s*(?:manual\b|inspection:)", re.IGNORECASE)
# Annotations around the names in a §6.1 cell (see `cell_test_names`).
_PAREN_NOTE = re.compile(r"\([^()]*\)")
_TAIL_NOTE = re.compile(r";|:\s")
_PLUS = re.compile(r"\s\+\s")


@dataclass
class TestCase:
    name: str
    spec: str
    requirements: list[str] = field(default_factory=list)
    enforced: bool = False
    found_in: list[str] = field(default_factory=list)

    @property
    def missing(self) -> bool:
        return self.enforced and not self.found_in


def _cells(line: str) -> list[str]:
    """The cells of a table row."""
    return [cell.strip() for cell in _CELL_END.split(line.strip().strip("|"))]


def _test_sections(text: str) -> list[str]:
    """The bodies of section 6.1 and of the 6.1 of each extension.

    A section ends at the next heading of its own level or higher, so the
    `####` tables under `### 6.1` belong to it.
    """
    bodies: list[str] = []
    level = 0
    for line in text.splitlines():
        match = _HEADING.match(line)
        if match and (not level or len(match.group(1)) <= level):
            level = len(match.group(1)) if _TESTS_HEADING.match(line) else 0
            if level:
                bodies.append("")
        elif level:
            bodies[-1] += line + "\n"
    return bodies


def requirement_status(text: str) -> dict[str, str]:
    """Map every SPEC-XXXX-Rn row to its status cell (the last column)."""
    status: dict[str, str] = {}
    for line in text.splitlines():
        match = _REQ_ROW.match(line)
        if not match:
            continue
        status[match.group(1)] = _cells(line)[-1]
    return status


def is_implemented(status: str) -> bool:
    return status.startswith("Implemented")


def _without_notes(cell: str) -> str:
    """The cell without its `†` markers and its notes in parentheses."""
    cell = cell.replace("†", " ")
    previous = None
    while previous != cell:
        previous = cell
        cell = _PAREN_NOTE.sub(" ", cell)
    return cell


def _long_names(text: str) -> list[str]:
    """The backticked names of three or more words. In these cells they are
    always tests; a shorter one can be a crate, a key, or a value."""
    return [name for name in _BACKTICKED.findall(text) if name.count("_") >= 2]


def cell_test_names(cell: str) -> list[str]:
    """The test names of a §6.1 first cell.

    Annotations are dropped first: a `†` marker and parenthesised notes (and any
    backticked token inside them). A name of three or more words then counts
    wherever it stands. A shorter one counts only before a `;` or a `: `, in a
    part between ` + ` that holds nothing but backticked names and the words in
    `_CELL_WORDS`, so `` `name` + `cargo tree` + public API inspection `` yields
    `name`.
    """
    cell = _without_notes(cell)
    names: list[str] = []
    for segment in _PLUS.split(_TAIL_NOTE.split(cell, maxsplit=1)[0]):
        found = _BACKTICKED.findall(segment)
        residual = _BACKTICKED.sub(" ", segment)
        words = {word for word in _RESIDUAL.split(residual.lower()) if word}
        if not words - _CELL_WORDS:
            names.extend(found)
    return names + [name for name in _long_names(cell) if name not in names]


def verification_test_names(cell: str) -> list[str]:
    """The test names of a requirement's Verification cell.

    Kinds and prose stand around the names (`unit with fake clock`, `stays
    green`), so only a name of three or more words counts, in the parts that do
    not start with `manual` or `inspection:`.
    """
    parts = [part for part in _without_notes(cell).split(";") if not _BY_A_PERSON.match(part)]
    return _long_names(";".join(parts))


def _requirement_columns(header: list[str]) -> list[int]:
    """The columns of a §6.1 table that name requirements, by its header row.

    Another cell can hold an `R3` that is no requirement of the spec, such as
    the budget in `gate (R3, §6.2)`. When no header names requirements (a title
    stands in their place), every column after the first is read.
    """
    named = [
        index
        for index, cell in enumerate(header)
        if index > 0 and cell.lower().startswith(("requirement", "verifies"))
    ]
    return named or list(range(1, len(header)))


def test_cases(path: Path, status: dict[str, str]) -> list[TestCase]:
    """Every test name of the spec, with the requirements it verifies."""
    text = path.read_text(encoding="utf-8")
    spec = "-".join(path.name.split("-")[:2])
    return _table_cases(spec, text, status) + _verification_cases(spec, text, status)


def _table_cases(spec: str, text: str, status: dict[str, str]) -> list[TestCase]:
    """The names in the tables of section 6.1."""
    cases: list[TestCase] = []
    for body in _test_sections(text):
        in_table = False
        manual_table = False
        requirement_columns: list[int] = []
        for line in body.splitlines():
            if not line.startswith("|"):
                in_table = False
                continue
            cells = _cells(line)
            if not in_table:
                # The header row. A "Manual check" table lists checks a person
                # performs, not code, so its names are never enforced.
                in_table = True
                manual_table = cells[0].lower().startswith("manual")
                requirement_columns = _requirement_columns(cells)
                continue
            if manual_table:
                continue
            if len(cells) < 2 or cells[0] in ("Test", "---") or set(cells[0]) <= {"-"}:
                continue
            names = cell_test_names(cells[0])
            if not names:
                continue
            refs: list[str] = []
            # A row too short to have those columns is read in full.
            named = [cells[index] for index in requirement_columns if index < len(cells)]
            for cell in named or cells[1:]:
                for number in _REQ_REF.findall(cell):
                    ref = f"{spec}-R{number}"
                    if ref not in refs:
                        refs.append(ref)
            for name in names:
                case = TestCase(name=name, spec=spec, requirements=refs)
                case.enforced = any(is_implemented(status.get(ref, "")) for ref in refs)
                cases.append(case)
    return cases


def fuzz_bins(manifest: Path) -> set[str]:
    """The binary targets of a fuzz folder, or none without a readable manifest."""
    try:
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError):
        return set()
    return {entry["name"] for entry in data.get("bin", []) if "name" in entry}


def _verification_cases(spec: str, text: str, status: dict[str, str]) -> list[TestCase]:
    """The names in the Verification column of the requirement rows."""
    cases: list[TestCase] = []
    header: list[str] = []
    for line in text.splitlines():
        if not line.startswith("|"):
            header = []
            continue
        cells = _cells(line)
        if not header:
            header = cells
            continue
        match = _REQ_ROW.match(line)
        if not match or len(cells) < len(header):
            continue
        ref = match.group(1)
        for index, title in enumerate(header):
            if not title.lower().startswith(("verification", "acceptance", "test")):
                continue
            # Counted from the end: a pipe in the requirement's text moves the
            # cells that follow it.
            for name in verification_test_names(cells[index - len(header)]):
                case = TestCase(name=name, spec=spec, requirements=[ref])
                case.enforced = is_implemented(status.get(ref, ""))
                cases.append(case)
    return cases


def source_index(root: Path = ROOT) -> dict[str, str]:
    """Map a test name to the first file that defines or names it."""
    found: dict[str, str] = {}
    for path in root.rglob("*"):
        if path.suffix not in SOURCE_SUFFIXES or not path.is_file():
            continue
        # The skip list applies to the tree below the root, never to the root's
        # own path: a checkout under `.../.claude/worktrees/<lane>` or inside a
        # directory named `bench` must still be scanned.
        try:
            relative = path.relative_to(root)
        except ValueError:
            continue
        if any(part in SKIP_DIRS for part in relative.parts):
            continue
        try:
            text = path.read_text(encoding="utf-8", errors="ignore")
        except OSError:
            continue
        relative = relative.as_posix()
        for regex in (_RUST_FN, _PY_FN, _TEST_TITLE, _TEMPLATE_TITLE):
            for match in regex.finditer(text):
                found.setdefault(match.group("name"), relative)
        if path.suffix == ".rs" and path.parent.name == "tests":
            # A Rust integration test target is named by its file stem
            # (`cargo test --test format_goldens`).
            found.setdefault(path.stem, relative)
        if (
            path.suffix == ".rs"
            and path.parent.name == "fuzz_targets"
            and path.parent.parent.name == "fuzz"
            and path.stem in fuzz_bins(path.parent.parent / "Cargo.toml")
        ):
            # A fuzz target has no `fn` of its name; `cargo fuzz` runs it by the
            # `[[bin]]`, so a file without one never runs.
            found.setdefault(path.stem, relative)
        if path.suffix == ".py":
            # unittest and pytest only collect `test_`-prefixed methods, so a
            # Python test of the spec name `x` is defined as `def test_x(`.
            for match in _PY_TEST_FN.finditer(text):
                found.setdefault(match.group("name"), relative)
    return found


def defined_in(name: str, index: dict[str, str]) -> str | None:
    """The file that defines a test, or the title with a variable that covers it."""
    if name in index:
        return index[name]
    for title, path in index.items():
        if "${" in title and re.fullmatch(_VARIABLE.sub("[a-z0-9_]+", title), name):
            return path
    return None


# A name counts as present when it is defined or registered as a test, never
# merely mentioned in prose: `fn name`, `def name`, `def test_name` in Python
# (the unittest/pytest collection prefix), or a quoted title inside
# `test(...)`/`it(...)`.
_RUST_FN = re.compile(r"\bfn\s+(?P<name>[a-z_][a-z0-9_]*)\s*[<(]")
_PY_FN = re.compile(r"\bdef\s+(?P<name>[a-z_][a-z0-9_]*)\s*\(")
_PY_TEST_FN = re.compile(r"\bdef\s+test_(?P<name>[a-z][a-z0-9_]*)\s*\(")
_TEST_TITLE = re.compile(r"(?:\btest|\bit|\bassert_eq!)\s*\(\s*[\"'`](?P<name>[a-z_][a-z0-9_]{3,})[\"'`]")


# A title with a variable, `renders_the_page_${locale}`, stands for a family.
_TEMPLATE_TITLE = re.compile(r"\b(?:test|it)\s*\(\s*`(?P<name>(?:[a-z0-9_]|\$\{[^}`]*\})+)`")
_VARIABLE = re.compile(r"\$\{[^}]*\}")


def allow_entries(path: Path) -> dict[str, str]:
    """Read `SPEC-XXXX-Rn name  # reason` lines; the reason is mandatory."""
    entries: dict[str, str] = {}
    if not path.exists():
        return entries
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        name, _, comment = line.partition("#")
        parts = name.split()
        if len(parts) != 2:
            raise SystemExit(f"spec-tests: bad allow line {line!r}: expected `<SPEC>-R<n> <test>`")
        if not comment.strip():
            raise SystemExit(f"spec-tests: allow line {line!r} needs a reason after #")
        entries[parts[1]] = comment.strip()
    return entries


def evaluate(specs: Path = SPECS, root: Path = ROOT) -> tuple[list[TestCase], dict[str, str]]:
    index = source_index(root)
    cases: list[TestCase] = []
    for path in sorted(specs.glob("SPEC-*.md")):
        if not _SPEC_FILE.match(path.name):
            continue
        status = requirement_status(path.read_text(encoding="utf-8"))
        for case in test_cases(path, status):
            found = defined_in(case.name, index)
            if found is not None:
                case.found_in = [found]
            cases.append(case)
    return cases, index


def report(cases: list[TestCase], allow: dict[str, str]) -> dict:
    by_name: dict[str, TestCase] = {}
    for case in cases:
        current = by_name.get(case.name)
        if current is None:
            by_name[case.name] = case
            continue
        current.enforced = current.enforced or case.enforced
        current.requirements = sorted(set(current.requirements) | set(case.requirements))
        current.found_in = current.found_in or case.found_in
    enforced = [c for c in by_name.values() if c.enforced]
    missing = [c for c in enforced if c.missing and c.name not in allow]
    excused = [c for c in enforced if c.missing and c.name in allow]
    stale = sorted(name for name in allow if name in by_name and by_name[name].found_in)
    unknown = sorted(name for name in allow if name not in by_name)
    return {
        "enforced": len(enforced),
        "present": len([c for c in enforced if c.found_in]),
        "missing": [{"name": c.name, "requirements": c.requirements} for c in sorted(missing, key=lambda c: c.name)],
        "excused": [{"name": c.name, "requirements": c.requirements, "reason": allow[c.name]} for c in sorted(excused, key=lambda c: c.name)],
        "stale_allow_entries": stale,
        "unknown_allow_entries": unknown,
    }


def _print(result: dict, verbose: bool = False) -> None:
    print(f"enforced test names: {result['enforced']} ({result['present']} present, {len(result['excused'])} excused by known-missing.txt)")
    if verbose:
        for entry in result["excused"]:
            print(f"  excused  {entry['name']}  [{', '.join(entry['requirements'])}]  {entry['reason']}")
    for entry in result["missing"]:
        print(f"  MISSING  {entry['name']}  [{', '.join(entry['requirements'])}]")
    for name in result["stale_allow_entries"]:
        print(f"  STALE    {name}  exists now: remove it from the allow file")
    for name in result["unknown_allow_entries"]:
        print(f"  UNKNOWN  {name}  no spec names it: remove it from the allow file")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--specs", type=Path, default=SPECS)
    parser.add_argument("--root", type=Path, default=ROOT, help="tree to search for the tests")
    parser.add_argument("--allow", type=Path, default=DEFAULT_ALLOW)
    parser.add_argument("--check", action="store_true", help="exit 1 on a missing test or a stale entry")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--verbose", action="store_true", help="also list the excused tests")
    args = parser.parse_args(argv)
    try:
        cases, _ = evaluate(args.specs, args.root)
        allow = allow_entries(args.allow)
    except OSError as error:
        print(f"spec-tests: {error}", file=sys.stderr)
        return 2
    result = report(cases, allow)
    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        _print(result, args.verbose)
    if args.check:
        if result["missing"] or result["stale_allow_entries"] or result["unknown_allow_entries"]:
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
