# ADR-0043 — Default text embedding model (provisional)

- **Status:** Proposed (acceptance reviewer required before the default is
  merged: [ADR-0029](0029-autonomous-agent-operation.md) §4 step 2)
- **Date:** 2026-11-30
- **Related:** WP-2.12 (this decision), WP-2.6 (embedding bake-off);
  [ADR-0019](0019-single-inference-engine.md) (ONNX Runtime, manifest,
  parity-on-load); [ADR-0022](0022-permissive-license-gate.md);
  [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md) (the committed,
  compiled-in asset manifest; supersedes ADR-0011);
  [ADR-0037](0037-d2-default-download-350-mb.md) (D2);
  [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) (manifest
  v1); [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md)
  (provisioning, R6/R22/R25);
  [WP-2.6 Stage A report](../benchmarks/results/2026-11-28-embedding-bakeoff/summary.md);
  [WP-2.6 Stage B report](../benchmarks/results/2026-11-28-embedding-bakeoff/stage-b/summary.md);
  [B0 baseline](../benchmarks/results/2026-11-30-baseline-b0/report.md);
  [B1 report](../benchmarks/results/2026-11-30-b1/report.md);
  [methodology](../benchmarks/methodology.md) §8.2, §8.4; decision log D-0076,
  D-0092.

## Context

Seeky has a model-agnostic runtime (ADR-0019), a manifest schema that carries
every behaviour of a text encoder (SPEC-0005 §4.1), and a provisioning contract
that names a default set per hardware profile (SPEC-0013-R6) — but **no default
text embedder**. The WP-2.6 Stage A screen ranked ten reference-runtime
candidates and Stage B deployed the compact finalists as ONNX Runtime CPU
artifacts; both reports deliberately select nothing, because methodology §8.2
gives the default to Stage C on the SDC `test` split. Stage C has not run: the
`sdc-v2` corpus is not published (only dev judgments exist).

That gap blocks real work. WP-2.12 must put a winner behind the traits and
measure B1 against B0; WP-1.7's B0 used `bekko-a8m` as a *deterministic
deployment choice* with no ADR behind it; the committed channel manifest
(ADR-0042) needs a named default pack, and a dev build needs one artifact the
product claims to run.
Without a decision, every lane invents its own embedder and the index-space
inventory (SPEC-0006 generations) has no reference space.

The evidence available today is strong enough for a **provisional** decision:

- **Stage A** (reference runtime, `mldr-pt` and `beir-scifact` dev): the
  compact `bekko-a8m` scores 66.89 macro nDCG@10 **on its fp32 reference**
  (424 MB; Stage A's 106.2 MB figure is the smallest *published* int8 file, a
  size estimate only, which Stage B §3.1 found not deployable) — +7.52 points
  over the accepted `multilingual-e5-small` baseline at comparable size — and
  sits on the quality × bytes Pareto frontier with `bekko-a25m` and
  `granite-97m-r2`.
- **Stage B** (ONNX Runtime CPU at T1-emulated, dev): int8 does **not** hold
  parity for these ModernBERT-class graphs (dynamic int8: cosine 0.9618,
  Recall@100 0.8532 on `bekko-a8m`; static QDQ collapses to 0.1249). The
  vendor's official mixed-precision ONNX graph holds it: mean cosine 0.9999,
  Recall@100 0.9885, nDCG@10 drop 0.1616 points against its own fp32 reference
  (methodology §8.4 tolerance: ≥ 0.99 / ≥ 0.98 / ≤ 0.5). It is also the
  smallest deployable artifact of the trio (130.1 MB, 124.1 MiB) and had the
  lowest peak RSS (885.5 MB) and the only compact indexing rate at I3 on long
  documents (75.6 passages/s).

The model card declares MIT and names its author; the upstream repository
publishes no separate LICENSE file at the pinned revision, so the pack
reproduces the MIT text with the model card's author line as the copyright
holder, and the NOTICE records exactly that provenance (ADR-0022). A maintainer
confirming the licence text is part of the queued publish gate; the model
selection itself is not licence-blocked (MIT, `allowed`).

## Decision

1. **Default text embedder (provisional):**
   `hotchpotch/bekko-embedding-v1-a8m` at revision
   `c721113d59a1d91b447450324f51c4b3332c924a` (`bekko-embedding-v1-a8m`),
   MIT, `dimension = 384`, `space_id = bekko-a8m/2026.11.r1`, in-graph mean
   pooling, L2-normalized, cosine, **no query or passage prompts**, tokenizer
   `c721113d` at `max_tokens = 512` (the model's 8k context is truncated for
   indexing per the Stage A decision; a longer window is a new recipe, never a
   silent change).

2. **Deployment variant: the official ONNX graph, `published_mixed`, CPU
   provider, dynamic shapes.** File `text_published_mixed.onnx`,
   130,099,924 bytes, SHA-256
   `5f9c543bc1ca125809c7f17e7b0a1a8e9cb7905390aeef0f533c04590982a4f8`,
   parity group `pg-v1-ca5f41703f7a43aa`. "Official" is exact here: the graph is
   the repository's published ONNX export at the pinned revision, with the
   manifest's mean-pooling and L2-normalization nodes appended
   (`tools/model-export` `wrap_published.py`); no weight or arithmetic of the
   encoder changes. The fp32 reference (`text_fp32.onnx`, 424,008,593 B, same
   parity group) is the reference the Stage B parity check measured against; it
   stays in the bake-off model directory and is **not** part of the pack. The
   emitted manifest declares exactly one variant, the deployed graph: 424 MB of
   reference weights would break D2, and `seeky-infer` preflights the first
   declared variant before selecting one, so a declared-but-absent fp32 variant
   would make the pack unloadable (reported as an engine defect in the B1
   report, not fixed here).
   FP16 passes parity but is 202.3 MiB and slower on CPU (the "fp16 trap" Stage
   B measured on `granite-97m-r2`); int8 variants fail parity. Neither is
   selected, and no additional quantization beyond the vendor's published
   graph is selected by this ADR.

3. **The pack is a provisioned asset named by the committed manifest.** The pack
   is the Model Manifest v1 emitted by `tools/model-export` (`model.json` +
   `parity_text.jsonl` load check + tokenizer + the deployed graph + LICENSE +
   NOTICE). Under [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md)
   the channel manifest is a committed file
   (`crates/seeky-provision/manifests/<channel>.json`) compiled into the app,
   and it names asset `embed/bekko-a8m/c721113d` as the **default text embedder
   pack** for the CPU profile (class `embedding-model`, provider `cpu`, platform
   any/any, licence `MIT`/`allowed`). Each file is downloaded as
   `<source>/<sha256>` from the `assets-<manifest_id>` GitHub release and
   verified by hash; nothing is fetched at runtime except those pinned bytes.
   Development builds reach the same pack through the documented
   `SEEKY_MODEL_DIR` override; release builds resolve it through the embedded
   manifest. The **full** parity evidence stays in the external model directory;
   the deployed manifest carries the deterministic 16-record load check, as B0's
   R6 finding and D-0102 require. The catalog entry and its exact digests are a
   separate commit on branch `wp/2.12-provision-catalog` (`1c1bcf9`), sequenced
   after Lane W5's `seeky-provision` rework; asset `embed/bekko-a8m/c721113d`
   is therefore **not shipped by this PR**, and until that branch and a release
   land, only the `SEEKY_MODEL_DIR` development path reaches the pack.

4. **This decision is provisional until WP-2.6 Stage C runs on `sdc-v2`.** It
   selects a default so the manifest entry, the dev path, and B1 can exist and
   be measured; it does not claim Q1/Q2, which belong to Stage C
   (methodology §8.2, §8.5). No result here is Verified.

5. **Revert rule (binding, and the reason this is an ADR).** The default
   reverts — through a superseding ADR, never silently — if either:
   - **Stage C** on `sdc-v2 test` shows another finalist ahead of this model on
     the weighted primary score by more than the 95 % confidence interval of
     the paired difference (that is, a significant loss, not a tie), or fails
     gate Q2 on any language slice or query category; or
   - **the B1 report** on `sdc-v1` dev (and `sdc-v2` dev once published) shows
     a statistically significant loss against B0 on the weighted primary score.
   The B1 trigger is **not yet evaluable against the defined B1**: the
   structured extractor is not wired into the engine and no B0-ranking control
   exists (SPEC-0010-R58), so the measured +5.15-point B1-HEAD delta is pipeline
   drift, not attributable to this model (B1 report §1.3, §3).
   In both cases the replacement is the winning finalist (compact tier:
   `bekko-a25m` or `granite-97m-r2`; mid tier only if it is resolved and
   parity-passing) with a new `space_id` and a new index generation — vectors
   from different models, revisions, dimensions, or recipes are never mixed
   (ADR-0019 decision 7).

6. **Publishing is a maintainer action, and it is three clicks.** Under
   [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md) there is no
   signing key, no bucket, and no CI secret beyond the repository token; the
   maintainer (1) triggers the publish workflow, which hashes and uploads every
   file to a *draft* `assets-<manifest_id>` release with `GITHUB_TOKEN` and
   opens the manifest PR, (2) publishes that draft release, and (3) merges the
   manifest PR. Those three steps are hard stops (AGENTS §4, SPEC-0013-R32
   under v0.5); this ADR authorises the pack, not the publish. The publish is
   queued for the plan's maintainer queue — the exact §16 rows are proposed in
   PR #113 — and not performed here.

## Consequences

- **Unblocked:** WP-2.12 can implement the winner behind `TextEmbedder`, name
  the pack in the committed channel manifest (ADR-0042), and measure B1; B0's
  dense numbers now have an ADR behind the artifact they were measured with.
- **Size:** the pack is 130,099,924 (graph) + 34,363,442 (tokenizer) + 3,100
  (`model.json`) + 200,464 (load-check parity) + licence/notice ≈ **164.7 MB
  decimal**, or **179.5 MB** with the ONNX Runtime CPU runtime
  (14,877,304 B): 51 % of D2 (350 MB, ADR-0037), leaving room for a reranker.
- **Index space:** existing indexes built with this artifact (B0's dense data
  directory) stay in the same space; a revision, dimension, pooling, prompt, or
  tokenizer change is a new `space_id` and a background generation.
- **Distribution:** under ADR-0042 the pack ships inside an app release: its
  bytes are pinned by the compiled-in manifest, and changing the model or its
  revision is a new app version. The revert rule in decision 5 therefore always
  lands as a superseding ADR plus a release, never as a hot asset swap.
- **Forbidden:** serving the fp32 graph as the default, selecting an int8
  variant of this candidate, hardcoding the dimension or the model ID in code
  (P8), counting the opt-in OCR/visual packs toward D2, and using `test`
  judgments to tune the default.
- **Follow-ups:** run Stage C when `sdc-v2` is published; resolve the mid tier;
  re-check S2 at `sdc-s` now that the vector-scan defect is fixed (the Stage B
  S2 miss was the vector path, not the embedder). The B1 report's Q2 regressions
  against B0 — `exact_identifier` −7.36, `known_item` −3.85, and the non-Latin
  slice −16.0 points — are **ranking-stage findings owned by WP-4.2/WP-4.7**
  (query routing and fusion weights), explicitly **not** embedder findings, and
  they must be resolved before any Q2 claim.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| `bekko-a25m` (same family, 25M active) | Stage A +0.65 macro points for +17.8 MB published, but the deployed pipeline lost 6.6 nDCG@10 points on the English slice in Stage B, and it is larger and higher-RSS than `bekko-a8m`; it stays the named revert candidate |
| `granite-97m-r2` (Apache-2.0, 32k context) | Only fp16 is deployable (195.3 MB) and Stage B measured its CPU throughput at 7.0 passages/s versus 53.7 for `bekko-a8m`; a size-first manifest picks a slow graph |
| `gte-multilingual-base` | Parity-on-load measured 0.9215 in `seeky-infer` and the engine refused it; not deployable in the Stage B window |
| `arctic-m-v2`, `granite-311m-r2` | Not exported inside the Stage B timebox: the mid tier is an explicit tie, not a ranking |
| `multilingual-e5-small` (accepted baseline) | Dominated: −7.52 macro points at comparable size, prefix-sensitive |
| No default until Stage C | Leaves the catalog empty and every lane choosing its own embedder; the provisional default is reversible and is the only way B1 can be measured |
| `bekko-a8m` fp16 or int8 | fp16 passes parity but is slower on CPU; int8 fails parity (0.9618 cosine, 0.8532 recall) |

## Evidence

- Stage A quality screen: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/summary.md`
  (ten candidates, `mldr-pt` and `beir-scifact` dev; `bekko-a8m` 61.52 pt /
  72.26 en, 66.89 macro).
- Stage B deployment bake-off:
  `docs/benchmarks/results/2026-11-28-embedding-bakeoff/stage-b/summary.md`
  (parity 2.1/2.2, budgets 2.5, compact recommendation §4; D-0076).
- Emitted manifest and load check: `tools/model-export/recipes/bekko-a8m/`
  (`model.json`, `parity_text.jsonl`, recipe and reproduction steps).
- B0 (the artifact already measured): `docs/benchmarks/results/2026-11-30-baseline-b0/report.md`
  (variant SHA-256 `5f9c543…`, 1.17 ms query-embedding p95, 53.0 chunks/s).
- B1 (provisional default through the engine): `docs/benchmarks/results/2026-11-30-b1/report.md`.
- Distribution model: [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md)
  (committed manifest, content-addressed files on the `assets-<manifest_id>`
  release, publisher using `GITHUB_TOKEN`).
- Decision log: D-0076 (Stage B recommendation, no default), D-0092 (B0 is a
  supported-subset baseline).
