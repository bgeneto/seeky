# Windows desktop manual validation — 2026-12-01

| Field | Value |
|---|---|
| Revision exercised | `6cd788d` on `main` |
| Scope | Phase 0 desktop smoke and selected SPEC-0014 §6.4 checks for WP-7.4, WP-7.5, and WP-7.7 |
| Environment | Windows desktop without a battery. Native Tauri app operated with Computer Use. |
| Corpus | Local synthetic PDFs, XLSX, TXT, and Python fixtures. An additional batch of 1,600 TXT files exercised the live queue. The run used disposable app profiles. |
| Matrix | Full checklist in English/dark. Visual checks of Search, Filters, Preview, Folders, and Settings in English/light, Portuguese/light, and Portuguese/dark. |

The Phase 0 desktop smoke passed. WP-7.4, WP-7.5, and WP-7.7 remain
**In progress**. The normal `npm run tauri dev` build focused the query field
but discarded typing and paste. The same native shell served the production
frontend from a local Vite preview server for the dependent checks. This run
establishes behavior on Windows. No performance budget or retrieval quality
was measured.

## Phase 0 desktop smoke

| Check | Result | Observation |
|---|---|---|
| Reopen the existing index | Pass | The app reopened with 1,607 searchable files. The file IDs and indexing timestamps matched the pre-restart snapshot. |
| Open a PDF result | Pass | Open file launched the PDF in PDF-XChange Editor. |
| Reveal a Python result | Pass | Open file selected the `.py` in Explorer. The instrumented fixture produced no execution marker. |

## WP-7.4 Folders and indexing

| Check | Result | Observation |
|---|---|---|
| Root, state, and progress | Pass | The local root appeared with its document count and state. Pending and in-flight counts changed while indexing ran. |
| Pause and restart | Pass | Pause persisted across restart. With pause active, 1,602 pending items remained queued and zero were in flight. |
| Resume | Pass | Pending items started processing and the searchable count rose. |
| Full speed | Partial | The control entered Full speed with a backlog and returned to Default after drain and on reopening the app. An AC-to-battery transition requires a laptop. The run took no controlled throughput measurement. |
| Search during indexing | Pass | A keyword query returned four results while the searchable-file count was still increasing. |
| Semantic model unavailable | Fail | The root showed “semantic not ready” alongside `0%` and a coverage bar. The keyword path stayed available. See F2. |
| Provisioning and repair | Pending | Active download, resume at a recorded offset, and corrupt-asset feedback were outside this run. The R61 repair surface is blocked in the spec. |

## WP-7.5 Search filters

The query `renewal` returned four rows with no filter. In separate runs,
extension TXT, modified since 2025-01-01, and the Finance subfolder each
returned three rows. A minimum size of 0.001 MB returned two rows.

| Check | Result | Observation |
|---|---|---|
| Four predicate types narrow results | Pass | The list and its result header changed for all four types. |
| Reversed date and size ranges | Pass | Apply produced an inline error and kept the last applied result set. |
| Unsupported filter | Pass | A synthetic file with a zero modification timestamp triggered the unavailable-date notice. The notice named the predicate and offered to remove it. Removing it preserved search usability. |
| Counts match the list | Fail | With the date filter, the settled report displayed “4 shown” and the list contained three rows. Returning from Folders could also show “No results yet” beside a retained row. See F3 and F4. |
| Keyboard removal | Pass | Tab traversal reached the TXT chip with a visible focus ring. Enter removed it and restored the four rows. |
| Restart clears filters | Pass | The same query returned four rows with no chips after restarting. |

## WP-7.7 Preview and file actions

| Check | Result | Observation |
|---|---|---|
| Highlight placement and accents | Pass | Highlights followed the displayed snippet. Both composed and decomposed forms of `ação` rendered with accents attached. The reranked-reorder case remains unverified. |
| Truncation | Pass | A long TXT showed a leading marker near the end of the source and a trailing marker near the start. The short complete TXT had neither marker. The preview uses localized text such as “O trecho continua” for the R49 marker. |
| Page, sheet/cell, and line | Fail | The PDF, XLSX, and TXT results displayed matching text without their locator labels. See F5. |
| Open and show in folder | Pass | Open launched the PDF and revealed the Python file without executing it. Show in folder selected the PDF, XLSX, TXT, and Python fixtures in Explorer. |
| Clear the query | Fail | The previous preview remained visible on the empty search screen. See F4. |

## Corrections and acceptance checks

The findings, each with its state after the 2026-12-01 fixes:

| ID | Owner | Status | Fix, test, and what still needs a person |
|---|---|---|---|
| F1 | WP-7.3, WP-7.8 | Fixed | [#151](https://github.com/bgeneto/seeky/pull/151): the unmount effect called `dispose()`, whose terminal flag then blocked every store update once React Strict Mode's effect replay had run, so the dev build discarded typing and paste; the controller now re-arms, with `search-controller-strict-mode.test.ts`. The native re-check is the maintainer's. |
| F2 | WP-7.4, R32–R33 | Fixed | [#152](https://github.com/bgeneto/seeky/pull/152): a root with no semantic generation renders the localized unavailable state, with no percentage and no progress bar; `coverage-absent.test.ts`. |
| F3 | WP-7.5, R40 | Fixed | [#153](https://github.com/bgeneto/seeky/pull/153): the filter report counts the hits that survive ranking and deduplication, so "shown" and the header agree with the list; `filter-count.test.ts`. |
| F4 | WP-7.3, WP-7.7 | Fixed | [#154](https://github.com/bgeneto/seeky/pull/154): the list, count, empty state, and preview stay in step, and a late document reply no longer repaints a discarded preview; `search-view-consistency.test.ts`. |
| F5 | WP-7.7, R51 | **Open** | The locator still has to be traced from extraction through storage to the session emission, then rendered in both locales. |
| F6 | WP-7.5, R38 and R41 | Fixed | [#155](https://github.com/bgeneto/seeky/pull/155): filter bounds keep every digit legible at the default window size and use the app locale's date convention; `filter-legibility.test.ts`. The four theme-and-locale combinations were confirmed by the maintainer on 2026-12-04 ([record](2026-12-04-theme-locale-manual-check.md)). |
| F7 | WP-7.9, WP-7.6 | Fixed | [#156](https://github.com/bgeneto/seeky/pull/156): unavailable provider explanations meet the real-webview contrast floor in their disabled rendering, and the contrast check covers them; `settings-contrast.test.ts`. The both-theme visual check was confirmed by the maintainer on 2026-12-04 ([record](2026-12-04-theme-locale-manual-check.md)). |
| F8 | WP-7.3, R30 | **Open** | The native WebView still offers the previous query in an empty search field; it needs the smoke run and a person to check the native behaviour. |

| ID | Owner | Reproduction and expected result | Local capture |
|---|---|---|---|
| F1 | WP-7.3, WP-7.8 | In a fresh `tauri dev` session, type and paste into Search and submit. The draft should update and Enter should run the query. Investigate the controller teardown during React Strict Mode's effect replay. Add a regression through the app composition root and repeat the native check. | `7.5-busca-sem-entrada-dev.jpg` |
| F2 | WP-7.4, R32–R33 | Add a root with no semantic generation. Render the localized unavailable state without a percentage or progress bar. Keep search usable and show exact coverage when a generation exists. | `7.4-semantica-0-por-cento.jpg` |
| F3 | WP-7.5, R40 | Apply a date bound to a corpus with multiple passages and duplicate PDFs. Reconcile the returned report with the rows surviving ranking and deduplication so “shown” and the result header agree with the rendered list. | `7.5-contagem-divergente.jpg` |
| F4 | WP-7.3, WP-7.7 | Submit a query, open a preview, switch to Folders and back, and clear the query. Keep the list, count, empty state, and preview consistent. When the selection is cleared, discard the old preview, including any late document reply. | `7.5-sem-resultados-com-lista.jpg`, `7.7-previa-apos-limpar-busca.jpg` |
| F5 | WP-7.7, R51 | Query matching text in a PDF, a sheet cell, and a TXT line with keyword search alone. Trace the locator from extraction through storage and the session emission. Render the correct, localized locator in English and Portuguese using the value supplied by the engine. | `7.7-pdf-sem-pagina.jpg`, `7.7-xlsx-sem-aba-celula.jpg`, `7.7-txt-sem-linha.jpg` |
| F6 | WP-7.5, R38 and R41 | Enter date and size bounds at the default window size, with and without the preview. Keep every digit legible and use the app locale for the date entry convention. Repeat in all four theme and locale combinations. | `matriz-pt-filtro-data-e-tamanho.jpg`, `7.5-filtros-com-previa.jpg` |
| F7 | WP-7.9, WP-7.6 | Open Settings in both themes. Make the explanations on unavailable provider cards readable in their rendered disabled state. Include those explanations in the real-webview contrast check. | `matriz-pt-escuro-contraste.jpg` |
| F8 | WP-7.3, R30 | Run a query, restart the app, and focus the empty search field. Prevent the native WebView from suggesting the previous query. Cover the native behavior in the smoke run. | `busca-sugestao-webview.jpg` |

Fix F1 first to restore the dev acceptance path. Then rerun the affected
checks and the open §6.4 cases before changing any Phase 7 WP to Done. Test
charger disconnect on a Windows laptop with a backlog. Any throughput claim
requires the indexing benchmark protocol. The reference criteria are in
[SPEC-0014 §6.4](../specs/SPEC-0014-desktop-experience.md#64-v2-ux-acceptance-criteria-per-work-package)
and the [implementation plan](../archive/plans/seeky-implementation-plan.md#16-immediate-next-actions).

The raw captures are local. The first disposable profile also picked up a
different root from the folder picker. After restarting, that profile indexed
56 files even though watching was paused. The remaining checks used a fresh
profile with only the intended corpus. The first profile was closed and its
local cleanup remains pending. Keep raw captures and profile data out of the
public repository.
