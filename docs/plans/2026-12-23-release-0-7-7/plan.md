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
- **Notes for the next agent:** `v0.7.7` points at `01e14342`, the second build (D1);
  the site bot commit `b83de179` follows it on `main`. Do not move the tag again: a
  correction is a new version (SPEC-0015-R31).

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

### Wave 3 — publish 0.7.7 again

- [x] S2.1 Move the `Unreleased` entries into the 0.7.7 section and say there that
  0.7.7 was published twice
- [x] S2.2 Turn the public release back into a draft, move `v0.7.7` to the merge
  commit, and follow the Release workflow to publication
- [x] S2.3 Verify that the tag, the five artifacts, `SHA256SUMS.txt`, and the live site
  belong to that commit, and record the evidence

**Acceptance:** `v0.7.7` points at a commit on `main` that has
[`2026-12-23-bounded-fts-merge`](../2026-12-23-bounded-fts-merge/plan.md) and
[`2026-12-22-large-index-responsiveness`](../2026-12-22-large-index-responsiveness/plan.md);
the installers come from the workflow run of that commit; their digests differ from
those of the first build and match `SHA256SUMS.txt`; the links of the site answer.
**Tests:** those of Wave 2.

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
- **The second build fails** (Wave 3): the publish job replaces the notes and the files
  of the draft before it checks them, so the draft can hold files of both builds. Put
  back the saved notes and the six saved files, download them again and check
  `SHA256SUMS.txt`, and make the release public. Only then move the tag back to
  `575cd2b2`: that push starts the Release workflow, which refuses to run only when
  the release is public.
- **A defect after publication:** the tag and artifacts stay; the fix is a new
  version. The first build of 0.7.7 does not change the database schema, so 0.7.6
  still opens an index that it used. **The second build upgrades the index to schema
  v15** (ADR-0097); neither 0.7.6 nor the first build of 0.7.7 opens it afterwards.
- **While 0.7.7 is published again** it is a draft for as long as the build runs, and
  the download links of the site do not answer.
- **The site workflow fails:** the release is valid; dispatch `site-release.yml`
  with `tag=v0.7.7`.

## Open questions

None.

## Decisions

- **D1 (2026-12-23):** 0.7.7 is published again under the same version, by direction of
  the maintainer. SPEC-0015-R31 asks for a new version for a correction, and R33 does
  not let the workflow overwrite a public release. Neither rule changes, and the
  workflow keeps its check: this is one exception, made by turning the release into a
  draft by hand. The maintainer was told that people who have 0.7.7 may not notice
  the new build and that 0.7.8 was possible. The changelog says that there are two
  builds. No `releases/0.7.7/` record exists that the new files could contradict.

## Release evidence

### First build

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

### Second build

| Item | Value |
|---|---|
| Tag / commit | `v0.7.7` / `01e14342745536f25c3b3181641aa15b7b158dfd`, one commit after the merge of PR #225 (`4f672f84`) |
| CI at the release commit | run [51442903338](https://github.com/bgeneto/seeky/actions/runs/51442903338), success |
| Release workflow | run [51446250404](https://github.com/bgeneto/seeky/actions/runs/51446250404), success |
| Published | 2026-12-23T22:04:12Z, not a draft; a draft since about 21:49Z |
| Windows NSIS | `Seeky_0.7.7_x64-setup.exe`, 11,256,713 bytes |
| Windows MSI | `Seeky_0.7.7_x64_en-US.msi`, 15,728,640 bytes |
| Linux AppImage | `Seeky_0.7.7_amd64.AppImage`, 93,870,584 bytes |
| Linux deb | `Seeky_0.7.7_amd64.deb`, 16,319,934 bytes |
| Linux rpm | `Seeky-0.7.7-1.x86_64.rpm`, 16,325,115 bytes |
| Checksums | all five installers downloaded again: they match `SHA256SUMS.txt`, and none is a file of the first build |
| Content | the program in each of the five has the key `root_removal:` of ADR-0099; in the first build none has it |
| Site workflow | run [51448922148](https://github.com/bgeneto/seeky/actions/runs/51448922148), success |
| Site | commit `b83de179`; the live page names 0.7.7 only, and its seven release links answer with the new files |

CI at the merge commit (run
[51439581485](https://github.com/bgeneto/seeky/actions/runs/51439581485)) failed on
Windows in one test, `filename_substring_mode_keeps_the_as_built_order`. The random
name of its temporary directory had matched the search. `01e14342` corrects the test,
so the release was built from there.

Not checked: installing the second build, on a clean machine or over the first one.

## Log

- 2026-12-23 — llm:claude-opus-5-6 — plan written; S1.1 and S1.2 done: version
  sources, changelog, user docs, and golden fixtures at 0.7.7; the hardware-free
  suite is green.
- 2026-12-23 — llm:claude-opus-5-6 — S1.3 and S1.4 done: PR #223 merged, CI green
  at `575cd2b2`, tag pushed, five installers published and verified, live site at
  0.7.7. Plan done.
- 2026-12-23 — llm:claude-opus-5-6 — reopened by direction of the maintainer to publish
  0.7.7 again with the fixes made since (D1). S2.1 done.
- 2026-12-23 — llm:claude-opus-5-6 — S2.2 and S2.3 done: PR #225 merged, a flaky
  test corrected at `01e14342`, CI green there, tag moved, five new installers
  published and verified, live site updated. Plan done.
