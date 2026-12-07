# ADR-0080 — Deduplicate local search history by query and canonical filters

- **Status:** Accepted (maintainer directive, 2026-12-07)
- **Date:** 2026-12-07
- **Related:** supersedes decision 4 of [ADR-0045](0045-local-search-history.md);
  [SPEC-0002](../specs/SPEC-0002-engine-api.md) §11 (R53, R55);
  [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) §3.3 (R72, R74, R75);
  [plan](../plans/2026-12-07-search-history-dedup/plan.md)

## Context

[ADR-0045](0045-local-search-history.md) decision 4 originally modeled local search
history as an append-only dated log: every repeated search appended a new row and
kept every historical timestamp.

In real use — especially with adaptive live search (`auto` 2 s dwell), explicit
Enter (`submit`), and history `replay` — repeating or confirming a query rapidly
fills the History list with consecutive identical rows (for example, three
identical entries within the same minute), obscuring earlier distinct searches
and consuming slots of the 1,000-entry retention cap.

Users expect search history to behave as a recency-ordered list of distinct
searches, where re-running a search refreshes its timestamp and promotes it to
the top rather than cluttering the list with duplicates.

## Decision

1. **Supersede ADR-0045 decision 4 (full deduplication).** Local search history
   shall keep **at most one entry per `(query, canonical filters_json)` pair**.
   The query comparison is exact (byte-for-byte, preserving SPEC-0002-R51's
   no-normalization rule); filter comparison uses the canonical filter JSON of
   SPEC-0002 §11.4.
2. **Promote on repeat.** When `record_search` records a `(query, filters)` pair
   that already exists in `search_history`, the engine shall replace the prior
   row(s) with the newly recorded row (new `id` and current `recorded_at_ms`),
   promoting the entry to the top of `list_search_history` (`recorded_at_ms DESC,
   id DESC`) without consuming an extra retention-cap slot.
3. **Clean up legacy duplicates on open.** During `Engine::open` retention
   (`retain_history`), if duplicate `(query, filters_json)` rows exist from
   earlier versions, the engine shall keep only the newest row per pair
   (`recorded_at_ms DESC, id DESC`) and delete the older duplicates before
   applying age and count retention.
4. **Preserve secure deletion (SPEC-0002-R55).** Every row removed by
   deduplication — whether on `record_search` or on `Engine::open` — shall be
   removed using the R55 `overwrite_and_delete` mechanism inside the same
   `IMMEDIATE` transaction.
5. **All other ADR-0045 decisions remain binding.** Retention (180 days / 1,000
   entries), minimal stored fields, privacy limits (P3), engine ownership
   (ADR-0015), user controls, and plain UI without counts or badges (ADR-0012)
   are unchanged.

## Consequences

- Positive: History stays clean and scannable; repeated live-search + Enter or
  replay workflows promote the entry to the top instead of creating duplicate
  rows; existing databases self-clean on open with no schema migration.
- Negative: Earlier timestamps of a repeated identical `(query, filters)` search
  are no longer retained once that exact search is run again.
- Follow-up: Amend SPEC-0002-R53 (§11.5, §11.6.1) and SPEC-0014-R74 (§5.14) and
  implement deduplication in `crates/seeky-store/src/history.rs`.
- Forbidden: Returning duplicate `(query, canonical filters_json)` rows from
  `list_search_history`, or adding a UI count/badge showing how many times a
  query was repeated (ADR-0012).

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep append-only log (ADR-0045 decision 4) | Produces cluttered duplicate rows in normal live-search + Enter and replay workflows |
| Deduplicate only consecutive entries or a short time window | Still accumulates duplicate rows across sessions and still requires users to scan past repeats |
| Group repeated queries in the UI only | Leaves duplicates in `seeky.db` consuming the 1,000-entry cap and puts policy in the UI instead of the engine (ADR-0015) |
| Enforce uniqueness via a `UNIQUE` SQLite index migration | Unnecessary schema bump for a ≤ 1,000-row table and harder to roll back; transaction-level dedup also guarantees R55 `overwrite_and_delete` |

## Evidence

Maintainer product directive (2026-12-07) based on live desktop usage showing
repeated identical entries within the same minute. Search latency and retrieval
quality budgets are unaffected (`record_search` remains off the search path).
