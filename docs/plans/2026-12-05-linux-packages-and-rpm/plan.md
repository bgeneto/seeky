# Tag-triggered Windows and Linux releases

- **Status:** done
- **Owner:** deepseek-v4.1-flash-fast
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-05
- **Updated:** 2026-12-06
- **Branch:** `main`
- **Records:** ADR-0072 (new; site trigger and manual release path amended by
  ADR-0074); SPEC-0015 v0.8 (R1, R6, R10, R16, R33, R34, §4.1, §4.2, §4.3,
  §4.4, §4.8, §5.1, §5.5, §5.9, §6.1, §6.3, §6.4, Q2-Q4, changelog); no
  engine or frontend behavior changes

## Current state

- **Next:** none. All waves are complete; the plan is `done`.
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py
  2026-12-05-linux-packages-and-rpm`, `python tools/spec-tests/spec_tests.py
  --check`, and the two tools suites.
- **Notes for the next agent:** v0.7.1 is published Windows-only and must not
  be rewritten (R31). v0.7.2 is the first tag-triggered release, published from
  `bf9c6b9` (run 47580966318); its assets and digests are verified, and the
  site run 47582517226, Pages deployment 8317525737, and bot commit `ee0d804`
  put v0.7.2 with Linux/RPM on the live page. The Tauri bundler names the RPM
  `Seeky-<version>-1.x86_64.rpm`. A `GITHUB_TOKEN` release does not re-trigger
  `release: published`, so the completed Release run starts the site workflow
  with `workflow_run` on `main`; a manual `gh release create` is not
  auto-rendered and needs the site workflow dispatch (ADR-0074). The
  cancelled-run cleanup is separate housekeeping and is not part of this plan
  (D4).

## Context and goal

v0.7.1 ships Windows MSI and NSIS only. Linux AppImage and `.deb` are built by
the matrix but stay in the CI artifact. The maintainer wants Linux packages
(including RPM) published alongside Windows, wants a `v<version>` tag push to
build and publish them, wants macOS out of the public release, and wants the
site to show the Linux downloads.

**Goal:** v0.7.2 publishes Windows x64 (MSI, NSIS) and Linux x86_64 (AppImage,
`.deb`, `.rpm`) from a tag push, with D1 and digest verification and no macOS.
The completed Release run triggers the site workflow, which updates the site
and deploys Pages; the page shows Linux buttons.

## Scope and non-scope

- **In scope:** ADR-0072 and ADR-0074; SPEC-0015 v0.7 and v0.8; Linux RPM in
  `tauri.linux.conf.json`, the release workflow, `tools/seeky-release`, and
  `tools/site-release` (plus tests); tag-triggered build/publish; reusable
  site and Pages workflows; v0.7.2 version bump; Linux install docs and site
  copy; CHANGELOG; the v0.7.2 build/publish/site run.
- **Not in scope:**
  - macOS builds, DMGs, signing, or publication.
  - A Linux repository, GPG signing, or package hosting; GitHub release assets
    are the download location.
  - Clean-machine RPM validation on Fedora/RHEL; the minimum stays declared,
    unverified.
  - Rewriting v0.7.1 (R31).
  - Engine, indexing, search, or UI behavior changes.
  - The conservative workflow-run cleanup promised after v0.7.1; it lands
    after the release as separate housekeeping (D4).

## Approach and rejected alternatives

**Chosen:** the release matrix is Windows x86_64 (MSI, NSIS) and Linux x86_64
(AppImage, `.deb`, `.rpm`). The existing `release.yml` workflow gains a
`v*` tag trigger and a publish job:

1. Validate the tag (`v<major>.<minor>.<patch>`), the version sources, and a
   successful CI run for the tagged commit; refuse an existing public release.
2. Build Windows and Linux in parallel on pinned runners; stage PDFium and
   notices; measure every artifact against D1.
3. Download the artifacts, reject a name/size/sha mismatch against each
   build's `measure.json`, create a draft release, upload the five installers
   and a sorted `SHA256SUMS.txt`, re-download and re-hash every asset, then
   publish.
4. The completed Release run triggers the site workflow on the default branch
   (`workflow_run`). It renders the release, commits the page, and deploys
   Pages. The tag run's `GITHUB_TOKEN` cannot trigger `release: published` or
   Pages, and the `github-pages` environment only allows `main`; the
   `workflow_run` context satisfies both. A manual `gh release create` uses the
   site workflow dispatch (ADR-0074).

The RPM is built by Tauri (`--bundles appimage,deb,rpm`) with
`Requires: webkit2gtk4.1, gtk3`. It is unsigned and shares D1 and the Ubuntu
24.04/glibc 2.39 minimum. macOS is removed from the public matrix; local
macOS builds remain possible but are not release artifacts.

Rejected alternatives:

- **Keep manual publication.** The maintainer explicitly wants a tag push to
  publish; the manual step is the failure mode being removed.
- **Publish a draft and have the maintainer publish it.** Not public from the
  tag push, and the site would wait for a person.
- **Trigger the site via `release: published`.** GitHub suppresses events
  caused by `GITHUB_TOKEN`, so the site would not run; use `workflow_run`
  instead.
- **Build RPM with `fpm`/`nfpm`.** A second packaging tool and dependency;
  Tauri supports RPM natively.
- **Keep macOS.** The maintainer explicitly excluded it.

## Waves

### Wave 1 — contract and tooling

- [x] S1.1 ADR-0072 and the SPEC-0015 v0.7 amendment.
- [x] S1.2 Update the release workflow (tag trigger, Windows + Linux matrix,
  RPM, publish job, D1/digest verification, no macOS), `tauri.linux.conf.json`,
  `tools/seeky-release`, and `tools/site-release` (RPM button and tests).
- [x] S1.3 Trigger `site-release.yml` on Release completion and deploy Pages
  itself; make `pages.yml` callable.

**Acceptance:** the workflow and tooling agree on five installers and the RPM
name; the release and site test suites are green.
**Tests:** `rpm_declares_webkit_and_gtk_dependencies`,
`release_artifacts_match_the_matrix`, `bundle_targets_are_explicit_per_platform`,
`windows_and_linux_release_adds_linux_buttons` (covers the RPM button),
`linux_release_without_rpm_keeps_two_buttons`, and the inspection
`tag_push_publishes_verified_artifacts` (SPEC-0015-R33).

### Wave 2 — version, docs, site copy

- [x] S2.1 Bump the workspace/frontend/golden version to 0.7.2; update the
  user docs, README, site FAQ/compute/platform copy, and CHANGELOG for Linux
  and RPM.
- [x] S2.2 Run the hardware-free suite, the tools suites, and the site
  renderer against the v0.7.1 payload (must remain valid for the two-format
  release).

**Acceptance:** every version source agrees on 0.7.2; docs and site no longer
say Linux is unavailable; the site names Windows 10/11 x64 and Linux x86_64.
**Tests:** `cargo test --workspace`, `npm run build`, `npm run test:unit`,
`python -m unittest discover -s tools/seeky-release/tests`,
`python -m unittest discover -s tools/site-release/tests`,
`python tools/spec-tests/spec_tests.py --check`.

### Wave 3 — tag, publish, verify

- [x] S3.1 Commit v0.7.2, tag `v0.7.2`, and push the tag; the tag workflow
  must build Windows + Linux, publish the five installers and checksums, and
  trigger the site/Pages workflows on completion.
- [x] S3.2 Verify the public release assets and digests, the bot site commit,
  the Pages deployment, and the live Linux/RPM buttons; close the
  maintainer-queue observation row.

**Acceptance:** the tag run is green end to end; the release lists five
installers plus `SHA256SUMS.txt`; the live page shows v0.7.2 with AppImage,
`.deb`, and `.rpm`; ADR-0074 and SPEC-0015 v0.8 match the implemented trigger.

## Affected files and modules

- `docs/adr/0072-linux-packages-and-tag-releases.md`,
  `docs/adr/0074-release-site-trigger.md`, `docs/adr/README.md`,
  `docs/adr/0063-linux-minimum-ubuntu-24-04.md` (renamed workflow link).
- `docs/specs/SPEC-0015-release-packaging-and-signing.md`,
  `docs/specs/README.md`.
- `.github/workflows/release.yml`, `.github/workflows/site-release.yml`,
  `.github/workflows/pages.yml`, `apps/desktop/src-tauri/tauri.linux.conf.json`.
- `tools/seeky-release/seeky_release.py`, `tests/support.py`,
  `tests/test_matrix.py`, `tests/test_record.py`.
- `tools/site-release/site_release.py`, `tools/site-release/README.md`,
  `tests/test_site_release.py`.
- `docs/plans/2026-12-05-release-triggered-site-update/plan.md` (supersession
  note).
- `Cargo.toml`, `Cargo.lock`, `apps/desktop/package.json`,
  `apps/desktop/package-lock.json`, the two golden fixtures.
- `README.md`, `CHANGELOG.md`, `docs/user/README.md`, `docs/user/pt/README.md`,
  `docs/user/getting-started.md`, `docs/user/pt/getting-started.md`,
  `docs/user/build-and-install-windows.md`, `site/index.html`, `site/README.md`.
- `docs/plans/maintainer-queue.md`.

No Tauri command, engine API, schema, persisted format, or model contract
changes. The release artifact matrix changes only through SPEC-0015 v0.7 and
ADR-0072; the site trigger and manual release path are clarified in v0.8 and
ADR-0074.

## Risks and rollback

- **RPM dependency names vary across distributions.** The declared `Requires`
  are `webkit2gtk4.1` and `gtk3`; a wrong name shows as an unresolved
  dependency on install, not a build failure. Correct it in a new patch
  release.
- **Automated publication.** A workflow bug can publish bad artifacts. The tag
  and version checks, green-CI gate, draft phase, post-upload re-download and
  re-hash, and D1 checks fail closed; a failed job leaves no public release.
- **The site deploy is skipped or stale.** The completed Release run triggers
  the site workflow with `workflow_run` on `main`, and the site workflow calls
  Pages; it commits only after a successful render and deploys only when files
  changed. A manual `gh release create` needs the site workflow dispatch
  (ADR-0074).
- **v0.7.1 links break.** They are untouched; v0.7.2 adds new assets and the
  site moves forward.
- **Rollback:** revert the workflow/config/tool commits and delete a bad
  unpublished draft release. A published release can be edited only by the
  maintainer.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | **Linux reconcile lock flake.** `reconcile_enqueues_only_differences` failed once on `ubuntu-24.04` with `Io(WouldBlock)` from the instance lock; Windows and earlier CI runs pass, and the release changes touch no engine code. | reproduce under a Linux stress loop and fix the shutdown/lock race; quarantine the test with a reason | reproduce and fix before 1.0; the release may proceed on a green rerun | no release work; a follow-up plan |

RPM is declared unsigned and clean-machine-unverified, matching the release
policy.

## Decisions

### D5 — site trigger contract after v0.7.2 (2026-12-06)

- By: maintainer (bgeneto) via session directive, 2026-12-06
- Options: add a `release: published` trigger; change the Pages environment;
  amend ADR-0072 decision 4 and SPEC-0015 to the implemented `workflow_run`
  path with a manual dispatch.
- Chosen: amend the contract, because the tag ref cannot deploy Pages, a
  `GITHUB_TOKEN` release does not emit `release: published`, and the v0.7.2 run
  proved the `workflow_run` path; a manual release uses the site workflow
  dispatch (ADR-0074).
- Revert: supersede ADR-0074 and restore the old wording plus a new trigger
  design.

### D4 — cancelled-run cleanup is not a plan step (2026-12-06)

- By: maintainer (bgeneto) via session directive, 2026-12-06
- Options: keep S3.3 in this plan; drop it and leave the cleanup as separate
  housekeeping.
- Chosen: drop it, because the plan already assigns the cleanup to separate
  housekeeping, deleting workflow runs is irreversible, and the release does
  not depend on it.
- Revert: add a new step or a separate housekeeping plan.

### D1 — new version instead of editing v0.7.1 (2026-12-05)

- By: deepseek-v4.1-flash-fast
- Options: attach Linux to v0.7.1; cut v0.7.2; build RPM outside Tauri.
- Chosen: cut v0.7.2, because the RPM and tag workflow are not on the v0.7.1
  tag, and R31 keeps published artifacts immutable.
- Revert: none needed.

### D3 — workflow_run for the Pages environment (2026-12-05)

- By: deepseek-v4.1-flash-fast
- Options: allow tag refs in the `github-pages` environment; deploy from a
  `workflow_run` on `main`; use a PAT.
- Chosen: `workflow_run` on `main`, because the environment's only allowed
  deployment ref is `main` and a tag-triggered Pages job would be rejected.
  The site workflow runs in the default-branch context and still fetches the
  release by tag.
- Revert: remove the `workflow_run` trigger and add a tag policy to the
  environment.

### D2 — workflow_run, not release-event chaining (2026-12-05)

- By: deepseek-v4.1-flash-fast
- Options: release event chain; PAT; direct `workflow_call`; `workflow_run`.
- Chosen: `workflow_run` of the Release workflow, because `GITHUB_TOKEN`
  suppresses the events that would trigger the chain, no PAT/secret is wanted,
  and the `github-pages` environment only allows deployments from `main`.
  `workflow_run` runs in the default-branch context.
- Revert: remove the workflow_run trigger and keep the manual dispatch path.

## Log

- 2026-12-05 — deepseek-v4.1-flash-fast — plan rewritten for the tag-triggered
  Windows + Linux release and no macOS; ADR-0072 accepted and SPEC-0015 v0.7
  amended; next S1.2.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.2 landed: the Release workflow
  builds Windows + Linux (AppImage, `.deb`, `.rpm`) from a tag, verifies D1 and
  digests, publishes, and calls the site workflow; the release and site tools
  gained RPM support and tests; next S1.3.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.3 landed: the site workflow is
  callable, deploys Pages itself, and Pages is callable; next S2.1.
- 2026-12-05 — deepseek-v4.1-flash-fast — S2.1 landed: version 0.7.2, Linux
  user docs/site copy, and the 0.7.2 changelog are staged for the release
  commit; next S2.2.
- 2026-12-05 - deepseek-v4.1-flash-fast - S2.2 landed: `cargo test
  --workspace` (131 test binaries, all green), the release-tool 91 tests, the
  site-tool 17 tests, the spec check, the plan check, the frontend build, and
  the unit tests pass. The real v0.7.1 payload remains a no-op; next S3.1.
- 2026-12-05 - deepseek-v4.1-flash-fast - before tagging, moved the site
  trigger to `workflow_run` because the `github-pages` environment only allows
  `main` deployments; the Release workflow ends after publish and the site
  workflow runs on the default branch. No release has been tagged yet.
- 2026-12-06 — deepseek-v4.1-flash-fast — S3.1/S3.2 landed: v0.7.2 was
  published from `bf9c6b9` (Release run 47580966318); the five installers and
  `SHA256SUMS.txt` are public and their digests match; site run 47582517226
  committed `ee0d804`, Pages deployment 8317525737 succeeded, and the live page
  shows v0.7.2 with AppImage, `.deb`, and `.rpm`; the maintainer-queue
  observation row is closed.
- 2026-12-06 — deepseek-v4.1-flash-fast — S3.3 removed from the plan by
  maintainer decision: the cancelled-run cleanup is separate housekeeping
  (D4); next, contract reconciliation.
- 2026-12-06 — deepseek-v4.1-flash-fast — ADR-0074 and SPEC-0015 v0.8
  reconcile the site trigger and manual release path (commit `6d5ec09`);
  plan closed as `done`.
- 2026-12-06 — deepseek-v4.1-flash-fast — corrected SPEC-0015 §5.1 step 7
  wording so the asset release stays a precondition (commit `b60e57a`); no
  plan state change.
