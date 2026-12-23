# Release 0.7.7

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-23
- **Updated:** 2026-12-23
- **Branch:** plan/2026-12-23-release-0-7-7
- **Records:** none; implements the existing [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md)
  R8/R31/R33/R34 and [ADR-0072](../../adr/0072-linux-packages-and-tag-releases.md),
  [ADR-0074](../../adr/0074-release-site-trigger.md) unchanged

## Current state

- **Next:** none. All waves are complete; the plan is `done`.
- **Work in progress:** none
- **Verify before continuing:** `gh release view v0.7.7` shows the five installers
  and `SHA256SUMS.txt`; the live page <https://bgeneto.github.io/seeky/> shows
  `v0.7.7`.
- **Notes for the next agent:** `v0.7.7` points at `575cd2b2`; the site bot commit
  `663d7ea7` follows it on `main`. Do not move the tag or re-upload an
  artifact: a correction is a new version (SPEC-0015-R31).

## Context and goal

`main` contains Waves 1 and 2 of
[large-index responsiveness](../2026-12-22-large-index-responsiveness/plan.md),
merged as PR #222, which is the only user-visible change since 0.7.6.

**Goal:** publish 0.7.7 from `main` with Windows MSI/NSIS and Linux
AppImage/`.deb`/`.rpm` artifacts, a `SHA256SUMS.txt`, and a landing page that
points at the new release.

## Scope and non-scope

- **In scope:** the version bump; the 0.7.7 changelog section; current-release
  references in the README and user docs; the two golden fixture version fields;
  the tag and publication; verification of the artifacts and the site.
- **Not in scope:** new code, dependencies, models, assets, schema changes,
  signing, and the queued manual checks.

## Approach and rejected alternatives

The established tag path: bump, pull request, merge, green CI on `main`, push
`v0.7.7`. The Release workflow validates the tag, builds the Windows and Linux
matrix, and re-hashes every asset before it makes the release public. Its
completion starts the site workflow, which renders the real release payload.

Rejected: a direct commit on `main`, as in 0.7.6, because the maintainer asked for
a pull request; tagging before the merge, because the preflight requires a commit
on `main` with green CI.

## Waves

### Wave 1 — release tree

- [x] S1.1 Bump `Cargo.toml`, `Cargo.lock`, `apps/desktop/package.json`,
  `apps/desktop/package-lock.json`, and the two golden fixtures to 0.7.7; move the
  `Unreleased` entries into a dated `CHANGELOG.md` section; update the README and
  user-doc current-release references
- [x] S1.2 Run the hardware-free checks and commit the release tree

**Acceptance:** the workspace version, frontend version, and golden fixtures agree
on 0.7.7.
**Tests:** the hardware-free suite of `AGENTS.md` §5.

### Wave 2 — publish and verify

- [x] S1.3 Merge the release pull request, wait for green CI at that commit on
  `main`, push `v0.7.7`, and follow the Release workflow to publication
- [x] S1.4 Verify the five artifacts and `SHA256SUMS.txt`, confirm the live page
  and its download links, record the evidence here, and close the plan

**Acceptance:** the `v0.7.7` release contains `Seeky_0.7.7_x64-setup.exe`,
`Seeky_0.7.7_x64_en-US.msi`, `Seeky_0.7.7_amd64.AppImage`,
`Seeky_0.7.7_amd64.deb`, `Seeky-0.7.7-1.x86_64.rpm`, and `SHA256SUMS.txt`; every
download link of the live site answers and names 0.7.7.
**Tests:** the Release workflow preflight and post-upload verification; the
site-release test suite.

## Affected files and modules

- `Cargo.toml`, `Cargo.lock`, `apps/desktop/package.json`,
  `apps/desktop/package-lock.json`
- `crates/seeky-engine/tests/golden/lexical.json`,
  `crates/seeky-engine/tests/golden/hybrid-cpu.json`
- `CHANGELOG.md`, `README.md`, `docs/user/`
- this plan

No public contract changes in this plan.

## Risks and rollback

- **A bundle fails:** the draft stays unpublished; fix, and tag a new commit.
- **A defect after publication:** the tag and artifacts stay; the fix is a new
  version. 0.7.7 does not change the database schema, so 0.7.6 still opens an
  index that 0.7.7 used.
- **The site workflow fails:** the release is valid; dispatch `site-release.yml`
  with `tag=v0.7.7`.

## Open questions

None.

## Decisions

None.

## Release evidence

| Item | Value |
|---|---|
| Tag / commit | `v0.7.7` / `575cd2b267a228809c145b2a8c181d55aa50ebba` (merge of PR #223) |
| CI at the release commit | run [51323162244](https://github.com/bgeneto/seeky/actions/runs/51323162244), success |
| Release workflow | run [51327032666](https://github.com/bgeneto/seeky/actions/runs/51327032666), success |
| Published | [Seeky 0.7.7](https://github.com/bgeneto/seeky/releases/tag/v0.7.7), 2026-12-23T12:16:32Z, not a draft |
| Windows NSIS | `Seeky_0.7.7_x64-setup.exe`, 11,210,490 bytes |
| Windows MSI | `Seeky_0.7.7_x64_en-US.msi`, 15,650,816 bytes |
| Linux AppImage | `Seeky_0.7.7_amd64.AppImage`, 93,796,856 bytes |
| Linux deb | `Seeky_0.7.7_amd64.deb`, 16,240,456 bytes |
| Linux rpm | `Seeky-0.7.7-1.x86_64.rpm`, 16,244,888 bytes |
| Checksums | `SHA256SUMS.txt`, 456 bytes; all five installers downloaded again and matched |
| Site workflow | run [51330010320](https://github.com/bgeneto/seeky/actions/runs/51330010320), success |
| Site | commit `663d7ea7`; the live page names 0.7.7 only, and its seven release links answer |

Not checked: installing and starting the published packages on a clean machine.

## Log

- 2026-12-23 — llm:claude-opus-5-6 — plan written; S1.1 and S1.2 done: version
  sources, changelog, user docs, and golden fixtures at 0.7.7; the hardware-free
  suite is green.
- 2026-12-23 — llm:claude-opus-5-6 — S1.3 and S1.4 done: PR #223 merged, CI green
  at `575cd2b2`, tag pushed, five installers published and verified, live site at
  0.7.7. Plan done.
