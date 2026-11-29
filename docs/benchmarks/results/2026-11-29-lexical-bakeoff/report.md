# 2026-11-29 — lexical: engine and analyzer bake-off, Stage A

| Field | Value |
|---|---|
| Work package / spec | WP-2.7 / SPEC-0006 (R20–R24), SPEC-0003 (metrics) |
| Hypothesis | An external segment engine (Tantivy) or a richer analyzer (Portuguese/English stemming, stopwords, trigram) improves lexical quality enough to repay its integration, latency, and disk cost |
| Gate(s) | S1 (≤ 30 ms p95), I3 (≥ 56 passages/s), R3 (peak RSS ≤ 1.5 GB), Q2 through the report's per-candidate quality |
| Decision | **Keep the as-built FTS5 `unicode61 remove_diacritics 2` default.** No challenger beats it on the fixed dev screen; the ADR stays Proposed (see [ADR-0030](../../../adr/0030-lexical-engine-and-analyzer.md)) |
| Commit | `6e323e4` (driver), `164eb4b` (bake-off area); measurement tree clean |
| Config hash | Not applicable at Stage A: the candidate manifest records each analyzer's canonical config (`candidates.json`), and no engine `RankingConfig` is involved |
| Hardware tier | **T2, not T1**: Intel Core Ultra 7 265KF (20 cores), 63.7 GB, Windows 11 Pro. Every latency and throughput figure is *latency-provisional* and never a Stage B number |

## 1. Setup

- **Corpus**: `sdc-smoke` (committed), split **`dev`**, corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`. The
  default configuration (no source-code root) is indexed: **180 documents,
  2,172 passages**. The `sdc-v1` judgment set that `sdc-s`/`sdc-m` require is
  not in the tree, and `sdc-s` is generated locally only, so `sdc-smoke` dev is
  the only committed fixed `dev` set — a limitation, not a choice.
- **Queries**: 40 `default`-configuration `dev` queries (25 `en`, 15 `pt`,
  5 `cross_lingual`). The 5 `code_search` queries belong to the
  `code_enabled` configuration and are out of this screen.
- **Systems compared** (baseline first). Each is a lexical instance with one
  analyzer behind the SPEC-0006 §4.4 `LexicalIndex` trait:

  | Id | Engine | Analyzer |
  |---|---|---|
  | `fts5` | SQLite FTS5 3.54.1 (as built) | `unicode61 remove_diacritics 2` |
  | `fts5-nofold` | SQLite FTS5 | `unicode61 remove_diacritics 0` |
  | `fts5-porter` | SQLite FTS5 | `porter` (English Snowball; no diacritic argument in 3.54.1) |
  | `fts5-trigram` | SQLite FTS5 | `trigram remove_diacritics 1` |
  | `tantivy-plain` | Tantivy 0.27.0 | ASCII folding, no stemming, no stopwords |
  | `tantivy-pt-stem-stop` | Tantivy 0.27.0 | Portuguese Snowball + Portuguese stopwords |
  | `tantivy-en-stem-stop` | Tantivy 0.27.0 | English Snowball + English stopwords |
  | `tantivy-pt-plain` | Tantivy 0.27.0 | Portuguese stopwords, no stemming |

- **Frozen inputs.** Every candidate indexes the same passages of the same
  documents and receives the same query expression, so the comparison is about
  the engine and analyzer, not about extraction or the query builder. The
  expression is the deployed one (`"term"* OR "term"*`), reproduced in the
  driver and pinned in production by the golden tests.
- **Retrieval depth.** 100 passages per query, the deployed shape: the engine
  ranks passages, maps them to documents, and the pipeline's lexical candidate
  depth is 80 (`candidate_depths.lexical`). A sensitivity run at 400 passages
  is reported in §3.
- **Metrics**: `seeky-bench bakeoff lexical --stage screen` over TREC runs, i.e.
  `seeky-eval` only. No metric is computed in the driver.

Commands (from the repository root):

```powershell
$env:CARGO_TARGET_DIR="<shared target>"
cargo build -p seeky-store --release --features lexical-challenger --example lexical-screen
# per variant, into <scratch> outside the worktree:
lexical-screen --variant <id> --corpus-root bench/corpora/sdc/sdc-smoke `
  --judgments bench/qrels/sdc/sdc-smoke-v1 --data-dir <scratch>/<id> `
  --run docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/<id>.trec `
  --stats docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/<id>.json
pwsh -File docs/benchmarks/results/2026-11-29-lexical-bakeoff/build-candidates.ps1
seeky-bench bakeoff lexical --stage screen `
  --candidates docs/benchmarks/results/2026-11-29-lexical-bakeoff/candidates.json `
  --corpus sdc-smoke --split dev `
  --output docs/benchmarks/results/2026-11-29-lexical-bakeoff/stage-a
```

The per-slice tables come from the same driver with `--slice en|pt|cross_lingual`
and `build-slice-candidates.ps1`; `seeky-eval` macro-averages over the
dataset's 40 queries, so a slice figure is multiplied by `40 / n_slice`
(en ×1.6, pt ×2.667, cross-lingual ×8) to express it over the slice's queries.
Ratios between candidates within a slice are unaffected.

## 2. Results

### Quality

All figures are `dev`, depth 100, document-level judgments.

| Candidate | nDCG@10 | pt | en | cross-lingual | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|---:|---:|
| fts5 | 0.5003 | 0.4341 | 0.5401 | 0.0000 | 0.5110 | 0.8408 | 0.4750 |
| fts5-nofold | 0.5003 | 0.4341 | 0.5401 | 0.0000 | 0.5110 | 0.8408 | 0.4750 |
| fts5-porter | 0.4697 | 0.3940 | 0.5151 | 0.0000 | 0.4851 | 0.8470 | 0.4500 |
| fts5-trigram | 0.4969 | 0.4190 | 0.5325 | 0.0558 | 0.5198 | 0.8458 | 0.4750 |
| tantivy-en-stem-stop | 0.4081 | 0.3025 | 0.4714 | 0.0000 | 0.4287 | 0.8092 | 0.3750 |
| tantivy-plain | 0.4301 | 0.3293 | 0.4705 | 0.1003 | 0.4333 | 0.7487 | 0.3750 |
| tantivy-pt-plain | 0.4304 | 0.2969 | 0.4705 | 0.2000 | 0.4388 | 0.8382 | 0.4000 |
| tantivy-pt-stem-stop | 0.4325 | 0.3144 | 0.4634 | 0.2000 | 0.4436 | 0.8063 | 0.4000 |

**No confidence interval accompanies these numbers.** `seeky-bench bakeoff`
Stage A reports point estimates and has no paired test path, and the statistic
must come from `seeky-eval`, not from a script. With n = 40 (en 25, pt 15,
cross-lingual 5) a 1–2 point difference is treated as a tie by inspection, not
by test; the 6–9 point Tantivy gap and the 3 point `porter` gap are large but
**untested**, so the decision below rests on "no candidate demonstrates a gain",
not on a significance claim.

Per-query matched-relevant-document means (`fts5` 2.53 of 3.48 judged relevant
per query, `fts5-trigram` 2.58, `tantivy-pt-stem-stop` 2.23, `tantivy-plain`
1.88): the Tantivy deficit is mostly *recall at depth*, not top-1 ordering,
which §3 explains.

### Performance

Build and query figures on the T2 development host, single process, cold data
directory, 40 queries per candidate (no repetition): **provisional**.

| Candidate | derived index bytes | build passages/s | p95 ms | p50 ms | p99 ms | store bytes |
|---|---:|---:|---:|---:|---:|---:|
| fts5 | 126976 | 12594 | 0.79 | 0.42 | 1.15 | 4945184 |
| fts5-nofold | 143360 | 12773 | 0.91 | 0.48 | 1.63 | 4986288 |
| fts5-porter | 143360 | 13052 | 0.78 | 0.43 | 1.19 | 4990408 |
| fts5-trigram | 450560 | 10300 | 1.77 | 1.08 | 2.08 | 5248368 |
| tantivy-en-stem-stop | 131801 | 7589 | 1.93 | 1.49 | 1.97 | 0 |
| tantivy-plain | 138796 | 8547 | 2.46 | 2.00 | 2.73 | 0 |
| tantivy-pt-plain | 135063 | 7562 | 2.31 | 1.55 | 2.79 | 0 |
| tantivy-pt-stem-stop | 132892 | 5476 | 2.68 | 1.65 | 3.45 | 0 |

- **Derived index bytes** are the marginal index: for FTS5, the database file
  before minus after dropping the instance's FTS5 tables and vacuuming (the
  metadata tables are the source of truth and exist for every candidate in a
  deployment); for Tantivy, its component directory. The `store bytes` column
  is the whole SQLite file the harness built next to the FTS5 index and is not
  a per-candidate cost.
- Per-query latency count is 40, below the methodology's ≥ 30 repetitions of a
  fixed query set that a budget claim needs; S1/I3 pass statuses in
  `stage-a/summary.md` are therefore indicative only.
- Passages/s covers indexing the 2,172 passages in 32-file writer commands
  (FTS5) or 512-change apply+commit batches (Tantivy); commits are included.

### Pareto view

`stage-a/pareto.json` and the summary's frontier: `fts5`, `fts5-nofold`
(quality × bytes; the frontier is degenerate because every candidate reports
`total_bytes = 0`). Read it together with the tables above, not alone.

## 3. Analysis

1. **The as-built analyzer is not beaten.** `fts5` is first or tied on every
   aggregate metric and on the `en`/`pt` slices. Its S1 p95 (0.79 ms) is two to
   three times lower than any Tantivy variant, and its index is the smallest of
   all eight candidates (126,976 bytes).
2. **Diacritic folding is behavior-preserving at the evaluated depth.** `fts5`
   and `fts5-nofold` return the **identical top-10 order on all 40 queries**
   (28 of 40 runs have identical full document sets; the rest differ only
   beyond rank 10). Folding therefore costs nothing where quality is measured
   and avoids a language-dependent failure mode, so the ablation gives no
   reason to change the default.
3. **English stemming hurts.** `fts5-porter` loses 3.1 nDCG points overall and
   3.0 on `en`, with lower MRR and Success@1: the porter tokenizer folds
   inflections that the dev judgments distinguish, and it cannot fold
   diacritics in SQLite 3.54.1. There is no Portuguese stemmer in FTS5 at all.
4. **The trigram tokenizer is a tie in quality and a loss in cost.** nDCG@10
   0.4969 against 0.5003 (inside any plausible noise at n = 40), MRR slightly
   *better* (0.5198 vs 0.5110), but a 3.5× larger index (450,560 vs 126,976
   bytes), 2.2× the p95, and a query-translation shim because the deployed
   expression uses the prefix operator that the trigram tokenizer rejects and
   terms under three characters cannot match. Its other advantage — identifier
   substrings — is mostly outside the `default` configuration, since code
   search is `code_enabled`.
5. **Tantivy loses 6–9 nDCG points and most of the recall, but the cause is
   candidate depth, not matching.** At the deployed depth of 100 passages,
   `tantivy-plain` returns fewer relevant documents per query (1.88 vs 2.53).
   Re-running the same candidate at 400 passages inverts that: 3.075 relevant
   documents per query against 2.875 for `fts5`, i.e. at equal *document*
   depth Tantivy finds more. Tantivy spreads its score across more passages
   and therefore exhausts a fixed passage budget before it has covered the
   relevant documents. The correct conclusion is **not "Tantivy is worse"** but
   "Tantivy needs a document-level candidate depth (or per-document collapse
   during retrieval) before it can be compared fairly"; that is a design
   change in `seeky-search`, not an adapter detail, and is a follow-up.
6. **Per-language pipelines help only their own slice, and cross-lingual
   questions need both.** On the 5 cross-lingual queries both Portuguese
   pipelines reach 0.2000 nDCG@10 against 0.0000 for both FTS5 variants and
   `tantivy-en-stem-stop`, because the Portuguese corpus answers English
   questions through accidental Portuguese term matches; on the English slice
   the same pipelines lose 7–8 points. An index has one analyzer, so a
   per-language Tantivy deployment needs language routing (two fields or two
   components), which is an integration cost the FTS5 default does not carry.
7. **The Stage 0 finding is confirmed by measurement**: the requested
   "stemming and stopwords on/off per language" ablation is only half
   expressible in FTS5 — English stemming via `porter`, nothing for
   Portuguese, and no stopword filter — while Tantivy has both for both
   languages. The engine that can run the ablation is the engine that loses on
   this screen, so the ablation does not rescue the challenger.
8. **Index/build cost is comparable, not a differentiator.** FTS5 12.6–13.1k
   passages/s and ~127–143 KB against Tantivy 5.5–8.5k passages/s and
   ~132–139 KB. Tantivy is smaller than the two non-default FTS5 variants but
   larger than the default by ~9%, and its external component carries the
   generation-marker, manifest-checksum, and outbox-replay obligations of
   SPEC-0006-R17 that the in-SQLite table does not.
9. **Update/commit cost favors the in-SQLite writer.** Tantivy's build is
   dominated by its commit barrier: 252–394 ms of the 254–397 ms total, i.e.
   five commits of 512 changes at roughly 50–79 ms each. FTS5 indexes the same
   2,172 passages in 173–211 ms with its per-batch commits inside the store
   transaction. On a desktop workload's shape — a changed file must be
   lexically searchable quickly (I1) — Tantivy pays a fixed per-commit cost
   that FTS5 shares with the metadata commit it already performs.
10. **Both challengers keep the R22 push-down contract.** The trigram variant
    reuses the as-built filtered BM25 query; the Tantivy adapter adds the
    allowed-file set as a zero-boost term-set clause so a filtered query ranks
    exactly like the unfiltered one restricted to those files. Both pass
    `pushdown_returns_top_k_of_allowed_units` and the R21 suite
    (`crates/seeky-store/tests/backend_conformance.rs`,
    `tests/tantivy_challenger.rs`), so the quality difference above is not a
    filtering artifact.

### Evidence in code

| Claim | Where it is pinned |
|---|---|
| The default analyzer keeps its DDL and build key | `the_default_analyzer_keeps_the_as_built_table`, `as_built_config_round_trips_unchanged` |
| Trigram matches substrings and identifiers, ignores < 3-char terms | `trigram_variant_matches_substrings_and_reports_its_backend`, `trigram_variant_ignores_terms_shorter_than_three_characters` |
| Diacritic folding changes nothing | `diacritic_folding_is_an_ablation_with_observable_behavior`, plus the identical top-10 runs above |
| English stemming changes results | `porter_analyzer_stems_english_inflections`, and the metric drop above |
| R21/R22 for the trigram variant | `lexical_variant_conformance::*` |
| R21/R22, commit, reopen, determinism, hostile input for Tantivy | `tests/tantivy_challenger.rs` |
| An unreadable analyzer config never falls back | `an_unreadable_recipe_is_a_typed_error_not_a_default` |

### Failure cases and threats to validity

- **n = 40, five queries per slice.** Cross-lingual conclusions rest on five
  queries; the 0.0000 baseline there means "no cross-lingual quality at all"
  for the as-built index on this set, which is consistent with the product's
  hybrid design but makes the slice's ranking unstable.
- **No paired significance test** (see §2). Differences of 1–2 points are
  treated as ties by inspection.
- **Depth asymmetry** (§3.5) is the largest validity threat: the deployed
  passage depth is a property of `seeky-search`, so the screen measures the
  engine *plus* the current candidate-depth policy.
- **Frozen passages, not extraction.** Both engines index the corpus sidecar,
  so extraction, OCR, and chunking differences are excluded by design; an
  end-to-end `seeky-bench eval` stays a Stage B step.
- **One corpus, one language mix** and a synthetic corpus: `sdc-smoke` is
  180 documents with deliberate duplicates; `sdc-s` (10k) needs the `sdc-v1`
  judgment set that is not published.
- **T2 host, no repetition.** Latency and throughput are indicative; RSS was
  not measured (the driver reports no RSS), so R3 is `not_measured`.
- **Repository-local analyzer reproduction.** The driver reproduces
  `seeky_search::fts_query` rather than calling it (the crate cannot depend on
  `seeky-search`); a divergence would change every candidate's query shape
  equally, and the production function is pinned by the golden tests.

## 4. Decision and follow-ups

Decision per methodology §7: **no candidate qualifies as a winner.** FTS5
`unicode61 remove_diacritics 2` stays the default; the challenger code stays
behind the off-by-default `lexical-challenger` feature and nothing switches
automatically. [ADR-0030](../../../adr/0030-lexical-engine-and-analyzer.md) is
**Accepted (delegated)** and keeps the as-built FTS5 default; WP-2.7 is Done,
with Stage B, the paired path, and document-level depth owned by WP-2.7's
remaining items.

Follow-ups this report justifies:

1. **Document-level candidate depth** for an external engine: re-run the screen
   after `seeky-search` can collapse to documents during retrieval (§3.5).
   Without it Tantivy cannot be fairly priced.
2. **Stage B on T1** (`seeky-bench perf` / `bakeoff --stage deploy`) for the
   finalists `fts5`, `fts5-trigram`, and one Tantivy configuration, including
   RSS and the interference ratio S5. Blocked: no T1 host in this run.
3. **A paired test path** in `seeky-bench bakeoff` (or an eval-side export of
   per-query values) so a Stage A screen can claim significance; today only
   `seeky-bench compare` on engine runs computes it.
4. **Code search is a separate screen**: the `code_enabled` configuration and
   identifier substrings are where the trigram variant is expected to win, and
   they were out of scope here.
5. **External-component wiring** (generation marker, manifest, outbox replay,
   rebuild cost, crash tests) belongs to the WP that adopts Tantivy, not to
   this screen.

## 5. Reproduction

- Driver: `crates/seeky-store/examples/lexical-screen.rs` (this work package).
- Harness area: `tools/seeky-bench/src/bakeoff.rs` (`lexical`), config
  `tools/seeky-bench/configs/lexical-screen.json`.
- Committed raw data: `raw/<candidate>.trec` and `raw/<candidate>.json`
  (per-query runs and the driver's build/latency/index-size statistics),
  `raw/slice-<slice>/` for the per-slice runs, `candidates*.json` for the
  manifests, `stage-a*/` for the `seeky-bench` outputs (`results.json`,
  `summary.md`, `pareto.json`, `deployment-costs.json`, `checksums.sha256`).
- Scripts: `build-candidates.ps1` and `build-slice-candidates.ps1` regenerate
  the manifests from the measured statistics; they never edit a number.
- Data directories and the shared Cargo target stayed outside the worktree and
  are not committed.
