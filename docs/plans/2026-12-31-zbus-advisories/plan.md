# Update zbus and zvariant for two advisories

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-31
- **Updated:** 2026-12-31
- **Branch:** `main` (a small, single-owner plan; the maintainer asked for it in this session, 2026-12-31)
- **Records:** none

## Current state

- **Next:** nothing.
- **Work in progress:** none.
- **Verify before continuing:** `cargo deny check`
- **Notes for the next agent:** `cargo update -p zbus` also moves unrelated packages to an older `windows-sys` and `getrandom`. The lockfile holds only the four version changes; `cargo metadata --locked` accepts it.

## Context and goal

RUSTSEC-2026-0740 (`zbus`) and RUSTSEC-2026-0741 (`zvariant`), both of 2026-12-29, turn `cargo deny check` red on every branch. A message on
D-Bus can use up the memory of the program, cut it off from the bus, or cause a panic. Only the Linux build has these packages, through
`tauri-plugin-opener` and `tauri-plugin-single-instance`. The goal: `cargo deny check` passes with no new exception.

## Scope and non-scope

- In scope: `zbus` and `zbus_macros` 5.19.2, `zvariant` 5.15.2, `zvariant_utils` 4.2.1, and the exception for RUSTSEC-2026-0724, which 5.19.1 fixed.
- Not in scope: zbus 6, which the two plugins do not take, and the other exceptions of `deny.toml`.

## Approach and rejected alternatives

Compatible patch versions in `Cargo.lock`; no manifest changes. The license stays MIT (ADR-0022). No public contract changes.

| Rejected | Why |
|---|---|
| Two more exceptions in `deny.toml` | A compatible fix exists |
| The whole result of `cargo update -p zbus` | It also changes the Windows dependencies of eight unrelated packages |

## Waves

### Wave 1 — The update

- [x] S1.1 The four versions in `Cargo.lock`, the exception out of `deny.toml`, and the changelog

**Acceptance:** `cargo deny check` passes, the lockfile is accepted with `--locked`, and the checks of AGENTS.md §5 pass.
**Tests:** the existing suite; no code changes. The compile check for Linux is in CI.

## Affected files and modules

`Cargo.lock`, `deny.toml`, `CHANGELOG.md`.

## Risks and rollback

A fault in the new versions would show on Linux only, when a link or folder is opened or a second instance starts. Revert the commit to undo.

## Open questions

None.

## Decisions

None.

## Log

- 2026-12-31 — llm:claude-opus-5-6 — S1.1 done; `cargo deny check` passes again.
