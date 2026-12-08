# ADR-0083 — Relevance funnel: scored filename mode, identifier clause modes, and pre-registered class-weight and rerank-depth gates

- **Status:** Proposed (Waves 1–5 gates passed on 2026-12-07; awaiting maintainer / ADR-0029 delegated reviewer acceptance on merge)
- **Date:** 2026-12-07
- **Amends / Supersedes (effective on acceptance; see Decision 7):**
  - Supersedes [ADR-0031](0031-filename-index.md) decision 2 for the progressive default's filename ordering (`FilenameScoring::Scored`, adopted D12). ADR-0031 decisions 1, 3, 4, and 5 stay in force for external filename components.
  - Supersedes the **Identifier** row of the [ADR-0054](0054-query-class-weighted-fusion-default.md) class-weight table (`lexical = 2.0, dense = 1.0, filename = 0.1`, adopted D15). The **Conceptual** row (`dense = 3.0, lexical = 1.0, filename = 0.1`) is **not** superseded (`S3.3` not adopted, D16).
  - [ADR-0081](0081-rerank-reaggregation-s6-budget-and-ocr-context.md) decision 2 is **not** amended (`S3.2` rerank depth not adopted, D17; `S3.4` non-reranked `document.score` ordering not adopted, D18).
- **Related:** [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) (R23, R45, R57), [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) (R1, R15, R24, R25, R42, R44, R49, R70), [ADR-0047](0047-release-1-0-decides-on-dev.md), [ADR-0070](0070-query-time-high-df-lexical-pruning.md), [ADR-0029](0029-autonomous-agent-operation.md), [methodology](../benchmarks/methodology.md) §4, §5, plan [`2026-12-07-search-relevance-funnel-bottlenecks`](../plans/2026-12-07-search-relevance-funnel-bottlenecks/plan.md)

## Context

A recall-funnel and per-query audit of `sdc-v3` `dev` after ADR-0081 found three bottlenecks. Each was then checked against the code, the bundled SQLite, FTS5, and the real query analyzer.

1. **Filename channel.** The default `sql-filename` backend matched `instr(lower(title), term) OR instr(lower(path), term)` and orders by `modified DESC`:
   - substring matches (`31` matches `131`);
   - SQLite's built-in `lower()` folds ASCII only (`lower('PRESTAÇÃO') = 'prestaÇÃo'`) and does not strip diacritics. This bug was fixed for every path on `main` (`99353f1`, SPEC-0006-R45 v0.14): the matcher now folds both sides in Rust. It is not part of this decision;
   - the absolute path makes the user's home and checkout components match every file;
   - the recency sort crowds the named file out of the 40-file window.

   `filename_partial` (a query is a file's own name) scores about 21 nDCG@10. ADR-0031 already measured this matcher as the weakest of four, and kept it as the default only because no challenger met its §3 evidence conditions.
2. **Identifier queries.** The lexical clause is `({context}) AND ({identifier})`, so a document that labels the identifier with a different word (`número`, `Nummer`, `αριθμός`) is filtered out. In addition, the Identifier class weights (`dense 1.0`, `lexical 1.0`, `filename 0.1`) let a dense-plus-filename passage (`1.1/61`) outrank a lexical-only exact match (`1.0/61`). Because the Identifier class stops at Hybrid and the Hybrid emission orders by the best fused passage score, that arithmetic is what the user sees. The Identifier class is 105 of the 168 `dev` queries, and 77 of them carry context words.
3. **Cross-language queries.** 12 of 13 are `Conceptual` (not `Mixed`; `Mixed` is 1 of 256 queries across the three `dev` sets). In the default path (no rerank), a same-language noise passage at lexical #1 and dense #20 (`1/61 + 3/80`) outranks a cross-lingual passage at dense #1 (`3/61`). In the opt-in rerank path, `select_pairs` stops at `max_pairs = 10` (SPEC-0010-R44), so relevant documents at fused ranks 11–20 are never scored.

The v1 API (`Engine::search` → `search_first_stage` → `baseline_config`) shares the filename backend and the lexical clause builder with the progressive path. SPEC-0010-R1 and SPEC-0006-R23 pin that path and its golden tests.

Principles served: P4 (each change is measured for latency), P5 (Unicode-correct folding for Portuguese names), P7 (every default change is gated by a pre-registered bake-off), P8 (no hardcoded model behavior).

## Decision

1. **New behavior is a ranking-config mode; the v1 path keeps the as-built values.**
   - `FilenameScoring { Substring, Scored }` travels to the filename backend in `FilenameQuery`.
   - `IdentifierContext { Required, Dropped, Scored }` lives in the query configuration.
   - An optional switch orders non-reranked emissions by `document.score`.

   `baseline_config` pins `Substring`, `Required`, the ADR-0054 weights, and the as-built emission order, so the v1 API, the SPEC-0002 goldens, and the B0 baseline do not move. New `RankingConfig` fields carry serde defaults equal to the as-built behavior, so existing serialized configs load unchanged.
2. **The `Scored` filename mode** (SPEC-0006-R57) works as follows:
   - it reads `(id, title, rel_path, modified, ordinal-0 passage)` in one pass, with the existing `FileSet` pushdown;
   - it folds with the SPEC-0006-R45 fold that `Substring` already uses (NFC, Unicode lowercase, Latin diacritic stripping, non-Latin scripts unchanged), shared with the filename challengers;
   - it tokenizes on non-alphanumerics. Numeric terms match only equal tokens, alphabetic terms of three or more characters match equal or prefix tokens, and two-character terms match whole tokens only;
   - it scores by the IDF-weighted share of query terms matched in the title, plus half that share for the `rel_path` directory segments, with bonuses for an equal folded stem and an equal extension;
   - it orders by score, then the as-built tie-break `modified DESC, title, id`, with an unchanged depth (40, clamped to 200);
   - the absolute path, and therefore the root and user components, never contributes.

   `Substring` runs the as-built matcher (folded substring match, newest first) unchanged.
3. **The identifier clause modes** (SPEC-0010-R70):
   - `Required` is the as-built `({context}) AND ({identifier})`.
   - `Dropped` keeps only the identifier group(s) in the `MATCH`.
   - `Scored` is `({identifier}) AND ({context} OR {identifier})`: context words never filter but still add BM25 mass.
   - In both new modes, the context group is pruned with the ADR-0070 high-DF set before it is composed, and an identifier with one-character alphanumeric segments becomes an FTS5 phrase of all its segments (`E-3123` → `"e 3123"`).
4. **Pre-registered evaluation protocol** for every arm in this ADR:
   - **Tuning set:** `sdc-v3` `dev`.
   - **Confirmation sets**, never tuned on: `sdc-smoke-v1` `dev` and `sdc-context-dev-v1`. Public sets are used only when `seeky-bench eval` can already run them on the reference workstation (the mMARCO pt-en/en-pt `dev` sets are 8.8 million documents and are recorded as not runnable).
   - **Primary endpoint:** overall nDCG@10 of the no-rerank arm, which is the shipped default, with MRR@10 and the rerank-512 arm reported alongside. Rerank-depth arms use the rerank-512 arm as primary.
   - **Statistics:** the methodology's paired 95% bootstrap CI. A difference inside the CI is a tie, and a tie keeps the current default; ties between arms go to the arm closest to the current default.
   - **Correctness fixes** (filename `Scored`, identifier `Dropped`/`Scored`) are adopted when Q2 holds on the tuning set and the overall point estimate is ≥ 0 on the tuning set and on every confirmation set.
   - **Tuning levers** (class weights, rerank depth, the optional title and ordering arms) are adopted only when the overall CI lower bound is > 0 on the tuning set, Q2 holds on the tuning set, and the overall point estimate is ≥ 0 on every confirmation set.
   - **Q2 as written** (methodology §5.5): no category or language slice of the tuning set regresses by more than 2.0 nDCG@10. Category deltas on the confirmation sets are reported, not gated.
   - **Latency:** on the T1-emulated profile (logical CPUs 0–7, 12 GiB job memory cap; the reports name it), CPU-only. S1 is measured end to end at `sdc-s` and for the filename channel alone on a 100k-file synthetic table. S6 is measured from query submission with the query cache cold, and the report gives the share of queries whose rerank pairs the S6 remainder cut or skipped.
   - **Disclosure:** every report states "decided on `dev` only; no held-out `test` confirmation (ADR-0047)".
5. **The arms and grids are fixed here; nothing outside them is tried.**

   | Arm | Values | Gate |
   |---|---|---|
   | Filename mode | `Substring`, `Scored` | correctness fix (ranking: coverage over recency), plus the filename channel at p95 ≤ 30 ms at 100k files, plus a channel-only nDCG@10 not below `trigram-filename` with a paired CI that excludes 0 |
   | Filename scan fallback | in-memory folded name table cached per snapshot | used only if `Scored` misses the 30 ms channel budget |
   | Absolute `title` signal | min-max (as-built), absolute normalized filename score | tuning lever |
   | Identifier clause | `Required`, `Dropped`, `Scored` | correctness fix; `known_item` and `needle_in_haystack` are named Q2 guardrails |
   | Identifier weights | lexical ∈ {2, 3, 4} × filename ∈ {0.1, 0.25, 0.5}, dense 1.0 | tuning lever; must satisfy `w_l / (60 + r) > (1 + w_f) / 61` for `r ≤ 3`; ties go to the smallest lexical weight |
   | Conceptual lexical weight | {0.5, 0.75, 1.0}, dense 3.0, filename 0.1 | tuning lever |
   | Rerank depth | `(documents, max_pairs)` ∈ {(10, 10), (15, 15), (20, 20)}, one passage per document, `token_budget` 512 | tuning lever, plus S6 p95 ≤ 500 ms cold, plus a budget-cut share ≤ 5% |
   | Non-reranked order | best passage (as-built), `document.score` with `p_max 10 : title 1` | tuning lever |

   The `Mixed` class weights and `conceptual_min_terms` are not swept: the current `dev` sets cannot measure them.
6. **Sequencing:**
   1. The filename mode is decided first, because it changes the filename ranking that enters RRF for every class, and the `title` signal.
   2. The identifier clause is decided next.
   3. The weight sweeps run on top of the adopted filename mode and clause.
   4. A final combined run of the pre-declared configuration, with no further tuning, confirms the result against the baseline.
7. **Adopted values and effective supersessions (Waves 2–5, decided on `dev` only; no held-out `test` confirmation, ADR-0047):**
   - **Adopted:**
     - `RankingConfig::filename_scoring = FilenameScoring::Scored` (with the pre-declared snapshot-pinned `FoldedFilenameTable` fallback, D11–D12; supersedes ADR-0031 decision 2 for the progressive default);
     - `QueryConfig::identifier_context = IdentifierContext::Scored` with the short-identifier FTS5 phrase (`E-3123` → `"e 3123"`) and ADR-0070 high-DF pruning of the optional context group (D14; SPEC-0010-R70);
     - `FusionConfig::class_weights.identifier = { lexical: 2.0, dense: 1.0, filename: 0.1, visual: 1.0 }` (D15; supersedes the ADR-0054 Identifier row).
   - **Not adopted (source ADRs and specs untouched):**
     - `DocumentConfig::absolute_title_signal` (`S4.5`, D13 — exact no-op in `prog`, negative tie in `rr512`);
     - Conceptual lexical weight reduction (`S3.3`, D16 — `lexical = 0.5` won `sdc-v3` but failed held-out `sdc-context-dev` confirmation `−1.06 < 0`);
     - Opt-in rerank depth `(15, 15)` / `(20, 20)` (`S3.2`, D17 — statistical ties on `sdc-v3`, Q2 fail at `15`, cold T1-emulated S6 `574.79–620.06 ms` p95 with `88.9%` budget-skipped);
     - Non-reranked `document.score` ordering (`S3.4`, D18 — statistical tie on `sdc-v3`, significant regression on held-out `sdc-context-dev` `−4.88 [−9.15, −1.07]`).
   - **Default config hash:** `559c1668b011595066a3cb6582b4d6d87aa79de114fe696077b05ec82fcffae4`. Legacy serialized schema-2 configs omitting the new fields continue to deserialize as `Substring` / `Required`.
8. **How ADR-0031 §3 applies to `Scored`.** `Scored` is not an external component: it is the in-store `sql-filename` backend, transactional with SQLite, so the §3 external-component obligations (generation marker, outbox) do not apply. Its conditions are met or replaced as follows:
   - **(a)** The deploy-tier measurement is replaced by the T1-emulated S1 measurement at `sdc-s` and 100k files. Physical-T1 confirmation is queued for the maintainer (plan, Open question 1).
   - **(b)** A paired CI on `dev`. The `test` half is replaced by ADR-0047 (which is later than ADR-0031 and seals `test` for 1.0) and by the held-out confirmation sets.
   - **(c)** Not applicable: `Scored` reads `files.modified` in the store, so it needs no trait-driven writer.
   - **(d)** The WP-1.8 smoke gate is re-baselined in the adoption PR (`smoke-rebaseline: ADR-0083`).

## Consequences

- The v1 API, its goldens, and the B0 baseline are frozen by construction. The progressive default can improve without a spec amendment to SPEC-0010-R1.
- `FilenameQuery` (a `seeky-core` trait input) gains a field. Every `FilenameIndex` implementation is updated; the challengers ignore it.
- `DEFAULT_CONFIG_HASH` changes when defaults are adopted, and the smoke gate is re-baselined in the same PR.
- There is no schema migration and no index rebuild: filename scoring and the lexical clause are query-time, and `files.rel_path` already exists.
- Forbidden:
  - folding filenames with SQLite `lower()` in any mode;
  - matching the absolute path in the `Scored` mode;
  - changing `baseline_config` modes in this work;
  - trying an arm or a grid value not listed in Decision 5 without amending this ADR first;
  - tuning on a confirmation set;
  - reading the `test` split.
- Follow-up work, not done here: a judged set of short (2–3 word) queries so that `Mixed` and `conceptual_min_terms` can be measured; and a `trigram-filename` adoption plan if `Scored` misses its gate.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Change the `sql-filename` query and the lexical clause in place | Moves the v1 path, its goldens, and B0, contrary to SPEC-0010-R1 and SPEC-0006-R23 |
| Persist a folded name column | A schema migration for a query-time concern; the in-memory table is the cheaper fallback |
| Adopt `trigram-filename` now (ADR-0031 decision 4) | An external component with lifecycle obligations; `Scored` is compared against it channel-only first |
| Identifier-only clause as a fixed decision (the plan's original D2) | Removes context words from BM25: on FTS5, `Dropped` scores a context-bearing and a context-free row identically, while `Scored` keeps recall and ranks the context-bearing row first. Both are measured |
| Two-query identifier fallback | An extra FTS5 round trip per query (P4) |
| Sweep `Mixed` weights and `conceptual_min_terms` | 1 of 256 `dev` queries is `Mixed`: no measurable effect (P7) |
| Raise `rerank.documents` alone | `select_pairs` truncates at `max_pairs`, so the sweep would be a no-op |
| `passages_per_document = 2` | Doubles inference without reaching fused ranks 11–20 |
| Gate on warm-cache latency at `sdc-smoke` scale on T2 | Budgets are defined at T1, from query submission. Warm caches and the S6 remainder truncation make a "≤ 500 ms" result self-fulfilling |

## Evidence

- Baseline (`S1.3` and post-D10 `S1.4`): [`2026-12-07-relevance-funnel-baseline/report.md`](../benchmarks/results/2026-12-07-relevance-funnel-baseline/report.md).
- Wave 2 (`S4.2` / `S4.4` / `S4.5` scored filename + 100k scale + absolute `title` signal): [`2026-12-07-scored-filename/report.md`](../benchmarks/results/2026-12-07-scored-filename/report.md) (D11–D13).
- Wave 3 (`S2.4` identifier clause modes; `S2.2` Identifier RRF weights): [`2026-12-07-identifier-clause/report.md`](../benchmarks/results/2026-12-07-identifier-clause/report.md) (D14) and [`2026-12-07-identifier-weights/report.md`](../benchmarks/results/2026-12-07-identifier-weights/report.md) (D15).
- Wave 4 (`S3.3` Conceptual weights, `S3.2` rerank depth, `S3.4` non-reranked ordering — all not adopted): [`2026-12-07-conceptual-weights/report.md`](../benchmarks/results/2026-12-07-conceptual-weights/report.md) (D16), [`2026-12-07-rerank-depth/report.md`](../benchmarks/results/2026-12-07-rerank-depth/report.md) (D17), and [`2026-12-07-non-reranked-docscore/report.md`](../benchmarks/results/2026-12-07-non-reranked-docscore/report.md) (D18).
- Wave 5 final combined confirmation (`S5.1`): [`2026-12-07-relevance-funnel-bakeoff/report.md`](../benchmarks/results/2026-12-07-relevance-funnel-bakeoff/report.md) (`sdc-v3` `prog` `62.77 → 70.48`, `+7.71 [+4.62, +11.26]`, weighted `59.12 → 64.95`, `+5.83 [+3.19, +8.84]`, `exact_identifier 100.00`, Q2 PASS `−0.52`, `sdc-smoke-v1 +2.25`, `sdc-context-dev +0.13`, frozen `v1` `0` changed queries, T1-emulated cold Instant S1 p95 `8.54 ms`, Hybrid S2 p95 `28.42 ms`, 100k filename p95 `9.82 ms`).
- Prior state: [`2026-12-07-rerank-reagg-token-budget/report.md`](../benchmarks/results/2026-12-07-rerank-reagg-token-budget/report.md); ADR-0031's filename screen.
- Mechanism checks (FTS5 clause shapes, SQLite `lower()`, the analyzer class distribution): plan [Context](../plans/2026-12-07-search-relevance-funnel-bottlenecks/plan.md#context-and-goal) and decision D3.
