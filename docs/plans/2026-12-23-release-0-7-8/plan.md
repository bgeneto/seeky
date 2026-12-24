# Release 0.7.8

- **Status:** in progress
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-23
- **Updated:** 2026-12-23
- **Branch:** plan/2026-12-23-idle-gpu-memory-and-code-coverage
- **Records:** none; implements the existing [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md)
  R8/R31/R33/R34 and [ADR-0072](../../adr/0072-linux-packages-and-tag-releases.md),
  [ADR-0074](../../adr/0074-release-site-trigger.md) unchanged

## Current state

- **Next:** S1.2: merge the pull request once CI is green, wait for green CI at the
  merge commit on `main`, and push `v0.7.8`.
- **Work in progress:** none
- **Verify before continuing:** `cargo test --workspace`
- **Notes for the next agent:** none

## Context and goal

0.7.7 keeps several gigabytes of memory when idle and never shows 100 % for a folder
with source code. [The plan of the corrections](../2026-12-23-idle-gpu-memory-and-code-coverage/plan.md)
has the details.

**Goal:** publish 0.7.8 from `main` with Windows MSI/NSIS and Linux
AppImage/`.deb`/`.rpm` artifacts, a `SHA256SUMS.txt`, and a landing page that points
at the new release.

## Scope and non-scope

- **In scope:** the version bump; the 0.7.8 changelog section; current-release
  references in the README and user docs; the two golden fixture version fields; the
  tag and publication; verification of the artifacts and the site.
- **Not in scope:** new code, dependencies, models, assets, schema changes, signing,
  and the queued manual checks.

## Approach and rejected alternatives

The path of 0.7.7: bump, pull request, merge, green CI on `main`, push the tag. The
Release workflow builds and checks the installers, and its completion starts the site
workflow. The bump goes in the pull request of the corrections, as the maintainer
asked. Rejected: a tag before the merge, because the preflight requires a commit on
`main` with green CI.

## Waves

### Wave 1 — Publish 0.7.8

- [x] S1.1 Bump the version sources, date the changelog section, and update the README
  and user docs
- [ ] S1.2 Merge the pull request, push `v0.7.8` at a green commit of `main`, and
  follow the Release workflow to publication
- [ ] S1.3 Verify the five artifacts, `SHA256SUMS.txt`, and the live site, and record
  the evidence

**Acceptance:** the `v0.7.8` release contains `Seeky_0.7.8_x64-setup.exe`,
`Seeky_0.7.8_x64_en-US.msi`, `Seeky_0.7.8_amd64.AppImage`, `Seeky_0.7.8_amd64.deb`,
`Seeky-0.7.8-1.x86_64.rpm`, and `SHA256SUMS.txt`; every download link of the live site
answers and names 0.7.8.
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
  0.7.8 keeps schema v15, so the second build of 0.7.7 still opens its index and counts
  the files again.
- **The site workflow fails:** the release is valid; dispatch `site-release.yml` with
  `tag=v0.7.8`.

## Open questions

None.

## Decisions

None.

## Log

- 2026-12-23 — llm:claude-opus-5-6 — plan written; S1.1 done.
