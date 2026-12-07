# Configurable desktop search result limit

- **Status:** done
- **Owner:** Codex
- **Approved:** maintainer directive in chat, 2026-12-07 (Settings slider from 10 to 50)
- **Updated:** 2026-12-07
- **Branch:** plan/2026-12-07-desktop-search-limit
- **Records:** ADR-0082, SPEC-0014-R113

## Current state

- **Next:** none. S1.1 is ready for pull request review.
- **Work in progress:** none
- **Verify before continuing:** npm --prefix apps/desktop run test:unit
- **Notes for the next agent:** The pull request carries native verification
  and shared-file additions for integration alongside the active reranker plan.

## Context and goal

The desktop always requests 24 hits even though the interactive engine
accepts up to 50. Put a keyboard-operable integer slider in Settings ›
Preferences › Search and indexing so people can choose how many results
the next desktop search may return.

## Scope and compatibility

- Display 10 through 50 in steps of one, with the current value visible in
  en and pt. Apply the value on the next session and save it locally.
- Continue to request 24 on installs without a valid saved value. Reuse the
  existing desktop preference storage fallback and typed start_search limit.
- The control caps the engine request. Existing readers, IPC, ranked stages,
  result rendering, and engine admission limits retain their contracts.

## Approach and rejected alternatives

Use a native range input with its label and visible value. Keep the current
limit in the desktop composition root and let the existing search controller
read it as each request starts. Persist the decimal preference using the
existing PreferenceStore. Applying it after IPC would still request excess
hits. Recreating the controller on a preference change would reset search
and history state. Pagination represents a separate interaction.

## Waves

### Wave 1 — Wire the slider and document its behavior

- [x] S1.1 Implement and verify the slider, persistence, and typed search request.

**Acceptance:** default 24, keyboard-accessible 10 to 50 integer range, and a
visible localized current value. Search requests at each end carry the
selected value. A fresh desktop mount reads the saved value and falls back
to 24 on malformed input. The repository's plan and spec checks pass.

**Tests:** desktop_search_limit_defaults_to_24,
desktop_search_limit_is_saved_and_applied_to_new_searches,
desktop_search_limit_recovers_from_invalid_storage, and
desktop_search_limit_is_localized_in_portuguese. Verify both themes and the
slider in a mock desktop browser. Run the hardware-free gates. For P4,
record the request and result-count workload at 10, 24 and 50. S*/Q* budget
verification continues under its existing profiles because the delivered
default and the engine's request contract are preserved.

**Observed UI impact.** Mock requests at 10, 24 and 50 used those exact limits.
For an equally shaped synthetic final update, the JSON payload sizes were
2,170, 4,592 and 9,090 bytes respectively. The view rendered all 50 rows at the
upper bound. The production CSS and JS bundles grew by 0.49 kB gzip relative
to the merged Settings baseline. Browser review at a 1000 × 680 window
showed the value, bounds, and focus in both themes and locales.

## Affected files and modules

- apps/desktop/src/App.tsx, App.css, and preferences.ts
- apps/desktop/src/search/controller.ts and resultLimit.ts
- apps/desktop/src/settings/SettingsView.tsx and the en/pt catalogs
- apps/desktop/tests/unit/ desktop and Settings view tests
- docs/adr/0082-desktop-search-result-limit.md and
  docs/specs/SPEC-0014-desktop-experience.md
- Shared changelog, ADR and spec indexes, and maintainer queue via the PR
  when another active plan edits the shared files.

## Risks and rollback

The visible count can fall below the cap for sparse matches. The slider
sets a maximum and uses the existing engine's admission. A malformed or
inaccessible preference uses the existing 24 limit. Reverting the wave
restores the previous UI and ignores the saved numeric value.

## Open questions

None. Manual native theme and keyboard verification goes to the maintainer.

## Decisions

### D1 — Retain 24 as the initial value (2026-12-07)

- By: Codex, applying the maintainer's 10–50 range.
- Chosen: Keep the existing interactive desktop request at 24 until the
  user moves the slider. Save the selection as a local desktop preference.
- Revert: Revert the wave.

## Log

- 2026-12-07 — Codex — Recorded the maintainer-approved scope and the desktop compatibility gate.

- 2026-12-07 — Codex — Completed S1.1. The Rust workspace suite, both Clippy configurations, cargo-deny, spec and plan checks, production build, formatting, theme and locale checks, and all 544 desktop tests passed. Recorded browser and payload evidence above.
