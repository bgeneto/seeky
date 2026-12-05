# Lexical high-DF cache and filename hardening

- **Status:** done
- **Owner:** llm:deepseek-v4.1-flash-fast@2026-12-05
- **Approved:** maintainer review 2026-12-05 (follow-up findings on merged PR #183)
- **Updated:** 2026-12-05
- **Branch:** `plan/2026-12-05-lexical-high-df-hardening`
- **Records:** none new; hardens ADR-0070, SPEC-0006-R44/R45, SPEC-0010-R63

## Current state

- **Next:** none; all steps implemented and the full hardware-free suite is green.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-store` and `cargo clippy -p seeky-store --all-targets -- -D warnings`
- **Notes for the next agent:** These are the non-blocking review findings from merged PR #183. No public contract, default, schema, or benchmark result changes.

## Context and goal

The merged high-DF pruning implementation works but has avoidable query cost
and cache-lifecycle nits:

- `prune_high_df_or_query` parsed and folded every `OR` part twice per search.
- The writer built and retained high-DF sets for trigram instances even though
  the reader never uses them, never evicted retired instances, and did not
  force a refresh after `RebuildLexical`.
- `refresh_touched` prepared its dynamic statement on every batch.
- `files.path` kept raw NFD bytes as required, so an NFD parent folder could
  still miss an NFC filename query.
- The custom BM25 module carried a hand-written combining-mark range instead
  of the `unicode-normalization` helper it already depends on.

**Goal:** remove the duplicate query work and close the cache/filename gaps
without changing the shipped `df_ratio`, any public type, or any benchmark
claim.

## Scope and non-scope

- **In scope:** single-pass query pruning; trigram exclusion in writer refresh;
  retired-entry eviction during collection; forced refresh after a lexical
  rebuild; cached refresh statement; NFD path fallback for filename queries;
  library combining-mark helper; tests for each.
- **Not in scope:** SQLite's ASCII-only `lower()` behavior for uppercase
  accented titles (pre-existing, needs a different matching design); the
  semantic/model-dependent Q1/Q2 benchmark arm; any default or schema change.

## Approach and rejected alternatives

- Parse each ` OR ` part once and decide whether to keep it in the same loop.
  Rejected a second `terms()` call: it duplicated the allocation and fold.
- Filter `backend != 'fts5-trigram'` at refresh time rather than deleting
  entries opportunistically; `retain_live` then removes anything left from an
  older build or a retired generation.
- For `RebuildLexical`, use a forced refresh because `units` stays unchanged.
- For filename paths, add an NFD spelling of each term to the path predicate
  while leaving the query and title predicates in NFC. `files.path` stays raw.
- Use `unicode_normalization::char::is_combining_mark` instead of a local
  range table.

## Waves

### Wave 1 — Review hardening

- [x] S1.1 Make `prune_high_df_or_query` parse and fold each part once.
- [x] S1.2 Skip trigram sets, evict retired sets on collection, force a refresh
  after `RebuildLexical`, and cache the touched-instance statement.
- [x] S1.3 Add the NFD path fallback and replace the hand-written combining-mark
  helper.

**Acceptance:** existing pruning invariants and filename tests stay green; the
new tests cover trigram/retired/forced refresh and NFD parent folders; no
search-path SQL is added.
**Tests:** `trigram_and_retired_instances_are_not_cached`,
`forced_refresh_rebuilds_at_the_same_unit_count`,
`nfd_parent_folder_matches_nfc_filename_query`, plus the existing
`high_df_pruning_*`, `custom_bm25_*`, and `nfd_filename_*` tests.

## Affected files and modules

- `crates/seeky-store/src/bm25.rs`, `high_df.rs`, `db.rs`, `writer.rs`
- `crates/seeky-store/tests/nfc_boundaries.rs`
- this plan

**Public contracts changed:** none. No schema, Tauri, engine API, or settings
change.

## Risks and rollback

| Risk | Mitigation / rollback |
|---|---|
| NFD path fallback adds one predicate per non-ASCII term | Only emitted when the decomposition differs; the common ASCII path is unchanged |
| Eviction removes a set still needed by an in-flight reader | Readers hold their own `Arc<HighDfTerms>`; eviction only changes the map, never a live snapshot |
| Forced refresh adds a small writer cost after a rebuild | Rebuild is rare and already O(corpus); the refresh is a few milliseconds |
| Any regression | Revert the branch; no persisted format or default changes |

## Open questions

None.

## Decisions

### D1 — Keep the uppercase-accented title limitation out of this hardening

`instr(lower(f.title), ?)` still uses SQLite's ASCII-only `lower()`; fixing it
needs a different matching design (custom collation or Rust-side filtering)
and is pre-existing. It stays out of scope so this patch does not change the
filename ranking contract.

## Log

- 2026-12-05 — llm:deepseek-v4.1-flash-fast — plan written from the PR #183
  review findings; implementation and tests in progress.
- 2026-12-05 — llm:deepseek-v4.1-flash-fast — all three steps implemented:
  single-pass pruning, trigram/retired/forced/cached cache lifecycle, NFD path
  fallback, and the library combining-mark helper. `cargo test --workspace --
  --test-threads=1`, clippy both feature sets, cargo deny, plan/spec checks are
  green; the pre-existing intermittent `stall` test passed alone and on the
  full rerun. No default, schema, or benchmark change.
