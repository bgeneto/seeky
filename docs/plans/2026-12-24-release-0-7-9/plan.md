# Release 0.7.9

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-24
- **Updated:** 2026-12-25
- **Branch:** plan/2026-12-24-release-0-7-9
- **Records:** none; implements the existing [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md)
  R8/R31/R33/R34 and [ADR-0072](../../adr/0072-linux-packages-and-tag-releases.md),
  [ADR-0074](../../adr/0074-release-site-trigger.md) unchanged

## Current state

- **Next:** nothing. 0.7.9 is published and verified.
- **Work in progress:** none
- **Verify before continuing:** `gh release view v0.7.9`
- **Notes for the next agent:** none

## Context and goal

Since 0.7.8 `main` has the user exclusions (PR #227), the lanes that sleep when idle
(PR #228), the pages of Settings (PR #229), and the CPU in place of a full or slow
graphics card (PR #231).

**Goal:** publish 0.7.9 from `main` with Windows MSI/NSIS and Linux
AppImage/`.deb`/`.rpm` artifacts, a `SHA256SUMS.txt`, and a landing page that points
at the new release.

## Scope and non-scope

- **In scope:** the version bump; the 0.7.9 changelog section; current-release
  references in the README and user docs; the two golden fixture version fields; the
  tag and publication; verification of the artifacts and the site.
- **Not in scope:** new code, dependencies, models, assets, schema changes, signing,
  and the queued manual checks, which stay in the queue unless the maintainer's test of
  this build covers them.

## Approach and rejected alternatives

The path of 0.7.8: bump, pull request, merge, green CI on `main`, push the tag. The
Release workflow builds and checks the installers, and its completion starts the site
workflow. The bump has its own pull request on top of PR #231, so its checks run while
that one waits. Rejected: a tag before the merge, because the preflight requires a commit
on `main` with green CI.

## Waves

### Wave 1 — Publish 0.7.9

- [x] S1.1 Bump the version sources, date the changelog section, and update the README
  and user docs
- [x] S1.2 Merge the pull request, push `v0.7.9` at a green commit of `main`, and
  follow the Release workflow to publication
- [x] S1.3 Verify the five artifacts, `SHA256SUMS.txt`, and the live site, and record
  the evidence

**Acceptance:** the `v0.7.9` release contains `Seeky_0.7.9_x64-setup.exe`,
`Seeky_0.7.9_x64_en-US.msi`, `Seeky_0.7.9_amd64.AppImage`, `Seeky_0.7.9_amd64.deb`,
`Seeky-0.7.9-1.x86_64.rpm`, and `SHA256SUMS.txt`; every download link of the live site
answers and names 0.7.9.
**Tests:** the hardware-free suite of `AGENTS.md` §5; the Release workflow preflight
and post-upload verification.

## Affected files and modules

- `Cargo.toml`, `Cargo.lock`, `apps/desktop/package.json`,
  `apps/desktop/package-lock.json`
- `crates/seeky-engine/tests/golden/lexical.json`,
  `crates/seeky-engine/tests/golden/hybrid-cpu.json`
- `CHANGELOG.md`, `README.md`, `docs/user/`, this plan

No public contract changes in this plan.

## Risks and rollback

- **A bundle fails:** the draft stays unpublished; fix, and tag a new commit.
- **A defect after publication:** the tag and artifacts stay; the fix is a new version.
  0.7.9 keeps the schema of 0.7.8, so 0.7.8 still opens its index; 0.7.8 does not know
  the user exclusions and indexes those files again.
- **The site workflow fails:** the release is valid; dispatch `site-release.yml` with
  `tag=v0.7.9`.

## Open questions

None.

## Decisions

None.

## Log

- 2026-12-24 — llm:claude-opus-5-6 — plan written; S1.1 done (`cargo test --workspace`: 2,836 passed, 0 failed; 660 frontend tests).
- 2026-12-24 — llm:claude-opus-5-6 — S1.2 on hold: the maintainer prefers to test before the release.
- 2026-12-24 — llm:claude-opus-5-6 — the maintainer's test found that choosing WebGPU answered "CPU ready"; fixed on `main` (`a09cd5b3`) and merged here. The test goes on with a new build.
- 2026-12-24 — llm:claude-opus-5-6 — second finding of the test: an ignored subfolder left the list on one click; it now asks first, and this is merged here. Files copied into another folder were checked too: they reuse their embeddings, and a test now covers it.
- 2026-12-24 — llm:claude-opus-5-6 — the maintainer tested the build of `7be239a1` and approved the release. The full-card check of the maintainer queue stays open.
- 2026-12-25 — llm:claude-opus-5-6 — S1.2 and S1.3 done: PR #232 merged, CI green at
  `71a9b6f8`, tag `v0.7.9` pushed, Release run 51627821676 and site run 51630210258
  green. The digests that GitHub reports for the five installers match
  `SHA256SUMS.txt`; every download link of the live site answers, and it names 0.7.9
  only. Plan done.
