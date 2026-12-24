# Split Preferences into one page per subject

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-24
- **Updated:** 2026-12-24
- **Branch:** plan/2026-12-24-settings-tabs
- **Records:** SPEC-0014 v0.41 (amends R42, R44, R46, R76, R81, R83, R103, R112, R113, R124, R126, R129, and §5.11 item 1); no ADR

## Current state

- **Next:** nothing in this plan. The maintainer merges the pull request; the check in the
  native window is in the maintainer queue.
- **Work in progress:** none
- **Verify before continuing:** `npm run test:unit` in `apps/desktop`
- **Notes for the next agent:** none

## Context and goal

Preferences holds every setting on one page: language, theme, shortcut, start at
login, four indexing options, three search options, provider, GPU, speed test, and
the optional packs. It was about 1,900 px high at the minimum window width before
"Ignore by name" was added, and the window can be 680 px high. The user scrolls past
unrelated subjects to find one switch.

**Goal:** each setting is on a page named after its subject, and each page needs
little or no scrolling.

## Scope and non-scope

- In scope: the secondary navigation of Settings, where each control is, the headings
  that become redundant, and the user documentation that names those places.
- Not in scope: new settings, changed defaults or behavior, Diagnostics and About, the
  Local Files page, a search field for settings.

## Approach and rejected alternatives

| Page (en / pt) | Settings |
|---|---|
| General / Geral | Language, Theme, Global shortcut, Start at login |
| Search / Busca | Maximum results, Progressive reranking, Save search history |
| Indexing / Indexação | OCR in scanned PDFs, Text in images, Source code, Ignore by name |
| Performance / Desempenho | Provider, GPU device, Speed test, Use the GPU for background indexing |
| Optional packs / Pacotes opcionais | OCR, Reranker, GPU acceleration: size, licence, install, remove |
| Diagnostics, About | No change |

- The five pages of settings are on the left of the bar. Diagnostics and About, which
  are for support, are on its right edge.
- Settings opens on General, from the main bar and from the tray.
- "Use the GPU for background indexing" moves from the packs to Performance, beside
  the other GPU choices. It still shows only while the GPU pack is installed (R83).
- Optional packs is always in the bar. When the engine names no pack, the page says so,
  because a page that appears late would move the ones after it.
- The page title replaces the heading of the old group. A subheading stays only where a
  page has more than one group.

Rejected:

- **Keep "Search and indexing" as one page.** It is the longest group: seven settings
  and a text field. "What is in the index" and "how search answers" are two questions.
- **Optional packs inside Performance.** OCR and the reranker change what Seeky can do,
  not how fast it is.
- **A side bar.** It takes about 180 px from an 860 px page, and the three provider
  cards become narrow.
- **Collapsible groups on one page.** They hide the settings and keep the long page.

### What the split could break

1. **Unsaved patterns.** The text in "Ignore by name" lives in the component. A change
   of page discards it without a word. That already happens on the way to Diagnostics,
   and more pages make it likely. The draft moves to the exclusions controller.
2. **The GPU offer (R44).** It shows at the top of Performance, which is no longer on
   the page that opens. It shows on General and on Performance until it is dismissed. Its
   text says to click WebGPU under Provider policy, so on General it also opens
   Performance.
3. **The progress of a pack.** The WebGPU card on Performance installs the pack, and the
   progress bar is in the list of packs. Performance shows its own bar. It also stops
   showing an error or a busy state that belongs to the reranker pack.
4. **The question before the search history is turned off.** It pauses the recording of
   searches while it is open. The tray can open General while it is on Search, and then
   the pause would go on unseen. Leaving the page cancels it.
5. **An empty Optional packs page.** The page also has to say when the packs could not be
   read.

## Waves

### Wave 1 — Prepare, with no visible change

- [x] S1.1 Split `PreferencesView` into one component per page, all still shown on
  Preferences
- [x] S1.2 Keep an unsaved "Ignore by name" draft when the user leaves the page

**Acceptance:** Settings looks and works as before; a draft is still there after a visit
to Diagnostics, and it is gone after a save.
**Tests:** existing settings tests pass unchanged for S1.1; new
`an_unsaved_pattern_draft_survives_a_change_of_page` for S1.2.

### Wave 2 — The pages

- [x] S2.1 Show the pages in the navigation, in en and pt, with the SPEC-0014 amendment
  and the changed tests in the same commit
- [x] S2.2 Correct the places named in `docs/user/` (en and pt), add the changelog entry,
  and queue the manual check

**Acceptance:** every setting of today is on exactly one page; the bar fits on one line
at 1000 px in en and pt; a change of page starts at the top with the focus on the title;
the links to Index and to the speed test results still open Diagnostics.
**Tests:** `settings_open_on_general_from_the_bar_and_the_tray`,
`each_setting_is_on_exactly_one_page`, `the_gpu_offer_shows_on_general_and_performance`,
`the_packs_page_says_when_there_is_no_pack`,
`background_indexing_gpu_switch_is_on_performance`; the existing settings tests open
their page first. A check in a browser with fake data, in both themes and both locales.

## Affected files and modules

- `apps/desktop/src/settings/` (`SettingsView.tsx` and one new file per page),
  `apps/desktop/src/exclusions/{PatternExclusions.tsx,controller.ts}`,
  `apps/desktop/src/{App.tsx,App.css}`, `apps/desktop/src/i18n/locales/`
- `apps/desktop/tests/unit/`
- `docs/specs/SPEC-0014-desktop-experience.md`, `docs/specs/README.md`, `docs/user/`,
  `CHANGELOG.md`, `docs/plans/maintainer-queue.md`

Public contracts: none changes. Commands, events, stored settings, and the tray item stay
as they are, so an existing install keeps every value.

## Risks and rollback

- A setting is lost in the move: `each_setting_is_on_exactly_one_page` fails.
- A user looks for a setting at its old place: the names of the old groups stay close to
  the new page names.
- Rollback: revert S2.1. Wave 1 can stay.

## Open questions

None.

## Decisions

- 2026-12-24 — SPEC-0014-R129 also says that an unsaved draft stays while the app runs,
  because S1.2 makes it behavior.
- 2026-12-24 — R126 asks for an error when a switch is not saved. "Use the GPU for
  background indexing" never showed it. The fix is a commit of its own in this branch,
  because S2.1 moves that row.
- 2026-12-24 — The spec goes to v0.41, not v0.40: the open plan `2026-12-24-busy-gpu`
  already uses v0.40.
- 2026-12-24 — Tests that say something about all of Settings (no telemetry, no model
  internals, order of the headings, classes with a style) now visit every page, because
  on one page they would pass for nothing.

## Log

- 2026-12-24 — llm:claude-opus-5-6 — plan written.
- 2026-12-24 — llm:claude-opus-5-6 — approved by the maintainer. S1.1 done: one file per
  page, all still on Preferences; the 646 frontend tests pass unchanged.
- 2026-12-24 — llm:claude-opus-5-6 — S1.2 done: the draft is in the exclusions controller;
  its test failed before the change.
- 2026-12-24 — llm:claude-opus-5-6 — S2.1 done. In a browser with fake data at 1000 x 680,
  en and pt, light and dark: the bar fits on one line with more than 250 px to spare, and
  only Indexing (810 px in en, 847 px in pt, in a view of 593 px) and About scroll.
- 2026-12-24 — llm:claude-opus-5-6 — S2.2 done. The guides also named places that had been
  gone since Settings v0.24 ("Advanced diagnostics", "Model paths"); they now name the
  current ones. Four rows of the maintainer queue changed instead of a new one.
- 2026-12-24 — llm:claude-opus-5-6 — a separate reviewer (the same model) read the branch
  and found nothing blocking. Fixed: the GPU offer stayed after the installation; an
  install control that waits for another pack gave no reason; an error stayed without its
  switch; the source guards of `api-boundary.test.ts` missed the new files; two tests
  about all of Settings read one page. Left as it was: a refused GPU choice shows no error
  if the user leaves Performance before the reply; it was so before this plan.
- 2026-12-24 — llm:claude-opus-5-6 — done. 656 frontend unit tests pass, with every other
  check of AGENTS.md section 5 that needs no hardware: the Rust tests, clippy with and
  without `hw-tests`, `cargo deny`, and the spec and plan checks.
