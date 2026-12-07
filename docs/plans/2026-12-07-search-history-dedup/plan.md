# Search history deduplication

- **Status:** done
- **Owner:** antigravity
- **Approved:** maintainer directive, 2026-12-07
- **Updated:** 2026-12-07
- **Branch:** main
- **Records:** ADR-0080 (supersedes ADR-0045 decision 4); SPEC-0002-R53 (v0.14); SPEC-0014-R74 (v0.23)

## Current state

- **Next:** none (all waves done and verified).
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-store history:: && cargo test -p seeky-engine --test history`
- **Notes for the next agent:** Complete. ADR-0080 accepted under maintainer directive; SPEC-0002 v0.14 (R53) and SPEC-0014 v0.23 (R74) amended; full deduplication enforced in `seeky-store` on record and open with R55 secure delete.

## Context and goal

[ADR-0045](../../adr/0045-local-search-history.md) decision 4 originally defined search history as an append-only dated log where repeated searches add duplicate rows. With adaptive live search (`auto` dwell), explicit Enter (`submit`), and history `replay`, running or confirming the same query quickly produces multiple identical consecutive entries in the History dropdown (e.g., three identical entries within the same minute).

**Goal:** Deduplicate search history by exact `(query, canonical filters_json)` in the engine store so each unique `(query, filters)` pair appears at most once with its most recent timestamp at the top of the list, while automatically cleaning up pre-existing duplicate rows on `Engine::open` using R55 secure deletion.

## Scope and non-scope

- In scope:
  - [ADR-0080](../../adr/0080-search-history-deduplication.md) superseding ADR-0045 decision 4 (and status-line update on ADR-0045 + `docs/adr/README.md`).
  - Spec amendments to `SPEC-0002` (v0.14: R53, §11.5, §11.6.1, changelog) and `SPEC-0014` (v0.23: R74, §5.14, changelog), plus `docs/specs/README.md`.
  - Store-level deduplication in `crates/seeky-store/src/history.rs` on `dispatch_record` and `dispatch_retain` (with R55 `overwrite_and_delete`).
  - Engine integration tests in `crates/seeky-engine/tests/history.rs` and doc-comment updates in `crates/seeky-engine/src/history.rs`.
  - `CHANGELOG.md` entry under `Unreleased`.
- Not in scope:
  - SQLite schema migration or `user_version` bump (unnecessary; `search_history` is bounded to ≤ 1,000 rows).
  - Case-folding, whitespace trimming, or Unicode normalization of `query` on record (SPEC-0002-R51 exact byte-for-byte storage remains intact).
  - UI grouping, counts, badges, or autocomplete from history (still forbidden by ADR-0045 / ADR-0012).

## Approach and rejected alternatives

- **Chosen:** Enforce uniqueness on `(query, filters_json)` inside `crates/seeky-store/src/history.rs`:
  - In `dispatch_record`: insert the new row (getting a fresh monotonically increasing `id` and `recorded_at_ms = now_ms`), securely delete (`overwrite_and_delete`, R55) any older rows with the same `(query, filters_json)` and `id != new_id`, then run age (180 d) and cap (1,000) retention. All in one `IMMEDIATE` transaction.
  - In `dispatch_retain` (called during `Engine::open` when history is `On` or `Unknown`): securely delete (`overwrite_and_delete`) any duplicate `(query, filters_json)` rows other than the single newest row (ordered by `recorded_at_ms DESC, id DESC`) before running age and cap eviction.
  - Compatibility: existing databases open with zero DDL; pre-existing duplicate rows are deduplicated on the first open, keeping the latest timestamp for each `(query, filters)` pair. Existing Tauri commands, IPC shapes, and desktop `record_search` call sites remain unchanged (`record_search` still returns the fresh `SearchHistoryId`).
- **Rejected alternative 1 — `UNIQUE(query, filters_json)` SQLite index via schema migration:** requires a `user_version` bump and migration code for a table capped at 1,000 rows, complicates rollback, and does not by itself use R55 `overwrite_and_delete` on replaced rows.
- **Rejected alternative 2 — Frontend-only suppression or UI grouping:** leaves duplicate rows in `seeky.db` consuming the 1,000-entry retention cap and breaks ADR-0015 engine-first ownership.
- **Rejected alternative 3 — In-place `UPDATE` of `recorded_at_ms`:** if two recordings occur in the same millisecond, reusing an older `id` would fail to move the entry above another entry recorded in the same millisecond with a higher `id`. Inserting a new row and deleting prior duplicates guarantees strict recency order `(recorded_at_ms DESC, id DESC)` and keeps R55 secure-delete semantics consistent.

## Waves

### Wave 1 — Governance (ADR & Spec amendments)

- [x] S1.1 Write plan, ADR-0080, update ADR-0045 status and ADR index, and amend SPEC-0002 (v0.14) and SPEC-0014 (v0.23) plus spec index.

**Acceptance:** ADR-0080 is Accepted under maintainer directive; ADR-0045 status notes decision 4 superseded; SPEC-0002-R53 and SPEC-0014-R74 reflect deduplication; `plan_status.py --check` passes.
**Tests:** `python tools/plan-status/plan_status.py --check` (and `spec_tests.py --check` after Wave 2/3).

### Wave 2 — Store deduplication

- [x] S2.1 Implement `(query, filters_json)` deduplication in `crates/seeky-store/src/history.rs` (`dispatch_record` and `dispatch_retain`) with unit, property, and R55 secure-delete tests.

**Acceptance:** Recording a repeated `(query, filters_json)` keeps one row with the newest timestamp and id; distinct filters for the same query stay separate; `retain_history` deduplicates pre-existing duplicate rows keeping the newest; replaced rows are securely overwritten/deleted (R55) and do not consume retention cap slots.
**Tests:** `repeated_query_replaces_previous_entry` (SPEC-0002-R53), `same_query_with_different_filters_stays_distinct` (SPEC-0002-R53), `dedup_on_open_keeps_newest_entry` (SPEC-0002-R53), `dedup_replaced_row_is_absent_from_the_store_files` (SPEC-0002-R53, R55), property test `retention_never_exceeds_the_caps` (updated to assert uniqueness as well).

### Wave 3 — Engine tests, verification, and closeout

- [x] S3.1 Update `crates/seeky-engine/tests/history.rs` and `crates/seeky-engine/src/history.rs` doc comments for SPEC-0002-R53 deduplication.
- [x] S3.2 Run full §5 verification suite, add `CHANGELOG.md` entry, and close plan.

**Acceptance:** All workspace Rust tests, clippy (with and without `hw-tests`), `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, and desktop checks pass green.
**Tests:** `repeated_query_replaces_previous_entry`, `same_query_with_different_filters_stays_distinct`, `dedup_on_open_keeps_newest_entry`, `list_is_newest_first_then_id_descending`.

## Affected files and modules

- `docs/plans/2026-12-07-search-history-dedup/plan.md`
- `docs/adr/0080-search-history-deduplication.md`
- `docs/adr/0045-local-search-history.md` (status line only)
- `docs/adr/README.md`
- `docs/specs/SPEC-0002-engine-api.md`
- `docs/specs/SPEC-0014-desktop-experience.md`
- `docs/specs/README.md`
- `crates/seeky-store/src/history.rs`
- `crates/seeky-engine/src/history.rs`
- `crates/seeky-engine/tests/history.rs`
- `CHANGELOG.md`

Public contract impact (§4.2): `Engine::record_search` and `Engine::list_search_history` signatures and IPC shapes are unchanged; behavioral change is that repeated `(query, canonical filters)` replace the earlier row and move to the top rather than appending duplicates.

## Risks and rollback

- **Risk:** Existing tests expecting duplicate rows (`repeated_query_appends_a_new_entry`) will fail until updated in Wave 3. Mitigated by updating tests in the same commit as the store change or in lockstep.
- **Risk:** Performance of scanning `search_history` during `dispatch_record`. Negligible: `search_history` is hard-capped at 1,000 rows, so a linear scan is sub-millisecond inside SQLite.
- **Rollback:** Revert the commit(s); no schema migration occurred, so the database remains 100% compatible in both directions.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|

## Decisions

### D1 — Deduplication key and zero-migration enforcement (2026-12-07)

- By: antigravity
- Options: (A) Deduplicate on exact `(query, canonical filters_json)` in `dispatch_record` and `dispatch_retain` with no schema bump; (B) Add a `UNIQUE` index via a new SQLite schema version.
- Chosen: A, because `search_history` is bounded to 1,000 rows (ADR-0045 decision 5), SPEC-0002-R51 forbids normalizing `query`, and enforcing uniqueness inside the existing `IMMEDIATE` transaction preserves R55 `overwrite_and_delete` and avoids an unnecessary schema migration.
- Revert: Revert the store dedup helper calls in `dispatch_record` and `dispatch_retain`.

## Log

- 2026-12-07 — antigravity — plan written, ADR-0080 and spec amendments drafted (Wave 1, S1.1).
- 2026-12-07 — antigravity — implemented store dedup (`dispatch_record`, `dispatch_retain`), updated engine integration tests, added `CHANGELOG.md` entry, and verified green across §5 checks (Wave 2–3, S2.1, S3.1, S3.2); plan closed as `done`.
