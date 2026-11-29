# 2026-11-29 — filename: partial-name and path index bake-off, Stage A

| Field | Value |
|---|---|
| Work package / spec | WP-2.8 / SPEC-0006 (R20–R23), SPEC-0003 (metrics) |
| Hypothesis | Ranking the filename channel by *how well a file matches* instead of by *recency* lifts the partial-name and exact-file categories enough to repay an extra index; among scored indexes, a term dictionary (`fst`), an FTS5 field, and a trigram table differ enough in cost to separate them |
| Gate(s) | S1 (≤ 30 ms p95); R3 (peak RSS ≤ 1.5 GB) reported for information; Q2 through the report's per-candidate quality. No I3: it counts passages per second, and a filename component indexes files |
| Decision | **Baseline beaten, challengers inconclusive.** The as-built SQL matcher loses 0.46–0.50 nDCG@10 to every challenger and answers the `filename_partial` category at rank 17–29 where all three challengers answer it at rank 1–2. The three challengers are a tie within noise at n = 40. The default stays `sql-filename`; [ADR-0031](../../../adr/0031-filename-index.md) is **Proposed** and names the preconditions for a switch |
| Commit | the WP-2.8 commits on `wp/2.8-filename-bakeoff` (challengers, scoring fix, driver and harness, this report, ADR-0031, smoke-gate check); measurement tree clean |
| Config hash | Not applicable at Stage A: the candidate manifest records each backend's identity and size (`candidates*.json`), and no engine `RankingConfig` is involved |
| Hardware tier | **T2, not T1**: Intel Core Ultra 7 265KF (20 cores), 63.7 GB, Windows 11 Pro. Every latency, build, and memory figure is *latency-provisional* and never a Stage B number |

## 1. Setup

- **Corpus**: `sdc-smoke` (committed), split **`dev`**, corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`. The
  default configuration (no source-code root) is indexed: **180 documents**,
  each with one ordinal-0 passage. A filename hit is a *file*, so the run maps
  file ids to corpus document ids and the evaluation stays document-level.
- **Queries**: the 40 `default`-configuration `dev` queries (25 `en`, 15 `pt`,
  5 `cross_lingual`) as the primary set, plus two category slices of 5 queries
  each: `filename_partial` (the file's own name is the query) and
  `exact_identifier` (an identifier such as `MAN-2025-0070`). `code_search`
  belongs to `code_enabled` and is out of this screen.
- **Systems compared** (baseline first). Each is a filename index behind the
  SPEC-0006 §4.4 `FilenameIndex` trait:

  | Id | Backend | Matching | Ranking |
  |---|---|---|---|
  | `sql` | `sql-filename` (as built) | `instr(lower(title), term) OR instr(lower(path), term)`, terms are ≥ 2 characters, boolean OR | PoC key only: `modified` seconds DESC, title, id |
  | `fts5` | `fts5-filename` | FTS5 field over `title` + `rel_path`, `unicode61 remove_diacritics 2`, deployed `"term"*` prefix shape | BM25, then the PoC key |
  | `fst` | `fst-filename` | `fst` term dictionary: exact token, token prefix, Levenshtein ≤ 1 | per-term weight (3 exact / 2 prefix / fuzzy by distance) summed over terms, then the PoC key |
  | `trigram` | `trigram-filename` | in-memory trigram table + substring verification; subsequence fallback for a term the table cannot find | per-term weight 3 substring / 1 subsequence summed over terms, then the PoC key |

- **Frozen inputs.** Every candidate sees the same documents (title,
  root-relative path, whole-second mtime from `metadata.modified_at`) and the
  same query text. The store build — which creates the file rows and the
  as-built index the baseline scans — is a shared cost reported once
  (92.7–114.1 ms); the per-candidate figure is the component's own build.
- **Retrieval depth.** 100 files per query, the deployed candidate depth
  (`candidate_depths.filename`).
- **Latency.** Five passes over the 40-query set, 200 samples per candidate,
  first pass writes the run. Methodology §6 wants 1,000 executions or 30
  repetitions before a number becomes a budget claim; 200 samples on a T2 host
  is neither, so S1 pass/fail in `stage-a*/summary.md` is indicative.
- **Metrics**: `seeky-bench bakeoff filename --stage screen` over TREC runs,
  i.e. `seeky-eval` only. No metric is computed in the driver or in a script.

Commands (from the repository root):

```powershell
$env:CARGO_TARGET_DIR="<shared target>"
cargo build -p seeky-store --release --features filename-challenger --example filename-screen
# per variant, into <scratch> outside the worktree:
filename-screen --variant <id> --corpus-root bench/corpora/sdc/sdc-smoke `
  --judgments bench/qrels/sdc/sdc-smoke-v1 --data-dir <scratch>/<id> `
  --run docs/benchmarks/results/2026-11-29-filename-bakeoff/raw/<id>.trec `
  --stats docs/benchmarks/results/2026-11-29-filename-bakeoff/raw/<id>.json
pwsh -File docs/benchmarks/results/2026-11-29-filename-bakeoff/build-candidates.ps1
cargo run -p seeky-bench --release -- bakeoff filename --stage screen `
  --candidates docs/benchmarks/results/2026-11-29-filename-bakeoff/candidates.json `
  --corpus sdc-smoke --split dev `
  --output docs/benchmarks/results/2026-11-29-filename-bakeoff/stage-a
```

The slice tables come from the same driver with `--slice filename_partial` /
`--slice exact_identifier` and the same script with `-Output
candidates-<slice>.json`. `seeky-eval` macro-averages over the dataset's 40
queries, so a slice figure is multiplied by `40 / 5 = 8` to express it over the
slice's own queries; ratios between candidates within a slice are unaffected.

## 2. Results

### Quality

All figures are `dev`, depth 100, document-level graded judgments, from
`seeky-eval`. The `40-query` columns are the deployed shape; the two slice
columns are already multiplied by 8 (see §1).

| Candidate | nDCG@10 (40) | MRR@10 (40) | Recall@100 (40) | Success@1 (40) | nDCG@10 filename_partial (5) | nDCG@10 exact_identifier (5) |
|---|---:|---:|---:|---:|---:|---:|
| sql | 0.0946 | 0.1546 | 0.5656 | 0.1000 | 0.0000 | 0.0000 |
| fts5 | 0.5596 | 0.6267 | 0.6870 | 0.5750 | 1.0000 | 0.5264 |
| fst | 0.5661 | 0.6079 | 0.6958 | 0.5500 | 1.0000 | 0.4864 |
| trigram | 0.5954 | 0.6729 | 0.8931 | 0.6000 | 1.0000 | 0.7000 |

**No confidence interval accompanies these numbers.** `seeky-bench bakeoff`
Stage A reports point estimates and has no paired test path; the statistic must
come from `seeky-eval`, not from a script. With n = 40 the 3–4 point spread
between `fts5`, `fst`, and `trigram` is treated as a tie by inspection, not by
test. The 0.46–0.50 nDCG@10 gap to the baseline is 5–6× larger than that spread
and larger than any plausible noise at n = 40, but it is still untested.

Where the first judged-relevant document sits, for the five `filename_partial`
queries (`raw/diagnostics.json`, a diagnostic, not a metric):

| Query | `sql` | `fts5` | `fst` | `trigram` |
|---|---:|---:|---:|---:|
| `q-sdc-smoke-v1-000026` Service Agreement - Client Alpha.epub | 21 | 1 | 1 | 1 |
| `q-sdc-smoke-v1-000027` Service Agreement - Delta Cooperative (digitalizado 10).png | 23 | 2 | 2 | 2 |
| `q-sdc-smoke-v1-000028` Supply Agreement - technical training.pdf | 26 | 1 | 1 | 1 |
| `q-sdc-smoke-v1-000029` Delivery Receipt - Client Beta (digitalizado 12).png | 29 | 2 | 2 | 2 |
| `q-sdc-smoke-v1-000030` Debit Note - material transport.pptx | 17 | 1 | 1 | 1 |

### Performance

Build, query, and memory figures on the T2 development host, one process per
candidate, five timing passes, cold component directory: **provisional**.

| Candidate | component build ms | derived index bytes | p50 ms | p95 ms | p99 ms | peak working set MB | documents/query | queries with no hit |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| sql | 0 (shared store) | 0 | 0.364 | 0.562 | 0.655 | 7.71 | 48.6 | 6 |
| fts5 | 142.3 | 77,827 | 0.087 | 0.203 | 0.325 | 8.02 | 39.2 | 10 |
| fst | 2.02 | 38,145 | 2.028 | 2.969 | 3.319 | 9.76 | 46.6 | 7 |
| trigram | 4.34 | 118,302 | 0.040 | 0.102 | 0.108 | 8.19 | 71.9 | 5 |

- **Derived index bytes** are the component directory the challenger owns. The
  as-built baseline owns none: its rows are the file table the deployment
  already has, and the query scans them.
- **Peak working set** is sampled every 10 ms from outside the process
  (`measure-rss.ps1`), because the workspace forbids `unsafe_code` and the
  driver therefore cannot call `GetProcessMemoryInfo` itself. It includes the
  store build, so it is a ceiling, not the component's own footprint; the
  spread across candidates (7.7–9.8 MB) is the only signal here. R3 (1.5 GB) is
  not at risk and is not claimed.
- **documents/query** counts what each backend returns at depth 100
  (`raw/diagnostics.json`). It explains both the recall column and a cost: a
  filename ranking is fused by RRF, so a backend that returns 72 documents per
  query feeds more candidates into fusion than one that returns 49.
- The store build (92.7–114.1 ms for 180 files with one passage each) is the
  same work for every candidate and is not a per-candidate cost.

### Pareto view

`stage-a*/pareto.json` and the summary's frontier. The frontier is degenerate
for a component with no download: quality x bytes x p95 puts the baseline at
zero bytes and lowest quality, and the three challengers differ by 1.5-3x in
bytes and up to 30x in latency. Read it with the tables above, not alone.

## 3. Analysis

1. **The as-built filename channel is the weakest link, and by a wide margin.**
   It matches a boolean OR of ≥ 2-character substrings and then orders the
   matches by recency (`modified` seconds DESC, title, id). A query naming a
   file exactly therefore competes with every file sharing one word, and the
   file itself lands at rank 17–29 in its own category. The category's
   nDCG@10 is 0.0000: nothing relevant reaches the top ten on any of the five
   queries. This is a design consequence, not a bug: the order exists because
   the WP-1.8 smoke gate pins it (decision log D-0006).
2. **Every scored index fixes it completely on this category.** All three
   answer 5/5 with the relevant file at rank 1 or 2, and all three lift the
   whole dev set from 0.09 to 0.56–0.60 nDCG@10. The gain is 0.46–0.50 absolute
   — five to six times the spread among challengers.
3. **Among the challengers, quality is a tie at n = 40.** `trigram` leads
   nDCG@10, MRR@10, Recall@100, and Success@1, but its lead over `fts5` is 3.6
   points and over `fst` 2.9 points, inside the noise this sample can resolve.
   The rank table above shows no separation at all on the category. No
   quality-based winner is claimed.
4. **Cost separates them where quality does not.**
   - `fst` is 15× the p95 of `fts5` and 29× that of `trigram` (2.97 ms against
     0.20 and 0.10 ms) for the smallest index (38 KB). The cost is the
     Levenshtein automaton and prefix enumeration per query term: the
     dictionary is tiny here, so the per-query automaton work dominates. At
     10,000 files the dictionary grows and this ratio is the first thing to
     re-measure.
   - `fts5` has the smallest index (77 KB) and is 14× cheaper per query than
     `fst`, but its build is 142 ms — 70× `fst`'s — because `commit` rebuilds
     the FTS5 content table, and it returns 10 empty results where the others
     return 5–7: BM25 over tokens has no substring, prefix-of-word, or typo
     path, which is exactly what a partial name needs.
   - `trigram` is the fastest (p95 0.10 ms, p99 0.11 ms — the tightest
     distribution of the four) and the broadest (Recall@100 0.89, 5 empty
     results), at 118 KB and 4.3 ms to build. Its recall partly reflects that
     it returns 72 documents per query against 49 for the baseline, so its
     RRF contribution is broader; Success@1 (0.60) and MRR@10 (0.673) are pure
     ranking measures and it leads there too.
5. **Diacritic folding is a real behavior gain, not a wash.** The as-built
   matcher lowercases inside SQLite, which folds ASCII only: `relatorio` does
   not reach `Relatório`. All three challengers fold both sides and match in
   both directions (pinned by `diacritics_and_case_fold_in_every_challenger`).
   For a Portuguese-first product (P5) that is the difference between a
   partial-name search working and not.
6. **Non-Latin names work in all four.** A Japanese and a Cyrillic file are
   found by their own characters in the token-based (`sql`, `fts5`, `fst`) and
   substring (`trigram`) backends. The challengers do not regress a script
   they do not know: `fold` leaves CJK and Cyrillic alone rather than guessing.
7. **The whole-second PoC order survives in every challenger.**
   `every_filename_challenger_keeps_the_poc_whole_second_order` pins that an
   equal-score tie keeps `modified` DESC, title, id across the same six files,
   so the smoke gate's invariant can survive an adoption: what changes is
   *which* files tie, not how a tie breaks. That makes a switch mechanically
   possible; it does not make it free of user-visible effect, because the
   ranking users see changes.
8. **Every challenger is an external component.** None lives in the
   source-of-truth database, so an adoption carries SPEC-0006-R17: a generation
   marker, the checksum manifest, idempotent outbox replay, a rebuild on
   corruption, and the disk accounting. The SQL baseline is transactional with
   the metadata commit and needs none of it.
9. **`FileChange` cannot express recency.** It carries `id`, `title`, and
   `rel_path` but no `modified`, so a writer driven only by the trait cannot
   reproduce the PoC tie-break. The challengers keep a known recency for an id
   and take the full [`FilenameDocument`] in the bake-off; a deployment needs
   the field in the change stream (a SPEC-0006 change) or the tie-break must
   move into the caller.
10. **Two defects were found and fixed before the numbers above were taken**,
    which is what a screen is for: the `trigram` subsequence fallback first ran
    whenever the result list was short, so it flooded ordinary queries with
    fuzzy neighbours (it now runs only for a term the trigram table cannot find
    at all); and the `fst` scorer first took the *maximum* weight per document
    across terms instead of summing per term, so a file matching four of five
    terms scored the same as one matching five. With the max, `fst` answered
    the `filename_partial` category at rank 9–26; with the sum it answers at
    rank 1–2 like the others. No number in this report predates the fix.

### Evidence in code

| Claim | Where it is pinned |
|---|---|
| R21 for every challenger (bounded, finite, sorted, deterministic) | `every_filename_challenger_obeys_r21` |
| R22 push-down for every challenger | `every_filename_challenger_pushes_down_top_k_of_allowed_units` |
| The PoC whole-second order survives a tie | `every_filename_challenger_keeps_the_poc_whole_second_order` |
| Partial names and path segments | `partial_names_and_path_segments_match_in_every_challenger` |
| Diacritics and case, both directions; the baseline does not fold | `diacritics_and_case_fold_in_every_challenger` |
| Japanese and Cyrillic names | `non_latin_names_match_in_every_challenger` |
| The exact file outranks its same-named scan | `exact_file_query_ranks_the_exact_file_first` |
| Bounded fuzzy matching, and the bound is per instance | `fst_and_trigram_match_a_typo_and_the_default_and_fts5_do_not` |
| Apply/commit/reopen, rename, delete | `updates_and_deletes_reach_the_component_on_commit` |
| Hostile query text never panics | `hostile_input_is_typed_and_never_panics` |
| The default backend did not move | `the_default_backend_is_still_the_sql_matcher`, `filename_channel_orders_by_whole_seconds_like_the_poc` |
| Folding and the term split | `folding_is_case_and_diacritic_insensitive_for_pt_and_en`, `query_terms_follow_the_as_built_split_rule` |

### Smoke-gate check

The WP-1.8 gate's configuration (`tools/seeky-bench/configs/ci-smoke-lexical.json`,
hardware-free lexical) was run on this branch and on `main` (`229c7a5`) with
`seeky-bench index` + `eval`, then `compare --gate wp1.8`:

- Across two worktrees the drop is **0.209 points**, inside the 1.0 ceiling.
  The residual is the artifact decision log D-0006 records: the filename channel
  matches the absolute path and orders by the file's mtime, and two worktrees
  differ in both. Proven, not assumed: the two indexes' passages are identical
  (`sha256` of every `passages` row, `7995a457…`) while the `files` rows differ
  only in `path` (worktree root) and `modified` (checkout time).
- With `SEEKY_BENCH_ROOT` pinned to one tree so both binaries read the same
  absolute paths and mtimes, the branch and `main` produce **byte-identical
  runs** (0 differing lines of 1,715; nDCG@10 `0.2698720349354011` on both) and
  `compare` reports a drop of **0.000000**.

WP-2.8 therefore changes no default retrieval behavior: the challengers are
unreachable without the feature, and `golden_lexical`,
`golden_hybrid_cpu`, and
`filename_channel_orders_by_whole_seconds_like_the_poc` all pass unchanged.

### Failure cases and threats to validity

- **No paired significance test** (see §2). Differences of 3–4 points among the
  challengers are treated as ties by inspection.
- **T2 host, no T1.** Every latency and memory figure is provisional and no
  requirement is Verified. Stage B (`bakeoff filename --stage deploy` on T1)
  has not run.
- **180 documents.** The corpus is the only committed fixed `dev` set;
  `sdc-s` (10,000 documents) needs the `sdc-v1` judgment set, which is not
  published. Candidate counts, index sizes, build cost, and the `fst` per-query
  automaton cost all scale with corpus size and are unmeasured past 180 files.
  This is the largest threat: the challengers are in-memory or scan-based, and
  only `fts5` has an index that grows sub-linearly with document count.
- **Five queries per slice.** The category conclusions rest on five queries;
  the ranks are stable across them, but the nDCG figures on the slices are
  single-digit counts of relevant documents.
- **One corpus, one language mix, deliberate duplicates.** `sdc-smoke` has
  duplicate and near-duplicate families by construction, which is realistic for
  a desktop corpus but favours a scorer that counts coverage (a copy with a
  suffix matches one fewer term).
- **`--slice` runs evaluate against the 40-query dataset**, so a slice figure is
  diluted by 8; §1 states the conversion, and the raw runs are committed.
- **Peak working set is sampled, not measured by the process.** 10 ms sampling
  can miss a short spike; it is a ceiling for comparison, not a budget figure.

## 4. Decision and follow-ups

Decision per methodology §7:

1. **The as-built SQL filename matcher is beaten, decisively.** Not by a
   marginal quality change but by 5–6× on nDCG@10 and by turning a category
   with nothing in the top ten into one where the exact file is at rank 1–2.
2. **No challenger is selected.** The three are a tie on quality at n = 40, no
   candidate has a Stage B number on T1, and none has a paired test. Per
   ADR-0029's "prefer the reversible and conservative option", the default
   stays `sql-filename` and `trigram-filename` is named the leading candidate
   in [ADR-0031](../../../adr/0031-filename-index.md) (Accepted, delegated),
   with `fts5-filename` as the lower-disk alternative.
3. **WP-2.8 is Done** for the Stage A evidence; the default switch stays gated
   on the named preconditions (Stage B, paired test, `modified` in
   `FileChange`, smoke-gate re-baseline, external wiring).

Follow-ups this report justifies:

1. **Stage B on T1** (`seeky-bench bakeoff filename --stage deploy`, or
   `seeky-bench perf`) for `trigram` and `fts5` against the baseline, including
   RSS and the interference ratio, plus the same screen on `sdc-s` for scaling.
2. **A paired test path** in `seeky-bench bakeoff` (or an eval-side export of
   per-query values) so this screen can claim significance.
3. **`modified` in `FileChange`** (a SPEC-0006 change) before any adoption, so
   a writer driven by the trait alone can keep the PoC tie-break.
4. **A smoke-gate re-baseline**: the challenger ranking changes which documents
   are returned for filename queries, which is exactly what the WP-1.8 gate's
   filename channel compares. Adoption needs a deliberate re-capture with the
   maintainer's visibility, not a silent drift.
5. **External-component wiring** (generation marker, manifest, outbox replay,
   rebuild cost, crash tests) belongs to the WP that adopts the winner.

## 5. Reproduction

- Driver: `crates/seeky-store/examples/filename-screen.rs` (this work package).
- Challengers: `crates/seeky-store/src/filename_challenger.rs`, behind the
  off-by-default `filename-challenger` feature.
- Harness area: `tools/seeky-bench/src/bakeoff.rs` (`filename`), config
  `tools/seeky-bench/configs/filename-screen.json`.
- Committed raw data: `raw/<candidate>.trec` and `raw/<candidate>.json` (runs
  and the driver's build/latency/size statistics), `raw/slice-<slice>/` for the
  slices, `raw/diagnostics.json`, `candidates*.json` for the manifests,
  `stage-a*/` for the `seeky-bench` outputs (`results.json`, `summary.md`,
  `pareto.json`, `deployment-costs.json`, `checksums.sha256`).
- Scripts: `build-candidates.ps1` regenerates the manifests from the measured
  statistics and never edits a number; `analyze-runs.ps1` produces the
  diagnostics (ranks, documents per query, overlap) and computes no metric;
  `measure-rss.ps1` samples the peak working set from outside.
- Data directories and the shared Cargo target stayed outside the worktree and
  are not committed.
