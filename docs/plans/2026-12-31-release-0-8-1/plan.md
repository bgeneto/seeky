# Release 0.8.1

- **Status:** in progress
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-31
- **Updated:** 2026-12-31
- **Branch:** `main` (a small, single-owner plan; the maintainer asked for the version and the tag in this session, 2026-12-31)
- **Records:** none; implements [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md) and
  [ADR-0120](../../adr/0120-a-release-is-checked-by-its-workflow.md) unchanged

## Current state

- **Next:** S1.2: push `v0.8.1` at the commit of S1.1, when CI and the smoke gate are green there, and follow the Release workflow to the end
- **Work in progress:** none
- **Verify before continuing:** `gh run list --branch main --limit 4`
- **Notes for the next agent:** the site changes by itself after the release (`site-release.yml`); do not edit `site/index.html` by hand

## Context and goal

Since 0.8.0 `main` has two changes that a user notices: text copied from the preview is only the text of the file, and the D-Bus library of the
Linux build is updated for two advisories (`2026-12-31-zbus-advisories`).

**Goal:** publish 0.8.1 from `main` with the five installers for Windows and Linux, `SHA256SUMS.txt`, `release.json`, and a landing page that
points at it.

## Scope and non-scope

- **In scope:** the version, the dated changelog section, the current release in the README and the user docs, the two golden files, the tag,
  and the check of the files and the site.
- **Not in scope:** new code, signing, and the manual checks of the maintainer queue.

## Approach and rejected alternatives

As for 0.8.0: bump, green CI and smoke gate on `main`, tag. Rejected: a trial run of the Release workflow, because the workflow did not change
since 0.8.0, and nothing is public until every check of it passes.

## Waves

### Wave 1 — Publish 0.8.1

- [x] S1.1 Bump the version, date the changelog section, update the README and the user docs
- [ ] S1.2 Push `v0.8.1` at a green commit of `main`, and follow the workflow to the end
- [ ] S1.3 Check the five installers, `SHA256SUMS.txt`, `release.json`, and the live site

**Acceptance:** the release `v0.8.1` has the five installers, `SHA256SUMS.txt`, and `release.json`; the digests that GitHub gives match; every
download link of the live site answers and names 0.8.1.
**Tests:** the checks of `AGENTS.md` §5, and those of the Release workflow.

## Affected files and modules

`Cargo.toml`, `Cargo.lock`, `apps/desktop/package.json`, `apps/desktop/package-lock.json`,
`crates/seeky-engine/tests/golden/{lexical,hybrid-cpu}.json`, `CHANGELOG.md`, `README.md`, `docs/user/`, this plan. No public contract changes.

## Risks and rollback

- **The workflow stops:** nothing is public; repair, and tag a new commit.
- **A defect after publication:** the fix is a new version (SPEC-0015-R31). 0.8.0 opens the same data, because the schema did not change.

## Open questions

None.

## Decisions

None.

## Log

- 2026-12-31 — llm:claude-opus-5-6 — plan written on the word of the maintainer; S1.1 done.
