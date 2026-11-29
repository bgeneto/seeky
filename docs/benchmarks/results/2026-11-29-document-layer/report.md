# 2026-11-29 — search: document layer aggregation and per-signal ablation (WP-4.4)

| Field | Value |
|---|---|
| Work package / spec | WP-4.4 / [SPEC-0010](../../../specs/SPEC-0010-ranking-pipeline.md) v0.2 (R23–R27, §5.4) |
| Hypothesis | Grouping by document with a passage cap and a weighted sum of the §5.4 signals (`p_max`, `p_topk`, `coverage`, `title`, `consensus`, `length_prior`) ranks documents better than the v1 "best passage" score, and each signal's contribution can be measured by disabling it alone |
| Gate(s) | **R26 ablation row** (one leave-one-out row per signal) and the start of **B3**. Q1/Q2 are **not** evaluated: no index was built and no `sdc-test` quality run exists for this stage (see §3.3) |
| Decision | **Inconclusive for weight selection** — the mechanism ships, the §4.2 provisional weights do not change, and `document.enabled` stays `false` in the as-built v1 path. See §4 |
| Commit | the WP-4.4 code commit; this report is committed on top |
| Config hash | `ed861df4ecb28cf4186c2b75a0ec69771dd283a9b57798cebba5a27d2f1b8aec` (`RankingConfig::default()`; **unchanged** from WP-4.1/4.2 — no shape and no default moved) |
| Hardware tier | **T2** (this workstation: Intel Core Ultra 7 265KF, 20 logical cores, Windows 11 Pro). No latency, throughput, or memory entry is a budget claim |

## 1. Setup

- **Corpus (fixture)**: the committed
  [`tests/document_layer.rs`](../../../../crates/seeky-search/tests/document_layer.rs)
  fixture — 6 synthetic documents over 10 passages. File titles and passage text
  are the only content; three fake, text-aware backends produce the first-stage
  rankings:
  - lexical: count of the query terms present in the passage;
  - filename: count of the query terms present in the title, mapped to the
    document's ordinal-0 passage;
  - dense: a fixed per-passage affinity scaled by the synthetic query vector's
    term axes (a fake embedding, not a model).
- **Fixed dev queries and judgments** (document level, grade 0–2):

  | query | grade 2 | grade 1 | grade 0 |
  |---|---|---|---|
  | `alpha beta gamma` | d1, d5 | d3, d2, d4 | d6 |
  | `beta gamma` | d2, d3 | d1, d5 | d4, d6 |
  | `alpha delta` | d6, d4 | d1, d3, d5 | d2 |

  The `test` split is not used; these are a fixed dev fixture, not `sdc-test`.
- **Systems compared** (same backends, same queries, same depths):

  | setting | document layer | weights |
  |---|---|---|
  | document layer off | disabled | not read; score = best fused passage |
  | all signals | enabled | §4.2 defaults: `p_max 1, p_topk 1, coverage 1, title 1, consensus 1, length 0`, `topk_k 3`, cap 8 |
  | without `<signal>` | enabled | all signals except that one (leave-one-out) |
  | no signals | enabled | every weight 0 |

  Dedupe, rerank, diversity, and snippets are disabled in every row so the row
  isolates the document layer. Candidate depths are the §4.2 defaults
  (filename 40, lexical 200, dense 200, visual 0); `limit = 50` so no row is
  depth-starved.
- **Metric**: document-level nDCG@10 with exponential gains (`2^rel − 1`) and
  MRR of the first **grade-2** document; means over the three queries. The
  metric consumes `RankingOutcome::documents` — the layer's own ordered output —
  not the v1 hit list (see §3.2).
- **Command** (from the workspace root, Windows PowerShell):

  ```powershell
  cargo test -p seeky-search --test document_layer document_layer_ablation_report -- --nocapture
  ```

  Raw output: [`raw/ablation.txt`](raw/ablation.txt).

## 2. Results

### Quality (document-layer ordering, mean of 3 dev queries)

| setting | mean nDCG@10 | mean MRR | Δ nDCG vs off | Δ nDCG vs all | Δ MRR vs all |
|---|---:|---:|---:|---:|---:|
| document layer off | 0.8629 | 0.6667 | — | −0.0537 | −0.1667 |
| **all signals** | **0.9166** | **0.8333** | **+0.0537** | — | — |
| without `p_max` | 0.9166 | 0.8333 | +0.0537 | 0.0000 | 0.0000 |
| without `p_topk` | 0.8629 | 0.6667 | 0.0000 | −0.0537 | −0.1666 |
| without `coverage` | 0.9166 | 0.8333 | +0.0537 | 0.0000 | 0.0000 |
| without `title` | 0.9166 | 0.8333 | +0.0537 | 0.0000 | 0.0000 |
| without `consensus` | 0.9166 | 0.8333 | +0.0537 | 0.0000 | 0.0000 |
| without `length_prior` | 0.9166 | 0.8333 | +0.0537 | 0.0000 | 0.0000 |
| no signals | 0.8367 | 0.6111 | −0.0262 | −0.0799 | −0.2222 |

Per-query document order and metrics (from `raw/ablation.txt`):

| setting | q1 `alpha beta gamma` | q2 `beta gamma` | q3 `alpha delta` |
|---|---|---|---|
| document layer off | d1,d3,d2,d4,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d1,d4,d6,d3,d5 0.839/0.500 |
| all signals | d1,d3,d4,d2,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d4,d6,d1,d3,d5 1.000/1.000 |
| without `p_max` | d1,d4,d3,d2,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d4,d6,d1,d3,d5 1.000/1.000 |
| without `p_topk` | d1,d3,d2,d4,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d1,d4,d6,d3,d5 0.839/0.500 |
| without `coverage` | d1,d4,d3,d2,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d4,d6,d1,d3,d5 1.000/1.000 |
| without `title` | d1,d3,d4,d2,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d4,d6,d1,d3,d5 1.000/1.000 |
| without `consensus` | d1,d3,d4,d2,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d4,d6,d1,d3,d5 1.000/1.000 |
| without `length_prior` | d1,d3,d4,d2,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d4,d6,d1,d3,d5 1.000/1.000 |
| no signals | d1,d2,d3,d4,d5 0.921/1.000 | d1,d2,d3,d5 0.828/0.500 | d1,d3,d4,d5,d6 0.760/0.333 |

### Performance

Not measured. This work package adds one aggregation pass over the capped
candidate set (≤ 160 passages at the §4.2 defaults) and no allocation-heavy
work in the fused path; S1–S6 remain WP-4.12/WP-1.7's, and no budget is claimed
or changed here.

## 3. Analysis

### 3.1 What the deltas say

- **The document layer's only measurable gain on this fixture comes from
  `p_topk`.** Removing it reproduces the "off" order exactly. On this corpus
  every document with more than one capped passage is separated by the mean of
  its top-3 fused scores, while the best-passage score is a near-tie. The
  leave-one-out rows for `p_max`, `coverage`, `title`, and `consensus` have a
  zero delta: with equal provisional weights the sum produces the same order
  whichever of them is removed, so this fixture cannot separate them.
- **`length_prior` is off by construction** (`document.weights.length = 0`,
  R38): its row is identical to "all signals". WP-4.6 owns the curve and the
  weight.
- **"No signals" is worse than "off"**: with every weight zero the document
  score is 0 for everyone and the order falls back to document ID, which is the
  spec's sum-of-enabled-signals contract, not a bug. It confirms that a
  configuration must enable at least one signal to be meaningful.
- **The absolute gain is small and not significant**: +0.0537 nDCG@10 and
  +0.1667 MRR over three queries with seven documents is a mechanism check, not
  a quality claim. The Q2 significance rule is not applied here.

### 3.2 What this report does and does not measure

- It measures `RankingOutcome::documents`, the ordered document list the
  document layer produces. The v1 blocking hit list is passage-level and is not
  reordered by the document score, so a leave-one-out signal cannot move a hit
  until WP-4.9 (MMR) consumes the document order. That is why the outcome's
  **hit** list is byte-identical across all rows; the report says so instead of
  presenting hit-level nDCG that would be identical everywhere.
- It does not measure the v1 path: `search_first_stage` (the engine path) uses
  `baseline_config`, which keeps `document.enabled = false`, and
  `golden_lexical` passes with the committed snapshot unchanged (see §3.4).
- It does not measure the per-document passage cap's quality effect. The cap
  changes `p_topk` on documents with more than three passages only; the fixture
  has at most two, so the cap is exercised by the unit and pipeline tests
  (`document_cap_keeps_top_passages`, `cap_drops_are_counted`,
  `truncation_sets_candidate_cap_reached`), not by this table.

### 3.3 Why not `sdc-smoke`

`seeky-bench` cannot yet pass a `RankingConfig` into the engine: `search_ranked`
and `RankingDiagnostics` transport (SPEC-0010 R58) are still Open, and
`Engine::search` uses the v1 `baseline_config`. Running the document layer on
`sdc-smoke` would therefore require changing `seeky-engine`/`seeky-bench`, which
is outside WP-4.4's owned paths. The task allows the WP-4.1 fixture set, so the
ablation uses it and the real-corpus run is a follow-up once R58 lands. This is
a coverage gap, not a hidden result.

### 3.4 Behaviour changes to report

- **v1 path unchanged**: `baseline_config` still disables the as-built document
  layer for `Engine::search`; `golden_lexical` passes byte-identically, the
  `RankingConfig` default hash is unchanged, and `cargo tree -p seeky-search`
  shows no `seeky-store`.
- **The document layer is now a real stage on an explicit config**: with
  `document.enabled = true` the pipeline caps passages (already in WP-4.1) and
  now computes the §5.4 signals, scores, and order. `RankingOutcome` carries the
  new `DocumentLayerReport` (`enabled_signals`, `documents`, `dropped_by_cap`)
  so a report can name a disabled signal; `RankingDiagnostics` keeps its §4.3
  shape.
- **`DepthReport::candidate_cap_reached` is now also set when the per-document
  cap drops a passage** (R27), using the existing SPEC-0002 §9.4.1 flag.
- **Ordering inside a document is now explicitly R8** (fused score descending,
  then passage ID ascending) rather than trusting the fused input order; the
  fused input already had that order, so no value changes.

### 3.5 Threats to validity

- Three queries, six documents, fake backends: the table demonstrates the
  mechanism and the per-signal switch, not a ranking effect. No confidence
  interval is meaningful, so none is reported.
- The dense channel is a synthetic affinity, not an embedding model; the
  document-layer signals consume ranks and fused scores only, so a real
  generation changes the numbers, not the formula.
- `title` uses the fake filename scores (term counts in the title). A real
  filename backend's calibration (ADR-0031) will change the raw values; the
  min-max form is what this work package fixes.

## 4. Decision and follow-ups

**Decision: Inconclusive for weight selection; mechanism adopted.** The
document layer implements R23–R27 and every signal is individually switchable.
The §4.2 provisional weights stay `p_max 1, p_topk 1, coverage 1, title 1,
consensus 1, length 0`; this fixture is too small to justify a change, and Q5
stays open. `document.enabled` stays `false` in the v1 `baseline_config` because
nothing consumes the document order until WP-4.9 and the task requires the v1
path to stay byte-identical.

Follow-ups:

- **WP-4.1 / R58**: expose `search_ranked` so the ablation can run on
  `sdc-smoke`/`sdc-test` dev with the real backends and a per-category report
  (Q1/Q2). Until then this report is fixture evidence.
- **WP-4.6**: owns the `length` weight and the `length_prior` curve; the formula
  is implemented and tested here (weight 0 by default).
- **WP-4.9**: MMR consumes the document order, which is when a document-layer
  signal first becomes user-visible; re-run this ablation at hit level there.
- **WP-4.7**: `document.topk_k` interacts with candidate depth; measure `k` once
  the fusion depths move.

## 5. Reproduction

All commands from the workspace root, Windows PowerShell.

```powershell
# 1. The §5.4 unit and property tests.
cargo test -p seeky-search --lib document::aggregate

# 2. The pipeline wiring, the cap flag, and the ablation table (§2).
cargo test -p seeky-search --test document_layer -- --nocapture

# 3. The WP-4.1 invariants and the v1 identity.
cargo test -p seeky-search --test pipeline
cargo test -p seeky-engine --test golden_lexical

# 4. Inspection: no store dependency.
cargo tree -p seeky-search
```

Checks run for the code commit: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`,
`cargo test --workspace`, `cargo deny check`, `cargo tree -p seeky-search` (no
`seeky-store`).

The table is generated by `document_layer_ablation_report`, which asserts the
committed means; a change to the aggregation fails the test and shows up in the
reprinted numbers.
