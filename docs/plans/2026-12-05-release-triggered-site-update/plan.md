# Release-triggered landing-page update

- **Status:** done
- **Owner:** deepseek-v4.1-flash-fast
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-05
- **Updated:** 2026-12-05
- **Branch:** `main`
- **Records:** none; preserves SPEC-0015-R33 (no automated release publication)

## Current state

- **Superseded in part (2026-12-06):** [ADR-0072](../adr/0072-linux-packages-and-tag-releases.md)
  replaced the `release: published` trigger with `workflow_run` on the completed
  Release run; [ADR-0074](../adr/0074-release-site-trigger.md) records the
  manual dispatch path. The renderer and its tests remain current.
- **Next:** none. All waves are complete; the plan is `done`.
- **Work in progress:** none.
- **Verify before continuing:** `python -m unittest discover -s tools/site-release/tests`
  and `python tools/site-release/site_release.py update --event <v0.7.1 event> --root . --check`.
- **Notes for the next agent:** the first real `release: published` run is
  queued in [`maintainer-queue.md`](../maintainer-queue.md); the v0.7.1
  dispatch (run 47575778505) and the real v0.7.1 event payload both report
  already current, and a temp-clone v0.7.2 fixture commits exactly
  `site/index.html` and `site/sitemap.xml`. Never let the workflow create or
  publish a release.
- **Notes for the next agent:** the manual v0.7.1 site update landed as
  `953c050` and `8d86f0d`; the live page shows v0.7.1. The generator must
  reproduce the checked-in v0.7.1 blocks from the real release payload with no
  diff. Never let the workflow create or publish a release: it reacts to
  `release: published` only.

## Context and goal

The landing page at <https://bgeneto.github.io/seeky/> hardcodes the latest
release in `site/index.html`: JSON-LD `softwareVersion`/`downloadUrl`, the
version label, the two Windows button URLs and sizes, the checksum and release
notes links, and `site/sitemap.xml`'s `lastmod`. Every release therefore needs
a manual site edit (v0.6.0, v0.6.1, and now v0.7.1 were all updated by hand),
and a missed edit leaves the download page pointing at old installers.

**Goal:** after a maintainer publishes a release, the site updates itself from
that release's assets — version, date, URLs, sizes, checksums, release notes,
JSON-LD, and sitemap — with no manual edit. The v0.7.2 release onward is
hands-free.

## Scope and non-scope

- **In scope:** a tested stdlib Python generator under `tools/site-release/`;
  release markers and an optional Linux download block in `site/index.html`
  and `site/sitemap.xml`; a `release: published` workflow that runs the
  generator and commits the result to `main` as `github-actions[bot]`; a
  `workflow_dispatch` path for testing; tool tests in CI; a short tool README
  and changelog entry.
- **Not in scope:**
  - Creating, uploading to, or publishing a release. That stays a maintainer
    action (SPEC-0015-R33, AGENTS.md §4.5).
  - Attaching release artifacts, changing the release matrix, or deciding
    which platforms are supported. The site reflects what the maintainer
    publishes.
  - A client-side GitHub API fetch, a site build step, or any new runtime
    dependency; the deployed site stays static.
  - macOS downloads. The generator ignores macOS assets until the site has a
    macOS section.
  - Redesigning the landing page.

## Approach and rejected alternatives

**Chosen:** a `release: published` workflow checks out `main`, builds a release
data file from the event payload (or from `gh api` on manual dispatch), runs
`tools/site-release/site_release.py` to replace the marked blocks in
`site/index.html` and the sitemap date, and pushes one bot commit. The existing
Pages workflow deploys on that `site/**` push. The checked-in site remains the
source of truth and the deployed bytes are what the repository says.

The generator is offline and deterministic: it validates the tag
(`v<major>.<minor>.<patch>`), rejects drafts and prereleases, requires the
Windows setup and MSI assets (and `SHA256SUMS.txt` when the maintainer uploaded
it), and renders a Linux AppImage/deb pair only when both are present. Every
value is derived from asset name, size, and `browser_download_url`; sizes use
decimal MB to match the existing copy.

Rejected alternatives:

- **Patch the site only inside the Pages build.** No bot commit, but the
  repository and the deployed page drift, and local previews show stale
  version references.
- **Fetch the latest release from `api.github.com` in the browser.** Zero CI,
  but adds a third-party request and rate limits to a privacy-first static
  page, and it breaks the "no build step, no runtime dependency" property.
- **Use `/releases/latest/download/...` URLs.** Still needs versioned asset
  names (the installers embed the version), and the visible version, date, and
  sizes would remain stale.
- **Auto-publish the release when a tag is pushed.** Forbidden by
  SPEC-0015-R33 and AGENTS.md §4.5; publication stays a maintainer action.

## Waves

### Wave 1 — generator and markup

- [x] S1.1 Add release markers, a platform-neutral download intro, and an
  optional Linux block to `site/index.html`; add the sitemap date marker.
- [x] S1.2 Add `tools/site-release/site_release.py` and its tests (fixtures
  for Windows-only, Windows+Linux, missing assets, draft/prerelease, malformed
  tag/JSON, and idempotence).
- [x] S1.3 Run the generator against the real v0.7.1 release payload and prove
  it reproduces the checked-in v0.7.1 page with no diff, then twice more with
  no change. Commit the tool tests into the CI spec-tests job.

**Acceptance:** `python -m unittest discover -s tools/site-release/tests` is
green; the generator's v0.7.1 run is a byte-for-byte no-op; a fixture v0.7.2
updates every reference in a temporary copy of `site/`.
**Tests:** `windows_only_release_updates_version_links_sizes_and_date`,
`windows_and_linux_release_adds_linux_buttons`,
`missing_windows_asset_fails_closed`, `prerelease_and_draft_are_skipped`,
`malformed_tag_is_rejected`, `malformed_release_json_is_typed_and_panic_free`,
`asset_names_must_match_the_release_version`, `idempotent_update_reports_no_change`,
`jsonld_and_sitemap_follow_the_release`.

### Wave 2 — workflow and verification

- [x] S2.1 Add `.github/workflows/site-release.yml` with `release: published`
  and `workflow_dispatch` (optional tag), `contents: write`, a concurrency
  group, and a no-change fast path.
- [x] S2.2 Document the workflow in `site/README.md`, run the manual dispatch
  against v0.7.1, and confirm it is green and makes no commit (the manual site
  is already current).
- [x] S2.3 Add the `CHANGELOG.md` entry, mark the plan done, and queue the
  first real post-release observation (v0.7.2) in the maintainer queue if the
  event-triggered run cannot be exercised in this session.

**Acceptance:** the manual dispatch succeeds without a commit; the workflow
YAML passes actionlint-style review and Prettier; the live page and the
checked-in page both show v0.7.1; the next published release updates the site
without a person editing `site/`.
**Tests:** the S1.2 suite plus the dispatch run log at the v0.7.1 tag.

## Affected files and modules

- `site/index.html`, `site/sitemap.xml`, `site/README.md`, `site/styles.css`
  (only if the Linux block needs layout).
- `tools/site-release/site_release.py`, `tools/site-release/README.md`,
  `tools/site-release/tests/`.
- `.github/workflows/site-release.yml`, `.github/workflows/ci.yml` (one test
  step).
- `CHANGELOG.md`.

No public contract changes: no Tauri command, engine API, schema, persisted
format, or release artifact changes. The release workflow remains manual.

## Risks and rollback

- **A bad release payload writes wrong links.** The generator validates the
  tag, version-matched asset names, and required Windows assets, and fails
  before writing; the workflow only commits on success. Revert the bot commit.
- **The bot push races another push to `main`.** The workflow checks out
  `main`, commits, and pushes; on a non-fast-forward it fails visibly without
  changing the site. Re-run the dispatch after the other push.
- **The bot commit triggers a full CI run.** It is a site-only change and
  cheap relative to a release; if that becomes noisy, add a `site/**` path
  filter in a separate decision.
- **A release is published without the expected asset names.** The workflow
  fails and leaves the previous page; the maintainer fixes the asset set or
  runs the generator manually. No broken link is published.
- **Rollback:** revert the workflow and generator commits; the manual site
  process still works. The site markup markers are inert comments.

## Open questions

None. Linux is rendered only when a release publishes both Linux formats;
whether Seeky officially supports Linux remains the maintainer's release
decision, not the site's.

## Decisions

### D1 — where the automation writes (2026-12-05)

- By: deepseek-v4.1-flash-fast
- Options: bot commit to `main`; patch only the Pages artifact; client-side
  API fetch; `releases/latest` URLs.
- Chosen: bot commit to `main`, because it keeps the repository and the live
  page identical, needs no runtime network call, and preserves SPEC-0015-R33:
  the workflow reacts to a release the maintainer already published.
- Revert: revert the workflow and generator commits.

### D2 — Linux presentation (2026-12-05)

- By: deepseek-v4.1-flash-fast
- Options: Windows-only; add Linux buttons when both Linux assets exist; add a
  separate Linux page.
- Chosen: add two secondary buttons only when the release carries both
  `Seeky_<version>_amd64.AppImage` and `Seeky_<version>_amd64.deb`, because the
  site should not link a half-published platform, and the release matrix
  already produces both.
- Revert: remove the optional block; the generator falls back to Windows-only.

## Log

- 2026-12-05 — deepseek-v4.1-flash-fast — plan written and approved by the
  maintainer's session directive; manual v0.7.1 site update published as
  `953c050` and `8d86f0d`.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.1 landed: release markers and
  platform-neutral copy in `site/index.html`; next S1.2.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.2 landed: offline stdlib
  renderer with 15 tests and a tool README; next S1.3.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.3 landed: the real v0.7.1
  payload is a no-op (`--check` exit 0), a v0.7.2 fixture rewrites every
  reference in a temp copy, and the tool tests run in CI; next S2.1.
- 2026-12-05 — deepseek-v4.1-flash-fast — S2.1 landed: release-published and
  dispatch workflow with a no-change fast path; next S2.2.
- 2026-12-05 — deepseek-v4.1-flash-fast — S2.2 landed: dispatch run
  `47575778505` is green, reports `site-release: already current for v0.7.1`,
  and leaves `origin/main` at `01c1837` (no bot commit). The real event
  payload with `action: published` also reports already current. A temp-clone
  v0.7.2 fixture produces the expected two-file bot commit; next S2.3.
- 2026-12-05 — deepseek-v4.1-flash-fast — S2.3 landed: CHANGELOG entry and a
  maintainer-queue row for the first live `release: published` run; plan done.
  The v0.7.1 page is live at <https://bgeneto.github.io/seeky/> with version
  0.7.1, the 10.3 MB setup, and the 14.3 MB MSI.
