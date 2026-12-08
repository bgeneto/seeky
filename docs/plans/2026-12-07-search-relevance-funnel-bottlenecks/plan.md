# Search Relevance Funnel Bottlenecks — Identifier, Cross-Language, and Filename Scoring

- **Status:** in progress
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-07 (re-draft D3–D8)
- **Updated:** 2026-12-08
- **Branch:** `plan/search-relevance-funnel-bottlenecks`
- **Records:** `ADR-0083` (Accepted, delegated ADR-0029; supersedes `ADR-0031` decision 2 for the progressive default's filename ordering; supersedes the `ADR-0054` Identifier class-weight row only; `ADR-0081` not amended), `SPEC-0006` (R23 amended; new R57 Implemented; R45 was amended on `main` by the direct fix `99353f1`, D10), `SPEC-0010` (R15 clarified, R42 stale default text corrected; new R70 Implemented)

## Current state

- **Next:** `S5.3` merge closeout on PR [#199](https://github.com/bgeneto/seeky/pull/199) (`smoke-rebaseline: ADR-0083`, label `smoke-rebaseline`). All code, tests, specs (`SPEC-0006-R57`, `SPEC-0010-R70`), benchmark reports (`S1.4`, `S4.2`–`S4.5`, `S2.4`, `S2.2`, `S3.3`, `S3.2`, `S3.4`, `S5.1`, `S5.2`), independent ADR-0029 code/spec/benchmark review (0 blocking findings, ADR-0083 Accepted delegated, non-blocking review polish applied), and GitHub Actions CI checks (including `WP-1.8 smoke gate`, `Clippy (default + hw-tests)`, and 3-OS `Compile`) are green. Ready for orchestrator/maintainer merge with the shared-file edits proposed in PR #199 (`CHANGELOG.md`, `docs/adr/README.md`, `docs/specs/README.md`, `docs/plans/maintainer-queue.md`), then setting `Status: done` + `[x] S5.3`.
- **Work in progress:** PR #199 open awaiting review/CI/merge (handed off, `Owner: unassigned` per AGENTS.md §4.7).
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check && python tools/spec-tests/spec_tests.py --check`
- **Notes for the next agent:**
  - `S1.4` (`docs/benchmarks/results/2026-12-07-relevance-funnel-baseline/report.md` §6, raw JSON in `raw-results/s14/`) is now the B0 (`v1`) and `prog` reference for every Wave 2–5 gate (`sdc-v3` dev `prog` 62.77 / weighted 59.12, `v1` 51.80 / weighted 47.49; `sdc-smoke-v1` `prog` 58.71, `v1` 56.17; `sdc-context-dev` `prog` 82.71, `v1` 59.02; T1-emulated cold Instant p95 10.99 ms, Hybrid p95 144.10 ms, Reranked cold p95 839.37 ms with 21/189 eligible emitted).
  - The previously flaky `flat_vector::tests::repeated_opens_reuse_the_same_mapped_snapshot` test was fixed on `main` (`6b53d3f3`, merged here) by scoping `SnapshotCache` invalidation epochs per directory/prefix.
  - On this machine the `seeky-desktop` crate can hit rustc ICEs; `CARGO_INCREMENTAL=0` and `-j 6` with `--exclude seeky-desktop` gives a clean workspace run. CI covers the desktop crate.
  - Execution order is the wave order below. Step ids keep the values first written (D6), so Wave 2 holds `S4.x`, Wave 3 holds `S2.x`, and Wave 4 holds `S3.x`.
  - `RerankConfig.max_pairs` (10) caps `select_pairs` (`crates/seeky-search/src/rerank.rs:53`, SPEC-0010-R44): a depth sweep moves `documents` and `max_pairs` together, or it is a no-op.
  - Reranking is opt-in (`RerankConfig::default().enabled = false`, D-0177). The no-rerank arm is the shipped default and the primary endpoint (D7).
  - The v1 API (`Engine::search` / `search_with` → `search_first_stage` → `baseline_config`) shares the `sql-filename` backend and `lexical_query_for` with the progressive path. Every new behavior is a ranking-config mode that `baseline_config` keeps at the as-built value (D4), so the SPEC-0002 goldens and the B0 baseline do not move.
  - SQLite's built-in `lower()` folds ASCII only (rusqlite `bundled`, no ICU). Since `99353f1` (D10) every filename match folds in Rust with `bm25::fold_into`; never fold in SQL.
  - The as-built filename mode is `Substring` (it was `Poc` in earlier drafts, D10): folded substring match, newest first.
  - New spec rows start as `Open (ADR-0083)` and flip to `Implemented` in the commit that adds their named tests: `spec_tests.py --check` enforces test names only on `Implemented` rows.
  - Never read or tune on `test` (ADR-0047). The tuning set is `sdc-v3` dev; the confirmation sets are never tuned on (D7).
  - Every arm's `seeky-bench` config carries an explicit `ranking` object: a config without one evaluates the frozen v1 path (D9).
  - `seeky-bench --config` accepts a schema-2 `ranking` object, so every arm is a ranking-config JSON; new config fields need serde defaults so committed bench configs keep loading.

## Context and goal

After ADR-0081 and commit `10a2d20`, a recall-funnel and per-query audit of `sdc-v3` dev (168 default-configuration queries; `code_search` excluded) found three bottlenecks. A review of the first draft on 2026-12-07 corrected several of its premises. Every fact below was checked against the code, the bundled SQLite, or the real analyzer (`seeky_search::analyze` with the default `QueryConfig`).

**Baseline** (`S1.4`, [report §6](../../benchmarks/results/2026-12-07-relevance-funnel-baseline/report.md#6-2026-12-07--post-d10--s14-re-baseline-reference-for-b0-and-prog); code at `6b53d3f3` after D9/D10 fixes; `sdc-s` index 8,950 documents / 9,397 passages; `S1.3` pre-D10 figures remain in §§1–4 of the report). The shipped progressive default (`prog`, rerank off) on `sdc-v3` dev: nDCG@10 `62.77` (weighted `59.12`), MRR@10 `69.11`; `exact_identifier 80.82`, `known_item 80.39`, `needle_in_haystack 80.81`, `filename_partial 21.56`, `cross_language 28.13`, `conceptual 45.29`, `exploratory 47.54`, `mixed_semantic_metadata 2.99` (unchanged from `S1.3` on `sdc-v3` and `sdc-context-dev` `82.71`; `sdc-smoke-v1` moved `59.62 → 58.71`). The opt-in rerank (`rr512`) is `63.12` (+0.35 [−0.41, +1.19], a tie; `cross_language 31.98`). The frozen v1 path (B0) is `51.80` (weighted `47.49`; `sdc-smoke-v1` `56.17`, `sdc-context-dev` `59.02`). T1-emulated `sdc-s`, cold, not budget-eligible: Instant p95 `10.99 ms` (down from `30.65 ms` in `S1.3`), Hybrid p95 `144.10 ms`, Reranked cold p95 `839.37 ms` (`21/189` eligible emitted after `d466b205`).

**Query classes of the default-configuration dev queries** (real analyzer):

| Set | Mixed | Identifier | Conceptual | Navigational |
|---|---:|---:|---:|---:|
| `sdc-v3` dev (168) | 1 | 105 | 33 | 29 |
| `sdc-smoke-v1` dev (40) | 0 | 5 | 27 | 8 |
| `sdc-context-dev` (48) | 0 | 1 | 47 | 0 |

### 1. `exact_identifier` (35 queries; Hit@1 22/35, Hit@10 30/35)

- **Bug A — context words are a hard `AND` filter** (`crates/seeky-search/src/query/mod.rs:273-275`): `({optional}) AND ({exact})` returns no lexical hit when the document labels the identifier with a different word. Seven dev queries carry a non-English label (`αριθμός` ×2, `Nummer` ×2, `número` ×2, `numéro` ×1).
- **Bug B — Identifier RRF weights** (`dense 1.0, lexical 1.0, filename 0.1`, ADR-0054): a passage at dense #1 and filename #1 scores `1.1/61` and outranks a lexical-only exact match at `1.0/61` when the exact match is outside the dense top 200. This arithmetic decides what the user sees: the Identifier class stops at Hybrid and never reranks, and the Hybrid emission orders documents by their best fused passage score (`crates/seeky-search/src/pipeline.rs:2229-2245`), not by the document-layer score.
- **Short identifiers lose their prefix:** `E-3123` analyzes to the single key `3123`, because `lexical_keys` drops one-character segments. Four dev queries (`E-3123`, `E-1139`, `E-1241`, `E-2805`).
- **Blast radius:** the Identifier class is 105 of 168 queries, and 77 of them carry context words (`exact_identifier` 7, `known_item` 39, `needle_in_haystack` 31). Any change to the identifier clause or the Identifier weights moves `known_item` and `needle` as much as `exact_identifier`.

### 2. `cross_language` (13 queries; rerank arm Hit@10 8/13 → Hit@20 11/13 → Hit@50 12/13)

- The first draft attributed the loss to the `Mixed` class. In fact 12 of the 13 queries are `Conceptual` (`dense 3.0, lexical 1.0, filename 0.1`); only "contract terms confidentiality" is `Mixed`. Across the three dev sets, 1 of 256 default-configuration queries is `Mixed`, so the `Mixed` row and `conceptual_min_terms` cannot be measured with the current data.
- **Default path (no rerank):** the visible order is the best fused passage score, so the lever is the Conceptual row's lexical weight. A same-language noise passage at lexical #1 and dense #20 (`1/61 + 3/80 = 0.0539`) outranks a cross-lingual passage at dense #1 (`3/61 = 0.0492`).
- **Opt-in rerank path:** relevant documents at fused ranks 11–20 are never scored. `select_pairs` takes `rerank.documents` (10) documents and truncates at `rerank.max_pairs` (10), and SPEC-0010-R44 forbids exceeding `max_pairs`.

### 3. `filename_partial` (11 queries; each query is a file's own name, e.g. `Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf`)

The `sql-filename` backend (`crates/seeky-store/src/db.rs:1187-1252`):

- matches `instr(lower(f.title), term) OR instr(lower(f.path), term)` for every term of two or more characters. This is substring matching, not token matching: `31` matches `131`, `231`, and `310`, and `de` or `ao` match almost every name;
- uses SQLite's ASCII-only `lower()`, so an upper-case accented name never matches (`lower('PRESTAÇÃO') = 'prestaÇÃo'`), and it does not fold diacritics (`relatorio` misses `Relatório`);
- matches the absolute path, so `users`, `documents`, the user's name, and the benchmark checkout path match every file. The golden harness depends on a synthetic `Documents` component (`crates/seeky-engine/tests/common/mod.rs:341`), and ADR-0031 records the resulting cross-machine drift (D-0006). `files.rel_path` already holds the root-relative path;
- orders by `modified DESC, title, p.id` and keeps 40 files, so the named file is crowded out by newer files that share one common term.

The same backend serves the frozen v1 API (`Engine::search` → `search_first_stage` → `baseline_config`, `crates/seeky-search/src/pipeline.rs:106`). SPEC-0010-R1 and SPEC-0006-R23 pin that path and its goldens.

**Goal:** fix the three bottlenecks with no new dependency and no schema migration, decided by pre-registered gates on `sdc-v3` dev and confirmed on held-out sets. Done means: the progressive default improves overall weighted nDCG@10 in the no-rerank arm, with Q2 holding; `S1 ≤ 30 ms` p95 holds on T1-emulated CPU with the filename channel at 100k files; and the v1 path, its goldens, and the B0 baseline (re-measured after D10) are unchanged.

## Scope and non-scope

- **In scope:**
  - A `Scored` mode of `sql-filename`. It reuses the shared Rust fold (every mode folds since D10), matches at token boundaries (numeric tokens exactly), weights term coverage by IDF, ranks the title above the root-relative path, adds full-stem and extension bonuses, and keeps the as-built tie-break. A ranking-config mode selects it, and `baseline_config` keeps `Substring`.
  - Identifier lexical clause modes in which context words never filter. Measured arms: identifier only (`Dropped`), and identifier `AND` (context `OR` identifier) (`Scored`). Identifiers with one-character segments become an FTS5 phrase. `baseline_config` keeps the as-built clause.
  - The Identifier class weights, swept after the scored filename lands.
  - The Conceptual row's lexical weight, which is the cross-language lever in the default path.
  - Opt-in rerank depth, with `(documents, max_pairs)` moved together.
  - Two pre-registered optional arms: an absolute (not min-max) `title` signal with the scored filename, and non-reranked emissions ordered by `document.score` with the post-rerank `p_max 10 : title 1` weights.
  - ADR-0083, the SPEC-0006 and SPEC-0010 amendments and new rows, benchmark reports, `DEFAULT_CONFIG_HASH`, and the smoke re-baseline PR.
  - The measurement tooling this needs: a per-query class column in `seeky-bench eval` output (if absent), and a scored variant plus a synthetic 100k-file scale mode in the `filename-screen` example.
- **Not in scope:**
  - `Mixed` weights and `conceptual_min_terms` (`S3.1` dropped, D8). They cannot be measured on the current dev sets (1 of 256 queries). Follow-up plan: judged short (2–3 word) queries (ADR-0026), then a stopword-insensitive class threshold (for example excluding the ADR-0070 high-DF set through `QueryEnvironment`, so Portuguese queries stop reaching `Conceptual` more easily than English ones, P5).
  - Promoting `trigram-filename` (an external component under ADR-0031 §3). That is a follow-up plan, opened only if `Scored` misses its gate (`S4.2`).
  - The sealed `test` split (ADR-0047); new dependencies, models, or datasets; generative features (P6, ADR-0021); UI or Tauri changes; OCR changes.
  - Any change to the v1 API, `baseline_config`, or the SPEC-0002 goldens (D4).
  - Turning reranking on by default (Q6 is unchanged).
  - The `mixed_semantic_metadata` synthetic `mtime` artifact in local scratch corpora.

## Approach and rejected alternatives

### 0. Common evaluation protocol (pre-registered in ADR-0083 at `S1.1`, D7)

- **Tuning set:** `sdc-v3` dev (168 queries).
- **Confirmation sets**, never tuned on (ADR-0047 §5): `sdc-smoke-v1` dev (40), `sdc-context-dev` (48), and mMARCO pt-en / en-pt dev when `seeky-bench eval` can already run them (`S1.3` records whether it can; no new wiring in this plan).
- **Primary endpoint:** overall weighted nDCG@10 in the no-rerank arm, which is the shipped default. MRR@10 and the rerank-512 arm are reported alongside. Rerank-depth knobs use the rerank-512 arm as primary.
- **Statistics:** the methodology's paired 95% bootstrap CI. A difference inside the CI is a tie, and a tie keeps the current default.
- **Adoption rules:**
  - *Correctness fixes* (identifier clause modes, filename folding and token matching): adopt when Q2 holds on the tuning set and the overall point estimate is ≥ 0 on every set.
  - *Tuning levers* (weights, rerank depth, optional arms): adopt only when the overall CI lower bound is > 0 on the tuning set, Q2 holds on the tuning set, and the overall point estimate is ≥ 0 on each confirmation set.
  - Ties among arms go to the arm closest to the current default.
- **Q2 as written** (methodology §5.5): no category or language slice of the tuning set regresses by more than 2.0 nDCG@10 against the current default. Category deltas on the confirmation sets (n = 5 per category in `sdc-smoke-v1`) are reported but not gated.
- **Small categories:** `exact_identifier` has 35 queries, `cross_language` 13, and `filename_partial` 11. Their gains are reported as point estimates with CIs and are never called significant unless the CI excludes 0.
- **Latency:**
  - Runs use the T1-emulated profile (methodology §4), CPU-only, and are labeled as such.
  - S1 p95/p99 is measured end to end at `sdc-s`, and for the filename channel alone on a 100k-file synthetic table (S1 is defined at `sdc-m` scale).
  - S6 is measured from query submission with the query cache and the rerank score cache cold. The report includes the share of queries whose pairs the S6 remainder cut (`reduced_by_budget > 0`) or skipped (`SkipReason::Budget`).
  - Warm-cache figures are reported but never decide.
  - Physical-T1 confirmation is Open question 1.
- **Disclosure:** every report and ADR-0083 state "decided on `dev` only; no held-out `test` confirmation (ADR-0047)".
- **Sequencing (D5):** the scored filename lands first. It changes the filename ranking that enters RRF for every class, and the `title` signal (post-rerank `Reaggregate`, dedupe canonical choice). The Identifier and Conceptual sweeps then run on top of it.

### 1. Scored filename mode (Wave 2)

- **Plumbing (D4):** a new `FilenameScoring { Substring, Scored }` travels to the backend in `FilenameQuery` (a `seeky-core` trait input, so a public contract) from a new ranking-config field. `baseline_config` sets `Substring`. `Substring` runs the as-built matcher unchanged (Rust-folded since D10), so the goldens, the B0 baseline, and the v1 path do not move. The challenger backends ignore the field.
- **`Scored`:**
  - *Candidates:* one pass over `files` that reads `(id, title, rel_path, modified, ordinal-0 passage)`, with the existing `FileSet` pushdown. There is no SQL prefilter, as in the as-built matcher since D10.
  - *Fold:* NFC, then Unicode lowercase, then strip Latin diacritics. It is `bm25::fold_into`, which the as-built matcher already uses (D10); `filename_challenger::fold` is moved onto it or re-exports it, not copied. Non-Latin scripts pass through unchanged (P5).
  - *Tokens:* the title and every directory segment of `rel_path` are split on non-alphanumerics. A numeric query term matches a name token only when they are equal. An alphabetic term of three or more characters matches equal or prefix tokens. A two-character term matches whole tokens only.
  - *Score:* the IDF mass of the matched query terms divided by the IDF mass of all query terms. This is computed for the title and, at half weight, for the `rel_path` directory segments. Bonuses apply when the folded query stem equals the folded title stem, and when the query's trailing extension equals the file's. IDF comes from the same pass.
  - *Order:* score descending, then the as-built `modified DESC, title, p.id`. Depth and clamp are unchanged (40, at most 200). The emitted score is normalized to `(0, 1]`.
- **Optional arm (`S4.5`):** the `title` signal uses the absolute normalized filename score instead of min-max over the surfaced documents. Under min-max, a single surfaced document gets `1.0` whatever its match quality. This needs a SPEC-0010-R25 amendment, only if adopted.
- **Scale:** one pass is O(files) per query; the as-built `instr` scan is already O(files). It is measured at 100k files on T1-emulated CPU (`S4.4`).
  - Pre-declared fallback if the filename channel's p95 exceeds 30 ms: an in-memory folded name table cached per snapshot (no schema change), then re-measured.
  - If it is still over budget, keep `Substring` as the default and open the `trigram-filename` follow-up plan.
- **Comparison with `trigram-filename`:** channel-only, through `filename-screen`. The challenger is not wired into `IndexBackends` or `seeky-bench` (ADR-0031 §5), and wiring it would be an external-component adoption. The end-to-end comparison is `Substring` against `Scored`.
- **One decision rule** (it replaces the draft's inconsistent "≥ 85% of the gap" and "> 5 points behind" pair). Adopt `Scored` when all three hold:
  - (a) the correctness-fix adoption rule holds end to end;
  - (b) the filename channel alone stays at p95 ≤ 30 ms at 100k files on T1-emulated CPU;
  - (c) on the screen's dev queries, its channel-only nDCG@10 is not below `trigram-filename` with a paired CI that excludes 0.
- **Rejected:**
  - Changing the as-built ranking in place (token/IDF scoring for the v1 path). It moves the v1 order, the goldens, and B0, which violates SPEC-0010-R1 and SPEC-0006-R23. The Unicode fold is different: it is a correctness fix, and it was changed in place for every path (D10).
  - A persisted folded column. It is a schema migration.
  - `fst-filename` (ADR-0031).
- **Records:** SPEC-0006-R23 amended (the default backends keep their order in the `substring` mode; the scored mode is governed by R57). SPEC-0006-R45 was amended on `main` (v0.14, D10): every mode folds in Rust. New SPEC-0006-R57. ADR-0083 supersedes ADR-0031 decision 2 for the progressive default.

### 2. Identifier clause and Identifier weights (Wave 3)

- **Clause modes:** a new `IdentifierContext { Required, Dropped, Scored }` in `QueryConfig`; `Required` is the as-built clause, and `baseline_config` keeps it.
  - `Dropped` (the old D2): the `MATCH` holds only the identifier group(s).
  - `Scored` (D3): `({exact}) AND ({optional} OR {exact})`. Checked on FTS5 with `unicode61 remove_diacritics 2` and 200 rows: `Dropped` returns both identifier-bearing rows with identical `bm25` (−12.76 and −12.76), so the context word no longer ranks anything. `Scored` returns the same two rows and ranks the context-bearing one first (−21.49 against −17.13). The optional group is pruned with the ADR-0070 high-DF set before composition, because an `AND` expression is not eligible for whole-query pruning.
  - In both new modes, an identifier with one-character alphanumeric segments becomes an FTS5 phrase of all its segments (`E-3123` → `"e 3123"`). Longer identifiers keep the `AND` of exact tokens; the first draft's rejection of phrases stands for them.
  - The custom-BM25 path (R34) falls back to stock `bm25()` for these expressions, as it does today for the as-built `AND` form.
- **Weights, after Wave 2:** `lexical ∈ {2, 3, 4}`, `dense 1.0`, `filename ∈ {0.1, 0.25, 0.5}`.
  - Invariant: an exact lexical match at lexical rank `r ≤ 3` outranks any passage surfaced only by dense and filename, that is `w_l / (60 + r) > (1 + w_f) / 61`.
  - Ties among arms go to the smallest lexical weight that satisfies the invariant.
- **Rejected:**
  - A hard post-filter on identifier matches. It drops identifiers found only in a filename or in OCR-noisy text.
  - A two-query fallback. It costs an extra FTS5 round trip (D2).
- **Records:** SPEC-0010-R15 clarified: context words never filter, and the lexical/filename emphasis is realized by the clause and the weight table (the current text says "emphasize filename" while the weight is 0.1). New SPEC-0010-R70 (clause modes). The ADR-0054 Identifier row is superseded only if a sweep is adopted.

### 3. Cross-language and opt-in rerank depth (Wave 4)

- **Conceptual row:** `lexical ∈ {0.5, 0.75, 1.0}` (current `1.0`), with `dense 3.0` and `filename 0.1`. Watch `needle` (13 Conceptual queries in `sdc-v3`), `conceptual`, `exploratory`, and the `sdc-context-dev` `known_item` queries (28 Conceptual).
- **Rerank depth** (rerank-512 arm): `(documents, max_pairs) ∈ {(10, 10), (15, 15), (20, 20)}`, `passages_per_document 1`, `token_budget 512`, `micro_batch 4`. Adoption needs the tuning-lever rule, S6 p95 ≤ 500 ms uncached on T1-emulated CPU, and a budget-cut share ≤ 5%.
- **Rejected:** `passages_per_document = 2`. It doubles inference cost without reaching fused ranks 11–20.
- **Records:** the ADR-0054 Conceptual row and the ADR-0081 / SPEC-0010-R44 / R49 depth defaults change only if adopted.

### 4. Optional arm: non-reranked emissions ordered by document score (Wave 4)

- Today the Hybrid and Refined emissions emit `best.score` and ignore `document.score` (`crates/seeky-search/src/pipeline.rs:2229`); ADR-0081 kept that.
- The arm orders non-reranked emissions by `document.score` with the post-rerank weights (`p_max 10 : title 1`, the others 0), behind a config switch that defaults to the as-built order (`baseline_config` keeps it off). A scored filename can then break ties among near-identical copies, and Hybrid → Reranked use one formula.
- It is adopted only by the tuning-lever rule. If adopted, ADR-0083 amends ADR-0081's "non-reranked emissions unchanged" and SPEC-0010-R24/R49 are reworded.

## Waves

### Wave 1 — Baseline, ADR-0083, and spec amendments (pre-registration)

- [x] S1.3 Re-measure the baseline at the current `main` HEAD:
  - the no-rerank and rerank-512 arms on `sdc-v3` dev, `sdc-smoke-v1` dev, `sdc-context-dev`, and mMARCO pt-en / en-pt dev if `seeky-bench eval` already runs them;
  - results per category and per language slice, with a per-query class column (added to `seeky-bench eval` output if absent) and the index's real document and passage counts;
  - T1-emulated S1 at `sdc-s`, and uncached S6 at depth 10 with the budget-cut share.

  Commit `docs/benchmarks/results/<date>-relevance-funnel-baseline/report.md` with its raw results, and replace the provisional numbers in Context.
- [x] S1.1 Write `docs/adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md` (status `Proposed`). It contains the §0 protocol, every arm and grid, the adoption rules, Q2, the confirmation sets, T1-emulated labeling, the wave sequencing (D5), the v1 freeze (D4), and the supersession and amendment statements for ADR-0031 decision 2, the ADR-0054 rows, and ADR-0081 (conditional). Propose the `docs/adr/README.md` index row in the PR description (AGENTS.md §4.6).
- [x] S1.2 Amend the specs, text only:
  - *SPEC-0010:* R15 clarified; R42's stale "default remains `rrf`" corrected to `query_class_weighted` (ADR-0054); new R70 (identifier clause modes) with status `Open (ADR-0083)`.
  - *SPEC-0006* (`docs/specs/SPEC-0006-storage-index-backends-and-generations.md`): R23 (the default backends keep their order in the `substring` filename mode; the scored mode is governed by R57); new R57 (scored filename mode) with status `Open (ADR-0083)`.
  - Changelog rows and versions in both specs.
  - New test names enter §6.1 only in the commit that adds the test.
- [x] S1.4 Re-measure the baseline after the filename fold fix (`99353f1`, D10). The fix changes the filename channel for accented and upper-case names in every arm, so the `S1.3` numbers no longer describe `main`. Re-run the `S1.3` arms (`v1`, `prog`, `rr512`) on the same sets with the same configs, add the results to the baseline report as a dated section next to the `S1.3` numbers (which stay), and make the new numbers the B0 and `prog` reference for every later gate.

**Acceptance:** the baseline report is committed with both arms and the class column; ADR-0083 is `Proposed` with every gate written before any default changes; `plan_status.py --check` and `spec_tests.py --check` pass.
**Tests:** `python tools/spec-tests/spec_tests.py --check`, `python tools/plan-status/plan_status.py --check`, and `cargo test -p seeky-bench` if the class column is added.

### Wave 2 — Scored filename retrieval behind a ranking-config mode (`S4.x`; runs before the fusion sweeps, D5)

- [x] S4.1 Plumbing and fold:
  - `FilenameScoring` in `seeky-core`: the `FilenameQuery` field, a ranking-config field with a serde default, `baseline_config` → `Substring`, and the config hash;
  - the challenger fold moved onto `bm25::fold_into`;
  - `Substring` keeps the as-built order.

  Tests first:
  - `filename_substring_mode_keeps_the_as_built_order` (`crates/seeky-store`, SPEC-0006-R23);
  - `baseline_config_keeps_substring_filename_scoring` (`crates/seeky-search/src/config.rs`, SPEC-0010-R1);
  - `filename_fold_agrees_with_query_fold_on_latin_fixtures`;
  - `old_ranking_config_without_new_fields_deserializes`.

  `golden_lexical` and `filename_channel_orders_by_whole_seconds_like_the_poc` stay green unchanged.
- [x] S4.3 Implement the `Scored` scorer per Approach §1. Tests first, all SPEC-0006-R57:
  - `filename_scorer_ranks_higher_term_coverage_above_newer_partial_match`;
  - `filename_scorer_numeric_terms_match_whole_tokens_only` (`31` against `131`, `231`, `310`);
  - `filename_scorer_ignores_root_and_user_path_components`;
  - `filename_scorer_folds_latin_diacritics_and_handles_punctuation` (`—`, `()`, `.ext`);
  - `filename_scorer_preserves_as_built_tiebreak_for_equal_scores`;
  - `filename_scorer_keeps_non_latin_names_unfolded`;
  - property `filename_scorer_monotonic_in_matched_idf_mass`;
  - `filename_scorer_handles_hostile_and_empty_queries_without_panic`.
- [x] S4.4 Scale: extend `crates/seeky-store/examples/filename-screen.rs` with `--variant sql-substring|sql-scored` and a synthetic 100k-file mode. Measure the filename channel's p95/p99 at 10k and 100k files, and end-to-end S1 at `sdc-s`, all on T1-emulated CPU. If the channel exceeds 30 ms, apply the pre-declared in-memory folded table and re-measure. Record the result in the plan.
- [x] S4.2 Quality:
  - end-to-end `Substring` against `Scored` on the tuning and confirmation sets, in both arms;
  - channel-only `Scored` against `trigram-filename` through `filename-screen`;
  - apply the single decision rule and record a Decisions entry;
  - commit `docs/benchmarks/results/<date>-scored-filename/report.md`.

  If `Scored` misses, keep `Substring` as the default and record the `trigram-filename` follow-up plan.
- [x] S4.5 Optional arm: absolute `title` signal with `Scored`, adopted only by the tuning-lever rule. If adopted, amend SPEC-0010-R25 and add test `title_signal_uses_absolute_filename_score_when_enabled`. (Not adopted, D13; SPEC-0010-R25 unchanged.)

**Acceptance:**
- `Substring` keeps the as-built order (goldens and the v1 path unchanged).
- `Scored` passes every named test.
- `filename_partial` improves over the `S1.3` baseline in both arms (target nDCG@10 ≥ 60, reported with its CI).
- Q2 holds.
- The filename channel meets S1 on T1-emulated CPU at 100k files, or the fallback or escalation is recorded.

**Tests:** the named tests above, `cargo test -p seeky-store -p seeky-search -p seeky-engine`, and `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings` (the challengers share the trait change).

### Wave 3 — Identifier clause and Identifier weights (`S2.x`)

- [x] S2.1 Implement the `IdentifierContext` modes (`Required` as-built, `Dropped`, `Scored`), including high-DF pruning of the optional group; `baseline_config` keeps `Required`. Tests first:
  - `identifier_query_with_unmatched_context_word_keeps_exact_identifier_match` (`crates/seeky-search/src/query/mod.rs`, SPEC-0010-R15, R70);
  - `baseline_config_keeps_required_identifier_context`;
  - on the real FTS5 through the progressive engine path with an explicit `RankingConfig` (`crates/seeky-engine/tests/identifier_clause.rs`, SPEC-0010-R70): `dropped_identifier_context_keeps_recall_for_foreign_label` and `scored_identifier_context_keeps_recall_and_ranks_context_bearing_document_first`.

  The existing `identifier_query_keeps_context_terms_optional` and `two_identifiers_are_alternatives_not_a_conjunction` keep asserting the `Required` mode; new cases cover the new modes, and nothing is weakened.
- [x] S2.3 Short-identifier phrase in the new modes. Tests first: `short_identifier_segments_form_an_fts5_phrase` (unit) and `single_letter_identifier_phrase_matches_only_the_adjacent_code` (real FTS5: `E-3123` against a document holding `e` and `3123` apart).
- [x] S2.4 Benchmark `Required` against `Dropped` and `Scored` (each with the short-identifier phrase) on the tuning and confirmation sets, with the no-rerank arm primary and `known_item` and `needle` as named guardrails. Record a Decisions entry and the report. (Adopted `IdentifierContext::Scored`, D14.)
- [x] S2.2 Identifier weight sweep on top of the Wave 2 and `S2.4` winners (grid and invariant per Approach §2). Test first: `identifier_lexical_match_outranks_dense_plus_filename_noise`, run end to end through `search_with_ranking_in` with a fake `VectorIndex` added to `crates/seeky-search/tests/identifier_fusion.rs` (SPEC-0010-R15, R42). Record the result. (Adopted `lexical = 2.0, dense = 1.0, filename = 0.1`, D15.)

**Acceptance:**
- The seven foreign-label queries reach the exact document in the lexical channel.
- `exact_identifier` Hit@1 improves (point estimate with CI).
- Q2 holds, including `known_item` and `needle`.
- The v1 path is unchanged.

**Tests:** the named tests above, and `cargo test -p seeky-search -p seeky-store -p seeky-engine`.

### Wave 4 — Cross-language, opt-in rerank depth, and the ordering arm (`S3.x`)

- [-] S3.1 Benchmark `QueryClass::Mixed` weights and `conceptual_min_terms` — dropped: 1 of 256 dev queries is `Mixed` (D8).
- [x] S3.3 Sweep the Conceptual row (`lexical ∈ {0.5, 0.75, 1.0}`, `dense 3.0`, `filename 0.1`), with the no-rerank arm primary. Test first: `conceptual_class_fusion_promotes_dense_over_single_lexical_noise` (`crates/seeky-search/src/fuse.rs`, SPEC-0010-R42). Record the result. (Not adopted, D16; ADR-0054 Conceptual row unchanged.)
- [x] S3.2 Rerank depth `(documents, max_pairs) ∈ {(10, 10), (15, 15), (20, 20)}` on the rerank-512 arm, with uncached T1-emulated latency and the budget-cut share. Tests first:
  - `rerank_depth_moves_documents_and_max_pairs_together` (`crates/seeky-search/src/rerank.rs`: `20×1` selects 20 pairs only when `max_pairs ≥ 20`; SPEC-0010-R44);
  - `rerank_depth_respects_configured_document_limit_and_band_order` (`crates/seeky-search/tests/pipeline.rs`, SPEC-0010-R49).

  Record the result. (Not adopted, D17; ADR-0081 `(10, 10)` default unchanged.)
- [x] S3.4 Optional arm: non-reranked emissions ordered by `document.score` (`p_max 10 : title 1`), behind a switch that defaults to off. Test first: `non_reranked_emission_orders_by_document_score_when_enabled`; the existing order tests stay green with the switch off. Adopt only by the tuning-lever rule. (Not adopted, D18; ADR-0081 and SPEC-0010-R24/R49 unchanged.)

**Acceptance:**
- In the no-rerank arm, `cross_language` improves (point estimate with CI), or the tie is recorded.
- The rerank-arm `cross_language` result is reported.
- At the adopted depth, S6 p95 ≤ 500 ms uncached on T1-emulated CPU, with a budget-cut share ≤ 5%.
- Q2 holds.

**Tests:** the named tests above, and the `seeky-bench eval` runs on the tuning and confirmation sets.

### Wave 5 — Combined confirmation, default adoption, and closeout

- [x] S5.1 Run the pre-declared final configuration from Waves 2–4 once, with no further tuning:
  - the `S1.3` baseline against the final configuration, in both arms;
  - on the tuning and confirmation sets, with 95% paired bootstrap CIs;
  - T1-emulated S1 and uncached S6.

  Commit `docs/benchmarks/results/<date>-relevance-funnel-bakeoff/report.md` with the ADR-0047 statement. (Done: `docs/benchmarks/results/2026-12-07-relevance-funnel-bakeoff/report.md`, compared against both `S1.4` and `S1.3`, plus frozen `v1` parity.)
- [x] S5.2 Adopt the winning defaults:
  - in `crates/seeky-core/src/ranking.rs`, and update `DEFAULT_CONFIG_HASH`;
  - switch tests that relied on the old defaults to explicit configs;
  - flip SPEC-0006-R57 and SPEC-0010-R70 (and any adopted optional rows) to `Implemented`, with their §6.1 test names;
  - take ADR-0083 to `Accepted` (maintainer, or an ADR-0029 delegated reviewer — updated with final evidence and effective supersessions; awaits maintainer/reviewer acceptance on merge);
  - draft the `CHANGELOG.md` `Unreleased` entry (proposed in `S5.3` PR body per §4.6);
  - run the full AGENTS.md §5 suite.
- [~] S5.3 Open the PR from `plan/search-relevance-funnel-bottlenecks`:
  - the body carries `smoke-rebaseline: ADR-0083`, and the PR has the `smoke-rebaseline` label (the smoke gate runs the engine's default `RankingConfig`) — opened as PR [#199](https://github.com/bgeneto/seeky/pull/199);
  - propose the `CHANGELOG.md`, ADR-index, and `maintainer-queue.md` edits in the body (§4.6) — included in PR #199;
  - set `Status: done` once it is merged.

**Acceptance:**
- In the no-rerank arm, the final configuration beats the `S1.3` baseline on overall weighted nDCG@10 with a CI lower bound > 0 on the tuning set, and its point estimate is ≥ 0 on each confirmation set.
- Q2 holds.
- S1 and S6 hold on T1-emulated CPU.
- The v1 path and the goldens are unchanged.
- Every §5 check and CI pass.

**Tests:** the full AGENTS.md §5 suite (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, and the `apps/desktop` build, format, theme, i18n, and unit checks), plus the S5.1 report.

## Affected files and modules

- **`seeky-core`:**
  - `src/ranking.rs`: the `FilenameScoring` and `IdentifierContext` fields, the Identifier and Conceptual rows, `RerankConfig.documents` and `max_pairs`, the optional ordering switch, and `DEFAULT_CONFIG_HASH`.
  - `src/storage.rs`: `FilenameQuery`.
- **`seeky-search`:**
  - `src/config.rs` (`baseline_config` modes);
  - `src/query/mod.rs` (clause modes, short-identifier phrase);
  - `src/retrieve/filename.rs` (passes the mode);
  - `src/fuse.rs` and `src/rerank.rs` (tests);
  - `src/pipeline.rs` (optional ordering arm);
  - `tests/identifier_fusion.rs` (fake `VectorIndex`) and `tests/pipeline.rs`.
  - `examples/query-classes.rs` (per-query class for benchmark breakdowns, `S1.3`).
- **`seeky-store`:**
  - `src/db.rs` (the `Substring` matcher unchanged, plus the scored path);
  - `src/index.rs` (`SqlFilenameIndex`);
  - `src/filename_challenger.rs` (shared fold);
  - `src/bm25.rs` and `src/high_df.rs` (optional-group pruning helper);
  - tests;
  - `examples/filename-screen.rs`.
- **`seeky-engine`:** `tests/identifier_clause.rs` (new). `tests/golden_*.rs` must stay green unchanged; no `src` change is expected.
- **`tools/seeky-bench`:** the per-query class column in `eval` output, if absent.
- **Docs:** ADR-0083; SPEC-0006 and SPEC-0010; the benchmark reports; this plan. `CHANGELOG.md`, `docs/adr/README.md`, and `docs/plans/maintainer-queue.md` are changed through the PR description (§4.6).
- **Public contracts and compatibility (AGENTS.md §4.2):**
  - `FilenameQuery` (a `seeky-core` trait input) gains a field. Every `FilenameIndex` implementation and caller is updated in `S4.1`; the challengers ignore it.
  - `RankingConfig` gains fields with serde defaults, so an old serialized config and the committed `seeky-bench` configs still load (tested).
  - `DEFAULT_CONFIG_HASH` changes at `S5.2`.
  - Unchanged: persisted settings keys, Tauri commands, IPC payloads, and the SQLite schema. There is no index rebuild: filename scoring and the lexical clause are query-time, and `files.rel_path` already exists.
  - The v1 API (`Engine::search` / `search_with`) is unchanged: `baseline_config` keeps `Substring`, `Required`, and the as-built weights.
  - The WP-1.8 smoke gate is re-baselined at `S5.3`.

## Risks and rollback

- **The scored filename scan exceeds S1 at 100k files.**
  - *Mitigation:* measured in `S4.4`, with the pre-declared in-memory folded table; then the `trigram-filename` follow-up plan.
  - *Rollback:* default back to `Substring`. It is a config value, and there is no data to unwind.
- **A clause mode regresses `known_item` or `needle`** (77 context-bearing identifier queries).
  - *Mitigation:* mode-gated arms, named Q2 guardrails, and the `Scored` arm, which keeps context in BM25.
  - *Rollback:* `Required`.
- **A lower Conceptual lexical weight hurts same-language `needle` or `conceptual` queries.**
  - *Mitigation:* Q2 and the confirmation sets.
  - *Rollback:* restore the ADR-0054 row.
- **A deeper rerank breaches S6 on slower CPUs.**
  - *Mitigation:* the uncached T1-emulated measurement and the ≤ 5% budget-cut gate.
  - *Rollback:* `documents = max_pairs = 10`.
- **Overfitting to `sdc-v3` dev.**
  - *Mitigation:* held-out confirmation sets that are never tuned on, small grids, levers tied to a diagnosed mechanism, and the ADR-0047 disclosure.
- **The fold functions diverge** (`normalize::fold`, `filename_challenger::fold`, `bm25::fold_token`).
  - *Mitigation:* one shared filename fold, and `filename_fold_agrees_with_query_fold_on_latin_fixtures`.
- **The `FilenameQuery` change breaks feature-gated code.**
  - *Mitigation:* clippy and tests with `--features hw-tests` and `filename-challenger` in `S4.1`.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | ADR-0031 §3(a) asked for Stage B on a physical T1 before a scored filename index is adopted. May ADR-0083 adopt defaults on labeled T1-emulated S1/S6 evidence, with physical-T1 confirmation queued in `maintainer-queue.md`? | A: T1-emulated now, physical T1 queued; B: wait for a physical T1 run | A: methodology §4 allows labeled T1-emulated runs until a T1 device exists, and ADR-0081 adopted its S6 default on T2 | `S5.2` adoption only |

## Decisions

### D18 — Do not adopt optional arm `S3.4` (non-reranked emissions ordered by `document.score`) (2026-12-07)

- By: antigravity (`S3.4`, [report](../../benchmarks/results/2026-12-07-non-reranked-docscore/report.md))
- Evidence (on top of Waves 2–3 winners `prog-s22-l2-f0p1` / `rr512-s22-l2-f0p1`; decided on `dev` only, ADR-0047):
  - `sdc-v3` dev (`prog` primary): `70.48 → 70.86` (`+0.38 [−0.05, +0.90]`, weighted `64.95 → 65.40`, `+0.45 [−0.08, +1.12]`, MRR `77.23 → 77.03`, Success@1 `75.00 → 74.40`) — statistical tie (CI lower bound ≤ 0).
  - Held-out confirmation (`prog` primary): `sdc-smoke-v1` `60.96 → 64.58` (`+3.62 [+1.08, +6.75]`), **`sdc-context-dev` `82.84 → 77.97` (`−4.88 [−9.15, −1.07]`)** — statistically significant regression caused by min-max `title` weight promoting incidental filename hits over dense-only Conceptual hits.
  - Opt-in `rr512`: tie (`71.16 → 71.24`, `+0.08 [−0.18, +0.47]` on `sdc-v3`).
- Chosen: do not adopt; keep `DocumentConfig::order_non_reranked_by_document_score = false` (default off, `baseline_config` off); ADR-0081 decision 2 and SPEC-0010-R24/R49 remain untouched.
- Revert: none needed.

### D17 — Do not adopt deeper opt-in rerank depth (`S3.2`); keep `(10, 10)` (2026-12-07)

- By: antigravity (`S3.2`, [report](../../benchmarks/results/2026-12-07-rerank-depth/report.md))
- Evidence (on top of Waves 2–3 winners `rr512-s22-l2-f0p1`; decided on `dev` only, ADR-0047):
  - Quality on `sdc-v3` dev (`rr512` primary): `(15, 15)` `71.16 → 71.37` (`+0.20 [−0.36, +0.83]`, weighted `+0.59 [−0.33, +1.62]`, Q2 FAIL `exploratory −2.16`); `(20, 20)` `71.16 → 71.59` (`+0.43 [−0.53, +1.47]`, weighted `+0.89 [−0.70, +2.62]`, `cross_language 31.86 → 36.62` `+4.75 [−4.26, +14.82]`, MRR `79.28 → 78.92`). Both are statistical ties whose CIs include 0.
  - Cold S6 latency & budget-cut share on T1-emulated CPU (`sdc-s`, 504 executions, 189 eligible, `-SkipPowerPlan`, exploratory): `21 / 189` eligible emitted (`88.9%` budget-skipped, > 5% gate) at all three depths, with cold S6 p95 `591.81 ms` at `(10, 10)`, `574.79 ms` at `(15, 15)`, and `620.06 ms` at `(20, 20)` (> 500 ms gate).
- Chosen: do not adopt; keep ADR-0081 `(documents = 10, max_pairs = 10)` opt-in default unchanged.
- Revert: none needed (ADR-0081 and SPEC-0010-R44/R49 untouched).

### D16 — Do not adopt `S3.3` Conceptual lexical weight reduction (failed held-out `sdc-context-dev` confirmation gate) (2026-12-07)

- By: antigravity (`S3.3`, [report](../../benchmarks/results/2026-12-07-conceptual-weights/report.md))
- Evidence (on top of Waves 2–3 winners, vs `S2.2` `Conceptual: dense 3.0, lexical 1.0, filename 0.1`; decided on `dev` only, ADR-0047):
  - `sdc-v3` dev (`prog` primary): `lexical = 0.5` beat both `1.0` (`70.48 → 71.24`, `+0.76 [+0.10, +1.54]`, weighted `64.95 → 66.45`, `+1.50 [+0.33, +2.67]`, `cross_language 27.62 → 36.85`, `+9.23 [+2.17, +16.00]`, Q2 PASS) and `0.75` (`70.85 → 71.24`, `+0.39 [+0.01, +0.83]`).
  - Held-out confirmation (`prog` primary) on selected candidate `lexical = 0.5`: `sdc-smoke-v1` `60.96 → 61.20` (`+0.24`), **`sdc-context-dev` `82.84 → 81.78` (`−1.06 [−3.99, +1.68]`)** — fails the pre-registered ADR-0083 tuning-lever confirmation gate (`point estimate ≥ 0 on every confirmation set`).
  - Per ADR-0047 §5 and ADR-0083 ("Forbidden: tuning on a confirmation set"), we do not back-fit to `0.75` using `sdc-context-dev`.
- Chosen: do not adopt; keep the ADR-0054 Conceptual row (`dense = 3.0, lexical = 1.0, filename = 0.1`) unchanged.
- Revert: none needed (ADR-0054 row untouched).

### D15 — Adopt `Identifier: lexical = 2.0, dense = 1.0, filename = 0.1` as `S2.2` winner (2026-12-07)

- By: antigravity (`S2.2`, [report](../../benchmarks/results/2026-12-07-identifier-weights/report.md))
- Evidence (3×3 grid on top of `FilenameScoring::Scored` + `IdentifierContext::Scored`, vs `S2.4` `l=1.0, f=0.10`; decided on `dev` only, ADR-0047):
  - `prog` (primary): `l=2.0, f=0.10` lifts `sdc-v3` dev macro nDCG@10 `68.72 → 70.48` (`+1.76 [+0.66, +3.08]`), weighted `63.39 → 64.95` (`+1.56 [+0.57, +2.73]`), MRR `74.85 → 77.23`, Success@1 `70.24 → 75.00` (`8/168` changed, all improved). `exact_identifier` reaches `100.00` (`35/35` Hit@1, `+7.38 [+3.16, +12.65]`), `needle_in_haystack 80.81 → 81.64` (`+0.84`), Q2 PASS (`worst slice delta +0.00`).
  - Held-out confirmation (`prog`): `sdc-smoke-v1` `60.96 → 60.96` (`+0.00`), `sdc-context-dev` `82.84 → 82.84` (`+0.00`).
  - Opt-in `rr512`: `sdc-v3` `69.41 → 71.16` (`+1.76 [+0.66, +3.08]`, weighted `64.43 → 65.99`), confirmation sets `+0.00`.
  - Pairwise tie-break: `l=3` and `l=4` are identical to `l=2`; `f=0.25` (`+0.09 [−0.13, +0.40]`) and `f=0.50` (`+0.08 [−0.15, +0.42]`) statistically tie `f=0.10`. By ADR-0083 Decisions 4–5 (ties go to smallest lexical weight and closest to default), `lexical = 2.0, dense = 1.0, filename = 0.1` wins.
- Chosen: adopt `Identifier: lexical = 2.0, dense = 1.0, filename = 0.1` (default flips at `S5.2`, superseding the ADR-0054 Identifier row).
- Revert: restore `Identifier: lexical = 1.0, dense = 1.0, filename = 0.1`.

### D14 — Adopt `IdentifierContext::Scored` as `S2.4` winner (tied with `Dropped` on `dev`, closer to `Required` default) (2026-12-07)

- By: antigravity (`S2.4`, [report](../../benchmarks/results/2026-12-07-identifier-clause/report.md))
- Evidence (on top of `FilenameScoring::Scored`, vs `S4.2` `Required`; decided on `dev` only, ADR-0047):
  - `prog` (primary): `sdc-v3` dev macro nDCG@10 `63.93 → 68.72` (`+4.79 [+2.11, +7.89]`), weighted `60.23 → 63.39` (`+3.17 [+1.14, +5.63]`), MRR `69.57 → 74.85`, Success@1 `64.29 → 70.24` (`11/168` changed, all 11 improved, 0 regressed). `sdc-smoke-v1` `60.96 → 60.96` (`+0.00`), `sdc-context-dev` `82.84 → 82.84` (`+0.00`).
  - Named guardrails & categories: `exact_identifier 84.05 → 92.62` (`+8.57 [+1.05, +17.89]`, Hit@1 `25/35 → 28/35`), `known_item 81.73 → 94.68` (`+12.95 [+4.11, +23.08]`), `needle_in_haystack 80.81 → 80.81` (`+0.00`), `non_latin_non_regression 66.16 → 100.00` (`+33.84`), `other 57.42 → 72.76` (`+15.34`). Q2 PASS (worst slice delta `+0.00`).
  - `rr512` (opt-in): `sdc-v3` `64.61 → 69.41` (`+4.79 [+2.11, +7.89]`, weighted `61.27 → 64.43`).
  - `Dropped` vs `Scored`: exact tie (`0` query differences on all 3 sets and both arms). Per ADR-0083 Decision 4 ("ties between arms go to the arm closest to the current default") and D3, `Scored` wins because it retains context words in BM25 for multi-document identifier tie-breaking while ADR-0070 high-DF pruning strips stopword context terms.
- Chosen: adopt `IdentifierContext::Scored` (with the `S2.3` short-identifier phrase; default flips at `S5.2`).
- Revert: switch `query.identifier_context` back to `Required` (or `Dropped`).

### D13 — Do not adopt optional arm `S4.5` (absolute `title` signal) (2026-12-07)

- By: antigravity (`S4.5`, [report §7](../../benchmarks/results/2026-12-07-scored-filename/report.md#7-optional-arm-s45--absolute-title-signal-not-adopted-d13))
- Evidence (on top of `prog-scored` / `rr512-scored`; decided on `dev` only, ADR-0047):
  - `prog-scored-abstitle` (primary): exact no-op across all three sets (`0/168` on `sdc-v3`, `0/40` on `sdc-smoke-v1`, `0/48` on `sdc-context-dev`; `+0.00 [+0.00, +0.00]`).
  - `rr512-scored-abstitle` (opt-in): `sdc-v3` `64.61 → 64.59` (`−0.03 [−0.10, +0.02]`, `4/168` changed, `filename_partial 24.83 → 24.38`), `sdc-smoke-v1` `61.07 → 60.91` (`−0.16 [−0.67, +0.43]`), `sdc-context-dev` `87.83 → 88.10` (`+0.27 [+0.00, +0.82]`).
- Chosen: do not adopt (fails tuning-lever rule: `prog` CI lower bound is not > 0). Keep `DocumentConfig::absolute_title_signal = false` (default min-max, `baseline_config` pinned `false`, SPEC-0010-R25 unchanged).
- Revert: set `document.absolute_title_signal = true` if a future non-reranked ordering arm makes absolute title scoring beneficial.

### D12 — Adopt `FilenameScoring::Scored` as Wave 2 winner (all three ADR-0083 Decision 5 conditions pass) (2026-12-07)

- By: antigravity (`S4.2`, [report](../../benchmarks/results/2026-12-07-scored-filename/report.md))
- Evidence (against `S1.4` baseline; decided on `dev` only, ADR-0047):
  - **(a) End-to-end correctness-fix rule (`prog` primary):** `sdc-v3` dev macro nDCG@10 `62.77 → 63.93` (`+1.16 [+0.31, +2.15]`, weighted `59.12 → 60.23`); `sdc-smoke-v1` `58.71 → 60.96` (`+2.25`); `sdc-context-dev` `82.71 → 82.84` (`+0.13`). Q2 holds across all categories and language slices (worst delta `−0.52` on `cross_language`/`cross_lingual`; `exact_identifier +3.23`, `pt +2.46`, `non_latin +3.04`). Opt-in `rr512`: `63.12 → 64.61` (`+1.49 [+0.58, +2.54]`).
  - **(b) 100k channel S1 (T1-emulated):** `9.82 ms` p95 (`10.91 ms` p99; budget ≤ 30 ms) with the D11 folded filename table; end-to-end `sdc-s` cold Instant S1 `8.45 ms` p95 (filename `1.09 ms`).
  - **(c) Channel-only vs `trigram-filename`:** statistical tie on both `sdc-smoke` (`55.73` vs `59.54`, `−3.68 [−9.81, +2.25]`) and `sdc-s` / `sdc-v3` (`15.73` vs `16.93` macro, `16.59` vs `17.70` weighted, `−1.25 [−2.76, +0.22]`), after adding exact-token `files.ext` matching so queries naming extensions without a dot (`em pdf`, `in xlsx`) score them (`mixed_semantic_metadata` jumped `3.10 → 25.73` on `sdc-s`, beating `trigram` `23.92`). `sql-scored` is 3.5× faster than `trigram` (`0.90 ms` vs `3.10 ms` p95 on `sdc-s`) with 0 external disk bytes.
  - **Honest note on end-to-end `filename_partial`:** channel-only `filename_partial` jumped `0.17 → 71.18` on `sdc-s` (`0.00 → 100.00` on `sdc-smoke`), but end-to-end `prog` moved only `21.56 → 21.74` (`21.14 → 24.83` in `rr512`), below the aspirational ≥ 60 note, because `Navigational` RRF weights are equal (`1:1:1`) and non-reranked emissions order by `best.score` rather than `document.score`. `S4.5` and `S3.4` test surfacing the `title` signal.
- Chosen: adopt `FilenameScoring::Scored` as the Wave 2 winner (no `trigram-filename` escalation; default flips at `S5.2`).
- Revert: keep `FilenameScoring::Substring` as the default.

### D11 — Apply pre-declared in-memory folded filename table for `Scored` after 100k channel scan hit 60.92 ms p95 (2026-12-07)

- By: antigravity (`S4.4`)
- Measurement (T1-emulated, CPUs 0–7, 12 GiB cap, `-SkipPowerPlan`, `sdc-v3` 168 dev queries × 3 passes, depth 40; not budget-eligible due to host `node`/`node_repl` processes):
  - Uncached SQL scan: 10k `sql-scored` p50 `4.90 ms`, p95 `6.05 ms`, p99 `6.51 ms` (vs `sql-substring` p95 `6.91 ms`); 100k `sql-scored` p50 `50.75 ms`, **p95 `60.92 ms`**, p99 `64.91 ms` (vs `sql-substring` p95 `89.40 ms`). Exceeded the 30 ms channel S1 budget.
  - Pre-declared fallback (ADR-0083 Decision 5): snapshot-pinned `FoldedFilenameTable` keyed by SQLite `commit_seq` (packed folded/raw title arenas, interned folded directories and extensions, zero-false-negative 2-byte prefix Bloom filter per file; cleared on `relieve_memory_pressure()` and `shutdown()`).
  - Re-measured with folded table: 10k `sql-scored` p50 `0.60 ms`, **p95 `0.87 ms`**, p99 `0.95 ms`; 100k `sql-scored` p50 `7.17 ms`, **p95 `10.43 ms`**, p99 `11.63 ms` (nearly 3× under the 30 ms budget).
  - End-to-end `sdc-s` (8,950 files, cold, T1-emulated): Instant S1 p50 `2.61 ms`, **p95 `8.45 ms`**, p99 `10.59 ms` (filename stage p95 `1.09 ms`, vs `10.99 ms` S1.4 `Substring`); Hybrid S2 p50 `30.47 ms`, **p95 `69.56 ms`**, p99 `95.32 ms` (vs `144.10 ms` S1.4).
- Chosen: keep the pre-declared snapshot-pinned `FoldedFilenameTable` for `FilenameScoring::Scored` (no schema change, exact parity with direct SQL scan verified by unit test, snapshot isolation verified across commits).
- Revert: drop `FoldedFilenameCache` and call `db::filename_files_scored` directly in `SqlFilenameIndex`.

### D10 — Reverse D4 for the filename fold: fix SQLite's ASCII-only `lower()` for every path now (2026-12-07)

- By: maintainer (directed), recorded by llm:claude-opus-5-5
- Conflict: D4 kept the as-built filename matcher byte-identical, and the first S1.2 text called it the `poc` mode and recorded that it still folded with SQLite's ASCII-only `lower()`. So `PRESTAÇÃO` would keep missing `prestação` in the v1 path, and in the progressive default until `Scored` was adopted. That is a correctness bug in a shipped product, not a ranking choice to benchmark, and "PoC" is a wrong name for the matcher of published releases.
- Options: A: keep D4 for the fold and fix it only through `Scored`; B: fix the fold in place for every mode as a direct fix on `main`, and keep only the ranking change (token boundaries, IDF coverage, title over path) behind the `Scored` mode
- Chosen: B. Landed on `main` as `99353f1` with the regression test `filename_match_folds_unicode_case_and_diacritics` and SPEC-0006 v0.14 (R45: every filename match folds in Rust). The goldens were unchanged. Filtering in Rust before sorting made the 100k-file filename scan faster than the old SQL (p95 55.4 ms against 129.2 ms in the commit's microbenchmark). The as-built mode is renamed `Substring`, this plan's SPEC-0006 amendment moves to v0.15 and no longer touches R45, and new step `S1.4` re-measures B0 and `prog`, because the `S1.3` numbers predate the fix.
- Revert: none; reverting the fix would reintroduce the bug.

### D9 — Baseline findings: explicit `ranking` in every arm; `S3.2` waits for the rerank cost-estimate fix (2026-12-07)

- By: llm:claude-opus-5-5 (`S1.3`)
- Findings (report §3):
  - A `seeky-bench` config without a `ranking` object evaluates the frozen v1 path, 11.13 points below the shipped progressive default on `sdc-v3`, while its run record names the default ranking hash.
  - Under T1-emulated pinning, the opt-in rerank never emits in `perf`. The rolling per-pair cost is sampled only after inference, and a budget skip happens before inference, so one slow pass can switch reranking off for the rest of the process.
  - The `Navigational` class is exactly `filename_partial` plus `mixed_semantic_metadata`.
  - `sdc-smoke-v1` has 27 Conceptual and 8 Navigational queries (the earlier probe lacked the extension set).
- Options: A: continue as planned; B: require an explicit `ranking` in every arm, take `prog` as the primary baseline, and block `S3.2` until the estimator is fixed by a separate bug fix with its own regression test
- Chosen: B. The plan's primary endpoint is the shipped default (D7), which only an explicit `ranking` measures. S6 for a deeper rerank cannot be measured while the estimator can lock reranking off, and the fix is outside this plan's affected files.
- Revert: none needed for the first rule; `S3.2` unblocks when the fix lands.

### D8 — Drop the `Mixed` sweep; move rerank `documents` and `max_pairs` together (2026-12-07)

- By: llm:claude-opus-5-5 (review of the approved draft)
- Options: A: keep `S3.1` and `S3.2` as approved; B: drop `S3.1` and fix `S3.2`
- Chosen: B. The real analyzer puts 1 of 256 default-configuration dev queries in `Mixed` and 12 of 13 `cross_language` queries in `Conceptual`, so `S3.1` cannot produce benchmark evidence (P7). `select_pairs` truncates at `max_pairs = 10` (SPEC-0010-R44), so `documents ∈ {15, 20}` alone selects the same 10 pairs. The cross-language lever in the default path is the Conceptual row (`S3.3`).
- Revert: restore `S3.1` once a judged `Mixed` query set exists (follow-up plan).

### D7 — Evaluation protocol: no-rerank primary, Q2 as written, held-out confirmation, T1-emulated (2026-12-07)

- By: llm:claude-opus-5-5
- Options: A: the approved draft's gates (rerank-arm baseline, "statistically significant regression", "≤ 0.5 pt on smoke", tuning and confirming on the same sets, latency from warm caches on T2 at 200 documents); B: the §0 protocol
- Chosen: B.
  - Reranking is opt-in (D-0177), so the no-rerank arm is what users get.
  - Methodology §5.5 locks Q2 at 2.0 points per category or slice. "Significant regression" lets a 10-point drop through at n = 11–13, and 0.5 points is noise at n = 40.
  - ADR-0047 §5 requires predeclared candidates and no tuning during confirmation.
  - S1 is defined at T1, `sdc-m` scale, and S6 is defined from query submission. The 7.48 ms figure was a warm-cache p95 on `sdc-smoke` on T2, and the S6-remainder truncation makes "≤ 500 ms" self-fulfilling unless the budget-cut share is reported.
- Revert: a new Decisions entry, before any sweep runs.

### D6 — Step ids keep their first-written values; waves are reordered (2026-12-07)

- By: llm:claude-opus-5-5
- Options: A: renumber every step to match the new wave order; B: keep the ids (plan template rule) and number the waves by execution order
- Chosen: B. The template says step ids never change once written. No step was claimed or committed, so either option is safe for trailers, and B follows the rule. Wave 2 holds `S4.x`, Wave 3 holds `S2.x`, and Wave 4 holds `S3.x`; new steps take new ids (`S1.3`, `S2.3`, `S2.4`, `S3.3`, `S3.4`, `S4.3`, `S4.4`, `S4.5`).
- Revert: none needed.

### D5 — The scored filename lands before the fusion sweeps (2026-12-07)

- By: llm:claude-opus-5-5
- Options: A: Identifier and Mixed sweeps first, filename last (approved order); B: filename first
- Chosen: B. The filename ranking enters RRF for every class, and the filename score feeds the `title` signal (post-rerank `Reaggregate`, dedupe canonical choice). Weights tuned against the recency-ordered matcher would be stale the moment Wave 2 lands.
- Revert: re-run the sweeps in the approved order.

### D4 — Freeze the v1 path with ranking-config modes (2026-12-07)

- By: llm:claude-opus-5-5
- Conflict: the approved plan changed `filename_files` in place while declaring the v1 path and its goldens out of scope. But `Engine::search` → `search_first_stage` → `baseline_config` uses the same `sql-filename` backend and `lexical_query_for`, and SPEC-0010-R1 and SPEC-0006-R23 pin that path. By precedence (AGENTS.md §3), the specs win.
- Options: A: change the shared code in place, amend R1 and R23, and re-capture the goldens; B: new behavior behind `FilenameScoring` and `IdentifierContext` modes, with `baseline_config` keeping the as-built values
- Chosen: B. It is reversible, keeps the B0 reference for Q1, and keeps the goldens. The cost is one additive field on `FilenameQuery` (a public contract, stated under Affected files).
- Revert: remove the modes and change the shared code in place under a spec amendment.

### D3 — Reverse D2: measure `Dropped` against `Scored` instead of fixing on the identifier-only clause (2026-12-07)

- By: llm:claude-opus-5-5
- Options: A: D2 as decided (identifier-only `MATCH`); B: two single-query arms, `Dropped` (D2) and `Scored` = `({exact}) AND ({optional} OR {exact})`, decided by `S2.4`
- Chosen: B. D2's rationale held that BM25 still rewards context terms, but an identifier-only `MATCH` removes them from the expression. On FTS5, `Dropped` scores a context-bearing and a context-free row identically (−12.76 and −12.76), while `Scored` keeps the same recall and ranks the context-bearing row first (−21.49 against −17.13). Both arms keep D2's goals: no extra FTS5 query, and full identifier recall. The change affects 77 queries, not only `exact_identifier`.
- Revert: adopt `Dropped`, which is D2.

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
- 2026-12-07 — llm:claude-opus-5-5 — review of the approved plan; findings checked against the code, the bundled SQLite, FTS5, and the real analyzer (class distribution, `lower()`, `max_pairs`, opt-in rerank, the shared v1 backend, `spec_tests` enforcement). Re-drafted per D3–D8: D1 is kept, but in-place becomes a `Scored` mode (D4); D2 is reversed into measured arms (D3); the `Mixed` sweep is dropped (D8). `Status` is back to `draft` for re-approval; no step started.
- 2026-12-07 — maintainer — re-draft approved; `Status: in progress`, owner llm:claude-opus-5-5; `S1.3` claimed.
- 2026-12-07 — llm:claude-opus-5-5 — `S1.1`: ADR-0083 written (`Proposed`), file renamed without "mixed" since the `Mixed` sweep is dropped (D8); it fixes the arms, grids, gates, sequencing, and how ADR-0031 §3 applies.
- 2026-12-07 — llm:claude-opus-5-5 — `S1.2`: SPEC-0010 v0.7 (R15 clarified, R42 default text corrected, new R70 `Open`) and SPEC-0006 v0.14 (R23 scoped to `poc`, R45 fold note, new R57 `Open`); both changelogs also record R69/R56, which ADR-0081 added without a row. New rows use `Open (ADR-0083)`, the specs' lifecycle term, instead of the plan's earlier "Specified".
- 2026-12-07 — llm:claude-opus-5-5 — `S1.3`: baseline report committed (three arms × three sets, per category, language, and class; T1-emulated S1/S2, not budget-eligible). `prog` 62.77, `rr512` 63.12 (tie), v1 51.64 on `sdc-v3` dev. Findings recorded in D9; `query-classes` example added to `seeky-search` for the class column instead of changing the `seeky-bench` results format. Wave 1 done.
- 2026-12-07 — llm:claude-opus-5-5 — D10: the maintainer rejected keeping SQLite's ASCII-only `lower()` in the as-built filename mode. The fold landed on `main` for every path (`99353f1`, SPEC-0006 v0.14 R45) and was merged here. The mode was renamed `Poc` → `Substring` in this plan, ADR-0083, and SPEC-0006 (now v0.15: R23 amended, new R57). `S1.4` was added to re-measure the baseline.
- 2026-12-07 — llm:claude-opus-5-5 — handed off at `S1.4`, `Owner: unassigned`. Direct fixes on `main` since `S1.3`: `d466b20` (rerank cost re-probe, D9), `99353f1` (Rust filename fold, D10), and `8d59c987` (filename scan plan test and the pinned challenger test).
- 2026-12-07 — antigravity — resumed by antigravity at S1.4 (merged `main` through `6b53d3f3`, which also fixes the flaky `flat_vector::tests::repeated_opens_reuse_the_same_mapped_snapshot` snapshot cache race; claimed `S1.4`).
- 2026-12-07 — antigravity — `S1.4`: re-measured `v1`, `prog`, and `rr512` across `sdc-v3`, `sdc-smoke-v1`, `sdc-context-dev`, plus T1-emulated `perf` (`instant`/`hybrid`/`reranked`) and pinned `rr512` eval after D9/D10 fixes (`6b53d3f3`). Added dated §6 and `raw-results/s14/` to the baseline report without erasing `S1.3`. On `sdc-v3`: `prog` `62.77` / weighted `59.12` (0 queries changed), `rr512` `63.12`, `v1` (B0) `51.80` (+0.16); `sdc-smoke-v1` `prog` `58.71`, `v1` `56.17`, `rr512` `60.02`; `sdc-context-dev` unchanged. T1-emulated cold Instant p95 dropped `30.65 → 10.99 ms`; Hybrid `144.10 ms`; Reranked cold now emits `21/189` eligible (`839.37 ms` p95). Wave 1 complete.
- 2026-12-07 — antigravity — `S4.1`: added `FilenameScoring { Substring, Scored }` to `seeky-core` (`FilenameQuery::scoring`, `RankingConfig::filename_scoring` with schema-2 serde default & canonical JSON/hash support keeping `DEFAULT_CONFIG_HASH` unchanged while `Substring`), pinned `baseline_config` to `Substring`, wired `FilenameScoring` through `seeky-search` retrieval into `SqlFilenameIndex`, moved `filename_challenger::fold` onto `bm25::fold_into` (`fold_filename_text`), and added all four S4.1 tests (`filename_substring_mode_keeps_the_as_built_order`, `baseline_config_keeps_substring_filename_scoring`, `filename_fold_agrees_with_query_fold_on_latin_fixtures`, `old_ranking_config_without_new_fields_deserializes`). `golden_lexical`, `filename_channel_orders_by_whole_seconds_like_the_poc`, `filename-challenger`, and clippy (`hw-tests` + `filename-challenger`) all pass.
- 2026-12-07 — antigravity — `S4.3`: implemented `db::filename_files_scored` and `SqlFilenameIndex` dispatch for `FilenameScoring::Scored` (SPEC-0006-R57): single-pass scan over `title`, `rel_path`, `ext`, `modified` (never `files.path`), shared `bm25::fold_into`, token-boundary matching with exact numeric/2-char and prefix ≥3-char alphabetic rules, first-byte bitmask prefilter, single-pass IDF-weighted title + half-weight `rel_path` directory scoring with stem/extension bonuses, `(0, 1]` score normalization, and `modified DESC, title, p.id` tie-breaking. All eight SPEC-0006-R57 unit/property tests and workspace checks pass.
- 2026-12-07 — antigravity — `S4.4`: extended `filename-screen.rs` with `--variant sql-substring|sql-scored` and `--synthetic-files`. Uncached 100k T1-emulated `sql-scored` hit `60.92 ms` p95 (> 30 ms budget), triggering the pre-declared snapshot-pinned `FoldedFilenameTable` fallback (D11). Re-measured on T1-emulated CPU: 10k `sql-scored` p95 `0.87 ms` (p99 `0.95 ms`), 100k `sql-scored` p95 `10.43 ms` (p99 `11.63 ms`, vs `90.43 ms` `sql-substring`); end-to-end `sdc-s` cold Instant S1 p95 `8.45 ms` (filename p95 `1.09 ms`) and Hybrid S2 p95 `69.56 ms`. Parity and snapshot-isolation/memory-relief tests pass.
- 2026-12-07 — antigravity — `S4.2`: added exact-token `files.ext` matching to `Scored` (closing `mixed_semantic_metadata` gap vs `trigram`), ran end-to-end `prog-scored` and `rr512-scored` across `sdc-v3`, `sdc-smoke-v1`, and `sdc-context-dev`, and ran channel-only `filename-screen` vs `trigram-filename` on `sdc-smoke` and `sdc-s`. All three ADR-0083 Decision 5 conditions pass (D12): `sdc-v3` `prog` `62.77 → 63.93` (`+1.16 [+0.31, +2.15]`), Q2 holds, 100k p95 `9.82 ms`, channel-only ties `trigram` on both sets (`−3.68 [−9.81, +2.25]` and `−1.25 [−2.76, +0.22]`). Committed report `docs/benchmarks/results/2026-12-07-scored-filename/report.md`.
- 2026-12-07 — antigravity — `S4.5`: implemented `DocumentConfig::absolute_title_signal` (default `false`, `baseline_config` `false`) with unit test `title_signal_uses_absolute_filename_score_when_enabled`, and benchmarked `prog-scored-abstitle` and `rr512-scored-abstitle` across all three sets. Result: exact no-op in `prog` (`0` queries changed across all sets, `+0.00 [+0.00, +0.00]`) and slight negative tie in `rr512` (`−0.03 [−0.10, +0.02]` on `sdc-v3`, `−0.16` on `sdc-smoke-v1`). Not adopted (D13); SPEC-0010-R25 unchanged. Wave 2 complete.
- 2026-12-07 — antigravity — `S2.1`: added `IdentifierContext { Required, Dropped, Scored }` to `seeky-core` (`QueryConfig::identifier_context`, serde default `Required`, omitted from `canonical_json` while `Required`), pinned `baseline_config` to `Required`, wired `lexical_query_for_mode` through `seeky-search` retrieval, extended `seeky-store::bm25::prune_high_df_or_query` to prune high-DF short terms from the `Scored` optional context group without altering `Required` or other expressions, and added all S2.1 unit + real-FTS5 tests (`identifier_query_with_unmatched_context_word_keeps_exact_identifier_match`, `baseline_config_keeps_required_identifier_context`, `high_df_pruning_prunes_scored_identifier_optional_group_only`, `dropped_identifier_context_keeps_recall_for_foreign_label`, `scored_identifier_context_keeps_recall_and_ranks_context_bearing_document_first`).
- 2026-12-07 — antigravity — `S2.3`: implemented short-identifier FTS5 phrases (`E-3123` → `"e 3123"`) in `Dropped` and `Scored` modes (keeping `AND` for longer identifiers and keeping `Required` unchanged) with unit test `short_identifier_segments_form_an_fts5_phrase` and real-FTS5 test `single_letter_identifier_phrase_matches_only_the_adjacent_code`.
- 2026-12-07 — antigravity — `S2.4`: benchmarked `Required` vs `Dropped` vs `Scored` (with `S2.3` short-identifier phrase) on top of `FilenameScoring::Scored` across all three sets and both arms. Both `Dropped` and `Scored` lift `sdc-v3` `prog` `63.93 → 68.72` (`+4.79 [+2.11, +7.89]`, weighted `60.23 → 63.39`), `exact_identifier 84.05 → 92.62` (Hit@1 `25/35 → 28/35`), `known_item 81.73 → 94.68`, `needle_in_haystack 80.81 → 80.81`, `non_latin 66.16 → 100.00`, Q2 PASS (0 regressions), confirmation sets `+0.00`. Exact tie between `Dropped` and `Scored` broken to `IdentifierContext::Scored` per ADR-0083 Decision 4 + D3 (D14). Committed `docs/benchmarks/results/2026-12-07-identifier-clause/report.md`.
- 2026-12-07 — antigravity — `S2.2`: added end-to-end fake-`VectorIndex` test `identifier_lexical_match_outranks_dense_plus_filename_noise` to `crates/seeky-search/tests/identifier_fusion.rs`, swept `lexical ∈ {2, 3, 4} × filename ∈ {0.1, 0.25, 0.5}` on `sdc-v3` dev, and confirmed `l=2.0, d=1.0, f=0.10` on `sdc-smoke-v1`, `sdc-context-dev`, and `rr512`. Passes the tuning-lever rule (D15): `sdc-v3` `prog` `68.72 → 70.48` (`+1.76 [+0.66, +3.08]`, weighted `63.39 → 64.95`), `exact_identifier 92.62 → 100.00` (35/35 Hit@1), Q2 PASS (0 regressions), confirmation sets `+0.00`. Committed `docs/benchmarks/results/2026-12-07-identifier-weights/report.md`. Wave 3 complete.
- 2026-12-07 — antigravity — `S3.3`: added unit test `conceptual_class_fusion_promotes_dense_over_single_lexical_noise` to `crates/seeky-search/src/fuse.rs` and swept Conceptual `lexical ∈ {0.5, 0.75, 1.0}` on `sdc-v3` dev. `lexical = 0.5` won `sdc-v3` (`70.48 → 71.24`, `+0.76 [+0.10, +1.54]`, `cross_language 27.62 → 36.85`) and beat `0.75` (`+0.39 [+0.01, +0.83]`), but failed held-out confirmation on `sdc-context-dev` (`82.84 → 81.78`, `−1.06 < 0`). Not adopted (D16; no back-fitting on confirmation sets per ADR-0047 §5); ADR-0054 Conceptual row unchanged. Committed `docs/benchmarks/results/2026-12-07-conceptual-weights/report.md`.
- 2026-12-07 — antigravity — `S3.2`: added `rerank_depth_moves_documents_and_max_pairs_together` (`rerank.rs`) and `rerank_depth_respects_configured_document_limit_and_band_order` (`tests/pipeline.rs`), evaluated `(15, 15)` and `(20, 20)` vs `(10, 10)` on `sdc-v3` dev (`rr512`), and measured uncached T1-emulated cold S6 latency + budget-cut share. Both depths are statistical ties (`+0.20 [−0.36, +0.83]` with Q2 fail on `exploratory`, and `+0.43 [−0.53, +1.47]`) and breach cold S6 (`574.79–620.06 ms` p95 > 500 ms, `88.9%` budget-skipped > 5%). Not adopted (D17); ADR-0081 `(10, 10)` default unchanged. Committed `docs/benchmarks/results/2026-12-07-rerank-depth/report.md`.
- 2026-12-07 — antigravity — `S3.4`: implemented opt-in `DocumentConfig::order_non_reranked_by_document_score` (default `false`, `baseline_config` `false`) with test `non_reranked_emission_orders_by_document_score_when_enabled`, and benchmarked `prog-s34-docscore` and `rr512-s34-docscore` across all three sets. Result: statistical tie on `sdc-v3` (`70.48 → 70.86`, `+0.38 [−0.05, +0.90]`, weighted `+0.45 [−0.08, +1.12]`) and significant regression on held-out `sdc-context-dev` (`82.84 → 77.97`, `−4.88 [−9.15, −1.07]`). Not adopted (D18); ADR-0081 and SPEC-0010-R24/R49 unchanged. Committed `docs/benchmarks/results/2026-12-07-non-reranked-docscore/report.md`. Wave 4 complete.
- 2026-12-07 — antigravity — `S5.1`: ran final pre-declared configuration (`FilenameScoring::Scored` + `IdentifierContext::Scored` with short-identifier phrase + `Identifier: l=2.0, d=1.0, f=0.1`) once against `S1.4` (and `S1.3`) across all three sets in both `prog` and `rr512` arms, verified frozen `v1` parity (`0` changed queries across all 3 sets), and ran T1-emulated cold `perf` on `sdc-s`. All acceptance gates pass: `sdc-v3` `prog` `62.77 → 70.48` (`+7.71 [+4.62, +11.26]`, weighted `59.12 → 64.95`, `+5.83 [+3.19, +8.84]`, `exact_identifier 100.00`, `known_item 94.68`, `non_latin 100.00`, Q2 PASS `−0.52`), `sdc-smoke-v1` `+2.25`, `sdc-context-dev` `+0.13`, T1-emulated Instant S1 p95 `8.54 ms`, Hybrid S2 p95 `28.42 ms`, 100k filename p95 `9.82 ms`. Committed `docs/benchmarks/results/2026-12-07-relevance-funnel-bakeoff/report.md`.
- 2026-12-07 — antigravity — `S5.2`: adopted winning defaults in `crates/seeky-core/src/ranking.rs` (`FilenameScoring::Scored`, `IdentifierContext::Scored`, `Identifier: lexical = 2.0, dense = 1.0, filename = 0.1`), updated `DEFAULT_CONFIG_HASH` to `559c1668b011595066a3cb6582b4d6d87aa79de114fe696077b05ec82fcffae4`, switched the three legacy-default tests (`identifier_fusion.rs` ×2, `query_environment.rs` ×1) to explicit configs, flipped `SPEC-0006-R57` and `SPEC-0010-R70` to `Implemented` with §6.1 rows (`1396/1481` present, 0 missing), updated ADR-0083 with final adopted values and Wave 1–5 evidence (awaiting maintainer/ADR-0029 acceptance on PR merge), and passed the full AGENTS.md §5 suite including `apps/desktop` checks.
- 2026-12-07 — antigravity — `S5.3`: opened PR #199 from `plan/search-relevance-funnel-bottlenecks` to `main` with `smoke-rebaseline` label, `smoke-rebaseline: ADR-0083`, and proposed shared-file edits (`CHANGELOG.md`, `docs/adr/README.md`, `docs/specs/README.md`, `docs/plans/maintainer-queue.md`); handed off (`Owner: unassigned`) awaiting CI, ADR-0083 acceptance, and merge.
- 2026-12-08 — antigravity — `S5.3`: PR #199 CI passed green across all checks (including `WP-1.8 smoke gate`, `Clippy (default + hw-tests)`, 3-OS `Compile`, `cargo-deny`, `Format`, `TypeScript`, `Spec-named tests`). Independent separate-session ADR-0029 review audited all code, tests, specs, ADR-0083, and 108 raw benchmark JSONs: 0 blocking findings, verdict `ACCEPT` (`Accepted (delegated: llm:antigravity@revision-unavailable, 2026-12-08, ADR-0029; same-model-family limitation)`). Applied all non-blocking review polish items (SPEC-0006 R57 snapshot-table wording + v0.15 changelog, SPEC-0010 v0.7 changelog, `FusionConfig::default()` ADR-0083 comment, `pipeline.rs` test comment cleanup, PR #199 shared-file index counts), posted the full review verdict on PR #199, and kept `Owner: unassigned` ready for merge.
