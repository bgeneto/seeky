# 2026-11-29 - search: reranker integration and Q6 evidence (WP-4.8)

| Field | Value |
|---|---|
| Work package / spec | WP-4.8 / [SPEC-0010](../../../specs/SPEC-0010-ranking-pipeline.md) v0.2 (R44-R49, 5.5); [ADR-0027](../../../adr/0027-progressive-reranking-budget.md) |
| Hypothesis | A cross-encoder reranker that meets S6 at a depth of at least 10 pairs adds >= 3.0 nDCG@10 over the Hybrid ordering (Q6). Mechanically, an absent or failing reranker never changes the ordering (R48), and the integration seam costs a small fraction of S6 |
| Gate(s) | **Q6 is not evaluable in this tree** (no ONNX cross-encoder is provisioned; WP-2.3 was only triggered for the reranker if no ORT candidate meets S6 - that check needs a model). **S6 is not measured** (no model). Measured: the R48 fail-open identity on the `sdc-smoke` dev split and the depth-50 integration seam cost |
| Decision | **No default change, no Q6 verdict.** The reranker stays in the default download per vision 5.1, `rerank.enabled` stays `true` in `RankingConfig`, and the deployed path reports `Skipped { NoModel }` + `Degraded { RerankerAbsent }` until a model is provisioned. The reranker matrix (Q6, S6, K1 depth) is **pending WP-2.3/SPEC-0005 provisioning** |
| Commit | `d17cf52` (R44-R49 mechanics and tests); this report and the raw runs are committed on top |
| Config hash | `ed861df4ecb28cf4186c2b75a0ec69771dd283a9b57798cebba5a27d2f1b8aec` (`RankingConfig::default()`, **unchanged** - no field, value or shape moved; the pair floor is a validation rule on `rerank.max_pairs`, not a new key) |
| Hardware tier | **T2** (this workstation: Intel Core Ultra 7 265KF, 20 logical cores, 63.7 GB, Windows 11 Pro). No latency or memory entry is a budget claim |

## 1. Setup

- **Corpus and split**: `sdc-smoke`, **`dev` only**, corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`; judgment
  set `sdc-smoke-v1`, hash
  `524300c7b5378ae2e8d96bdf9e06b131da99a285a00952a993327049c0e74c10`. All 40
  default-configuration dev queries. **No `test` split exists for this corpus
  and none was used.**
- **No reranker exists in this tree.** ADR-0027 moved the reranker to
  WP-4.8 and WP-2.3 starts only if no ORT candidate meets S6; no ONNX
  cross-encoder artifact, manifest, or weight is provisioned or committed
  (ADR-0022 forbids committing weights). The harness therefore measures the two
  things that need no model: the fail-open identity (R48) and the integration
  seam's own cost.
- **Inputs are the committed first-stage runs**, replayed through the real
  pipeline (the WP-4.7 pattern): `2026-11-29-lexical-bakeoff/raw/fts5.trec` and
  `2026-11-29-filename-bakeoff/raw/sql.trec`, with fake `LexicalIndex`,
  `FilenameIndex` and `Hydration` implementations over the run rows. Analysis,
  retrieval, fusion, hydration, grouping and ordering are the shipped code; only
  the backends are fake. The analyzer receives the corpus extension registry
  (SPEC-0010-R18), as in the WP-4.7 report.
- **Systems** (same backends, queries and depths; document layer, dedupe,
  diversity and snippets disabled so the row isolates the reranked emission):

  | id | rerank config | wiring |
  |---|---|---|
  | `rerank-absent` | `enabled = true` (default) | `RerankWiring::none()`: no model, the deployed path today |
  | `rerank-disabled` | `enabled = false` | none; the mechanism's off state |

- **Metric**: document-level nDCG@10, MRR@10, Recall@10, Recall@100, Success@1
  from `seeky-eval` only; macro means over 40 queries; paired
  randomization/bootstrap (10,000 resamples, alpha = 0.05, seed
  `seeky-eval-v1`). A difference inside the CI is a tie.
- **Seam latency**: 200 repeats over a fixed 25-document x 2-passage fixture
  (50 pairs) with a **zero-cost in-process scorer** (`SeamScorer`, not a model;
  its scores are `1 / (len + 1)`) and a fixed-step clock, in a release build.
  It times pair selection, the 50 score-cache SHA-256 keys, the 13 micro-batch
  handoffs, and score integration - the share of S6 the mechanism consumes
  before inference. It is **not** a reranker latency measurement.
- **Command** (from the workspace root, Windows PowerShell):

  ```powershell
  pwsh -File docs/benchmarks/results/2026-11-29-reranker/run.ps1
  ```

  It writes [`raw/`](raw/) beside itself: `rerank-absent.trec`,
  `rerank-disabled.trec`, `metrics.txt`, `paired.txt`, `latency.txt`,
  `latency-samples.txt`, `setup.txt`, `inputs.sha256`.

## 2. Results

### 2.1 Fail-open identity (R48), 40 dev queries

| System | nDCG@10 | MRR@10 | Recall@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| `rerank-absent` (no model wired) | 0.3381 | 0.3382 | 0.5005 | 0.9103 | 0.2250 |
| `rerank-disabled` | 0.3381 | 0.3382 | 0.5005 | 0.9103 | 0.2250 |

Paired differences (`rerank-absent` minus `rerank-disabled`), full table in
[`raw/paired.txt`](raw/paired.txt):

| metric | delta | 95 % CI | verdict |
|---|---:|---|---|
| nDCG@10 | +0.000000 | [0.000000, 0.000000] | tie (exact identity) |
| MRR@10 | +0.000000 | [0.000000, 0.000000] | tie |
| Recall@10 | +0.000000 | [0.000000, 0.000000] | tie |
| Recall@100 | +0.000000 | [0.000000, 0.000000] | tie |
| Success@1 | +0.000000 | [0.000000, 0.000000] | tie |

The two `.trec` files are identical row for row (same queries, documents, ranks
and scores); they differ only in the run id column. The recorded outcomes in
[`raw/setup.txt`](raw/setup.txt):

```text
rerank-absent.skipped:no_model=35
rerank-absent.skipped:query_class=5
rerank-disabled.disabled=35
rerank-disabled.skipped:query_class=5
```

35 queries report `Skipped { NoModel }` plus one `Degraded { RerankerAbsent }`
event; the 5 `identifier` queries report `Skipped { QueryClass }` and never
consider the reranker (R19). That is R48 on the deployed path: an absent model
is a typed skip, a typed event, and the Refined ordering unchanged.

### 2.2 Depth-50 seam cost (not S6)

| path | p50 | p95 | notes |
|---|---:|---:|---|
| fail-open (`RerankWiring::none`) | 0 us | 0 us | returns before selection; no hashing, no call |
| zero-cost scorer, 50 pairs, micro-batch 4 | **244 us** | **277 us** | 13 scorer calls, 50 cache keys, integration |

Full samples: [`raw/latency-samples.txt`](raw/latency-samples.txt);
[`raw/latency.txt`](raw/latency.txt).

The mechanism costs **~0.28 ms p95 at depth 50** before any inference, i.e.
0.02 % of the 1.5 s S6 budget. Whatever S6 allows, the seam is not what
consumes it.

### 2.3 S6 projection from the committed WP-0.6 measurements (not a measurement)

ADR-0027 cites the WP-0.6 gate: `hs-rerank-1` published ONNX at depth 50 is
2,285 ms p50 / 4,966 ms p95 on the T1-emulated profile, i.e. ~45.7 ms and
~99.3 ms per pair. Dividing the S6 budget by those per-pair costs (arithmetic
on committed numbers, **not** a rerun) gives:

| per-pair basis | pairs affordable in 1,500 ms | verdict for the 10-pair floor |
|---|---:|---|
| p50 (45.7 ms) | ~32 pairs | floor fits |
| p95 (99.3 ms) | ~15 pairs | floor fits; depth 50 does not |

This reproduces ADR-0027's "roughly 15 pairs" and shows the floor is reachable
at that artifact's p95, but the **actual** S6 verdict needs the model in the
loop and belongs to WP-2.3/SPEC-0005 provisioning. It is reported here as a
projection and is not used to accept or reject anything.

## 3. Analysis

- **The fail-open guarantee is exact, not approximate.** Because the reranked
  emission only replaces the Refined ordering when the model returned finite
  scores within the budget, an absent model is a no-op: same hits, same scores,
  same ranks, and two typed markers (`SkipReason::NoModel`,
  `DegradeReason::RerankerAbsent`). The same holds for an inference error,
  a non-finite score vector, an exhausted budget, or a per-call cancellation;
  the unit tests cover each path with a fake model and a fake clock, no sleeps.
- **The seam is negligible.** 244 us p50 / 277 us p95 at depth 50 for
  selection, keying, batching and integration. The model dominates by three to
  four orders of magnitude, so the S6 design question is depth, not plumbing.
- **The 10-pair floor is a config rule, not a runtime reach.** Pair selection
  takes at most `rerank.max_pairs` and at most `documents x passages_per_document`;
  validation rejects an enabled stage below the floor
  (`rerank.max_pairs < 10`, or a configured depth product `< 10`) rather than
  silently scoring fewer pairs. S6 still wins: if the remaining headroom cannot
  fit one micro-batch of the floor, the stage records `Skipped { Budget }` and
  keeps the Refined order (R44/5.5).
- **What is not measured:** Q6 (needs a model), S6 (needs a model), K1 at
  >= 10 pairs (needs a model), and the engine-level integration (constructing
  the model, the rolling per-pair estimator, and the engine-owned cache). The
  numbers above say nothing about whether a reranker is worth shipping.
- **Threats to validity:** 40 queries, one corpus, two retrievers, no dense
  channel; the latency rows are one workstation (T2) with a synthetic fixture
  and a probe scorer, so they bound the seam and are not budget-eligible. The
  quality rows compare two configurations of the same pipeline, so they prove
  identity, not quality.

## 4. Decision and follow-ups

**Decision: Q6 pending, no default change.** No cross-encoder is provisioned,
so the reranker cannot earn its cost yet. The mechanics (R44-R49) are
implemented and tested; the deployed path stays fail-open and does not change
the as-built ordering or the `RankingConfig` hash. When WP-2.3/SPEC-0005 lands
an ONNX candidate, this harness becomes the Q6/S6 run with that model in
`RerankWiring`.

Follow-ups:

- **WP-2.3 / SPEC-0005**: provision the reranker artifact; then rerun this
  harness with the model (Q6 at depth 50 and at the largest depth that meets
  S6), and record the K1 re-derivation of ADR-0027 decision 4.
- **Engine wiring (WP-4.3/WP-4.8 integration)**: construct the cross-encoder
  from the active manifest, keep one process-local `RerankCache` per engine,
  and feed the rolling per-pair estimate from the previous pass. The
  `search_with_ranking_reranked[_in]` entry points and `RerankWiring` are the
  seam; no engine or store code changes in this work package.
- **SPEC-0010 4.2**: the R44 floor is expressed as validation on
  `rerank.max_pairs`/`rerank.documents` and `S6_RERANK_BUDGET_MS` replaces the
  "S6 remainder" prose for the default; propose a 4.2 range note and a
  changelog row (no shape change, no version bump).
- **Q13 (S6 over floor)** stays as the spec records it: a systematic
  `Skipped { Budget }` is a Q6 signal, not a silent overrun.

## 5. Reproduction

All commands from the workspace root, Windows PowerShell.

```powershell
# 1. R44-R49 unit, property and seam tests (no model, fake clock, fake reranker).
cargo test -p seeky-search --lib rerank
cargo test -p seeky-search --test pipeline

# 2. The v1 identity: goldens and the config hash unchanged.
cargo test -p seeky-engine --test golden_lexical
cargo test -p seeky-core --lib ranking

# 3. The fail-open and seam tables (scratch crate; writes raw/ beside it).
pwsh -File docs/benchmarks/results/2026-11-29-reranker/run.ps1
```

The harness prints the same tables that are committed in `raw/`, and
`raw/inputs.sha256` pins the five input files. It never opens the `test` split:
`load_sdc(..., Split::Dev, ...)` is the only dataset call.

Checks run for the code commit: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`,
`cargo test --workspace`, `cargo deny check`,
`cargo tree -p seeky-search` (no `seeky-store`).
