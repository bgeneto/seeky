# ADR-0072 — Publish Windows and Linux packages from a tag, with RPM

- **Status:** Accepted (maintainer directive, 2026-12-05; decision 4's
  site-trigger and manual-release sentences amended by
  [ADR-0074](0074-release-site-trigger.md))
- **Date:** 2026-12-05
- **Related:** [SPEC-0015](../specs/SPEC-0015-release-packaging-and-signing.md)
  v0.7, [ADR-0062](0062-installer-budget-200-mb.md),
  [ADR-0063](0063-linux-minimum-ubuntu-24-04.md),
  [ADR-0071](0071-memory-footprint-and-pressure-liveness.md)

## Context

Seeky 0.7.x publishes Windows MSI and NSIS installers only. The release matrix
already builds Linux AppImage and `.deb` bundles on `ubuntu-24.04`, but they
stay in the CI artifact and are not published. The maintainer wants Linux
packages (including RPM) published alongside Windows, wants a tag push to
build and publish them, and does not want macOS in the public release.

The pinned Tauri bundler (`tauri-bundler 2.10.6`) has a native RPM backend:
`npm run tauri build -- --bundles rpm` produces
`Seeky-<version>-1.x86_64.rpm` on the Linux runner. No second packaging tool,
key, or repository is needed.

## Decision

1. The public release matrix is **Windows x86_64** (MSI, NSIS) and **Linux
   x86_64** (AppImage, `.deb`, `.rpm`). macOS is not built or published.
2. The Linux RPM declares `Requires: webkit2gtk4.1, gtk3`; the `.deb` keeps
   `Depends: libwebkit2gtk-4.1-0, libgtk-3-0`.
3. All artifacts are **declared unsigned**, share the D1 installer budget
   (200,000,000 bytes), and the Linux minimum stays Ubuntu 24.04 (glibc 2.39),
   declared unverified.
4. **Pushing a `v<major>.<minor>.<patch>` tag publishes the release.** The
   tag-triggered workflow builds Windows and Linux, checks the version sources
   and green CI at the commit, refuses a tag that already owns a public
   release, creates a draft, uploads and re-verifies the assets and
   `SHA256SUMS`, publishes it, and then calls the site update/deploy workflow.
   A manual `gh release create` remains supported and still triggers the site
   workflow.
5. This **supersedes SPEC-0015-R33** for application releases at the
   maintainer's direction. The release workflow must fail closed: a failed
   build, digest mismatch, dirty version, missing green CI, or existing public
   release stops before publication. Build jobs keep read-only tokens; only
   the publish job gets `contents: write`.
6. The completed Release run triggers the site workflow on the default branch
   (`workflow_run`), which renders the release, commits the page, and deploys
   Pages. The default-branch context is required because the `github-pages`
   environment only allows `main`; a `GITHUB_TOKEN` push cannot trigger the
   Pages workflow itself.
7. No Linux repository, GPG key, package hosting, or macOS notarization is
   added. The GitHub release page remains the download location.

## Consequences

- Positive: Fedora/RHEL-family and Debian/Ubuntu users get native packages; a
  tag push produces a public release and, when the run completes, updates and
  deploys the site without manual steps; the site automation's Linux path is
  exercised by a real release.
- Negative: RPM dependency names vary across distributions; the package is
  not clean-machine verified and may need a dependency fix in a later patch.
  Automated publication removes the human publication gate; the workflow must
  enforce the same checks the manual path did, and a bug in it can publish
  bad artifacts. The tag and version checks plus post-upload digest
  verification are the guard.
- Follow-up: v0.7.2 is a new version; v0.7.1 stays immutable
  (SPEC-0015-R31). macOS can return with its own verification plan and spec
  amendment. A Linux repository or signing remains out of scope (Q4).

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep manual publication | The maintainer explicitly wants a tag push to build and publish; manual steps are the failure mode being removed |
| Publish only AppImage + `.deb` | The maintainer requested RPM; Fedora/RHEL users have no native package |
| Build RPM with `fpm`/`nfpm` outside Tauri | A second packaging tool, new dependency/licence review, and a separate reproducibility story; Tauri supports RPM natively |
| Keep macOS in the matrix | The maintainer explicitly excluded it; DMGs stay unbuilt and unpublished, and local macOS builds remain possible |
| Auto-publish with a long-lived PAT | Requires a secret and broader token scope; the workflow's own job-scoped `GITHUB_TOKEN` is enough for build and publish, and `workflow_run` chains the site deploy |
| Call the site workflow directly from the tag run | The tag ref is not allowed by the `github-pages` environment branch policy, and a `GITHUB_TOKEN` release does not emit the release event; `workflow_run` runs on the default branch |

## Evidence

- [Release-bundles run 47573769824](https://github.com/bgeneto/seeky/actions/runs/47573769824)
  built Linux AppImage and `.deb` and passed D1 for both.
- `tauri-bundler 2.10.6` source (`src/bundle/linux/rpm.rs`) names
  `Seeky-<version>-1.x86_64.rpm` and exposes the `rpm` package type.
- SPEC-0015 §4.1 and R1 define the matrix this ADR amends.
