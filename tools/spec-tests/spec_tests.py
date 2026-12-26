"""Check that every spec-named test of an Implemented requirement exists.

Reads docs/specs/SPEC-*.md (stdlib only, offline, read-only):

- section 6.1 lists, per spec, a table of test names and the requirement IDs
  each one verifies;
- section 3 gives each requirement's status.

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


def _sections(text: str, max_level: int = 3) -> list[tuple[str, str]]:
    """Split a markdown document into (heading, body) pairs.

    Only headings of level `max_level` or higher (fewer `#`) start a section;
    deeper subheadings stay in their parent's body, so the `#### ...` tables
    inside section 6.1 belong to 6.1.
    """
    parts: list[tuple[str, str]] = []
    heading = ""
    body: list[str] = []
    for line in text.splitlines():
        match = _HEADING.match(line)
        if match and len(match.group(1)) <= max_level:
            parts.append((heading, "\n".join(body)))
            heading = line
            body = []
        else:
            body.append(line)
    parts.append((heading, "\n".join(body)))
    return parts


def requirement_status(text: str) -> dict[str, str]:
    """Map every SPEC-XXXX-Rn row to its status cell (the last column)."""
    status: dict[str, str] = {}
    for line in text.splitlines():
        match = _REQ_ROW.match(line)
        if not match:
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        status[match.group(1)] = cells[-1]
    return status


def is_implemented(status: str) -> bool:
    return status.startswith("Implemented")


def cell_test_names(cell: str) -> list[str]:
    """The test names a §6.1 first cell lists, or none when the cell is prose.

    Annotations are dropped first: a `†` marker, parenthesised notes (and any
    backticked token inside them), and everything after a `;` or a `: `. The
    rest is split at ` + `; each segment that holds only backticked names and
    the words in `_CELL_WORDS` contributes its names, so
    `` `name` + `cargo tree` + public API inspection `` still yields `name`.
    """
    cell = cell.replace("†", " ")
    previous = None
    while previous != cell:
        previous = cell
        cell = _PAREN_NOTE.sub(" ", cell)
    cell = _TAIL_NOTE.split(cell, maxsplit=1)[0]
    names: list[str] = []
    for segment in _PLUS.split(cell):
        found = _BACKTICKED.findall(segment)
        if not found:
            continue
        residual = _BACKTICKED.sub(" ", segment)
        words = {word for word in _RESIDUAL.split(residual.lower()) if word}
        if words - _CELL_WORDS:
            # Prose, not a list of test names.
            continue
        names.extend(found)
    return names


def test_cases(path: Path, status: dict[str, str]) -> list[TestCase]:
    """Every backticked test name in section 6.1, with the requirements it verifies."""
    spec = path.name.split("-")[0] + "-" + path.name.split("-")[1]
    text = path.read_text(encoding="utf-8")
    cases: list[TestCase] = []
    for heading, body in _sections(text):
        if not heading.startswith("### 6.1"):
            continue
        in_table = False
        manual_table = False
        for line in body.splitlines():
            if not line.startswith("|"):
                in_table = False
                continue
            cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
            if not in_table:
                # The header row. A "Manual check" table lists checks a person
                # performs, not code, so its names are never enforced.
                in_table = True
                manual_table = cells[0].lower().startswith("manual")
                continue
            if manual_table:
                continue
            if len(cells) < 2 or cells[0] in ("Test", "---") or set(cells[0]) <= {"-"}:
                continue
            names = cell_test_names(cells[0])
            if not names:
                continue
            refs: list[str] = []
            for cell in cells[1:]:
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
        for regex in (_RUST_FN, _PY_FN, _TEST_TITLE):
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


# A name counts as present when it is defined or registered as a test, never
# merely mentioned in prose: `fn name`, `def name`, `def test_name` in Python
# (the unittest/pytest collection prefix), or a quoted title inside
# `test(...)`/`it(...)`.
_RUST_FN = re.compile(r"\bfn\s+(?P<name>[a-z_][a-z0-9_]*)\s*[<(]")
_PY_FN = re.compile(r"\bdef\s+(?P<name>[a-z_][a-z0-9_]*)\s*\(")
_PY_TEST_FN = re.compile(r"\bdef\s+test_(?P<name>[a-z][a-z0-9_]*)\s*\(")
_TEST_TITLE = re.compile(r"(?:\btest|\bit|\bassert_eq!)\s*\(\s*[\"'`](?P<name>[a-z_][a-z0-9_]{3,})[\"'`]")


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
            if case.name in index:
                case.found_in = [index[case.name]]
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
