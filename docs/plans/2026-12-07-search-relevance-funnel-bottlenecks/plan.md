# Search Relevance Funnel Bottlenecks — Identifier, Cross-Language/Mixed, and Filename Scoring

- **Status:** approved
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-07
- **Updated:** 2026-12-07
- **Branch:** `plan/search-relevance-funnel-bottlenecks`
- **Records:** `ADR-0083` (proposed; supersedes `ADR-0054` class-weight table, amends `ADR-0081` if `rerank.documents` changes, updates `ADR-0031` filename default path), `SPEC-0006` (R23), `SPEC-0010` (R15, R42, R43, R49, §5.2)

## Current state

- **Next:** Ready to start: claim `S1.1` on branch `plan/search-relevance-funnel-bottlenecks` and author `docs/adr/0083-relevance-funnel-identifier-mixed-and-filename-scoring.md`.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-search -p seeky-store && python tools/plan-status/plan_status.py --check && python tools/spec-tests/spec_tests.py --check`
- **Notes for the next agent:**
  - Never tune on or evaluate against the sealed `test` split (`ADR-0047`); all sweeps use `sdc-v3` `dev` (168 queries, 8,950 docs / 8,344 chunks), `sdc-smoke-v1` `dev` (40 queries), and `sdc-context-dev`.
  - Baseline on `main` (`10a2d20`) with `hs-rerank-1` (`10×1`, `token_budget = 512`, `10:1` post-rerank `Reaggregate`, `S6 = 500 ms`): overall `sdc-v3` dev nDCG@10 = `54.87`, MRR@10 = `61.34` (`exact_identifier = 76.53`, `filename_partial = 21.15`, `cross_language = 35.07`, `conceptual = 49.89`, `exploratory = 58.68`, `known_item = 72.95`, `needle_in_haystack = 57.61`).
  - Any change to `RankingConfig::default()` updates `DEFAULT_CONFIG_HASH` in `crates/seeky-core/src/ranking.rs` and requires `smoke-rebaseline: ADR-0083` in the PR body plus the `smoke-rebaseline` label (`.github/workflows/smoke-gate.yml`).

## Context and goal

Following the `ADR-0081` rerank reaggregation fix and commit `10a2d20` (parentheses plain-group fix + `Refined`-aligned rerank candidate selection), a Staff Search Relevance recall-funnel and per-query failure audit on `sdc-v3` `dev` (168 default-configuration queries, 8,950 documents) identified **three structural retrieval and ranking bottlenecks** that account for the majority of remaining preventable relevance loss:

1. **`exact_identifier` (`nDCG@10 = 76.53`, `Hit@1 = 62.9%` vs `Hit@10 = 85.7%`, 13/35 queries not Hit@1):**
   - **Bug A — Hard `AND` on optional context words (`crates/seeky-search/src/query/mod.rs:273-275`):** `lexical_query_for` joins non-identifier context terms (`optional`) with the required identifier group using `({optional}) AND ({exact})`. Queries such as `numéro <UUID>`, `Nummer <UUID>`, or `αριθμός <UUID>` return **0 FTS5 hits** whenever the document uses a different label (e.g., `"ID:"` or `"UUID:"`), even though `"<UUID>"` alone matches the single ground-truth document uniquely (4/13 misses are total misses from this bug).
   - **Bug B — `Identifier` RRF weight inversion (`ADR-0054`, `crates/seeky-core/src/ranking.rs`):** `QueryClass::Identifier` uses `dense = 1.0, lexical = 1.0, filename = 0.1` (`k = 60`). Any document at `dense #1 + filename #1` accumulates `1.1 / 61 = 0.01803`, strictly outranking the **only** exact lexical identifier match (`1.0 / 61 = 0.01639`) whenever the exact match falls outside dense top-K. This caused 8/13 `exact_identifier` misses (e.g., `CT-2020-*` and `CT-2019-*` codes pushed to rank #2–#3 behind a generic contract matching the year).

2. **`cross_language` & `Mixed` stuck in ranks #11–#20 (`nDCG@10 = 35.07`, `Hit@10 = 61.5%` → `Hit@20 = 84.6%` → `Hit@50 = 92.3%`):**
   - Short 2–3 term topical and cross-lingual queries (e.g., `"contract terms confidentiality"`, `"indoor air quality study"`) fall below `conceptual_min_terms = 4` (`crates/seeky-search/src/query/classify.rs:120`) into `QueryClass::Mixed`, which has equal weights `dense = 1.0, lexical = 1.0, filename = 1.0`. Because `lexical + filename` (`2.0`) outvotes single-channel `dense` (`1.0`), cross-lingual dense matches land at ranks #11–#20.
   - `RerankConfig::default().documents = 10` never evaluates ranks #11–#20, even though CPU-only `hs-rerank-1` at `10×1, token_budget = 512` measured `7.48 ms` warm p95 / `123.73 ms` p99 / `162.39 ms` uncached max — leaving ~338 ms of headroom under `S6 = 500 ms` (`ADR-0081`).

3. **`filename_partial` (`nDCG@10 = 21.15`, 7/11 queries not Hit@1, 3 total misses):**
   - As documented in `ADR-0031`, the as-built `sql-filename` backend (`crates/seeky-store/src/db.rs:1187-1252`) executes an ASCII-only `instr(lower(f.title), term) OR instr(lower(f.path), term)` `OR`-disjunction over all 2+ char terms and orders results purely by `f.modified DESC, f.title, p.id`.
   - Any file sharing a single common word (`contrato`, `acordo`, `service`) with a newer or lexicographically earlier `modified` timestamp crowds out the exact filename match before the `cap` limit, and diacritics (`cópia`, `idêntica`, `prestação`) are not folded.

**Goal:** Eliminate all three bottlenecks with principled, zero-new-dependency, hardware-free-tested fixes backed by a CPU-only `seeky-bench` bake-off on `sdc-v3` `dev` and `sdc-smoke-v1` `dev`, achieving statistically significant gains on `exact_identifier`, `cross_language`, `filename_partial`, and overall weighted nDCG@10 / MRR@10 while keeping `S1` (Instant) and `S6 <= 500 ms` (Rerank) budgets green on CPU.

## Scope and non-scope

- **In scope:**
  - Fixing `lexical_query_for` so non-identifier context words around an identifier are never a hard `AND` filter (`crates/seeky-search/src/query/mod.rs`).
  - Re-tuning `QueryClass::Identifier` and `QueryClass::Mixed` fusion weights (and evaluating `conceptual_min_terms` `3` vs `4`) via `seeky-bench` on `dev` splits (`crates/seeky-core/src/ranking.rs`).
  - Benchmarking `RerankConfig.documents ∈ {10, 15, 20}` at `token_budget = 512` on CPU against `S6 <= 500 ms` and adopting the winning depth only if quality improves outside the 95% CI without breaching `S6`.
  - Replacing recency-only `sql-filename` ranking with a diacritic-folding, token-coverage and title-weighted filename scorer (keeping the PoC `modified DESC, title, p.id` deterministic tie-break), benchmarked head-to-head against `trigram-filename` (`crates/seeky-store/src/filename_challenger.rs`) on `sdc-s` (8,950 docs).
  - Authoring `ADR-0083`, amending `SPEC-0006` and `SPEC-0010`, updating `DEFAULT_CONFIG_HASH`, committing the benchmark report, and handling the WP-1.8 `smoke-rebaseline` PR.
- **Not in scope:**
  - Evaluating on or tuning against the sealed `test` split (`ADR-0047`).
  - Adding new third-party dependencies, ML models, or generative/query-expansion features (`P6`, `ADR-0021`, `ADR-0022`).
  - Changing the frozen v1 `search_with` path (`baseline_config`) or its golden tests.
  - Visual/OCR pipeline changes or UI/Tauri command changes.
  - Fixing `mixed_semantic_metadata` synthetic `mtime` normalization in local scratch corpora (test-fixture artifact, not an engine bug).

## Approach and rejected alternatives

### 1. `exact_identifier` — Identifier-only required clause + lexical-dominant `Identifier` fusion

- **Design:**
  - In `crates/seeky-search/src/query/mod.rs` (`lexical_query_for`), when `identifier_groups` is non-empty, emit **only** the required identifier group(s) (or `(exact)` with optional context terms expressed without rejecting identifier-only matches; in FTS5, `exact` alone guarantees 100% recall of the identifier, while BM25 + dense + document-layer coverage naturally reward documents that also contain the context terms).
  - In `FusionConfig` (`QueryClass::Identifier`), elevate `lexical` weight above `dense + filename` (sweep `lexical ∈ {2.0, 3.0, 4.0}`, `dense = 1.0`, `filename ∈ {0.1, 0.25, 0.5}`) so an exact lexical identifier match (`>= 2.0 / 61`) cannot be beaten by `dense #1 + filename #1` (`<= 1.5 / 61`).
- **Rejected alternative:** Making identifier matching a hard post-filter over all channels. Rejected because identifiers that appear only in a filename or scanned/OCR-noisy text would be dropped even when dense or filename channels find them.
- **Rejected alternative:** Changing `quote_and` to a strict FTS5 phrase (`"ct 2020 01951"`). Rejected as primary fix because `CT-2020-01951` already matched uniquely with `"ct" AND "2020" AND "01951"`, and strict adjacency can hurt identifiers formatted with minor punctuation variations; keep as optional diagnostic check only if collisions appear.
- **Binding records changed:** `SPEC-0010` R15 (clarify optional context terms never filter out exact identifier matches), `ADR-0054` (superseded class-weight table via `ADR-0083`).

### 2. `cross_language` & `Mixed` — Dense-tilted `Mixed` weights + CPU-budgeted rerank depth

- **Design:**
  - Sweep `QueryClass::Mixed` weights (`dense ∈ {1.5, 2.0, 2.5, 3.0}`, `lexical = 1.0`, `filename ∈ {0.1, 0.25, 0.5, 1.0}`) and `conceptual_min_terms ∈ {3, 4}` on `sdc-v3` `dev` and `sdc-smoke-v1` `dev`, with pre-registered guardrails: no statistically significant regression on `known_item`, `filename_partial`, or `exact_identifier`.
  - Sweep `RerankConfig.documents ∈ {10, 15, 20}` (`passages_per_doc = 1`, `token_budget = 512`) on CPU-only `hs-rerank-1`. Because `10×1` sits at `7.48 ms` warm p95 / `162.39 ms` uncached max, `15×1` (~240 ms max) and `20×1` (~325 ms max) remain well under `S6 = 500 ms` while bringing `cross_language` ranks #11–#20 into cross-encoder scoring.
  - **Pre-registered adoption rule:** Adopt `documents > 10` only if (a) `S6` p95 <= 500 ms and uncached max <= 500 ms on CPU, and (b) overall weighted nDCG@10 improves with non-negative CI on `sdc-v3` dev and no regression > 0.5 pts on `sdc-smoke-v1` dev.
- **Rejected alternative:** Increasing `passages_per_doc` from 1 to 2. Rejected because doubling passages per document doubles inference cost without expanding document recall beyond rank #10 (where `cross_language` is actually stuck).
- **Binding records changed:** `ADR-0054` (`Mixed` weights), `ADR-0081` / `SPEC-0010` R49 (only if `documents` default changes from `10`), via `ADR-0083`.

### 3. `filename_partial` — Diacritic-folding, coverage-scored filename retrieval

- **Design:**
  - **Primary candidate (Option A — Scored `sql-filename`):** Upgrade `filename_files` in `crates/seeky-store/src/db.rs` (and `crates/seeky-store/src/index.rs`) to compute a deterministic match-quality score in Rust/SQLite with **zero new dependencies and zero external index files**:
    - Fold case and Latin diacritics (sharing the same `fold()` semantics as `filename_challenger.rs`, NFC-normalized, P5-safe no-op for non-Latin scripts).
    - Compute per-candidate score combining: (1) distinct matched query-term coverage (`matched_terms / total_terms`), (2) title-match weight > path-match weight (`title` weighted 2× `path`), (3) exact-stem / full-title substring bonus, and (4) extension match bonus when query ends with a known extension.
    - Keep the exact PoC tie-break (`modified DESC, title ASC, p.id ASC`) whenever scores are equal (`SPEC-0006-R23` deterministic ordering).
    - Emit the normalized positive finite `f32` score through `FilenameIndex::search` instead of a flat constant or rank-only placeholder.
  - **Head-to-head benchmark vs Option B (`trigram-filename`):** Run `seeky-bench` comparing Option A against the existing `trigram-filename` challenger (`ADR-0031` §4) on `sdc-s` (8,950 docs) for `filename_partial` nDCG@10, overall nDCG@10, S1 p95/p99 latency, and RSS.
  - **Decision rule:** Adopt Option A if it closes >= 85% of the quality gap to `trigram-filename` while meeting `S1 <= 30 ms` p95 at 8,950 docs (avoids external-component schema/outbox/rebuild complexity and extra disk footprint); escalate to Option B (`trigram-filename` + `FileChange.modified` amendment per `ADR-0031` §3) only if Option A fails `S1` latency or trails `trigram-filename` by > 5 nDCG@10 points on `filename_partial`.
- **Rejected alternative:** Adopting `fst-filename` (`ADR-0031` already rejected it for 29× higher latency and unmaintained `utf8-ranges` transitive dependency).
- **Binding records changed:** `ADR-0031` (superseded/amended by `ADR-0083` for scored default filename retrieval) and `SPEC-0006` R23 (scored ordering with PoC tie-break).

## Waves

### Wave 1 — ADR-0083 & Spec Amendments

- [ ] S1.1 Write `docs/adr/0083-relevance-funnel-identifier-mixed-and-filename-scoring.md` (status `Proposed`, with pre-registered sweep grids and adoption gates) and add it to `docs/adr/README.md`.
- [ ] S1.2 Amend `docs/specs/SPEC-0010-ranking-pipeline.md` (R15 identifier optional-context contract, R42/R43 class-weighted fusion table notes, §6.1 named tests) and `docs/specs/SPEC-0006-storage-and-indexes.md` (R23 scored filename ordering with PoC tie-break, §6.1 named tests).

**Acceptance:** `ADR-0083` is cleanly linked from `docs/adr/README.md`; all pre-registered sweep grids and adoption gates are documented before any default changes; `python tools/spec-tests/spec_tests.py --check` passes.
**Tests:** `python tools/spec-tests/spec_tests.py --check`, `python tools/plan-status/plan_status.py --check`.

### Wave 2 — Bottleneck #3: `exact_identifier` Lexical Fix & Class Weighting

- [ ] S2.1 Fix `lexical_query_for` in `crates/seeky-search/src/query/mod.rs` so non-identifier context words around an identifier never act as a hard `AND` filter; add failing unit and integration tests first.
- [ ] S2.2 Benchmark `QueryClass::Identifier` fusion weights (`lexical ∈ {2.0, 3.0, 4.0}`, `dense = 1.0`, `filename ∈ {0.1, 0.25, 0.5}`) on `sdc-v3` `dev` and `sdc-smoke-v1` `dev`; record winning weight and unit-test that exact lexical identifier hits outrank `dense #1 + filename #1` noise.

**Acceptance:** `numéro <UUID>`, `Nummer <UUID>`, and `αριθμός <UUID>` return the exact matching document at rank #1; `CT-2020-*` / `CT-2019-*` exact lexical hits outrank non-matching dense+filename candidates; `exact_identifier` `Hit@1` and `nDCG@10` improve on `sdc-v3` `dev` with zero regression on other categories.
**Tests:**
- `identifier_query_with_unmatched_context_word_keeps_exact_identifier_match` (`crates/seeky-search/src/query/mod.rs`, `SPEC-0010-R15`)
- `identifier_lexical_match_outranks_dense_plus_filename_noise` (`crates/seeky-search/tests/identifier_fusion.rs`, `SPEC-0010-R15`, `SPEC-0010-R42`)
- `cargo test -p seeky-search`

### Wave 3 — Bottleneck #1: `cross_language` & `Mixed` Recall + Rerank Depth

- [ ] S3.1 Benchmark `QueryClass::Mixed` weights (`dense ∈ {1.5, 2.0, 2.5, 3.0}`, `lexical = 1.0`, `filename ∈ {0.1, 0.25, 0.5, 1.0}`) and `conceptual_min_terms ∈ {3, 4}` on `sdc-v3` `dev` and `sdc-smoke-v1` `dev`; verify guardrails on `known_item` and `filename_partial`.
- [ ] S3.2 Benchmark `RerankConfig.documents ∈ {10, 15, 20}` (`passages_per_doc = 1`, `token_budget = 512`, CPU-only `hs-rerank-1`) on `sdc-v3` `dev`, `sdc-smoke-v1` `dev`, and `sdc-context-dev`, measuring quality + warm p95 / p99 / uncached max latency against `S6 <= 500 ms`.

**Acceptance:** `cross_language` `nDCG@10` and `Hit@10` improve substantially over the `35.07` baseline on `sdc-v3` `dev` without regressing `known_item` or `exact_identifier`, and CPU rerank latency stays strictly `<= 500 ms` (`S6`).
**Tests:**
- `mixed_class_fusion_promotes_dense_over_single_channel_noise` (`crates/seeky-search/src/fuse/mod.rs`, `SPEC-0010-R42`)
- `rerank_depth_respects_configured_document_limit_and_band_order` (`crates/seeky-search/tests/pipeline.rs`, `SPEC-0010-R49`)
- `seeky-bench eval` on `sdc-v3` `dev` and `sdc-smoke-v1` `dev` (hardware-backed CPU run).

### Wave 4 — Bottleneck #2: Scored Filename Retrieval (`filename_partial`)

- [ ] S4.1 Implement Option A (diacritic-folding, token-coverage + title-weighted scored `sql-filename` with PoC tie-break) in `crates/seeky-store/src/db.rs` and `crates/seeky-store/src/index.rs`, with unit, property, and malformed-input tests written first.
- [ ] S4.2 Run head-to-head `seeky-bench` comparison on `sdc-s` (8,950 docs, `sdc-v3` `dev`) and `sdc-smoke-v1` `dev`: baseline `sql-filename` vs Option A (scored `sql-filename`) vs Option B (`trigram-filename`), checking `filename_partial` nDCG@10, overall nDCG@10, S1 latency (p95/p99), and RSS. Record decision in `Decisions` (and only if Option A misses the gate, add follow-up step `S4.3` to promote `trigram-filename`).

**Acceptance:** `filename_partial` nDCG@10 improves dramatically over `21.15` on `sdc-v3` `dev` (target `>= 60.0`) and improves on `sdc-smoke-v1` `dev`; diacritics (`relatorio` -> `Relatório`, `copia` -> `cópia`) and punctuation (`—`, `()`) match cleanly; equal-score ties preserve the PoC `modified DESC, title ASC, p.id ASC` order; Instant `S1` p95 stays within budget (`<= 30 ms`).
**Tests:**
- `filename_scorer_ranks_higher_term_coverage_above_newer_partial_match` (`crates/seeky-store/src/db.rs`, `SPEC-0006-R23`)
- `filename_scorer_folds_latin_diacritics_and_handles_punctuation` (`crates/seeky-store/src/db.rs`, `SPEC-0006-R23`, `SPEC-0006-R45`)
- `filename_scorer_preserves_poc_tiebreak_for_equal_scores` (`crates/seeky-store/src/db.rs`, `SPEC-0006-R23`)
- `filename_scorer_monotonic_in_matched_term_count_property` (property test in `crates/seeky-store/src/db.rs`)
- `filename_scorer_handles_hostile_and_empty_queries_without_panic` (`crates/seeky-store/src/db.rs`)

### Wave 5 — Combined Bake-Off, Default Adoption, Smoke Re-Baseline & Closeout

- [ ] S5.1 Run combined end-to-end CPU-only `seeky-bench` evaluation (`baseline 10a2d20` vs `Wave 2` vs `Wave 2+3` vs `Wave 2+3+4` both `no-rerank` and `rerank-512`) on `sdc-v3` `dev`, `sdc-smoke-v1` `dev`, and `sdc-context-dev`, with 95% paired bootstrap CIs and latency reports; commit `docs/benchmarks/results/2026-12-07-relevance-funnel-bakeoff/report.md`.
- [ ] S5.2 Adopt winning defaults in `crates/seeky-core/src/ranking.rs` (update `DEFAULT_CONFIG_HASH`), finalize `ADR-0083` (`Status: Accepted` via ADR-0029 review), update `CHANGELOG.md` under `Unreleased`, and run the full `AGENTS.md` §5 green suite.
- [ ] S5.3 Open PR from `plan/search-relevance-funnel-bottlenecks` with `smoke-rebaseline: ADR-0083` in the PR body and the `smoke-rebaseline` label; mark plan `Status: done` once merged.

**Acceptance:** Combined winner beats `10a2d20` baseline on `sdc-v3` `dev` overall weighted nDCG@10 and MRR@10 outside the 95% CI, improves all three target categories (`exact_identifier`, `cross_language`, `filename_partial`) with zero statistically significant regressions on any language slice or category, satisfies `S1 <= 30 ms` and `S6 <= 500 ms` on CPU, and passes all §5 checks + CI.
**Tests:** Full `AGENTS.md` §5 suite (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, `apps/desktop` build/format/theme/i18n/unit checks) + `docs/benchmarks/results/2026-12-07-relevance-funnel-bakeoff/report.md`.

## Affected files and modules

- **Engine / Core:**
  - `crates/seeky-core/src/ranking.rs` — `FusionConfig::default()`, `RerankConfig::default()`, `QueryClassRules::default()`, `DEFAULT_CONFIG_HASH` (public contract: persisted ranking config hash & schema defaults).
  - `crates/seeky-search/src/query/mod.rs` — `lexical_query_for` identifier clause construction.
  - `crates/seeky-search/src/fuse/mod.rs` — unit tests for class-weighted fusion.
  - `crates/seeky-search/tests/identifier_fusion.rs` — identifier regression tests.
  - `crates/seeky-search/tests/pipeline.rs` — rerank depth tests.
  - `crates/seeky-store/src/db.rs` and `crates/seeky-store/src/index.rs` — scored `sql-filename` retrieval and tests.
- **Docs & Benchmarks:**
  - `docs/adr/0083-relevance-funnel-identifier-mixed-and-filename-scoring.md` and `docs/adr/README.md`
  - `docs/specs/SPEC-0006-storage-and-indexes.md` and `docs/specs/SPEC-0010-ranking-pipeline.md`
  - `docs/benchmarks/results/2026-12-07-relevance-funnel-bakeoff/report.md`
  - `CHANGELOG.md`
- **Public contracts & compatibility (`AGENTS.md` §4.2):**
  - No Tauri command, IPC payload, SQLite schema migration, or persisted settings key changes. Existing user `settings.json` files continue to load unchanged.
  - `DEFAULT_CONFIG_HASH` changes when `RankingConfig::default()` updates; no user index rebuild is required because all changes are query-time retrieval/fusion/rerank behavior.
  - WP-1.8 Smoke Gate requires an explicit `smoke-rebaseline: ADR-0083` PR body line and `smoke-rebaseline` label.

## Risks and rollback

- **Risk 1 — Scored `sql-filename` scan latency at 10k+ files:** Scoring candidate rows in Rust/SQLite could exceed `S1 <= 30 ms` if SQL fetches too many rows on common 2-char terms.
  - *Mitigation:* Filter in SQL first (still using the existing `OR` predicate or a fast pre-filter) and benchmark `S1` p95/p99 on 8,950 docs (`sdc-s`); if `S1` approaches 30 ms, cap/optimize SQL scoring or escalate to `trigram-filename` (`S4.3`).
  - *Rollback:* Revert `filename_files` in `crates/seeky-store/src/db.rs` to the recency-ordered SQL query; no schema or on-disk format changes to unwind.
- **Risk 2 — Raising `Mixed.dense` or lowering `conceptual_min_terms` hurts `known_item` / `filename_partial`:** Short 2–3 word queries that are actually filenames without extensions could lose lexical/filename signal.
  - *Mitigation:* Pre-registered guardrail on `known_item` and `filename_partial` across both `sdc-v3` `dev` and `sdc-smoke-v1` `dev`, and Wave 4's scored filename channel gives higher-precision filename hits so smaller filename weights still win when a filename truly matches.
  - *Rollback:* Restore `ADR-0054` `FusionConfig::default()` weights in `crates/seeky-core/src/ranking.rs`.
- **Risk 3 — Raising `rerank.documents` to 15 or 20 breaches `S6 = 500 ms` on slower CPUs (T1):**
  - *Mitigation:* Keep `documents = 10` unless 15/20 stays comfortably below 500 ms with margin (e.g., uncached max <= 350 ms on T2 CPU) and yields a clear CI-positive gain.
  - *Rollback:* Restore `RerankConfig::default().documents = 10`.
- **Risk 4 — Overfitting to `sdc-v3` `dev`:**
  - *Mitigation:* Every lever is grounded in a structural bug/mechanism (not per-query tuning), uses small coarse grids, and must hold on **both** `sdc-v3` `dev` (168 queries) and the independent `sdc-smoke-v1` `dev` (40 queries) without ever touching `test`.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|

*(All open questions resolved at approval: see D1 and D2 below.)*

## Decisions

### D2 — Identifier-only required FTS5 clause for context-bearing identifier queries (2026-12-07)

- By: maintainer
- Options: A: FTS5 `MATCH` requires only the identifier group(s) (BM25/dense/coverage tie-break); B: Two FTS5 queries (strict `AND` with fallback to identifier-only)
- Chosen: Option A, because it adds zero extra FTS5 latency (`P4`), preserves 100% identifier recall when surrounding label words differ (`SPEC-0010-R15`), and lets dense + document-layer coverage break ties if multiple documents share an identifier.
- Revert: Restore `({optional}) AND ({exact})` or switch to two-query fallback in `crates/seeky-search/src/query/mod.rs`.

### D1 — Start Wave 4 with in-place scored `sql-filename` (Option A) benchmarked against `trigram-filename` (2026-12-07)

- By: maintainer
- Options: A: In-place scored `sql-filename` first, head-to-head vs `trigram-filename` on `sdc-s`; B: Promote `trigram-filename` immediately (`ADR-0031` §3)
- Chosen: Option A, because it avoids external-component lifecycle/outbox/disk overhead while staying transactional with SQLite, and still benchmarks head-to-head against `trigram-filename` on `sdc-s` (8,950 docs) with an explicit escalation gate if quality or `S1` latency misses.
- Revert: Revert `filename_files` in `crates/seeky-store/src/db.rs` or escalate to `S4.3` (`trigram-filename`).

## Log

- 2026-12-07 — agent — draft plan written from `sdc-v3` `dev` recall-funnel and per-query failure audit (`10a2d20` baseline).
- 2026-12-07 — maintainer — plan approved (`Status: approved`) with D1 (Option A first) and D2 (single identifier-only FTS5 clause); branch `plan/search-relevance-funnel-bottlenecks` created, implementation not yet started.
