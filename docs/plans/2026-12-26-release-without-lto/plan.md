# Release builds without link-time optimization

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-26
- **Updated:** 2026-12-27
- **Branch:** main
- **Records:** ADR-0108 (new, amends ADR-0032 decision 1); SPEC-0001 R8 (v0.10)

## Current state

- **Next:** nothing
- **Work in progress:** none
- **Verify before continuing:** `git grep -n "^lto" Cargo.toml` shows `lto = "off"`
- **Notes for the next agent:** reports before 2026-12-26 are of builds with LTO; rebuild both sides to compare

## Context and goal

Link-time optimization makes release builds slow and memory-hungry. The
maintainer wants it off in every build. Done when no profile uses it and its
effect on the budgets is known.

## Scope and non-scope

- In scope: the `release` profile, and `profiling`, which inherits it.
- Not in scope: the other values of the profile.

## Approach and rejected alternatives

Set `lto = "off"`. The alternatives are in
[ADR-0108](../../adr/0108-release-builds-without-lto.md).

## Waves

### Wave 1 — Turn it off

- [x] S1.1 Set `lto = "off"`; ADR-0108, SPEC-0001 R8, and the build guide say so
- [x] S1.2 Measure installer size and query and index latency with and without LTO; report against the budgets

**Acceptance:** Cargo builds the release profile without LTO; the report of
S1.2 is committed, with any missed budget named.
**Tests:** inspection of the profile, as SPEC-0001-R8 says; S1.2 uses
`seeky-bench`.

## Affected files and modules

`Cargo.toml`, ADR-0108, SPEC-0001, `docs/user/build-and-install-windows.md`.
No public contract changes: an existing install, its database, and its
settings stay as they are.

## Risks and rollback

The installer can grow and searches can become slower; S1.2 shows it. To undo,
set `lto = true` with a superseding ADR.

## Open questions

None.

## Decisions

None.

## Log

- 2026-12-26 — llm:claude-opus-5-6 — plan written and S1.1 done; next S1.2.
- 2026-12-27 — llm:claude-opus-5-6 — S1.2 done: no budget is missed; the installer is 2 % smaller, S2 p95 15.4 ms
  against 14.6 ms ([report](../../benchmarks/results/2026-12-27-release-without-lto/report.md)). Plan done.
