# 2026-11-30 — b1: provisional default embedder, pack verification, and a blocked B1

| Field | Value |
|---|---|
| Work package / spec | WP-2.12 / SPEC-0003 (R21, R25), SPEC-0005 (R28, R30), SPEC-0013 v0.5 (R6, R25, R32) |
| Hypothesis | The provisional default pack (ADR-0043) loads and serves through the engine, and the B1 pipeline (structured extractor + `bekko-a8m` + RRF, no new ranking stages) beats B0 on weighted nDCG@10. |
| Gate(s) | Q1/Q2 informatively only; S2, S5, I3, R1, R3, R4, D2 measured; **no gate is claimed** (dev split, sparse pool) |
| Decision | **Inconclusive for B1 as defined**: the structured extractor is not wired into the engine and the ranking config no longer expresses B0. The pack itself is verified end to end and the default is proposed in [ADR-0043](../../adr/0043-default-text-embedding-model.md). |
| Commit | `117143cd880fc960dedbdedf6653bc3679437c3b` (clean: `commit.dirty = false` in both `eval` runs; the release binary was built at this commit) |
| Config hash | search `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8`; index sidecar `7be3ab2bf4d9e1172105a07f2dbc41ba752dce99aee0d1d538d64578c3503da2` |
| Hardware tier | `T1-emulated` (Gate H3 profile: CPUs 0-7, 12 GiB Job Object, High Performance), **not budget-eligible**: the quiet window could not verify because the agent harness runs `node`/`python` |

## 1. Setup

### 1.1 Corpus and split

| Field | Value |
|---|---|
| Corpus | `sdc-s` at corpus hash `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` — the hash `sdc-v1` was retargeted to, identical to B0 |
| Split | `dev` only; no `test` query, qrels file, or confirmation was read |
| Judgment set | `sdc-v1`, `state: frozen`, hash `64ae5c256bcfb688a0e39e4e1ddd7ef983967f9cf46421f3a76435a5497a0c9b` |
| Queries | 322 (360 `dev` minus the 38 `code_search` queries; `--code-enabled` absent) |
| Indexed | 5,589 documents / 5,829 chunks — **62.1 % of documents and 5.3 % of the 109,689 canonical passages**, exactly B0's coverage |

`sdc-v2` is not published (no `test` judgments), so the brief's second corpus
slot does not exist yet.

### 1.2 Systems compared

| System | What it is |
|---|---|
| **B0** | The committed baseline: `sdc-v1` dev, dense PoC config at `2cd9f68`, `bekko-a8m/c721113d` variant `text-published_mixed` (SHA-256 `5f9c543…`), frozen v1 ranking config with document layer, dedupe, rerank, and diversity **off** |
| **B1-HEAD** | This commit's engine with the **shipped default pack** — the same artifact bytes (same SHA-256) described by the pack's `model.json` (`371cd292…`) and named by ADR-0043 — and the **v2 `RankingConfig`** the same `b0-poc-cpu.json` now derives (dedupe on, diversity λ 0.8, document layer on, rerank on, query router on, length prior, candidate depths 200) |
| **Pack smoke** | The same pack on the committed `sdc-smoke` corpus, to prove a dev build with `SEEKY_MODEL_DIR` returns semantic results |

The pack is the shippable shape: `model.json` declares exactly one variant (the
deployed `text_published_mixed` graph), plus the tokenizer, the 16-record
parity-on-load check, and the MIT licence bundle — 164.67 MB decimal.

### 1.3 Why this is not the B1 the plan defines — and what was done instead

The plan's B1 is "implement winners behind traits; new components, RRF fusion,
**no new ranking stages**". Two preconditions for that do not hold on this
commit, and neither belongs to WP-2.12:

1. **The structured extractor is not wired into the engine.** The engine's text
   path still runs `AsBuiltExtraction`
   (`crates/seeky-engine/src/extraction.rs`), which indexes the six legacy
   formats; the structured extractor is implemented in `seeky-extract` but its
   engine wiring is the open half of WP-3.4 (plan §15.3). The 62.1 % coverage
   above is the proof, not an assumption: the same 5,589 documents as B0.
   Producing the brief's "structured extractor + `bekko-a8m`" would mean
   changing another lane's path, which this worker does not own.
2. **The ranking config no longer expresses B0.** `b0-poc-cpu.json` is
   unchanged (`{"schema_version":1,"name":"b0-poc-cpu","backend":"cpu","semantic":true}`),
   but at this commit the harness derives the **v2** `RankingConfig` from it
   (`config.snapshot.json`: dedupe enabled, diversity λ 0.8, document layer,
   rerank enabled, query router, candidate depths 200), where B0's snapshot was
   the frozen v1 with every stage off. There is no entry point that asks for
   "B0's ranking, current code" (`Engine::search_ranked`, SPEC-0010-R58, is
   Open), so the comparison below measures the **whole commit-to-commit drift**,
   not the effect of the embedder.

What was measured instead is recorded as **B1-HEAD**: it answers "does the
shipped default pack run, and where does this commit stand against B0?", which
is what the ADR's revert rule needs to *not* fire, and what the next B1 must be
re-run against. **None of the quality delta may be attributed to the embedder**:
the artifact is byte-for-byte the one B0 already used.

### 1.4 Commands

```powershell
$bench = ".\target\release\seeky-bench.exe"
$env:SEEKY_MODEL_DIR  = "<external>\pack-shipped"       # the shipped pack shape
$env:SEEKY_ORT_LIB    = "<external>\onnxruntime.dll"

& $bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-cpu.json `
  --data-dir "<external>\b1\sdc-s-cpu" --output "<external>\b1\index"

& $bench eval --corpus sdc-s --split dev `
  --config tools\seeky-bench\configs\b0-poc-cpu.json `
  --data-dir "<external>\b1\sdc-s-cpu" --output "<external>\b1\quality-dev" `
  --judgment-set sdc-v1 --system-id b1-bekko-a8m --require-clean

# the same command into quality-dev-repeat, for determinism

& $bench compare `
  --baseline docs\benchmarks\results\2026-11-30-baseline-b0\quality-cpu-dev\results.json `
  --candidate "<external>\b1\quality-dev\results.json" `
  --output "<external>\b1\compare-b0-vs-b1" --seed seeky-eval-v1

pwsh -File tools\seeky-bench\scripts\run-t1-emulated.ps1 `
  -BenchExe $bench -Corpus sdc-s -Config tools\seeky-bench\configs\b0-poc-cpu.json `
  -DataDir "<external>\b1\sdc-s-cpu" -Output "<external>\b1\perf" `
  -QueriesFile bench\qrels\sdc\drafts\sdc-v1\queries.draft.jsonl `
  -Suite all -Stage single -Repetitions 30 -Queries 50 -Cpus "0-7" `
  -MemoryLimitBytes 12884901888 -WorkPackage WP-2.12 -Spec SPEC-0003
```

## 2. Results

### 2.1 Overall quality (document level, 322 queries)

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 | Success@1 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| B0 (PoC hybrid) | 24.32 | 24.50 | 29.97 | 2.49 | 32.51 | 37.86 | 28.37 | 24.22 |
| B1-HEAD (this run) | 29.47 | 31.19 | 34.70 | 2.65 | 40.05 | 45.19 | 32.54 | 25.78 |

### 2.2 Per category

| Category | n | B0 nDCG@10 | B1 nDCG@10 | Δ (points) | B0 R@100 | B1 R@100 |
|---|---:|---:|---:|---:|---:|---:|
| conceptual | 37 | 34.77 | 36.10 | +1.34 | 29.96 | 29.32 |
| cross_language | 34 | 2.49 | 2.65 | +0.16 | 12.47 | 11.91 |
| exact_identifier | 40 | 37.40 | 30.04 | -7.36 | 72.50 | 72.50 |
| exploratory | 35 | 56.75 | 59.72 | +2.97 | 22.30 | 22.63 |
| filename_partial | 40 | 8.69 | 7.79 | -0.89 | 32.50 | 32.50 |
| known_item | 44 | 26.30 | 22.45 | -3.85 | 70.45 | 70.45 |
| mixed_semantic_metadata | 42 | 0.00 | 42.16 | +42.16 | 0.00 | 57.14 |
| needle_in_haystack | 50 | 45.01 | 44.53 | -0.48 | 51.55 | 51.41 |

The harness emits no slice-level paired statistics, so these deltas are
descriptive. They are not significance claims (B0 §4.3 item 6 asks for the same
capability).

### 2.3 Paired comparison, B1-HEAD vs B0

Paired queries: 322; seed `seeky-eval-v1`. Positive Δ favours B1-HEAD.

| Metric | Δ (points) | 95 % CI (points) | p | Holm p | Verdict |
|---|---:|---|---:|---:|---|
| collapsible_duplicate_rate_10 | +0.577 | [+0.12, +1.04] | 0.0127 | 0.0127 | significant |
| duplicate_rate_10 | +0.857 | [+0.29, +1.44] | 0.0035 | 0.0035 | significant |
| family_recall_10 | +6.898 | [+3.86, +10.08] | 9.999e-05 | 9.999e-05 | significant |
| mrr_10 | +4.171 | [+1.25, +7.24] | 0.006899 | 0.006899 | significant |
| ndcg_10 | +4.368 | [+1.83, +7.07] | 0.0014 | 0.0014 | significant |
| recall_100 | +7.333 | [+4.58, +10.34] | 9.999e-05 | 9.999e-05 | significant |
| success_1 | +1.553 | [-2.17, +5.28] | 0.5064 | 0.5064 | notsignificant |
| weighted_primary | +5.153 | [+2.43, +8.04] | 0.0004 | 0.0004 | significant |

**No loss against B0.** The ADR-0043 revert trigger ("B1 shows a statistically
significant loss against B0") does not fire — with the caveat of §1.3 that this
is B1-HEAD, not the defined B1.

### 2.4 Performance (T1-emulated, not budget-eligible)

| Search (single stage) | p50 | p95 | p95 95 % CI | p99 |
|---|---:|---:|---|---:|
| warm_idle (1500 samples) | 27.28 | 53.39 | [51.00, 55.63] | 97.99 |
| warm_indexing (1500 samples) | 45.83 | 62.87 | [61.80, 63.78] | 71.37 |

Query embedding (batch 1): p50 0.72 ms, p95 1.14 ms, p99 2.11 ms.

Indexing: 42.4 files/s, 44.2 passages/s, 0.15 MB/s extracted text.

Interference ratio (S5): **1.524**, 95 % CI [1.484, 1.561] (idle p95 41.25 ms,
under indexing 62.87 ms).

RSS: idle 785.9 MB, peak 958.9 MB. Index bytes as walked: 467.6 MB
(80.22 GB/1M). The walked figure includes the uncheckpointed WAL (420.0 MB of a
597.7 MB data directory); after shutdown the store is 47.5 MB, i.e. about
**8.15 GB per 1M passages**.

| Budget | Target | Measured here | Verdict at 5,829 chunks |
|---|---|---|---|
| S2 hybrid p95 | ≤ 120 ms | 53.39 ms (single stage, idle) | provisional pass; staged numbers await WP-4.3 |
| S5 interference | ≤ 1.5 | 1.524 [1.484, 1.561] | **miss** (CI excludes 1.5) |
| I3 100k passages | ≤ 30 min | 44.2 passages/s ≈ 37.7 min | **miss** (projected) |
| R1 idle RSS | ≤ 300 MB | 785.9 MB | **miss** |
| R3 peak RSS (`sdc-m` budget) | ≤ 1.5 GB | 958.9 MB | pass at this scale only |
| R4 disk/1M | ≤ 2.5 GB | 8.15 GB/1M store-only | **miss** |
| D2 default download | ≤ 350 MB | 179.5 MB (pack + ORT runtime) | pass |

No result here is budget-eligible: `qualifies_for_budget = false` because the
quiet window could not be verified (the agent harness's `node`/`python`
processes were alive). The measurements are reported as measured, never as
qualified.

### 2.5 The pack loads and serves (the MUST that is provable today)

The shipped shape — `model.json` declaring only the deployed variant,
`text_published_mixed.onnx` (130,099,924 B, SHA-256 `5f9c543…`), the pinned
tokenizer, the 16-record load check, the licence bundle — was put in a directory
and opened through the documented dev override:

```
SEEKY_MODEL_DIR=<pack> seeky-bench index --corpus sdc-smoke ...   -> 93 documents / 98 chunks
SEEKY_MODEL_DIR=<pack> seeky-bench eval  --corpus sdc-smoke ...   -> 40 queries, 3,255 hits
```

`results.json` records the active model as `bekko-a8m/c721113d`, variant
`text-published_mixed`, SHA-256 `5f9c543…`, provider `cpu`; macro nDCG@10 is
0.3054 over the `sdc-smoke` dev queries. The same run against the fuller
external manifest (with the fp32 reference variant present) produced
byte-identical metrics, so the pack shape changes nothing but the file set.

### 2.6 Determinism

Two `eval` runs over the same index produced byte-identical `run.trec` files
(SHA-256 `bb1c72cedd4274ea7bf71621fcdbe0d298984f491e3e3774b0ed0385d08ad18a`)
and identical quality blocks.

## 3. Analysis

1. **The quality gain is pipeline drift, not the model.** The embedder artifact
   is the same SHA-256 B0 used. The +5.15 weighted points come with the v2
   ranking config (document layer, query router, length prior, dedupe) and the
   SDC date fix: `mixed_semantic_metadata` goes 0.00 → 42.16 because the
   regenerated `sdc-s` tree now carries each document's declared mtime (the
   content hash is unchanged), where B0 recorded the category as structurally
   unanswerable. `family_recall_10` +6.90 and `recall_100` +7.33 are consistent
   with the document layer and the date fix, not with a different encoder.
2. **Q2 does not pass against B0.** `exact_identifier` regresses 7.36 points and
   `known_item` 3.85, both beyond Q2's 2.0-point allowance, and the non-Latin
   slice falls from 54.92 to 38.91 (−16.0). The weighted primary hides this; a
   per-class fusion weight or an identifier override is the B0 §3 item 1
   follow-up (WP-4.2/WP-4.7), still open. **This is a ranking finding, not an
   embedder finding**, and it blocks any claim that the current default beats
   B0 on Q2.
3. **Extraction coverage is unchanged at 62.1 %**, so recall is still capped by
   unindexed formats and the brief's B1 (structured extractor) is unmeasurable.
   This is the single largest validity threat in the table above.
4. **The harness paired two runs with different config hashes silently.**
   `compare` accepted baseline system `ff833d6a` (frozen v1 config) against
   candidate `92af5e18` (v2 config) and reported CIs without a warning. B0 §4.2
   warned that two variants could *share* a hash; this run shows the opposite
   hole — different configs pair without a guard. A B1/B2 series needs
   `compare` to refuse a config-hash mismatch unless an explicit
   `--allow-config-drift` is passed, otherwise a cross-commit table looks like a
   model comparison.
5. **`seeky-infer` preflights the wrong variant.** Loading a manifest that
   declares the fp32 reference variant first and the deployed variant second
   fails with `MissingAsset { ModelWeights }` when the fp32 file is absent,
   because the loader verifies `component.variants[0]` before selecting. The
   pack therefore declares and ships only the deployed variant (SPEC-0005-R4
   asks for the *selected* variant). Recorded as an engine defect; not fixed
   here (outside this worker's paths).
6. **MUST items that hold.** The pack is a `tools/model-export` emission with
   parity vectors; the dev override returns semantic results; ADR-0043 names
   the model, variant, revision, and the revert rule.
7. **MUST items that do not hold.** The provisioning catalog entry is not on
   this branch: Lane W5 owns `crates/seeky-provision/**` and is reworking it
   under ADR-0042, so the catalog commit lives on
   `wp/2.12-provision-catalog` (see the PR body); the in-app check is a headless
   engine run, not a click-through (manual app checks are `[human]` hard stops);
   publishing is a maintainer action.

### Threats to validity

- **Emulated, unverified quiet window**: no result verifies a locked budget.
- **Sparse judgments**: B0 measured 82–89 % of top-20 results unjudged on
  `sdc-v1` dev (B0 §2.6); this run does not re-measure the pool, and the CIs
  reflect paired variance, not pool completeness.
- **Cross-commit comparison**: B0 is a different commit; its binary and this one
  differ in every merged change since `2cd9f68`.
- **One slice**: `beir-scifact` and `mldr-pt` were not re-run; a Portuguese
  regression large enough to fail Q2 would already show on `sdc-v1`'s pt slice,
  which moved 24.50 → 31.19, but that is not a substitute for Stage C.

## 4. Decision and follow-ups

- **No default change by this report.** ADR-0043 is the decision, it is
  Proposed, and it needs the ADR-0029 acceptance reviewer.
- **B1 must be re-run after WP-3.4's engine wiring lands** and after a B0
  ranking configuration becomes expressible (`Engine::search_ranked`,
  SPEC-0010-R58). Until both, no B1 table can attribute anything to the model.
- **Follow-ups:** (1) wire the structured extractor (WP-3.4) and re-index
  `sdc-s`; (2) guard `compare` against a config-hash mismatch; (3) fix the
  variant preflight in `seeky-infer`; (4) investigate the `exact_identifier` /
  `known_item` / non-Latin regressions before any Q2 claim; (5) run Stage C on
  `sdc-v2` once published.

## 5. Reproduction

- Committed artifacts: [`quality-dev/`](quality-dev/results.json) (full run),
  [`quality-dev-repeat/`](quality-dev-repeat/results.json) (determinism),
  [`perf/`](perf/results.json), [`compare-b0-vs-b1/`](compare-b0-vs-b1/results.json),
  and [`summarize.py`](summarize.py), whose output is §2 verbatim.
- Every table above is copied from those `results.json` files; no number is
  hand-edited. `summarize.py` reads them and the committed B0 baseline.
- Not committed: the `sdc-s` tree (git-ignored), the data directory, the
  external model pack, and the ONNX Runtime DLL. `config.snapshot.json`,
  `index/index.json`, and `system.models[]` pin the config, corpus, and model
  variant with its SHA-256.
- Environment: Windows 11 Pro 10.0.26200, Intel Core Ultra 7 265KF, 20 threads,
  63.7 GiB, ONNX Runtime 1.22.0 CPU provider, `seeky-bench` 0.1.0 release.

## 6. Post-R58 rerun (WP-4.1, SPEC-0010-R58)

`Engine::search_ranked` now exposes the evaluation-only
`RankedOutcome`/`RankingDiagnostics` of SPEC-0010 §4.3 without changing any v1
payload or the schema-2 configuration snapshot. The surface is proven by the
engine tests named in §6.1 (`bench_reads_ablation_signals_through_search_ranked`,
`search_ranked_is_not_a_shell_command`,
`ranking_diagnostics_contain_no_content_or_paths`) and the frozen v1 snapshot
fixture, **not** by the table below.

The table is the B1 rerun §4 asked for, now that WP-3.4's structured extractor
is the engine default: a fresh index at this commit over the same `sdc-s`
corpus and `sdc-v1` dev judgments, with the same `b0-poc-cpu` configuration and
an identical search config hash (`92af5e18…`). B1-HEAD reused an index built
before that extractor landed (5,589 documents / 5,829 chunks); this index covers
8,110 documents / 8,344 chunks. The deltas are cross-commit drift, not an R58
ranking effect. The B1 index could not be reused because its sidecar stores
absolute paths from another checkout; the model pack and corpus content hash
are unchanged.

| Field | B1-HEAD | post-R58 |
|---|---|---|
| Commit | `117143cd…` | `95245e6…` |
| Index | 5,589 docs / 5,829 chunks | 8,110 docs / 8,344 chunks |
| Config hash | `92af5e18…` | `92af5e18…` (identical) |
| Corpus / judgments | `sdc-s` `3dbc2e22…` / `sdc-v1` | same |
| Queries | 322 dev | 322 dev |
| System | `b1-bekko-a8m` | `post-r58` |
| Model | `bekko-a8m/c721113d`, `text-published_mixed` | same artifact |

The numbers are `summarize.py`'s output over the committed
[`post-r58/results.json`](post-r58/results.json) and
[`post-r58-compare/results.json`](post-r58-compare/results.json):

```text
## post-R58

| Metric | B1-HEAD | post-R58 | Δ (points) |
|---|---:|---:|---:|
| Weighted nDCG@10 | 29.47 | 34.51 | +5.04 |
| pt | 31.19 | 36.46 | +5.26 |
| en | 34.70 | 42.89 | +8.19 |
| cross-lingual | 2.65 | 0.19 | -2.46 |
| other | 40.05 | 44.71 | +4.66 |
| Recall@100 | 45.19 | 58.47 | +13.28 |
| MRR@10 | 32.54 | 36.23 | +3.69 |
| Success@1 | 25.78 | 27.33 | +1.55 |
| duplicate_rate_10 | 7.04 | 9.24 | +2.21 |
| family_recall_10 | 27.48 | 34.65 | +7.17 |

| Category | n | B1-HEAD nDCG@10 | post-R58 nDCG@10 | Δ (points) |
|---|---:|---:|---:|---:|
| conceptual | 37 | 36.10 | 36.46 | +0.36 |
| cross_language | 34 | 2.65 | 0.19 | -2.46 |
| exact_identifier | 40 | 30.04 | 28.72 | -1.32 |
| exploratory | 35 | 59.72 | 60.20 | +0.47 |
| filename_partial | 40 | 7.79 | 11.73 | +3.94 |
| known_item | 44 | 22.45 | 28.16 | +5.71 |
| mixed_semantic_metadata | 42 | 42.16 | 69.16 | +26.99 |
| needle_in_haystack | 50 | 44.53 | 50.25 | +5.71 |

Paired post-R58 vs B1-HEAD, same corpus and configuration:

| Metric | Δ (points) | 95 % CI (points) | p | Holm p | Verdict |
|---|---:|---|---:|---:|---|
| collapsible_duplicate_rate_10 | +0.456 | [-0.26, +1.17] | 0.215 | 0.215 | notsignificant |
| duplicate_rate_10 | +2.206 | [+1.20, +3.19] | 9.999e-05 | 9.999e-05 | significant |
| family_recall_10 | +7.170 | [+3.44, +11.04] | 9.999e-05 | 9.999e-05 | significant |
| mrr_10 | +3.687 | [+0.56, +6.82] | 0.0189 | 0.0189 | significant |
| ndcg_10 | +5.346 | [+2.66, +8.16] | 9.999e-05 | 9.999e-05 | significant |
| recall_100 | +13.279 | [+9.56, +17.09] | 9.999e-05 | 9.999e-05 | significant |
| success_1 | +1.553 | [-2.17, +5.28] | 0.5204 | 0.5204 | notsignificant |
| weighted_primary | +5.037 | [+2.32, +7.87] | 9.999e-05 | 9.999e-05 | significant |
```

- **What is attributable to this lane:** nothing in the table. `search_ranked`
  is a new read path over the same pipeline; the engine goldens and the WP-1.8
  smoke gate are unchanged and are not re-baselined.
- **What is not:** the weight gain is extraction coverage (structured extractor
  default, 62.1 % → 90.1 % of the 9,000 non-code documents) plus the
  declared-mtime corpus. The `mixed_semantic_metadata` +26.99 is the
  date-filter category becoming fully answerable on the wider index.
- **Q2 still does not pass:** `cross_language` drops 2.46 points (limit 2.0),
  so the current default still cannot claim Q2 against B1-HEAD.
- **Duplicates:** `duplicate_rate_10` rises 2.21 points, but the Q4 metric
  (`collapsible_duplicate_rate_10`) moves +0.46 with a CI that includes zero.
- **Still pending:** Stage C on `sdc-v2` (not published), a B0-control run that
  isolates the ranking config, and the perf series (not rerun; this section
  reports quality only).
