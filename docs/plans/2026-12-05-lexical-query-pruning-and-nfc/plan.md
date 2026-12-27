# Query-time high-DF lexical pruning and end-to-end Unicode NFC normalization

- **Status:** done
- **Owner:** llm:deepseek-v4.1-flash-fast@2026-12-05
- **Approved:** maintainer directive 2026-12-05 (implement in full); delegated acceptance review by llm:deepseek-v4.1-flash-fast@2026-12-05 (ADR-0029, separate session from the plan author). The reviewer checked scope against the vision, ADR-0030/0046/0055, SPEC-0006/SPEC-0010, and that every wave names acceptance criteria and tests.
- **Updated:** 2026-12-05
- **Branch:** `plan/2026-12-05-lexical-query-pruning-and-nfc`
- **Records:** new ADR-0070 (query-time high-DF pruning on unquoted FTS5 `OR` queries; explicitly keeps index-time stopword removal and stemming off, refining ADR-0030); SPEC-0006 amendment (read-only `fts5vocab` high-DF cache per lexical instance, NFC normalization at store filename/BM25 boundaries); SPEC-0010 amendment (query-time high-DF pruning invariant for unquoted `OR` expressions, preserving strict phrase/Boolean/identifier semantics).

## Current state

- **Next:** none. All waves are complete. The lexical `df_ratio` sweep now covers `sdc-smoke`, `sdc-s`, `mldr-pt` (213,655 chunks), and `beir-scifact`; `0.50` is exactly equal to off on both multilingual corpora. The semantic/model-dependent hybrid arm is queued in `docs/plans/maintainer-queue.md` because the checkout has no model assets, and it does not change the shipped `0.50` default.
- **Work in progress:** none
- **Verify before continuing:** `cargo test --workspace` and the full `AGENTS.md` §5 hardware-free suite are green; the benchmark evidence is `docs/benchmarks/results/2026-12-05-lexical-query-pruning/report.md`.
- **Notes for the next agent:** Do **not** add index-time stopword removal or stemming — both are explicitly rejected by ADR-0030 and this plan's scope. Do **not** compute per-term document frequency via `SELECT COUNT(*) FROM lexical_fts_N WHERE lexical_fts_N MATCH ?` at query time, because that still scans the full postings list of every stopword and defeats the `S1` speedup; use the O(1) in-memory high-DF term set populated from `fts5vocab` (`row` mode) and cached per lexical instance. Light plural/inflection handling is intentionally **out of scope** here and registered under Future Work for a separate hybrid bake-off.

## Context and goal

Seeky deliberately omits index-time stopword removal and stemming (ADR-0030): neural encoders (`bekko-a8m` + reranker) require intact natural sentences, BM25 IDF naturally down-weights common terms, exact phrase/Boolean queries (`ADR-0055`) depend on keeping all tokens in the index, and Seeky's multilingual `pt`/`en` corpora suffer severe cross-language stopword collisions (`no`, `do`, `as`, `os`, `die`, `a`).

Two targeted, modern gaps remain on the lexical and normalization paths:

1. **High-DF function words bloat `S1` latency on natural-language FTS5 `OR` queries.**
   - `seeky-search` (`crates/seeky-search/src/query/mod.rs::lexical_query_for`) translates plain multi-term queries into unquoted FTS5 `OR` expressions (`"term1"* OR "term2"* OR ...`).
   - On a 190k-passage (or 1M-passage) corpus, function words such as `de`, `do`, `o`, `a`, `the`, `of`, `and` match 50–95% of all passages. Even though BM25 assigns them near-zero IDF weight, SQLite FTS5 still scans and scores every posting entry for each such term, adding tens to hundreds of milliseconds to `S1` (budget: `≤ 30 ms` p95 warm).
   - Pruning ultra-high-DF terms **at query time only** (never at index time) on pure unquoted `OR` queries — using a language-agnostic, corpus-adaptive high-DF set cached in memory via `fts5vocab` — eliminates those full-corpus posting scans in ~50 ns per term while keeping exact phrases, Boolean queries, identifiers, and all-stopword queries 100% faithful.

2. **Unicode NFC normalization is incomplete outside extraction and query parsing.**
   - `seeky-extract/src/normalize.rs` and `seeky-search/src/query/normalize.rs` already normalize extracted text and user queries to NFC, but three boundaries still allow NFD-decomposed characters (common on macOS APFS/HFS+ filenames and some PDFs/OCR engines) to cause silent misses:
     - `files.title` / `files.rel_path` vs `db::filename_files` (`instr(lower(f.title), ?)` does byte-exact substring matching, so an NFC query misses an NFD filename);
     - OCR-transcribed passages before `CommitOcrPassages` (must be NFC-normalized consistently with extracted passages);
     - `crates/seeky-store/src/bm25.rs` (`term_frequency` and `terms` must handle NFC-normalized and diacritic-folded tokens identically to FTS5 `unicode61 remove_diacritics 2`).

**Goal:** Cut natural-language `S1` lexical p95 latency on large corpora by skipping high-DF terms in O(1) on unquoted FTS5 `OR` queries with zero index changes and zero quality regression (`Q1`/`Q2` and WP-1.8 smoke gate intact), and guarantee consistent Unicode NFC normalization across filenames, OCR passages, queries, and Rust-side BM25 scoring.

## Scope and non-scope

- **In scope:**
  - New **ADR-0070** recording query-time high-DF pruning (threshold, safety floor, language-agnostic `fts5vocab` cache) and reaffirming no index-time stopword removal or stemming.
  - Amendments to `SPEC-0006` and `SPEC-0010` for the high-DF pruning contract and NFC boundary guarantees.
  - Read-only `fts5vocab` high-DF term cache on `StoreInner` (refreshed lazily when a lexical instance's unit count crosses the minimum corpus size or grows by ≥ 20%, zero extra SQL queries on the hot search path).
  - Query-time high-DF pruning in `crates/seeky-store/src/db.rs` (`bm25_filtered` and `bm25_filtered_with`) strictly for pure unquoted `OR` expressions with `>= 2` terms, always retaining at least 1 term (and falling back to the unmodified query if all terms exceed the threshold).
  - End-to-end Unicode NFC normalization audit and fixes across `files.title` / `filename_files`, OCR passage ingestion, and `crates/seeky-store/src/bm25.rs` (`terms`, `fold_token`, `term_frequency`).
  - Benchmark report sweeping `df_ratio` thresholds (`0.30`, `0.50`, `0.70`) on `sdc-smoke` + `sdc-s` / `mldr-pt` / `beir-scifact` `dev` splits (`S1` p50/p95 + `Q1`/`Q2` paired CIs).
- **Not in scope (including registered future intention):**
  - **Index-time stopword removal or stemming** — permanently rejected for the default hybrid FTS5 index (breaks phrases, harms multilingual precision, hurts neural inputs).
  - **Light plural/inflection handling (registered future intention):** Portuguese has richer inflection than English (`contrato`/`contratos`, `rescindir`/`rescisão`), which can matter in lexical-first mode (`ADR-0018`, before semantic embeddings finish). Intentionally deferred from this plan; if future lexical-only or hybrid evaluations show a significant gap on `pt`/`en` slices, it will be evaluated in a separate, benchmark-gated plan (e.g., query-side gentle plural expansion or per-language Tantivy analyzer routing per ADR-0030) without breaking exact-match precision.
  - Schema migrations or FTS5 table rebuilds (this plan makes **zero** on-disk schema changes).
  - UI, Tauri command, or dense-vector changes.

## Approach and rejected alternatives

### 1. Language-agnostic query-time high-DF pruning via cached `fts5vocab`

- **Cache construction (`crates/seeky-store/src/high_df.rs`):**
  - Verify bundled SQLite in `rusqlite` exposes the `fts5vocab` virtual table module (`CREATE VIRTUAL TABLE temp.vocab USING fts5vocab(lexical_fts_<n>, 'row')` — or an on-demand read-only temp query on a reader connection; because `temp` virtual tables require write access to `temp` even on `query_only=ON`, verify whether `query_only=ON` permits `temp` virtual tables or whether the store refreshes the high-DF set on the writer connection / a dedicated read-only check during idle/startup and publishes `Arc<HashSet<String>>` to readers).
  - Query: `SELECT term FROM <vocab> WHERE doc >= ?1` where `threshold = (total_passages as f64 * df_ratio).ceil() as i64`, active only when `total_passages >= MIN_PASSAGES_FOR_PRUNING` (provisional `1_000`, so tiny/smoke corpora are unaffected unless explicitly tested with a lower test threshold).
  - Store `Arc<HighDfTerms>` (`instance_id`, `units_at_build`, `terms: HashSet<String>`) in a lock-free/short-`RwLock` map on `StoreInner`. Refresh only when `current_units >= 1_000` and `|current_units - units_at_build| * 5 >= units_at_build` (≥ 20% corpus growth) or on generation promotion.
  - Because `fts5vocab(..., 'row')` reads only the compact term dictionary B-tree, refreshing takes a few milliseconds and holds **~20–100 terms** (< 10 KB RAM).
- **Query-time pruning (`crates/seeky-store/src/bm25.rs` + `db.rs`):**
  - Only eligible when `bm25::terms(query)` succeeds (guarantees the expression is a pure flat `"t1"* OR "t2"* ...` list — never `AND`, `NOT`, `NEAR`, quoted multi-word phrases, or identifier-required `(...) AND (...)` expressions!).
  - Require `terms.len() >= 2`.
  - Filter out terms whose folded text is in `high_df.terms` (for prefix terms `"t"*`, prune only if `"t"` itself is in `high_df.terms` and length `<= 4`, or exact term match — never accidentally prune a rare content prefix like `"contract"*`!).
  - **Fallback invariant:** If pruning would leave `0` terms (e.g., `"to be or not to be"`), keep the **original unmodified query** so search never silently drops results.
  - Apply identically to both `bm25_filtered` (stock FTS5 `bm25()`) and `bm25_filtered_with` (`ADR-0046` custom `k1`/`b`).

**Rejected alternatives:**
- *Index-time stopword list in FTS5:* Breaks exact phrase search (`ADR-0055`), fails on cross-language collisions (`no`, `do`, `as`, `os`), requires schema/rebuild, and saves negligible disk.
- *Hardcoded static `pt`/`en` stopword list at query time:* Fails on other languages (`es`, `fr`, `de`, `P5`) and misses corpus-specific boilerplate terms (e.g., `"confidential"` or `"clausula"` appearing in 80% of a user's legal folder). Corpus-adaptive `df_ratio` handles every language and domain automatically.
- *Computing `SELECT COUNT(*) FROM fts WHERE fts MATCH ?` per term at query time:* Forces SQLite to scan the entire postings list of every stopword on every query, making `S1` *slower* instead of faster.

### 2. End-to-end Unicode NFC normalization

- Reuse a single pure-Rust NFC normalizer (either the existing `seeky-search::query::normalize::nfc` / `seeky-extract` helper promoted to a tiny zero-extra-dep helper or `unicode-normalization` if license-checked via `ADR-0022` — note `unicode-normalization` is MIT/Apache-2.0 and already used transitively in `Cargo.lock`; `seeky-core` keeps its `serde`+`thiserror`-only dependency limit per `SPEC-0001-R14`, so NFC stays in `seeky-store`, `seeky-extract`, and `seeky-search`).
- Normalize:
  1. `files.title` on ingest (`writer.rs` / `indexer.rs`) and `filename_terms()` on query (`db.rs`) to NFC so macOS NFD filenames always match NFC queries (without altering `files.path`, which must preserve exact OS filesystem bytes for `open_file`).
  2. OCR-transcribed passage text before `CommitOcrPassages` (`seeky-engine` OCR lane).
  3. `bm25::terms` and `bm25::term_frequency` (`crates/seeky-store/src/bm25.rs`): NFC-normalize and fold both `term.text` and passage tokens, handling combining marks cleanly.

## Waves

### Wave 1 — ADR-0070, Spec Amendments, and `fts5vocab` Feasibility Verification

- [x] S1.1 Write and get accepted **ADR-0070** (query-time high-DF pruning on unquoted FTS5 `OR` queries; index-time stopwords/stemming explicitly kept off; future light plural/inflection intention recorded); update `docs/adr/README.md`.
- [x] S1.2 Amend **SPEC-0006** (cached high-DF term set per lexical instance, NFC title/BM25 boundaries) and **SPEC-0010** (query-time high-DF pruning invariants: pure unquoted `OR` only, `>= 2` terms, never prunes to empty, never alters quoted phrases/Boolean/identifiers).
- [x] S1.3 Verify `fts5vocab` availability in bundled `rusqlite` and whether `query_only=ON` allows `temp` virtual tables (or confirm writer-side/dedicated refresh path); add unit test proving `fts5vocab` reads exact per-term document frequencies without scanning postings.

**Acceptance:** ADR-0070 accepted; SPEC-0006 and SPEC-0010 amended; `fts5vocab` query path verified in a hermetic unit test on bundled SQLite.
**Tests:** `fts5vocab_reports_exact_term_document_frequencies` (unit, `seeky-store`); `python tools/spec-tests/spec_tests.py --check`.

### Wave 2 — Cached High-DF Term Set and Query-Time `OR` Pruning

- [x] S2.1 Implement `crates/seeky-store/src/high_df.rs`: `HighDfCache` stored on `StoreInner` holding `Arc<HashSet<String>>` per lexical `instance_id`, populated from `fts5vocab` when `units >= MIN_PASSAGES_FOR_PRUNING` (`1_000`, configurable in tests) and refreshed lazily on ≥ 20% growth or generation promotion.
- [x] S2.2 Implement `prune_high_df_or_query(query: &str, high_df: &HashSet<String>) -> Cow<'_, str>` in `crates/seeky-store/src/bm25.rs`: prunes only pure flat unquoted `OR` terms (`>= 2` terms), skips prefix terms > 4 chars unless exact-matched, never touches phrases/`AND`/`NOT`/identifiers, and falls back to the original query when every term is high-DF.
- [x] S2.3 Wire `prune_high_df_or_query` into `db::bm25_filtered` and `db::bm25_filtered_with` (`crates/seeky-store/src/db.rs` / `index.rs`) and add a `tracing` debug field (`pruned_terms`) with zero query text (preserving `SPEC-0006-R13` redaction).
- [x] S2.4 Add unit, property, and scale microbenchmark tests covering all pruning invariants and measuring `S1` speedup on a 100k–200k passage synthetic corpus with high-DF boilerplate/function words.

**Acceptance:** High-DF unquoted `OR` terms are pruned in O(1) at query time with zero extra SQL queries per search; phrases, Boolean queries, identifiers, single-term queries, and all-high-DF queries are byte-identical to before; microbenchmark proves significant `S1` reduction on multi-term natural-language queries.
**Tests:** Written first:
- `high_df_pruning_skips_common_or_terms_when_content_terms_remain` (unit, SPEC-0010)
- `high_df_pruning_keeps_all_terms_when_every_term_is_high_df` (unit, SPEC-0010)
- `high_df_pruning_never_alters_phrases_boolean_or_identifiers` (unit + proptest, SPEC-0010)
- `high_df_cache_refreshes_on_corpus_growth_and_generation_switch` (integration, SPEC-0006)
- `high_df_pruning_microbenchmark` (`#[ignore]` release bench in `seeky-store`)

### Wave 3 — End-to-End Unicode NFC Normalization Hardening

- [x] S3.1 Audit and unify Unicode NFC normalization across `seeky-store` (`files.title` on commit, `db::filename_terms` on query — keeping `files.path` raw OS bytes for `open_file`), `crates/seeky-store/src/bm25.rs` (`terms` + `fold_token` + `term_frequency`), and OCR passage ingestion (`seeky-engine`).
- [x] S3.2 Add regression and property tests proving NFD-decomposed Portuguese/European filenames, OCR passages, and queries match identically to their NFC equivalents across `SqlFilenameIndex`, `SqliteLexicalIndex` (stock and custom BM25 `k1`/`b`), and snippet highlighting.

**Acceptance:** NFD and NFC forms of Portuguese/Latin filenames, passages, OCR text, and queries produce identical search hits and BM25 scores; `files.path` remains exact OS bytes so opening files on macOS/Windows/Linux never breaks.
**Tests:** Written first:
- `nfd_filename_matches_nfc_query_and_preserves_os_path` (integration, `seeky-store`)
- `nfd_ocr_passage_normalizes_to_nfc_before_commit` (integration, `seeky-engine`)
- `custom_bm25_matches_uppercase_diacritics_and_nfd_text` (unit + proptest, `seeky-store`, ADR-0046)

### Wave 4 — Benchmark Sweep, Verification, and Closeout

- [x] S4.1 Run `seeky-bench` sweep of `df_ratio ∈ {0.30, 0.50, 0.70}` (and `off` baseline) on `sdc-smoke`, `sdc-s`, `mldr-pt`, and `beir-scifact` `dev` splits, plus the synthetic 190k `S1` microbenchmark; commit report at `docs/benchmarks/results/2026-12-05-lexical-query-pruning/report.md` and lock the winning `df_ratio` in ADR-0070. `mldr-pt` (213,655 chunks) and `beir-scifact` were materialized and verified; `0.50` is exactly equal to off on both. The semantic/model-dependent hybrid arm remains queued in `docs/plans/maintainer-queue.md`.
- [x] S4.2 Run the full `AGENTS.md` §5 hardware-free green suite, update `CHANGELOG.md` under `Unreleased`, queue any physical T1 verification in `docs/plans/maintainer-queue.md`, and mark the plan `done`.

**Acceptance:** Benchmark report proves `S1` improves on multi-term queries with no `Q1`/`Q2` regression (WP-1.8 smoke gate drop ≤ 1.0); all `AGENTS.md` §5 checks green.
**Tests:** Full `AGENTS.md` §5 suite + committed benchmark report.

## Affected files and modules

- **Governance & docs:**
  - `docs/adr/0070-query-time-high-df-lexical-pruning.md` (new), `docs/adr/README.md`
  - `docs/specs/SPEC-0006-storage-index-backends-and-generations.md`, `docs/specs/SPEC-0010-ranking-and-retrieval-pipeline.md`, `docs/specs/README.md`
  - `docs/benchmarks/results/2026-12-05-lexical-query-pruning/report.md`, `CHANGELOG.md`, `docs/plans/maintainer-queue.md`
- **Store (`seeky-store`):**
  - `crates/seeky-store/src/high_df.rs` (new: `fts5vocab` reader & cached `Arc<HashSet<String>>`)
  - `crates/seeky-store/src/bm25.rs` (`prune_high_df_or_query`, NFC + folded `terms`/`term_frequency`)
  - `crates/seeky-store/src/db.rs` (`bm25_filtered`, `bm25_filtered_with`, `filename_terms`)
  - `crates/seeky-store/src/index.rs`, `lib.rs`, `writer.rs` (NFC `files.title`, `HighDfCache` wiring)
  - `crates/seeky-store/tests/*`
- **Engine (`seeky-engine`):**
  - `crates/seeky-engine/src/indexing/ocr.rs` (or OCR commit boundary: NFC normalize OCR passage text)
  - `crates/seeky-engine/tests/*`

**Public contracts changed (AGENTS.md §4.2):** None. No schema change, no Tauri command/event change, no `seeky-core` trait signature change.

## Risks and rollback

| Risk | How it shows | Mitigation / Rollback |
|---|---|---|
| **`query_only=ON` rejects `CREATE VIRTUAL TABLE temp.vocab`** | SQLite error on reader connection | Refresh `HighDfCache` on the writer actor (or via a dedicated read-only check on open/idle) and publish immutable `Arc<HashSet<String>>` to readers. Verified first in `S1.3`. |
| **Over-pruning lowers recall on short queries** | `Q1`/`Q2` drop in Wave 4 sweep | Restrict to pure unquoted `OR` with `>= 2` terms, never prune to 0 terms, sweep `df_ratio ∈ {0.30, 0.50, 0.70}` on `dev`, and default conservatively (`0.50`). |
| **Altering `files.path` breaks opening NFD files on macOS** | `open_file` returns NotFound | Normalize `files.title` and `filename_terms()` to NFC only; **never** mutate `files.path`. |
| **Rollback** | Any latency or quality regression | Set `df_ratio = 1.0` (disables pruning) or revert the branch; zero schema or index migration needed. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Can `query_only=ON` readers create `temp` `fts5vocab` virtual tables, or must `HighDfCache` refresh on the writer connection? | (A) Reader `temp` table; (B) Writer-side refresh published as `Arc<HashSet<String>>` | Test in `S1.3`; (B) is cleaner anyway because it runs once per 20% corpus growth rather than per reader | S2.1 |
| 2 | Should `seeky-store` depend directly on `unicode-normalization` (MIT/Apache-2.0, already in `Cargo.lock`) or share a small internal NFC helper? | (A) Direct `unicode-normalization` dep in `seeky-store`; (B) Internal helper | (A) `unicode-normalization` is complete UAX #15 NFC, zero `unsafe`, permissive license, and avoids partial Latin-only tables | S3.1 |

## Decisions

### D1 — Defer light plural/inflection handling to a future benchmark-gated plan (2026-12-05)

- By: maintainer direction (2026-12-05)
- Options: (A) Include Portuguese/English light plural or stemmer handling in this plan; (B) Keep this plan focused on zero-risk query-time high-DF pruning + NFC normalization and register inflection handling as a future benchmark-gated candidate.
- Chosen: (B), because hybrid dense retrieval (`bekko-a8m`) already covers most morphological variation, while index-side stemming regressed `-3.1` nDCG@10 in ADR-0030; isolating query-time high-DF pruning and NFC normalization delivers immediate `S1` and cross-platform correctness gains with zero index rebuilds.
- Revert: Draft a follow-up plan for query-side plural expansion or Tantivy per-language routing once hybrid `pt`/`en` bake-off data shows a statistically significant gap.

## Log

- 2026-12-05 — llm:gemini — plan drafted on `main` (status `draft`, awaiting approval).
- 2026-12-05 — llm:deepseek-v4.1-flash-fast — approved by maintainer directive (implement in full) with a delegated acceptance review (ADR-0029); branch `plan/2026-12-05-lexical-query-pruning-and-nfc` opened and work started.
- 2026-12-05 — llm:deepseek-v4.1-flash-fast — S1.1/S1.2: ADR-0070 accepted and SPEC-0006 v0.12 (R44/R45) plus SPEC-0010 v0.5 (R63) amended (`4a55ddc`).
- 2026-12-05 — llm:deepseek-v4.1-flash-fast — S1.3/S2/S3: `fts5vocab` verification and query-only reader probe; writer-refreshed `HighDfCache`, `prune_high_df_or_query` in both BM25 paths, NFC title/filename/BM25/OCR boundaries, unit + property + integration tests, and the 190k release microbenchmark (`fcd62fb`, `4b10b6a`). The query-only probe proves SQLite rejects the temp virtual table, so the refresh runs on the writer connection.
- 2026-12-05 — llm:deepseek-v4.1-flash-fast — S4.1: clean-tree sweep on `sdc-smoke` (40 queries) and `sdc-s` (322 queries) with `df_ratio ∈ {0.30, 0.50, 0.70, off}`; `0.50` keeps smoke top-10 identical and measures `sdc-s` nDCG@10 −0.035 points [−0.104, 0.000], instant p50 15.473 → 13.969 ms (−9.7 %), p95 flat inside S1. The 190k microbenchmark measures 91.9× fewer postings. Report committed at `docs/benchmarks/results/2026-12-05-lexical-query-pruning/report.md`; ADR-0070 keeps `0.50`.
- 2026-12-05 — llm:deepseek-v4.1-flash-fast — S4.2: full AGENTS §5 hardware-free suite green (fmt, clippy both feature sets, workspace tests, deny, spec-tests, plan checks, Python tools, npm build/format/theme/i18n/unit); CHANGELOG updated; the `mldr-pt`/`beir-scifact` + semantic Q1/Q2 sweep queued for a T1 host. Plan done.
- 2026-12-05 — llm:deepseek-v4.1-flash-fast — review correction: S4.1 was not complete because the original plan requires `mldr-pt` and `beir-scifact`. Reopened the plan; materialized and verified both pinned datasets (`dataset_fetch verify`, fingerprints `471e4f47…` and `07305042…`); running the lexical sweep now. The semantic/model arm remains queued.
- 2026-12-05 — llm:deepseek-v4.1-flash-fast — S4.1 complete: `mldr-pt` dev (200 queries, 213,655 chunks) and `beir-scifact` dev (809 queries) swept at `{off, 0.30, 0.50, 0.70}`. `0.50` is exactly equal to off on every metric; `0.30` moves nDCG@10 by −0.250 points (`mldr-pt`, CI [−0.750, 0.000]) and −0.086 points (`beir-scifact`, CI [−0.246, +0.033]); `0.70` is also equal to off. Report and ADR evidence updated; only the semantic hybrid arm remains queued. Plan done.
- 2026-12-27 — llm:claude-opus-5-6 — The queued arm with the embedding model is answered by step S4.8 of plan
  `2026-12-25-search-ranking`: the fit of the new score ran with and without the limit, and it stays.
