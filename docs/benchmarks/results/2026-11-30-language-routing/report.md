# 2026-11-30 - language routing and the analyzer-only rebuild (WP-3.9)

- **Work package:** WP-3.9 (language ID and per-language analyzer wiring)
- **Spec:** [SPEC-0008](../../../specs/SPEC-0008-document-extraction.md) R15, R16
  (`SPEC-0008-R15`, `SPEC-0008-R16`); [SPEC-0006](../../../specs/SPEC-0006-storage-index-backends-and-generations.md)
  R31 and §4.3
- **ADR:** [ADR-0030](../../../adr/0030-lexical-engine-and-analyzer.md) (accepted:
  FTS5 `unicode61 remove_diacritics 2` stays the default)
- **Branch:** `wp/3.9-language-analyzer`, based on `main` at `6412514`
- **Host:** Windows x64 development machine (T2); no T1 host available
- **Metrics:** `seeky-bench bakeoff lexical --stage screen` over TREC runs, i.e.
  `seeky-eval` only. No metric is computed in the driver.

## 1. What this run answers

WP-3.9 adds an explicit generation-level language router and proves the R16
mechanism (an analyzer change creates a new text generation with a different
lexical build key while every vector is reused from the embedding cache). This
report answers the one quality question that decision raises:

> Does the only language-specific analyzer the shipped build can select (FTS5
> `porter`, English stemming) beat the language-neutral default on the pt and en
> slices?

It does not. The router therefore keeps the as-built analyzer for every corpus
that reaches it, and the default configuration, build keys, and goldens are
unchanged.

## 2. Method

- **Corpus:** the committed `sdc-smoke` `dev` split, corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`
  (180 documents, 2,172 passages). Judgment set `sdc-smoke-v1`, `dev`.
- **Driver:** `crates/seeky-store/examples/lexical-screen.rs` (this work
  package). It indexes the frozen committed passages with one analyzer and
  writes a document-level TREC run, so extraction, chunking, and the model are
  excluded and only the analyzer differs.
- **Candidates:**
  - `fts5` - `{"tokenizer":"unicode61 remove_diacritics 2"}`, the language-neutral
    default (`AnalyzerRouting::Uniform`).
  - `fts5-porter` - `{"tokenizer":"porter","language":"en"}`, the configuration
    `AnalyzerPolicy::ByDocumentLanguage.route(&["en", ...])` records for an
    English-only corpus.
- **Slices:** all 40 `dev` queries, the 20 English queries, and the 15
  Portuguese queries.

Commands (from the repository root; data directories and raw outputs are
outside the worktree when regenerated):

```powershell
$env:CARGO_TARGET_DIR="<shared target>"
cargo build -p seeky-store --release --example lexical-screen
# per variant (fts5, fts5-porter) and per slice (all, en, pt):
lexical-screen --variant <id> [--slice en|pt] `
  --corpus-root bench/corpora/sdc/sdc-smoke `
  --judgments bench/qrels/sdc/sdc-smoke-v1 `
  --data-dir <scratch>/<id>-<slice> `
  --run docs/benchmarks/results/2026-11-30-language-routing/raw/<slice>/<id>.trec `
  --stats docs/benchmarks/results/2026-11-30-language-routing/raw/<slice>/<id>.json
seeky-bench bakeoff lexical --stage screen `
  --candidates docs/benchmarks/results/2026-11-30-language-routing/candidates-<slice>.json `
  --corpus sdc-smoke --split dev `
  --output docs/benchmarks/results/2026-11-30-language-routing/stage-a[-<slice>]
```

The per-slice runs are scored over the dataset's full 40 queries, so the
slice figure is the macro nDCG@10 multiplied by `40/n_slice` (en x2, pt x2.667),
exactly as the WP-2.7 report records; ratios between candidates inside a slice
are unaffected.

## 3. Results

`dev`, depth 100, document-level judgments. Macro nDCG@10 as the harness emits
it (over all 40 queries); the slice columns are the same runs expressed over the
slice's own queries.

| Candidate | Analyzer | nDCG@10 | en (x2) | pt (x2.667) | MRR@10 | Recall@100 | Success@1 |
|---|---|---:|---:|---:|---:|---:|---:|
| `fts5` | `unicode61 remove_diacritics 2`, language-neutral | **0.5003** | **0.5401** | **0.4341** | 0.5110 | 0.8408 | 0.4750 |
| `fts5-porter` | `porter`, recorded as `en` | 0.4697 | 0.5152 | 0.3939 | 0.4851 | 0.8470 | 0.4500 |
| Delta (points) | | **-3.06** | **-2.49** | **-4.02** | -2.59 | +0.62 | -2.50 |

Per-slice raw macro figures from `stage-a-en/summary.md` and
`stage-a-pt/summary.md`: en 0.3375 -> 0.3220 (-1.55 points), pt 0.1628 ->
0.1477 (-1.51 points).

### Reproduction check

The neutral candidate reproduces the committed WP-2.7 numbers exactly, so this
tree serves the same index as the one that bake-off priced:

| Figure | This run | Committed (WP-2.7) |
|---|---:|---:|
| `fts5` nDCG@10 (all) | 0.5003 | 0.5003 |
| `fts5-porter` nDCG@10 (all) | 0.4697 | 0.4697 |
| `fts5` en slice | 0.5401 | 0.5401 |
| `fts5` pt slice | 0.4341 | 0.4341 |
| `fts5-porter` en slice | 0.5152 | 0.5151 |
| `fts5-porter` pt slice | 0.3939 | 0.3940 |

### Performance (provisional, T2, single run, cold data directory)

| Candidate | derived index bytes | build passages/s | query p95 ms |
|---|---:|---:|---:|
| `fts5` | 126,976 | 17,547 | 0.77 |
| `fts5-porter` | 147,456 | 17,377 | 0.45 |

The English stemmer costs 16 % more index bytes and nothing measurable in
latency at this corpus size.

## 4. Decision

1. **Keep the language-neutral analyzer as the default.** English stemming loses
   3.06 nDCG@10 macro and loses on both slices (-2.49 en, -4.02 pt), matching
   ADR-0030's earlier screen. `AnalyzerPolicy::Uniform` stays the default and no
   ADR is needed: nothing switches.
2. **Route only where it can help, and record it.** `AnalyzerPolicy::
   ByDocumentLanguage` is implemented and tested, but the shipped FTS5 build has
   a language-specific analyzer for English only; Portuguese, mixed, unknown, and
   unsupported corpora route to the neutral analyzer, so a mixed pt/en corpus
   (`sdc-v1`, `mldr-pt`) is unaffected by construction.
3. **R16 is proven at the store seam.** `analyzer_change_rebuilds_lexical_only`
   asserts the routed generation shares the vector instance, the space key, and
   every cache row, and that the rebuild embeds zero passages.

## 5. What was not measured, and why

- **No 95 % confidence interval.** `seeky-bench bakeoff --stage screen` reports
  point estimates and has no paired path (`results.json` from `seeky-bench eval`
  does); the run shows the "Weighted nDCG@10" column as `-` for the same reason.
  With n = 40 (and 20/15 per slice) the 1.5-point slice figures are inside the
  inspection-level noise floor, so they are treated as "not better", never as a
  significance claim. The paired test needs `seeky-bench eval` on the engine.
- **`sdc-v1` dev and the pinned `mldr-pt` dev slice were not re-run.**
  - Both corpora are absent from this checkout: `sdc-s` is generated on demand
    and git-ignored, and `mldr-pt` is download-only (`files_root: data/files`,
    absent). Generating/downloading them is a separate, long step.
  - Decisively, `seeky-bench eval` cannot select an analyzer today: the engine
    hard-codes `BackendDefaults::default().lexical`
    (`crates/seeky-engine/src/engine.rs`, `ensure_semantic_generation`). So an
    engine-level A/B of the routed analyzer is blocked until the engine calls the
    new routing API; that signature is reported with this PR.
  - The default path is byte-identical (`DEFAULT_ANALYZER_CONFIG`, the lexical
    build key, and the DDL are unchanged and asserted by
    `as_built_config_round_trips_unchanged` and
    `the_default_analyzer_keeps_the_as_built_table`), so `sdc-v1`/`mldr-pt`
    results cannot differ from the committed baselines by this change.

## 6. Threats to validity

- One synthetic corpus with a deliberate language mix and a small judgment pool
  (82-89 % unjudged at depth 20, recorded by the B0 report).
- Stage A indexes frozen passages, so extraction and chunking are excluded by
  design; an end-to-end run stays a Stage B step.
- Single run, T2 host: latency and throughput are indicative only.

## 7. Reproduction

- Driver: `crates/seeky-store/examples/lexical-screen.rs`.
- Harness: `tools/seeky-bench/src/bakeoff.rs` (`lexical` area).
- Committed raw data: `raw/<id>.trec` and `raw/<id>.json` (all 40 queries),
  `raw/slice-{en,pt}/` for the slice runs, `candidates*.json` for the manifests,
  `stage-a*/` for the harness outputs (`results.json`, `summary.md`,
  `pareto.json`, `deployment-costs.json`, `checksums.sha256`).
- Data directories and the shared Cargo target stayed outside the worktree and
  are not committed.
