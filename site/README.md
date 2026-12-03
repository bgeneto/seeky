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
