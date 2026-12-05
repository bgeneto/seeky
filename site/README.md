# Seeky website

The static landing page served at <https://bgeneto.github.io/seeky/>.

## Local preview

```powershell
python -m http.server 8765 -d site
# open http://127.0.0.1:8765/
```

## Deploy

Push to `main` with a change under `site/`, or run the **Pages** workflow from
the Actions tab. The workflow uploads this directory as the Pages artifact and
deploys it; GitHub Pages is configured for workflow builds.

## Release updates

The **Update site for release** workflow runs when a release is published and
is called directly by the tag-triggered **Release** workflow. It validates the
release payload with
[`tools/site-release/site_release.py`](../tools/site-release/README.md), then
rewrites the version, JSON-LD, download buttons (Windows, plus Linux AppImage,
`.deb`, and `.rpm` when published), checksum/release links, and the sitemap
date. If a site file changed it pushes one `docs(site): release <tag>` commit
and deploys that commit to Pages. A release that is a draft, a prerelease, or
an `assets-*` release is skipped.

Pushing a `v<major>.<minor>.<patch>` tag publishes the release
([ADR-0072](../docs/adr/0072-linux-packages-and-tag-releases.md)); macOS is not
in the release matrix. To test the site workflow without cutting a release, run
**Update site for release** from the Actions tab with the `tag` input set to
an existing tag. The run is safe to repeat: it reports `already current` and
makes no commit when the page already matches.

## Assets

- `assets/search-light-2x.png`, `assets/search-dark-2x.png`, and
  `assets/preview-detail-2x.png` are screenshots of the Windows app over a
  seven-file synthetic demo library (`renewal-notice-2026.txt`, `vendor-renewal.pdf`,
  `vendor-agreement.docx`, `quarterly-review.html`, `budget-2026.md`,
  `atlas-project-brief.md`, `weekly-notes.md`). Paths and results are illustrative.
- `assets/seeky-icon-*.png` come from `apps/desktop/src-tauri/icons/1024x1024.png`.
- `assets/og.png` is the social card, rendered from the same brand and screenshot.
- `assets/fonts/` contains the self-hosted Archivo and Spline Sans Mono WOFF2
  subsets (SIL Open Font License); the full licence texts are beside them.
