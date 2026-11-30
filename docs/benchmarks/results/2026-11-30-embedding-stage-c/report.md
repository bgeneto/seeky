# 2026-11-30 — embedder: WP-2.6 Stage C on `sdc-v2` dev (report skeleton)

> **Status: skeleton. No number below was measured.** The confirming run on
> `sdc-v2` **dev** has not happened. Every `TBD` is filled from the queue's
> `results.json`/`compare` output; never type a number from memory. The
> runnable inputs are in [`README.md`](README.md), and the decision evidence is
> [`adr-0043-proposal.md`](adr-0043-proposal.md) (embedder) and
> [`adr-0033-evidence.md`](adr-0033-evidence.md) (chunking).
>
> **Decided on `dev` only; no held-out confirmation (ADR-0047).** The `test`
> split stays sealed and `test_exposure` stays `unexposed`. This is the 1.0
> decision split by [ADR-0047](../../../adr/0047-release-1-0-decides-on-dev.md).

| Field | Value |
|---|---|
| Work package / spec | WP-2.6 Stage C, WP-2.10 Stage B/C / SPEC-0005 R30, SPEC-0008 §5.7, ADR-0047 |
| Hypothesis | The provisional default `bekko-a8m` holds its Stage B lead over `bekko-a25m` and `granite-97m-r2` on the full `sdc-v2` dev split, Q2 included; structure-aware 256/32 chunking is at least a quality tie with the code-default 384/48 in a dense space. |
| Gate(s) | Q1, Q2 on `sdc-v2` **dev** with paired 95 % CIs (ADR-0047 decision 1); the ADR-0043 revert rule; ADR-0033 quality/cost criteria. Q1 is the pipeline panel's gate; this run decides the embedder and does not claim Q1. |
| Decision | `TBD` — confirm `bekko-a8m`, or supersede ADR-0043 with the winning finalist; and 256/32 / 384/48 / reject for ADR-0033 |
| Commit | `TBD` (the queue records the commit and the clean-tree state) |
| Config hash | `TBD` — per system in `results.json`; the run config is [`configs/stage-c-cpu.json`](configs/stage-c-cpu.json), byte-equivalent to `b0-poc-cpu` |
| Hardware tier | `T1-emulated` (Gate H3: CPUs 0-7, 12 GiB job object, High Performance) unless the queue uses a physical T1; record `qualifies_for_budget` honestly |

## 1. Setup

### 1.1 Dataset and split

| Field | Value |
|---|---|
| Corpus | `sdc-s`, corpus hash `TBD` (compare with `3dbc2e22…` from the B0 re-baseline) |
| Judgment set | `sdc-v2`, hash `TBD` |
| Split | **`dev` only** (ADR-0047). 264 published dev queries; the evaluated population excludes the 38 `code_enabled` queries (ADR-0024) and the recorded exclusions, as in the B0 re-baseline (226 evaluated) |
| Test split | **sealed.** No 1.0 decision reads it; `test_exposure` stays `unexposed` |
| Depth | `--limit 100`, default metric set (seven ids incl. the two duplicate rates and family recall) |

### 1.2 Systems

One deployed variant per finalist, each bound to its own index by
`SEEKY_MODEL_DIR`. The digests and bytes are also in the candidate table of
[`README.md`](README.md) §3.

| System | Revision | Variant | Graph bytes | Graph SHA-256 | Parity group | Licence | Role |
|---|---|---|---:|---|---|---|---|
| `bekko-a8m` | `c721113d59a1d91b447450324f51c4b3332c924a` | `text-published_mixed` | 130,099,924 | `5f9c543bc1ca125809c7f17e7b0a1a8e9cb7905390aeef0f533c04590982a4f8` | `pg-v1-ca5f41703f7a43aa` | MIT | baseline (provisional default) |
| `bekko-a25m` | `44f0b8af0f487acd0ccf1a7cb7ae7a29a6dfc09c` | `text-published_mixed` | 199,301,096 | `a5045c73fad086717810fd8c8aebcb72468b786f2eb8e05781bf4374dd11e718` | `pg-v1-0ba0edf7b4c6ff51` | MIT | candidate |
| `granite-97m-r2` | `835ad14087e140460703cf0fae09f97d469d65c2` | `text-fp16` | 195,257,532 | `ae194b7cad7d3813a1ae0ba213c7f4d11ff471c701b55ed53fc56c2577dcebbc` | `pg-v1-12498b472b1f9fb7` | Apache-2.0 | candidate |

Mid tier: **not in this comparison** (unresolved; see README §3). A resolved
mid-tier winner would need its own predeclared run.

Chunking arms for WP-2.10 (same embedder, same ranking config, only the
chunking profile differs). The pair is the code-default 384/48 against the
ADR-0033 target 256/32; the deployed 1,200/200 window is an optional control.
The `SEEKY_CHUNK_PROFILE` column is the exact env value.

| Arm | `SEEKY_CHUNK_PROFILE` | Role |
|---|---|---|
| Current code default | `structure,target=384,overlap=48,min=24,header=1` | baseline of the pair (`ChunkRecipe::DEFAULT`) |
| ADR-0033 target | `structure,target=256,overlap=32,min=24,header=1` | candidate (`ChunkPlan::ADR_0033_TARGET`) |
| Deployed control (optional) | *(unset)* | 1,200/200 characters; context only |

The profile is not yet in the engine config snapshot (ADR-0033 decision 6), so
the pair's `compare` identifies the arms by `system_id` and the index sidecar,
not by the hash. Never mix the arms' vectors: the chunking key differs.

### 1.3 Commands

The exact invocations are in [`README.md`](README.md) §5 (embedder §5.1-§5.3,
chunking pair §5.5) and [`run-stage-c.ps1`](run-stage-c.ps1). Record here the
commit, the real command lines, the tier, and the environment capture
(`environment.json` from `seeky-bench`).

## 2. Results

### 2.1 Quality — `sdc-v2` dev (fill from `results.json`)

| System | Weighted nDCG@10 | Macro nDCG@10 | MRR@10 | Recall@100 | Success@1 | Queries without a positive |
|---|---:|---:|---:|---:|---:|---:|
| `bekko-a8m` | TBD | TBD | TBD | TBD | TBD | TBD |
| `bekko-a25m` | TBD | TBD | TBD | TBD | TBD | TBD |
| `granite-97m-r2` | TBD | TBD | TBD | TBD | TBD | TBD |

Paired differences against the baseline, 95 % CI, seed `seeky-eval-v1`
(from `compare`): `TBD`. A CI that spans zero is a tie; do not call a point
estimate a win.

### 2.2 Q2 — language and query category (`sdc-v2` dev)

The gate is a regression of more than 2.0 nDCG@10 points against the baseline;
the denominator is the evaluated dev population, and `code_search` is out of
the default configuration (ADR-0024).

| Slice / category | `bekko-a8m` | `bekko-a25m` | `granite-97m-r2` | Worst delta vs baseline | Q2 |
|---|---:|---:|---:|---:|:--:|
| Portuguese | TBD | TBD | TBD | TBD | TBD |
| English | TBD | TBD | TBD | TBD | TBD |
| Other languages | TBD | TBD | TBD | TBD | TBD |
| `conceptual` | TBD | TBD | TBD | TBD | TBD |
| `cross_language` | TBD | TBD | TBD | TBD | TBD |
| `exact_identifier` | TBD | TBD | TBD | TBD | TBD |
| `exploratory` | TBD | TBD | TBD | TBD | TBD |
| `filename_partial` | TBD | TBD | TBD | TBD | TBD |
| `known_item` | TBD | TBD | TBD | TBD | TBD |
| `mixed_semantic_metadata` | TBD | TBD | TBD | TBD | TBD |
| `needle_in_haystack` | TBD | TBD | TBD | TBD | TBD |

### 2.3 Deployment cost — Stage B table (§8.5)

Stage C is a quality confirmation; cost fields are metadata. Record them from
the dev `bakeoff deploy` output at the same commit.

| System | D2 download (≤ 350 MB) | S2 p95 (≤ 120 ms) | I3 passages/s (≥ 56) | Peak RSS (≤ 1.5 GB) | R4 GB/1M | Load ms |
|---|---:|---:|---:|---:|---:|---:|
| `bekko-a8m` | 179.4 MB (Stage B) | TBD | TBD | 885.5 MB (Stage B) | TBD | TBD |
| `bekko-a25m` | 248.5 MB (Stage B) | TBD | TBD | 1349.2 MB (Stage B) | TBD | TBD |
| `granite-97m-r2` | 235.4 MB (Stage B) | TBD | TBD | 1343.0 MB (Stage B) | TBD | TBD |

The Stage B S2 figures predate the WP-2.9 vector-scan fix; S2, I3, and R4 must
be re-measured on the fixed path at this commit before any budget claim. D2
uses [ADR-0037](../../../adr/0037-d2-default-download-350-mb.md), not the older
250 MB constant the Stage B report quoted.

### 2.4 Chunking — WP-2.10 arms (fill from the profile runs)

| Arm | Chunks | Chunks over 512 real tokens | Weighted nDCG@10 | Paired delta vs 384/48 (95 % CI) | I3 | Q2 |
|---|---:|---:|---:|---|---:|:--:|
| Deployed 1,200/200 | TBD | TBD | TBD | — | TBD | TBD |
| Structure 384/48 | TBD | TBD | TBD | TBD | TBD | TBD |
| Structure 256/32 | TBD | TBD | TBD | TBD | TBD | TBD |

## 3. Analysis

- **Attribution.** Compare identical ranking configs and identical indexes per
  model; the only variable is the embedder (and, for §2.4, the chunk profile).
  Do not attribute a ranking-stage delta to the embedder without a control.
- **Tie handling.** A difference inside the 95 % CI is a tie; the tie-breakers
  are methodology §7 (no new engine, image capability, then size/RAM/throughput/
  simplicity).
- **Revert rule.** ADR-0043 decision 5 fires on a significant loss or a Q2
  failure. On this run the Q2 view is relative to the baseline on `dev`; an
  absolute Q2 miss shared by every system is a ranking-stage finding
  (WP-4.2/WP-4.7), not an embedder loss.
- **ADR-0047 caveat.** `dev` both selects and confirms, so the risk of
  overfitting is higher than a held-out confirmation. The candidates and
  configs were predeclared; this report must say "decided on `dev` only; no
  held-out confirmation (ADR-0047)". It must not be described as a held-out
  result.
- **Threats to validity.** `T1-emulated` vs physical T1; unverified quiet
  window if the harness runs Node/Python; the 38 `code_enabled` queries outside
  the default; filtered queries that return no document; `granite-97m-r2`'s
  fp16 CPU throughput; fp16 being a deployment fallback, not an accelerator
  path.

## 4. Decision and follow-ups

Fill exactly one row per decision and link the ADR text.

| Decision | Outcome | Evidence |
|---|---|---|
| ADR-0043 default | `TBD` — confirm `bekko-a8m` / supersede with `TBD` | §2.1-§2.2; proposed text in [`adr-0043-proposal.md`](adr-0043-proposal.md) |
| ADR-0033 recipe | `TBD` — 256/32 / 384/48 / reject structure family | §2.4; checklist in [`adr-0033-evidence.md`](adr-0033-evidence.md) |
| Re-index / space | `TBD` — a model or recipe change is a new `space_id` and a background generation, never a silent swap | ADR-0019, SPEC-0006/0007 |

Both decisions are **decided on `dev` only; no held-out confirmation
(ADR-0047)**.

Follow-ups that are explicitly **not** part of this decision: the
`exact_identifier`/`known_item`/non-Latin findings (WP-4.2/WP-4.7); the `gte`
parity-on-load input-path defect; the mid-tier export; the `seeky-infer`
`variants[0]` preflight defect. The `test` pool and a held-out audit are
post-1.0 work (ADR-0047 decision 3).

## 5. Reproduction

1. Build `seeky-bench` at the recorded commit.
2. Follow [`README.md`](README.md) §5 in order (index → dev deploy; the
   chunking pair separately).
3. Copy `results.json`, `summary.md`, `pareto.json`, and
   `deployment-costs.json` from the external workspace into this directory (a
   sanitised copy: no absolute paths, no query text).
4. Fill this report from those files; run the ADR-0033 checklist.
5. Commit the report and the proposed ADR records in one change, with the
   "decided on `dev` only" statement.
