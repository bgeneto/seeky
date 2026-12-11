# Release 0.7.6

- **Status:** done
- **Owner:** llm:deepseek-v4.1-flash-fast
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-11
- **Updated:** 2026-12-11
- **Branch:** `main`
- **Records:** none; implements the existing [SPEC-0015](../specs/SPEC-0015-release-packaging-and-signing.md)
  R8/R31/R33/R34 and [ADR-0072](../adr/0072-linux-packages-and-tag-releases.md),
  [ADR-0074](../adr/0074-release-site-trigger.md) unchanged

## Current state

- **Next:** none. All waves are complete; the plan is `done`.
- **Work in progress:** none.
- **Verify before continuing:** `gh release view v0.7.6` shows the five
  artifacts and `SHA256SUMS.txt`; the live page
  <https://bgeneto.github.io/seeky/> shows `v0.7.6`.
- **Notes for the next agent:** `v0.7.6` points at `5d35a130`; the site bot
  commit `d4185c35` follows it on `main`. Do not move the tag or re-upload an
  artifact — a correction is a new version (SPEC-0015-R31).

## Context and goal

0.7.5 was published on 2026-12-11. `main` now also contains the startup
critical-path work merged as PR #221: first paint no longer waits for the
engine, the high-DF set is a validated persisted memo, and an idle checkpoint
refreshes the clean-shutdown stamp. Those are the only user-visible changes
since 0.7.5 and were moved from `CHANGELOG.md` `Unreleased` into the 0.7.6
section.

**Goal:** publish 0.7.6 from `main` with Windows MSI/NSIS and Linux
AppImage/`.deb`/`.rpm` artifacts, a `SHA256SUMS.txt`, and a landing page that
points at the new release.

## Scope and non-scope

- **In scope:** the single-source version bump; the 0.7.6 changelog section;
  current-release references in the README and user docs; the two golden
  fixture version fields; the tag and publication; verification of the release
  and site workflows.
- **Not in scope:** new code, dependencies, models, assets, schema changes,
  signing, a release record under `releases/` (the tag workflow does not emit
  one), and the queued manual startup matrix.

## Approach and rejected alternatives

Follow the established tag release path: bump the version in the one source
(`Cargo.toml`) and the frontend manifest, refresh the lockfiles and golden
fixtures, move the `Unreleased` entries under `0.7.6`, commit to `main`, wait
for CI, then push `v0.7.6`. The Release workflow validates the tag and version
sources, builds the pinned Windows and Linux matrix, publishes the draft, and
re-downloads and re-hashes every asset before making it public. The completed
Release run triggers the site workflow on `main`, which renders the real
release payload into `site/index.html` and `site/sitemap.xml`.

Rejected alternatives:

- **Tag the merge commit without a version bump:** the preflight rejects it
  because `Cargo.toml` and `package.json` still say 0.7.5.
- **Publish manually with `gh release create`:** bypasses the matrix build and
  the post-upload hash verification, and would need a separate site dispatch
  (ADR-0074).
- **Edit the site by hand now:** artifact byte sizes are only known after the
  build; the renderer derives the version, URLs, sizes, and date from the
  published payload.

## Waves

### Wave 1 — release tree

- [x] S1.1 Bump `Cargo.toml`, `apps/desktop/package.json`,
  `apps/desktop/package-lock.json`, `Cargo.lock`, and the two golden fixtures
  to 0.7.6; move the startup entries into a dated `CHANGELOG.md` section; update
  the README and user-doc current-release references.
- [x] S1.2 Run the hardware-free checks that cover the bump (version sources,
  golden tests, formatting, frontend build/unit tests, spec and plan checks)
  and commit the release tree.

**Acceptance:** the tag version, workspace version, frontend version, and
golden fixtures agree on 0.7.6; the tree is clean.
**Tests:** `cargo test -p seeky-engine --test golden_lexical --test
golden_hybrid`; `cargo fmt --all --check`; `npm run build`; `npm run
test:unit`; `python tools/spec-tests/spec_tests.py --check`; `python
tools/plan-status/plan_status.py --check`.

### Wave 2 — publish and verify

- [x] S1.3 Push the release commit to `main`, wait for green CI at that commit,
  push `v0.7.6`, and monitor the Release workflow through publication.
- [x] S1.4 Verify the five artifacts and `SHA256SUMS.txt`, confirm the site
  workflow updated the landing page to 0.7.6, record the evidence here, and
  close the plan.

**Acceptance:** <https://github.com/bgeneto/seeky/releases/tag/v0.7.6> contains
`Seeky_0.7.6_x64-setup.exe`, `Seeky_0.7.6_x64_en-US.msi`,
`Seeky_0.7.6_amd64.AppImage`, `Seeky_0.7.6_amd64.deb`,
`Seeky-0.7.6-1.x86_64.rpm`, and `SHA256SUMS.txt`; the live site shows 0.7.6.
**Tests:** the Release workflow preflight and post-upload verification; the
site-release test suite and the site workflow run.

## Affected files and modules

- `Cargo.toml`, `Cargo.lock`
- `apps/desktop/package.json`, `apps/desktop/package-lock.json`
- `crates/seeky-engine/tests/golden/lexical.json`,
  `crates/seeky-engine/tests/golden/hybrid-cpu.json`
- `CHANGELOG.md`, `README.md`, `docs/user/README.md`,
  `docs/user/pt/README.md`, `docs/user/getting-started.md`,
  `docs/user/pt/getting-started.md`,
  `docs/user/build-and-install-windows.md`
- this plan

No public command, engine API, schema, or persisted-format change. The release
matrix and signing policy are unchanged.

## Risks and rollback

- **A version source disagrees:** the Release preflight fails before building.
  Fix the source and cut a new commit; do not move a tag that already has a
  public release.
- **CI is red at the bump commit:** the preflight rejects the tag. Fix the
  failure, commit, wait for green CI, and tag the new commit.
- **A bundle or D1 fails:** the Release workflow fails before publication and
  the draft stays unpublished; fix and use a new version if a public release
  was already created.
- **The site workflow fails:** the release is still valid; dispatch
  `site-release.yml` with `tag=v0.7.6` and let it commit the rendered page.

## Open questions

None. The maintainer directed the release in this session.

## Decisions

### D1 — Release from `main` without a PR (2026-12-11)

- By: maintainer directive via session
- Options: direct release commit on `main`; a release PR with review.
- Chosen: direct `main`, because the change only bumps version sources, docs,
  and golden fixtures, `main` has no branch protection, and the tag workflow
  independently requires green CI and a clean version match before publishing.
- Revert: revert the bump commit and delete the local tag before any public
  release; after publication, a fix is a new version.

## Release evidence

| Item | Value |
|---|---|
| Tag / commit | `v0.7.6` / `5d35a130e44f39ba59800ca829ceb8647f963859` |
| CI at the release commit | run [48867026706](https://github.com/bgeneto/seeky/actions/runs/48867026706), success |
| Release workflow | run [48869626517](https://github.com/bgeneto/seeky/actions/runs/48869626517), success |
| Published | [Seeky 0.7.6](https://github.com/bgeneto/seeky/releases/tag/v0.7.6), 2026-12-11T20:45:34Z, not a draft |
| Windows NSIS | `Seeky_0.7.6_x64-setup.exe`, 11,175,218 bytes |
| Windows MSI | `Seeky_0.7.6_x64_en-US.msi`, 15,609,856 bytes |
| Linux AppImage | `Seeky_0.7.6_amd64.AppImage`, 93,755,896 bytes |
| Linux deb | `Seeky_0.7.6_amd64.deb`, 16,200,228 bytes |
| Linux rpm | `Seeky-0.7.6-1.x86_64.rpm`, 16,201,540 bytes |
| Checksums | `SHA256SUMS.txt`, 456 bytes; five lines, re-hashed by the Release job after upload |
| Site workflow | run [48872173855](https://github.com/bgeneto/seeky/actions/runs/48872173855), success |
| Site commit | `d4185c35 docs(site): release v0.7.6`; live page shows `v0.7.6` |

## Log

- 2026-12-11 — llm:deepseek-v4.1-flash-fast — plan written; S1.1 in progress.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S1.1/S1.2: version sources,
  changelog, user docs, and golden fixtures bumped to 0.7.6; local
  `cargo test --workspace`, both clippy runs, `cargo deny check`, the frontend
  build and 618 unit tests, and the spec/plan checks are green. Next: push
  `main`, wait for CI, tag `v0.7.6`.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S1.3/S1.4: `5d35a130` passed CI
  (run 48867026706) and was tagged `v0.7.6`; the Release workflow published the
  five installers and `SHA256SUMS.txt`; the site workflow committed `d4185c35`
  and the live page shows v0.7.6. Plan done.
