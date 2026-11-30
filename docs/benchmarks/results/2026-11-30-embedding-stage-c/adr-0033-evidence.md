# ADR-0033 — accept / reject evidence for the orchestrator's measurement

> **Status: checklist, not evidence.** [ADR-0033](../../../adr/0033-chunking-recipe-and-context-header.md)
> is Accepted (delegated 2026-11-29) with **256/32/24 + heading path** as the
> target, but its own decision 2 makes that target conditional on a post-fix
> quality re-measure and a dense-space run. Neither exists yet. The deployed
> default is still the 1,200/200 character window; no default changes in this
> work package.
>
> **Decided on `dev` only; no held-out confirmation (ADR-0047).** The dense
> half runs on the full `sdc-v2` dev split; the `test` split stays sealed.

## 1. What is measured, and what is not

| Question | Evidence required | Why it is not answered yet |
|---|---|---|
| Is 256/32 quality-neutral post-fix? | paired lexical re-measure on the WP-2.10 dev slices, same documents and queries | the Stage A tie was measured **pre-fix**, when 3.12 % of 256/32 chunks were truncated |
| Does 256/32 hold in the deployed dense space? | the embedded engine, `bekko-a8m`, one config, only the chunk profile varies | Stage A is lexical; the header and chunk size are dense-space effects |
| Is 384/48 significantly better? | same run with `structure,target=384,overlap=48` | the Stage A +0.17-point estimate is not significant and was pre-fix |
| Is any recipe cheaper or more expensive in practice? | chunks, index bytes, I3, S2 | fewer chunks was **not** cheaper at this scale (Stage A: 40 % fewer chunks, 7 % larger data dir) |
| Does the header ever leak file metadata? | R18 inspection + the existing engine test | already proven; re-state, do not re-measure |

## 2. Runs to fill

All runs use the same corpus hash and judgment set as the Stage C run
(`sdc-v2` dev for the quality half). The only variable is the chunk profile.

### E1 — lexical re-measure (post-fix)

Profiles: deployed (no profile), `structure,target=256,overlap=32,min=24,header=1`,
`structure,target=384,overlap=48,min=24,header=1`.
Slices: `mldr-pt` dev (200 queries, 6,569 documents) and `sdc-v2` dev.
Metrics: `seeky-eval` weighted nDCG@10, per-category, paired 95 % CI, seed
`seeky-eval-v1`.

### E2 — dense-space run (deployed embedder)

Same three profiles, indexed with `bekko-a8m` (ADR-0043), one ranking config
([`configs/stage-c-cpu.json`](configs/stage-c-cpu.json)), depth 100. The pair
the queue runs first is [`chunking-candidates.json`](chunking-candidates.json):
the **code default `structure-384-48`** against the **ADR-0033 target
`structure-256-32`**, with the deployed 1,200/200 window as the optional
control. This is the run the ADR's consequence 4 calls unproven. Report the
primary score, Q2 slices/categories, chunks, index bytes, I3, S2.

The profile is still a `SEEKY_CHUNK_PROFILE` override and is not in the engine
config snapshot (ADR-0033 decision 6), so the pair's `compare` distinguishes the
arms by `system_id` and the index sidecar, not by the config hash. A move of
the default is a separate, measured change: **do not change
`ChunkRecipe::DEFAULT` on this evidence alone.**

### E3 — truncation share

Count chunks whose embedding input exceeds 512 real tokens with the deployed
tokenizer (`bekko-a8m` tokenizer, `max_tokens = 512`) on the same sample, per
profile. The ADR records 0.00 % at 256/32 and 0.01-0.05 % at 384/48 post-fix;
the measurement confirms or contradicts that on the stats corpus, not on the
estimator.

### E4 — header ablation (once, dense)

`header=1` versus `header=0` at the chosen target, same everything else. The
lexical ablation was unmeasurable; the dense run is the only place it can show
a benefit or a cost. Keep the header on unless the dense run shows a
statistically significant loss.

## 3. Fill this table

| Row | Deployed 1,200/200 | 256/32/24 | 384/48/24 | Header off (at target) |
|---|---:|---:|---:|---:|
| Weighted nDCG@10 (`mldr-pt` dev) | TBD | TBD | TBD | — |
| Weighted nDCG@10 (`sdc-v2` dev) | TBD | TBD | TBD | TBD |
| Δ vs deployed, 95 % CI | — | TBD | TBD | TBD |
| Δ 384/48 vs 256/32, 95 % CI | — | — | TBD | — |
| Worst Q2 slice/category delta | TBD | TBD | TBD | TBD |
| Chunks | TBD | TBD | TBD | TBD |
| Chunks over 512 real tokens | TBD | TBD | TBD | TBD |
| Index bytes | TBD | TBD | TBD | TBD |
| I3 passages/s | TBD | TBD | TBD | TBD |
| S2 p95 ms | TBD | TBD | TBD | TBD |

## 4. Accept / reject rule (write the verdict in one row)

Methodology §7 plus ADR-0033 decisions 2-4:

| Condition (all must hold) | Verdict |
|---|---|
| 256/32 is not significantly worse than the deployed window on either slice; no Q2 loss > 2.0 points with a CI excluding zero; truncation ≈ 0; I3/S2 hold | **Accept 256/32** as the default target (ADR-0033 decision 2 stands) |
| 384/48 is significantly better than 256/32 (CI excludes zero), no Q2 loss, truncation inside the recorded 0.01-0.05 %, and its cost is acceptable | **Supersede ADR-0033** to 384/48 (its own decision 2 says the target may move up after the re-measure) |
| 256/32 is significantly worse than the deployed window, or fails Q2, or fails I3 | **Reject the structure family for now**; keep the deployed window and record the finding |
| Every paired CI contains zero | **Tie**: keep 256/32 as the conservative target (anchored, structure-aware, budget-conforming), and record that 384/48 is viable but not selected |

A tie is not a reason to change the deployed default. ADR-0029's
reversible-and-conservative rule and ADR-0033 decision 1 keep the deployed
chunker until this table is filled. The verdict is **decided on `dev` only; no
held-out confirmation (ADR-0047)**.

## 5. The code/spec conflict this evidence must close

| Item | Current value | Binding document | Owner |
|---|---|---|---|
| Deployed chunker | 1,200/200 characters (`chunk_text`) | ADR-0033 decision 1 | WP-3.4 / WP-2.10 |
| `ChunkRecipe::DEFAULT` | **384/48/24**, `heading_path_format = 1` | code in `crates/seeky-core/src/extraction.rs` | outside this worker's paths |
| SPEC-0008 §4.5 v0.5 | `extract.chunk.target_tokens = 256`, overlap 32 | Accepted | WP-2.10 |
| `ChunkPlan::ADR_0033_TARGET` | 256/32/24, header on | added by this change | `seeky-extract` |
| Engine grid test | asserts `structure,target=384,… == ChunkRecipe::DEFAULT` | `crates/seeky-engine/src/chunker/tests.rs` | outside this worker's paths |

The constant and the engine test move together with the measured report: a
two-line `seeky-core` change (256/32) plus the engine test's literal, in the
same commit as the ADR-0033 verdict. This worker did not make that change
because the paths are outside the brief, and a default move without the measured
report is exactly what the task and ADR-0033 decision 1 forbid.

## 6. Proposed records (orchestrator applies)

### 6.1 Plan §15.3 — WP-2.10

```markdown
| 2.10 | <Done / In progress> | ... Stage B/C dense evidence on `sdc-v2` dev:
deployed 1,200/200 vs 256/32/24 vs 384/48 with `bekko-a8m`, chunk sizes and
truncation share, report in [`benchmarks/results/2026-11-30-embedding-stage-c/`](../benchmarks/results/2026-11-30-embedding-stage-c/adr-0033-evidence.md);
`ChunkPlan::ADR_0033_TARGET` pins the target recipe. | <Verdict: 256/32 stays /
384/48 supersedes / structure family rejected>; the deployed default is
<changed / unchanged>; `seeky-core` `ChunkRecipe::DEFAULT` and the engine grid
test <moved / still 384/48>; the config-snapshot key remains the follow-up;
decided on `dev` only, no held-out confirmation (ADR-0047). |
```

### 6.2 CHANGELOG

```markdown
- test(extract): pin the ADR-0033 target recipe (256/32/24, heading path on)
  and record that `ChunkRecipe::DEFAULT` still holds the pre-amendment 384/48
  pending the measured report; no default changes.
```

### 6.3 Decision log (after the measurement)

```markdown
### D-XXXX — Chunking recipe after the post-fix dense re-measure (YYYY-MM-DD)
- By: orchestrator, WP-2.10
- Question: is 256/32 the default, does 384/48 supersede it, or does the
  structure family stay a target only?
- Options: keep the deployed 1,200/200 window; adopt 256/32; adopt 384/48.
- Chosen: <verdict>, because <paired CI, Q2, truncation, cost>.
- Revert: a later re-measure on a refreshed judgment set supersedes it.
- Links: report, ADR-0033, §15.3 row.
```
