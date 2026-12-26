# spec-tests

Checks that the tests a spec names actually exist. Read straight from
[`docs/specs/`](../../docs/specs/), stdlib Python 3.12, offline, read-only.
Internal tooling, never shipped.

```powershell
python tools/spec-tests/spec_tests.py           # human-readable report
python tools/spec-tests/spec_tests.py --check    # exit 1 on a gap or a stale entry
python tools/spec-tests/spec_tests.py --json
```

A name from a spec's §6.1 table is **enforced** when at least one requirement it
verifies is `Implemented` in that spec's §3. The requirements come only from the
column whose header says so (`Requirement IDs`, `Requirements`, `Verifies`): the
`R3` of a layer cell such as `gate (R3, §6.2)` is a budget. A table with no such
header is read in full. The name must then exist as code: a
Rust `fn name`, a Rust integration test target `tests/name.rs`, a Python
`def name`, or a quoted test title in `test(...)` / `it(...)`. A mention in
prose or a comment does not count.

§6.1 runs to the next `##` or `###` heading, so tables under `####`
subheadings count. In a row's first cell, a `†` marker, a parenthesised note
(and any backticked token inside it), and anything after a `;` or `: ` are
annotations; the rest is split at ` + `, and each part that holds only
backticked names and the kind words (`unit`, `integration`, `inspection`, …)
contributes its names. A part with other words is prose and names nothing. A
table whose header starts with `Manual` lists checks a person performs and is
never enforced.

`--check` fails on two things, both of them gaps a review should not have to
find:

- a missing test that [`known-missing.txt`](known-missing.txt) does not excuse;
- a listed test that now exists, so the file can only shrink.

`known-missing.txt` is the debt ledger for the C-S4 sweep in the
[2026-12-01 audit](../../docs/archive/plans/repo-audit-2026-12-01.md). Every line needs
a reason, and one may name the closest existing test when the likeliest fix is
to point the spec at a renamed test. Never add a line to make the check pass
without a reason; never relax the check.

CI runs `--check` and this tool's own tests (`Spec-named tests exist`).

```powershell
python -m unittest discover -s tools/spec-tests/tests
```
