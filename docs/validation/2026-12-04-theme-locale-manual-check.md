# Theme and locale manual check — 2026-12-04

| Field | Value |
|---|---|
| Date | 2026-12-04 |
| Reported by | Maintainer |
| Revision exercised | Not recorded |
| Scope | Both themes × both locales (English/light, English/dark, Portuguese/light, Portuguese/dark) over Folders, Settings and diagnostics, filters, preview including the reranked reorder, history disclosure, and onboarding |
| Result | Pass. No defect was reported in any combination. |
| Evidence | Maintainer confirmation. No screenshots or captures are committed; keep raw captures out of the repository. |

## What this closes

- The theme × locale matrix of the maintainer-queue item "Manual desktop
  checks" (AGENTS.md §4.5), which was the remaining human gate for the v1
  surfaces of SPEC-0014 §6.4 and for the both-theme follow-ups in the
  [2026-12-01 desktop validation](2026-12-01-desktop-manual-validation.md) (F6
  filter bounds, F7 Settings readability).
- It is a maintainer confirmation, not an instrumented run: the revision and
  per-surface observations were not captured. If a later regression is
  suspected, re-run the matrix and record it here or in a new dated record.

## What stays open

These were not part of this check and remain in
[the maintainer queue](../plans/maintainer-queue.md):

- Full speed on AC loss on a battery laptop with a live backlog
  (SPEC-0007-R5). The 2026-12-01 run had no battery.
- First paint and Settings responsiveness while toggling reranking, OCR, and
  code indexing.
- F5 (preview locator labels for page, sheet/cell, and line) and F8 (native
  WebView offering the previous query in an empty field), still **Open** in the
  2026-12-01 validation record.
