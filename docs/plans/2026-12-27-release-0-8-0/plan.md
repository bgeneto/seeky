# Release 0.8.0

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-27
- **Updated:** 2026-12-28
- **Branch:** plan/2026-12-27-release-0-8-0
- **Records:** none; implements [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md),
  [ADR-0120](../../adr/0120-a-release-is-checked-by-its-workflow.md), and
  [ADR-0121](../../adr/0121-the-appimage-carries-system-libraries.md) unchanged

## Current state

- **Next:** nothing. 0.8.0 is public
- **Work in progress:** none
- **Verify before continuing:** `gh release view v0.8.0`
- **Notes for the next agent:** the manual checks of the maintainer queue were not done before the release

## Context and goal

Since 0.7.9 `main` has the new search (`2026-12-25-search-ranking`), the rebuild of a damaged index
(`2026-12-26-rebuild-damaged-index`), the CPU or GPU badge (`2026-12-27-cpu-or-gpu-badge`), one
release tool (`2026-12-26-one-release-tool`), and builds without link-time optimization. Since D1 it also has the two
speeds of indexing (`2026-12-27-economical-and-full-speed-modes`), the time limit for a scanned page
(`2026-12-27-ocr-page-time-limit`), and the new OCR model with the update that installs it
(`2026-12-27-sumoocr-default`), whose files are public on `assets-stable-2026.12.28.1`.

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
- [x] S1.5 (before S1.2) Everything that `main` got since then goes into 0.8.0 (D1): the changelog, and this plan
- [x] S1.6 (before S1.2) The Release workflow is tried again on this branch without publishing, and a real index of 0.7.9 is
  updated to this version in the app, apart from the installed one: the schema, what is read again, and the new OCR pack
- [x] S1.2 The maintainer decides when the tag is set (D2; before: tries a build of this version)
- [x] S1.3 Merge, push `v0.8.0` at a green commit of `main`, and follow the workflow to the end
- [x] S1.4 Check the five installers, `SHA256SUMS.txt`, `release.json`, and the live site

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

### D1 — 0.8.0 has everything (2026-12-28)

- By: maintainer (bgeneto)
- The question was whether the two speeds of indexing and the new OCR model wait for the next version, because the build
  under test was older. The maintainer: this version has to have everything new that was made. So the changelog of
  Unreleased moves to 0.8.0, and the test of the maintainer starts again with a new build.

### D2 — The tag is set without waiting for a test (2026-12-28)

- By: maintainer (bgeneto)
- The maintainer: everything goes into 0.8.0 except the value `usual_cosine_range`, and the tag is to be made so that the CI makes the
  installers. Whether they tried a build before is not known, so S1.2 is now this decision.

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written on the word of the maintainer.
- 2026-12-27 — llm:claude-opus-5-6 — S1.1 done. The Release workflow, tried on this branch without publishing
  (run 52118875428, before the last merge of `main`), built the five installers twice and found them equal. A
  test of the release tool refused every release commit, because Unreleased is empty then; repaired. The
  rebuild of a damaged index was tried with the release build of the engine on a damaged copy of a
  synthetic index: found in 4 ms, rebuilt in 24 ms, its folder kept.
- 2026-12-28 — llm:claude-opus-5-6 — S1.5 done on the word of the maintainer (D1). No branch has work that `main` does not have.
- 2026-12-28 — llm:claude-opus-5-6 — S1.6 done. The Release workflow, tried on this branch without publishing (run
  52289210430, `3a5d89ff`), passed. The update from 0.7.9 was tried in the real app with its own data: 0.7.9 indexed 201
  public and synthetic files (22 of them read by OCR), and this version opened the same index. The schema went from 15 to
  16. The new OCR pack came by itself, and the rows of the pages read before stayed as they were. The text changed in the
  14 RTF files only, which this version reads again on purpose. The data files (`json`, `jsonl`) lost their vectors as
  ADR-0116 says, and every other passage has one. All 30 test words found their file before and after, and 33 of 33 after
  three new scans, which the new model read. The log has no warning and no error. Not tried: a large index, and Linux.
- 2026-12-28 — llm:claude-opus-5-6 — `main` got the search in the history (`2026-12-28-history-search`), so S1.2 needs a new build. The
  value `usual_cosine_range` of the text model is left out ([report](../../benchmarks/results/2026-12-28-usual-meaning-range/report.md)).
- 2026-12-28 — llm:claude-opus-5-6 — S1.2 to S1.4 done. No branch, worktree, stash, or closed pull request had work that `main` did not have, apart
  from the plan `2026-12-28-usual-meaning-range`. A build of `e03f4b00` was tried in the real app with its own data: 179 synthetic files
  indexed, a search, and the search in the history. The tag `v0.8.0` is at `e03f4b00`, with CI and the smoke gate green there. Run 52339001233: the first
  Linux build hung for 20 minutes while it installed system packages, so the run was cancelled and only that job was repeated. The two builds
  of each system are equal. All seven files were downloaded without a login: every digest is right, `release.json` names the commit, and
  each download link of the live site answers and names 0.8.0. Not tried: the published installers on a clean machine, and Linux.
