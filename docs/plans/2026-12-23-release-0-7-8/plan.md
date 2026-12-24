# Release 0.7.8

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-23
- **Updated:** 2026-12-23
- **Branch:** plan/2026-12-23-idle-gpu-memory-and-code-coverage
- **Records:** none; implements the existing [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md)
  R8/R31/R33/R34 and [ADR-0072](../../adr/0072-linux-packages-and-tag-releases.md),
  [ADR-0074](../../adr/0074-release-site-trigger.md) unchanged

## Current state

- **Next:** none. All steps are complete; the plan is `done`.
- **Work in progress:** none
- **Verify before continuing:** `gh release view v0.7.8` shows the five installers and
  `SHA256SUMS.txt`; the live page <https://bgeneto.github.io/seeky/> shows `v0.7.8`.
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
- [x] S1.2 Merge the pull request, push `v0.7.8` at a green commit of `main`, and
  follow the Release workflow to publication
- [x] S1.3 Verify the five artifacts, `SHA256SUMS.txt`, and the live site, and record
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

## Release evidence

| Item | Value |
|---|---|
| Tag / commit | `v0.7.8` / `9fc7ac67dc9a15c78fab41137f612d7a7d0116b6` (merge of PR #226) |
| CI at the release commit | run [51476786829](https://github.com/bgeneto/seeky/actions/runs/51476786829), success |
| Release workflow | run [51479215762](https://github.com/bgeneto/seeky/actions/runs/51479215762), success |
| Published | [Seeky 0.7.8](https://github.com/bgeneto/seeky/releases/tag/v0.7.8), 2026-12-24T01:20:59Z, not a draft |
| Windows NSIS | `Seeky_0.7.8_x64-setup.exe`, 11,268,625 bytes |
| Windows MSI | `Seeky_0.7.8_x64_en-US.msi`, 15,740,928 bytes |
| Linux AppImage | `Seeky_0.7.8_amd64.AppImage`, 93,862,392 bytes |
| Linux deb | `Seeky_0.7.8_amd64.deb`, 16,323,812 bytes |
| Linux rpm | `Seeky-0.7.8-1.x86_64.rpm`, 16,329,823 bytes |
| Checksums | all five installers downloaded again and matched with `SHA256SUMS.txt` |
| Content | the program in each of the five has the log event `provider.sessions_released` of ADR-0100 |
| Site workflow | run [51481559625](https://github.com/bgeneto/seeky/actions/runs/51481559625), success |
| Site | commit `e071851b`; the live page names 0.7.8 only, and its seven release links answer |

Not checked: installing 0.7.8, on a clean machine or over 0.7.7.

## Log

- 2026-12-23 — llm:claude-opus-5-6 — plan written; S1.1 done.
- 2026-12-23 — llm:claude-opus-5-6 — S1.2 and S1.3 done: PR #226 merged, CI green at
  `9fc7ac67`, tag pushed, five installers published and verified, live site at 0.7.8.
  Plan done.
