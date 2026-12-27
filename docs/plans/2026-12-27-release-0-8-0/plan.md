# Release 0.8.0

- **Status:** in progress
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-27
- **Updated:** 2026-12-27
- **Branch:** plan/2026-12-27-release-0-8-0
- **Records:** none; implements [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md),
  [ADR-0120](../../adr/0120-a-release-is-checked-by-its-workflow.md), and
  [ADR-0121](../../adr/0121-the-appimage-carries-system-libraries.md) unchanged

## Current state

- **Next:** S1.2, the test of the maintainer; the tag waits for it.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-engine --test golden`
- **Notes for the next agent:** the maintainer tests a build of `b48087af`. Tag what was tested; code that
  reaches `main` later needs their word or waits for the next version

## Context and goal

Since 0.7.9 `main` has the new search (`2026-12-25-search-ranking`), the rebuild of a damaged index
(`2026-12-26-rebuild-damaged-index`), the CPU or GPU badge (`2026-12-27-cpu-or-gpu-badge`), one
release tool (`2026-12-26-one-release-tool`), and builds without link-time optimization.

**Goal:** publish 0.8.0 from `main` with the five installers for Windows and Linux, `SHA256SUMS.txt`,
`release.json`, and a landing page that points at it.

## Scope and non-scope

- **In scope:** the version, the dated changelog section, the current release in the README and the
  user docs, the two golden files, the tag, and the check of the files and the site.
- **Not in scope:** new code, signing, and the queued manual checks that the test of the maintainer
  does not cover. Plans that are not implemented when the tag is set wait for the next version.

## Approach and rejected alternatives

As for 0.7.9: bump, pull request, green CI and smoke gate on `main`, tag. The Release workflow is
tried on the branch first, because this is its first release with the checks of ADR-0120. Rejected: a
tag first and repairs later, because a published version is never replaced (SPEC-0015-R31).

## Waves

### Wave 1 — Publish 0.8.0

- [x] S1.1 Bump the version, date the changelog section, update the README and the user docs; try the
  Release workflow on the branch without publishing
- [ ] S1.2 The maintainer tries a build of this version
- [ ] S1.3 Merge, push `v0.8.0` at a green commit of `main`, and follow the workflow to the end
- [ ] S1.4 Check the five installers, `SHA256SUMS.txt`, `release.json`, and the live site

**Acceptance:** the release `v0.8.0` has the five installers, `SHA256SUMS.txt`, and `release.json`;
the digests that GitHub gives match; every download link of the live site answers and names 0.8.0.
**Tests:** the checks of `AGENTS.md` §5, and those of the Release workflow.

## Affected files and modules

`Cargo.toml`, `Cargo.lock`, `apps/desktop/package.json`, `apps/desktop/package-lock.json`,
`crates/seeky-engine/tests/golden/{lexical,hybrid-cpu}.json`, `CHANGELOG.md`, `README.md`,
`docs/user/`, this plan. No public contract changes in this plan.

## Risks and rollback

- **No way back to 0.7.9 with the same data:** schema 16 cannot be opened by an older Seeky
  (ADR-0117). The files are read again once after the update.
- **The workflow stops:** nothing is public; repair, and tag a new commit.
- **A defect after publication:** the fix is a new version.

## Open questions

None.

## Decisions

None.

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written on the word of the maintainer.
- 2026-12-27 — llm:claude-opus-5-6 — S1.1 done. The Release workflow, tried on this branch without publishing
  (run 52118875428, before the last merge of `main`), built the five installers twice and found them equal. A
  test of the release tool refused every release commit, because Unreleased is empty then; repaired. The
  rebuild of a damaged index was tried with the release build of the engine on a damaged copy of a
  synthetic index: found in 4 ms, rebuilt in 24 ms, its folder kept.
