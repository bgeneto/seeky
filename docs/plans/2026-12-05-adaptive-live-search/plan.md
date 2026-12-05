# Adaptive intent-aware live search with two-tier rerank gating

- **Status:** done
- **Owner:** antigravity
- **Approved:** maintainer, 2026-12-05
- **Updated:** 2026-12-05
- **Branch:** main
- **Records:** SPEC-0014 v0.20 (R23, R75 amendment)

## Current state

- **Next:** none (all waves complete and verified)
- **Work in progress:** none
- **Verify before continuing:** `cd apps/desktop && npm run test:unit && cargo test -p seeky-desktop sessions::`
- **Notes for the next agent:** Phase 1 + Phase 2 adaptive live search is complete and green. `SearchSessionOptions.stop_after` (SPEC-0002-R28) gates live typing at `refined` before settling into `reranked`.

## Context and goal

The main search input has no visible submit button, so users naturally expect search-as-you-type rather than having to discover that Enter is required. Meanwhile, naive fixed-timer debouncing wastes CPU on local neural inference (query embedding + ~350 ms cross-encoder reranking) during fast typing bursts and feels sluggish on paste or slow exploratory queries.

The goal is an adaptive, intent-aware live-search scheduler paired with two-tier progressive stage gating (`stop_after: "refined"` during active typing, upgrading to full `Reranked` only after the query settles, or immediately on paste/drop/Enter), while keeping search history clean via dwell/reveal gating (SPEC-0014-R75).

## Scope and non-scope

- In scope:
  - SPEC-0014 v0.20 amendment to R23 and R75.
  - Optional `stop_after` parameter on Tauri `start_search` command and `StartSearchRequest` (backward-compatible, omitted by default).
  - Pure deterministic scheduler `apps/desktop/src/search/liveSubmit.ts` (EWMA inter-keystroke cadence, paste/drop immediate submit, backspace delay/clear, IME guard, incomplete-syntax guard, deduplication, two-tier rerank settle timer).
  - `SearchController` integration (`inputDraft`, `auto` history admission mode) and `App.tsx` input event wiring (`onChange`, `onPaste`, `onDrop`, `onCompositionStart`/`End`).
  - Deterministic unit and component tests.
- Not in scope:
  - Changes to `seeky-engine` ranking, fusion, or query cache.
  - User-configurable debounce/dwell settings (the desktop owns the policy).

## Approach and rejected alternatives

- **Rejected: fixed `debounce(300ms)`** — fires wasted neural sessions mid-sentence for slow typists and feels laggy on paste or single-word queries.
- **Rejected: firing full `Reranked` on every live pause** — spends ~350 ms CPU per intermediate pause even when the user resumes typing immediately.
- **Chosen:** EWMA cadence-adaptive scheduler (`liveSubmit.ts`) + two-tier `stop_after: "refined"` live pass followed by a settle upgrade to full `Reranked` when reranking is enabled, reusing `SearchSessionOptions.stop_after` (SPEC-0002-R28) and `historyCommit.ts` dwell gating (SPEC-0014-R75).

## Waves

### Wave 1 — Spec amendment and shell stage-budget forwarding

- [x] S1.1 Amend SPEC-0014 R23 and R75 (v0.20) for adaptive live submission and `auto` history dwell gating
- [x] S1.2 Forward optional `stop_after` through Tauri `start_search` (`sessions.rs`, `lib.rs`) and `DesktopApi` (`types.ts`, `desktop.ts`)

**Acceptance:** `start_search` accepts optional `stop_after` (`"instant" | "hybrid" | "refined" | "reranked"`), defaults to `None` when omitted, and all existing Rust and frontend IPC tests pass unchanged.
**Tests:** `session_options_accepts_optional_stop_after`; existing `api-boundary.test.ts` and `sessions.rs` tests.

### Wave 2 — Adaptive live-search scheduler, controller wiring, and tests

- [x] S2.1 Implement pure `apps/desktop/src/search/liveSubmit.ts` scheduler and `auto` mode in `historyCommit.ts`
- [x] S2.2 Integrate `inputDraft` and two-tier rerank gating into `SearchController` and `App.tsx`, with deterministic unit and component tests

**Acceptance:** Paste/drop and Enter submit immediately with full reranking; typing adapts delay to EWMA cadence, holds back incomplete syntax and IME composition, avoids duplicate submits, gates `Reranked` behind a settle window during active typing, and records `auto` sessions in history only after dwell or reveal.
**Tests:** `adaptive_cadence_scales_with_typing_speed`, `paste_and_drop_submit_immediately_with_rerank`, `incomplete_syntax_holds_auto_submit`, `two_tier_live_search_gates_rerank_until_settle`, `auto_submit_records_history_only_after_dwell_or_reveal`.

## Affected files and modules

- `docs/specs/SPEC-0014-desktop-experience.md`
- `apps/desktop/src-tauri/src/lib.rs`, `apps/desktop/src-tauri/src/sessions.rs`
- `apps/desktop/src/api/types.ts`, `apps/desktop/src/api/desktop.ts`
- `apps/desktop/src/search/liveSubmit.ts` (new), `apps/desktop/src/search/historyCommit.ts`, `apps/desktop/src/search/controller.ts`
- `apps/desktop/src/App.tsx`
- `apps/desktop/tests/unit/search-live-submit.test.ts` (new)
- `CHANGELOG.md`

Public contract impact (§4.2): `start_search` adds an optional trailing parameter `stop_after: Option<String>` (omitted = `None`, fully backward-compatible).

## Risks and rollback

- Risk: live search triggers noisy history entries or cancels an in-flight rerank unexpectedly. Mitigated by `"auto"` dwell-only history mode and deduplication on normalized `(query, filters, stopAfter)`.
- Rollback: revert commits; `stop_after` is optional and no persisted format or schema changes.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|

## Decisions

- 2026-12-05: Reuse existing `SearchSessionOptions.stop_after` (SPEC-0002-R28) instead of adding a new engine flag; keeps `seeky-core` and `seeky-engine` untouched.

## Log

- 2026-12-05: Plan created and approved by maintainer for Phase 1 + Phase 2 adaptive live search.
- 2026-12-05: Completed S1.1–S2.2; verified with `npm run format:check`, `theme:check`, `i18n:check`, `build`, `test:unit` (495/495), `spec_tests.py --check`, `plan_status.py --check`, `cargo fmt --check`, `cargo clippy -p seeky-desktop`, and `cargo test -p seeky-desktop sessions::`.
