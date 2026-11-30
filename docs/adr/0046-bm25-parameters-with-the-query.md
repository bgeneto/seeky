# ADR-0046 - BM25 k1/b travel with the lexical query

- **Status:** Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029)
- **Date:** 2026-11-30
- **Related:** WP-4.6 (SPEC-0010-R34); [ADR-0003](0003-fusion-and-ranking-baseline.md)
  (RRF stays the fusion default); [ADR-0019](0019-single-inference-engine.md);
  [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) R34;
  [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) R31/R37;
  [PR #127](https://github.com/bgeneto/seeky/pull/127), [PR #132](https://github.com/bgeneto/seeky/pull/132);
  decision log D-0083, D-0131.

## Context

The lexical channel is SQLite FTS5 with the stock `bm25()` scorer, whose `k1`
and `b` are compiled into SQLite and cannot be tuned. SPEC-0010-R34 requires the
engine to carry BM25 parameters explicitly so a future bake-off can tune them
without forking SQLite. `LexicalQuery` had no carrier (D-0083). Two carriers
were considered:

- **A, query-time:** the parameters travel with the lexical query and the store
  computes the score from `%_docsize` plus term frequencies, falling back to the
  stock scorer when no parameters are configured.
- **B, generation build key:** `k1`/`b` become part of the lexical generation
  build key, so a tuning point rebuilds the lexical index and FTS5 keeps the
  stock scorer.

## Decision

**Adopt carrier A.** `Bm25Parameters` (validated) is an additive parameter on
`LexicalIndex::search_with_bm25`; `FTS5_DEFAULT` reproduces SQLite's values;
a backend that cannot honour explicit parameters returns a typed error
(the `InvalidBm25Parameters` variant) rather than silently ignoring them; the stock
`search` fallback exists only for the as-built pair and for an absent carrier. `seeky-search` reads
`RankingConfig.length.bm25_k1/b` and takes the stock `search` path for the
as-built pair, so the shipped bytes are unchanged: `as_built_default_is_byte_identical`
compares the two paths, and no index rebuild or migration is needed to tune a
value. `bm25_parameters_reach_the_lexical_query` proves the configured pair
arrives at the backend with the query.

## Consequences

- Tuning is reversible and local: one query carries one pair, and the default
  path is untouched, so a lost bake-off changes nothing.
- The custom path is O(N) per query because it streams `%_docsize` and scans
  term frequencies; it is opt-in and off the shipped path. A bake-off that
  wants it must price the cost (S5) before adopting a value.
- Carrier B is rejected: it makes every tuning point a rebuild, it needs a new
  generation for a score-only change, and it cannot express parameters that
  differ per query class.
- A non-decomposable expression (the identifier pipeline emits
  `("a"* OR "b"*) AND ("id")`) is refused with a typed error when a non-default
  pair is configured, so no backend default can silently override the
  configured value; plain expressions take the custom scorer.
- `k1`/`b` remain 1.2/0.75 by default; changing a value is a separate, measured
  decision with its own report.

## Alternatives

- Fork SQLite FTS5 to expose `k1`/`b` as functions: extra native code, a
  maintenance burden, and a binary-size cost for a tuning point.
- Rank in Rust over a full candidate dump: loses the FTS5 filter pushdown and
  the bounded top-k, and duplicates the query planner.

## Revert

Delete `search_with_bm25` and the `Bm25Parameters` type and the one call site in
`seeky-search`; no stored state changes, so no migration is required. A value
change is reverted by removing the configured pair.
