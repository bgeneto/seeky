# Separate desktop preferences, diagnostics, and about

- **Status:** done
- **Owner:** Codex
- **Approved:** maintainer, 2026-12-07, approved the three destinations and requested implementation and both spec amendments in chat
- **Updated:** 2026-12-07
- **Branch:** plan/2026-12-07-settings-navigation
- **Records:** SPEC-0014-R36, R42, R45, R47, R103, R104, R106, R112; SPEC-0017-R6, R15

## Current state

- **Next:** none. S1.1 is complete and ready for PR review.
- **Work in progress:** none
- **Verify before continuing:** npm --prefix apps/desktop run test:unit
- **Notes for the next agent:** The native theme and locale check is recorded in the maintainer queue.

## Context and goal

Settings places preferences, optional components, legal information, and
technical work on one scroll surface. A browser review with mocked desktop
IPC measured about four viewport heights before diagnostics were opened.
Give each task a predictable destination in the existing Settings workspace.

## Scope and non-scope

- Inside Settings, add a persistent secondary navigation for Preferences,
  Diagnostics, and About. The top-level bar continues to provide Search,
  Local Files, and Settings. The top-level Settings and tray action enter
  Preferences. Keep focus and scroll predictable across transitions.
- Group controls as Application, Search and indexing, and Performance.
  Keep PDF OCR, image OCR, and source code in the current keyboard order.
  Keep the speed test and its headline in Performance. Link to its detailed
  report in Diagnostics when a result exists.
- Put copy and open-log actions at the top of Diagnostics. Expand index
  health, provider details, and engine configuration on demand. Link from
  Local Files index health to the expanded index details. Keep full paths
  behind the explicit reveal and reset that reveal on leaving the details.
- Put version, local privacy statement, and the existing notices disclosure
  in About. Preserve the established colors, typography, native controls,
  light/dark tokens, and en/pt catalog policy.
- UI placement only. Engine algorithms, preferences and persisted values,
  Tauri commands, event payloads, log format and redaction stay compatible.

## Approach and rejected alternatives

Extend the incumbent desktop workspace with one navigation row and a single
scroll region. Reuse the session controller and render each destination only
when selected. Open legal and technical details on explicit action. A
top-level menu slot per destination would increase competition with Search.
Keeping a single long page with jump links would still mix unrelated tasks.

ADR-0012 already requires a minimal interface and gates technical internals.
This plan changes presentation contracts in SPEC-0014 and SPEC-0017. The
local-first vision, accepted ADR decisions, and shipped preference defaults
continue to govern the implementation.

## Waves

### Wave 1 — Ship the three destinations

- [x] S1.1 Amend the specs, implement the workspace, add the contextual shortcuts and verify the four theme and locale combinations.

**Acceptance.** Main or tray entry opens Preferences. Diagnostics and About
are reachable by keyboard without scrolling for their navigation. Each route
starts at the top with an announced title. The index and speed shortcuts open
the expected detail. The support actions remain local and paths stay shortened
until revealed. The about page exposes notices on request. Check the minimum
desktop viewport in light and dark and in en and pt using mocked IPC.

**Tests.** Write settings_navigation_keeps_primary_destinations_and_resets_to_preferences,
folders_index_health_links_to_diagnostic_details, and
speed_test_uses_compact_result_and_opens_provider_details first. Migrate
the existing SPEC-0014 disclosure/privacy and SPEC-0017 copy/log tests to
their destinations without weakening their behavioral assertions. Run the
hardware-free workspace gates. S/I/R/D/O/V/Q workloads have no code or data
change. The UI gate checks on-demand commands and localized rendering.

**Observed UI impact.** With the same mocked Portuguese CPU fixture at a
978 × 582 CSS viewport, the scroll region measured 1,976 px before and
1,385 px for Preferences after the change, a 30% reduction. All reviewed
theme and locale combinations kept the navigation row visible without a
horizontal scrollbar. The production CSS and JS bundles grew by a combined
1.50 kB gzip. The browser review used synthetic state and the native check
is queued.

## Affected files and modules

- apps/desktop/src/App.tsx and App.css
- apps/desktop/src/settings/ desktop views and controller if needed for deferred reads
- apps/desktop/src/indexing/FoldersView.tsx
- apps/desktop/src/i18n/locales/{en,pt}.json
- apps/desktop/tests/unit/ settings, workspace and folder component tests
- docs/specs/SPEC-0014-desktop-experience.md,
  docs/specs/SPEC-0017-local-diagnostics-and-logging.md, the SPEC-0008-R29
  navigation cross-reference, docs/specs/README.md,
  docs/plans/maintainer-queue.md and CHANGELOG.md

## Risks and rollback

A link could open the wrong disclosure or leave scroll and keyboard focus at
the previous page. Test both contextual links with service fixtures. Prevent
duplicate unnecessary reads on each toggle and keep route state in memory.
Revert the wave commit to restore the previous presentation and spec wording.
There is no state migration.

## Open questions

None. Native validation in both themes and locales is a maintainer check.

## Decisions

### D2 — Preserve the published history spec version (2026-12-07)

- By: Codex
- Chosen: Keep the search history amendment at SPEC-0014 v0.23, as published
  on main. Record Settings navigation as v0.24 and preserve both changelog
  entries and their acceptance records.
- Revert: Revert the Settings wave to remove its v0.24 amendment.

### D1 — Keep support content inside Settings (2026-12-07)

- By: maintainer and Codex
- Chosen: Preferences, Diagnostics, and About share the desktop Settings workspace.
- Revert: revert the navigation wave.

## Log

- 2026-12-07 — Codex — Recorded the approved design and implementation gate.

- 2026-12-07 — Codex — Completed S1.1. The Rust workspace tests, both Clippy gates, cargo-deny, formatting, the desktop build, 540 frontend tests, theme and catalog checks, and the spec/plan gates passed. Browser captures confirmed navigation, focus, and layout in both themes and locales. The native check remains queued.

- 2026-12-07 — Codex — Integrated the main branch's history deduplication and reconciled the SPEC-0014 version sequence.
