# 2026-11-29 — search: snippet engine and snippet-scorer bake-off (WP-4.10)

| Field | Value |
|---|---|
| Work package / spec | WP-4.10 / [SPEC-0011](../../../specs/SPEC-0011-snippet-engine.md) v0.2 (R1–R33, §6.2), [SPEC-0010](../../../specs/SPEC-0010-ranking-pipeline.md) §5.1 (`Refined`, `RankingStage::Snippets`) |
| Hypothesis | The heuristic snippet engine returns evidence-bearing snippets and costs a small fraction of S3 (≤ 400 ms p95). A model-backed scorer would only be adopted if it beat the heuristic by the pre-registered effect on evidence-hit rate or span F1 with a 95 % CI excluding zero, without regressing the other metric and while meeting S3 |
| Gate(s) | **S3 is not measured end-to-end** (no full Refined pass over `sdc-m` in this tree); the snippet pass alone is timed. **Quality is measured** on `sdc-smoke` dev and on a committed long-passage fixture. Model challengers are **not evaluable** (no snippet model is provisioned) |
| Decision | **Keep `snippets.engine = heuristic`, no ADR needed.** The default does not change (R24): the bake-off has no model row and the corpus fixture is degenerate for window choice. The quality comparison is deferred to a corpus with long passages and a provisioned `task = "snippet"` model (SPEC-0005/SPEC-0013) |
| Commit | `WP-4.10` commits on `wp/4.10-snippets`; this report and the raw runs are committed on top |
| Config hash | `7a461a3465d0bacd62d4d761d535e2a802947afddb7433abee3033640ca019a0` (`RankingConfig::default()`, **version 2**: SPEC-0011 added ten `snippets.*` keys) |
| Hardware tier | **T2** (this workstation: Intel Core Ultra 7 265KF, 20 logical cores, Windows 11 Pro). No latency entry is a budget claim |

## 1. Pre-registration (fixed before the run)

Written before the harness ran, so the metric cannot be chosen after the fact:

- **Primary metric**: evidence-hit rate, micro, per SPEC-0011 §6.2.
- **Secondary metric**: span F1, micro (§6.2).
- **Minimum effect**: **+0.02** (two percentage points) on the primary metric, with
  the 95 % bootstrap CI of the paired difference excluding zero. A tie keeps the
  heuristic (methodology §6–§7, SPEC-0011 §6.2).
- **Regression rule**: no significant decrease on the secondary metric.
- **Latency rule**: the snippet pass must fit inside S3 (≤ 400 ms p95) with
  headroom; a scorer that wins on quality but misses S3 is ineligible.
- **Paired test**: 10,000 paired bootstrap resamples (percentile CI) and a
  10,000-draw sign-flip randomization test, seed `0x5EED5EED`.

## 2. Setup

- **Corpus and split**: `sdc-smoke`, **`dev` only**, corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`; judgment
  set `sdc-smoke-v1`, hash
  `524300c7b5378ae2e8d96bdf9e06b131da99a285a00952a993327049c0e74c10`. All 40
  default-configuration dev queries. **No `test` split exists for this corpus and
  none was used** (`Split::Dev` is the only dataset call).
- **Inputs** (hashes in [`raw/inputs.sha256`](raw/inputs.sha256)): the `sdc-smoke`
  corpus and passages, the `sdc-smoke-v1` dev queries and qrels (with
  `evidence_spans`), and the committed lexical first-stage run
  `2026-11-29-lexical-bakeoff/raw/fts5.trec` as the returned document set.
- **Unit of evaluation** (§6.2): every dev (query, document) pair with document
  grade ≥ 2 and at least one gold `evidence_spans` entry on a judged passage —
  **22 pairs**, all 22 returned at depth 50. Gold spans are converted from
  passage-relative to document bytes by adding the passage's `start_utf8`
  (qrels spans are validated against the passage text, not the document).
- **Returned snippet**: the corpus has a document-level run only, so the harness
  uses the document's judged evidence passage with the best query-term coverage
  (identical for every system) and extracts one snippet from it through the real
  `seeky_search::extract`. That is §6.2's "highest-ranked returned passage"
  approximated by a passage-score surrogate; it cannot favour one system.
- **Systems**:

  | id | engine | scorer | note |
  |---|---|---|---|
  | `heuristic` | `heuristic` (default) | none | the deployed path (R23) |
  | `uniform` | `bi_encoder` | harness `UniformScorer` (0.5 per sentence) | model-free ablation: equal scores fall back to the leading sentence |

  The `bi_encoder` and `cross_encoder` **challengers are not evaluable in this
  tree**: no model is provisioned, ADR-0022 forbids committing weights, and
  SPEC-0005's `embed_query_batch` does not exist yet (SPEC-0011 §7 Q2). They are
  implemented behind `SnippetScorer` and are the rows this harness runs the day
  a model exists.
- **Latency**: one snippet pass over 50 fixed results (real corpus passages),
  200 repeats, release build, timing `extract` per result. It measures the
  snippet stage only — not the whole Refined emission.
- **Command** (from the workspace root, Windows PowerShell):

  ```powershell
  pwsh -File docs/benchmarks/results/2026-11-29-snippets/run.ps1
  ```

  It writes [`raw/`](raw/) beside itself: `metrics.txt`, `pairs.tsv`,
  `paired.txt`, `window-fixture.txt`, `latency.txt`, `latency-samples.txt`,
  `setup.txt`, `inputs.sha256`.

## 3. Results

### 3.1 Quality on `sdc-smoke` dev (22 pairs)

| System | evidence-hit micro | macro | span F1 micro | macro | precision | recall | misses |
|---|---:|---:|---:|---:|---:|---:|---:|
| `heuristic` | **1.000** | 1.000 | **0.6164** | 0.5987 | 0.4455 | 1.000 | 0 |
| `uniform` | 1.000 | 1.000 | 0.6164 | 0.5987 | 0.4455 | 1.000 | 0 |

Paired differences (`heuristic` minus `uniform`) from
[`raw/paired.txt`](raw/paired.txt):

| metric | delta | 95 % CI | randomization p | verdict |
|---|---:|---|---:|---|
| evidence-hit | +0.000000 | [0.000000, 0.000000] | 1.000 | tie |
| span F1 | +0.000000 | [0.000000, 0.000000] | 1.000 | tie |

**Why the two systems tie here:** the judged passages are short. The window
statistics in [`raw/metrics.txt`](raw/metrics.txt) are min 16 / mean 84 / max
**108** characters, so every snippet is smaller than `window_min_chars = 200`
and the whole passage is returned; sentence scoring cannot change the slice. On
this corpus the snippet is the passage, and span precision (0.4455) is bounded
by passage granularity, not by the window. The evidence-hit rate is saturated at
1.0 because every judged passage of a returned document contains its gold span.

Per-slice and per-category breakdowns are in `raw/metrics.txt` (`en` slice only;
`ExactIdentifier` 5 pairs, `FilenamePartial` 2, `NeedleInHaystack` 15).

### 3.2 Quality on the committed long-passage fixture (6 pairs)

The corpus cannot discriminate window choice, so the harness also evaluates a
synthetic fixture where the evidence sentence sits ~600 characters into a
~1,200-character passage ([`raw/window-fixture.txt`](raw/window-fixture.txt)):

| System | evidence-hit micro | span F1 micro | precision | recall | mean window |
|---|---:|---:|---:|---:|---:|
| `heuristic` | **1.000** | **0.3639** | 0.2224 | 1.000 | 300 |
| `uniform` | 0.000 | 0.000 | 0.000 | 0.000 | 311 |

The metrics and the window logic discriminate: a leading window misses the
evidence entirely, and the heuristic finds it. The fixture measures the
mechanism, not corpus quality, and it is not used for any adoption decision.

### 3.3 Latency of the snippet pass (S3 fraction, not S3)

| path | p50 | p95 | share of S3 (400 ms) |
|---|---:|---:|---:|
| 50 results, heuristic, release | **0.649 ms** | **0.809 ms** | **0.20 %** |

Full samples: [`raw/latency-samples.txt`](raw/latency-samples.txt);
[`raw/latency.txt`](raw/latency.txt). The snippet stage leaves essentially the
whole S3 budget to the rest of the Refined emission; S3 itself still needs an
end-to-end `sdc-m` run (WP-4.12/B3).

## 4. Decision

- **No default change.** `snippets.engine` stays `heuristic` (R24). No ADR is
  required because no rule or default moves; the report is the evidence for
  keeping the model-free default.
- **Challengers stay candidates.** A bi-encoder or cross-encoder scorer may only
  be adopted by a later report that (a) has a provisioned `task = "snippet"`
  model, (b) beats the heuristic by the pre-registered effect with a CI
  excluding zero on at least one metric, (c) does not regress the other, and (d)
  meets S3. None of that is measurable today.
- **The corpus fixture is too easy for snippet evaluation.** Every judged
  passage of `sdc-smoke` fits in one window, so the two metrics saturate. A
  future snippet evaluation needs documents whose judged passages exceed
  `window_max_chars`; this is recorded as a data gap for the corpus owner, not a
  code defect.

## 5. Raw artifacts

| File | Contents |
|---|---|
| [`raw/setup.txt`](raw/setup.txt) | corpus/judgment hashes, pair counts, the snippet config snapshot, window statistics |
| [`raw/inputs.sha256`](raw/inputs.sha256) | SHA-256 of every input file |
| [`raw/metrics.txt`](raw/metrics.txt) | per-system metrics plus slice/category breakdowns |
| [`raw/pairs.tsv`](raw/pairs.tsv) | per-pair hit, F1, overlap, lengths, window |
| [`raw/paired.txt`](raw/paired.txt) | paired deltas, bootstrap CI, randomization p, verdict |
| [`raw/window-fixture.txt`](raw/window-fixture.txt) | long-passage fixture table |
| [`raw/latency.txt`](raw/latency.txt), [`raw/latency-samples.txt`](raw/latency-samples.txt) | snippet-pass latency |
| [`bakeoff.rs`](bakeoff.rs), [`run.ps1`](run.ps1) | the harness and its runner (not part of the workspace build) |
