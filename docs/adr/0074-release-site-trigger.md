# ADR-0074 — Release site trigger for tag and manual releases (amends 0072)

- **Status:** Accepted (maintainer directive, 2026-12-06)
- **Date:** 2026-12-06
- **Related:** [ADR-0072](0072-linux-packages-and-tag-releases.md),
  [SPEC-0015](../specs/SPEC-0015-release-packaging-and-signing.md) v0.8
- **Amends:** [ADR-0072](0072-linux-packages-and-tag-releases.md) decision 4
  (the direct site-workflow call and the manual `gh release create` trigger);
  decision 6 stands.

## Context

v0.7.2 was the first tag-triggered release. The tag run (`bf9c6b9`) built and
published five installers plus `SHA256SUMS`; its completion started
"Update site for release" through `workflow_run` on `main`, which committed
`docs(site): release v0.7.2` and deployed Pages. The live page shows v0.7.2
with the Linux and RPM buttons.

ADR-0072 decision 4 still says the tag workflow "calls the site update/deploy
workflow" and that a manual `gh release create` "still triggers the site
workflow". Neither is true in the implemented design: a `GITHUB_TOKEN`-created
release does not emit `release: published`, the tag ref is not allowed by the
`github-pages` environment, and a manual release event runs in the tag context,
so it cannot deploy Pages. The released page must be rendered by a workflow
run in the default-branch context. The site workflow already exposes a
`workflow_dispatch` input for the manual case.

## Decision

1. The tag-triggered Release workflow ends after publishing. The completed
   Release run starts `site-release.yml` through `workflow_run`; the site
   workflow runs on the default branch, renders the release, commits the page,
   and deploys Pages. The Release workflow does not call the site workflow
   directly.
2. A manual `gh release create` is not auto-rendered. The supported manual
   path is to dispatch "Update site for release" with the tag (empty uses the
   latest published release). This is the only manual path that can deploy
   Pages under the current environment policy.
3. This supersedes ADR-0072 decision 4's sentences about calling the site
   workflow and about a manual `gh release create` triggering the site update.
   ADR-0072 decision 6 (workflow_run on the default branch) remains.
4. SPEC-0015 R33 and §5.1 step 7 are amended in v0.8 to match. No release
   matrix, artifact, version, or budget changes.

## Consequences

- Positive: the tag path stays hands-free; the manual path is explicit and
  works without a PAT, a new environment policy, or a release event trigger.
- Negative: an out-of-band manual release needs one dispatch before the site
  reflects it. The tag ref cannot deploy Pages directly.
- Follow-up: if manual release rendering must be automatic, change the Pages
  environment policy or add a PAT in a new ADR; neither is wanted now.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Call the site workflow directly from the tag run | The tag ref is rejected by the `github-pages` environment and the `GITHUB_TOKEN` release does not emit the event |
| Trigger the site from `release: published` | Release events run in the tag context and cannot deploy Pages; `GITHUB_TOKEN`-created releases are suppressed |
| Use a long-lived PAT | Adds a secret and broader token scope; the job-scoped token plus `workflow_run` is enough |
| Keep the ADR-0072 wording and require a manual `gh release create` to trigger the site | The trigger cannot deploy Pages; the requirement would fail closed on every manual release |

## Evidence

- Release run [47580966318](https://github.com/bgeneto/seeky/actions/runs/47580966318)
  published v0.7.2 (five installers, `SHA256SUMS`).
- Site run [47582517226](https://github.com/bgeneto/seeky/actions/runs/47582517226)
  committed `ee0d804` and deployed Pages; deployment `8317525737` succeeded.
- The live page shows v0.7.2 with AppImage, `.deb`, and `.rpm`
  (<https://bgeneto.github.io/seeky/>).
