# reranker-hs-rerank-1 — WP-4.8 reranker pack recipe (screening candidate)

The offline half of the **leading reranker candidate** for WP-4.8
([ADR-0027](../../../../docs/adr/0027-progressive-reranking-budget.md), S6
p95 ≤ 1.5 s CPU-only at a floor of 10 pairs):
`hindsight-ai/hs-rerank-1` at revision
`6bc7caf42bfcd5873ed76309cd0785cb1f550f51` (MIT), deployed as the upstream
published ONNX graph (int8 vocabulary table, 160,582,339 B) and measured
against an exported fp32 reference. `ADR-0037` measured this ONNX as the
reranker artifact of its sizing comparison; the reranker itself is an
**optional pack** (section 3), not part of the default installed set.

This directory is the candidate recipe, the pinned provenance, and the ADR-0022
licence bundle. **No weights, manifest, or parity file is committed**: the
weights stay outside every Git worktree, and the manifest and load-check parity
file are emitted by the export/parity run the orchestrator performs. No
measurement is run here.

| File | What it is |
|---|---|
| `candidate.json` | the `tools/model-export` candidate spec (manifest v1 fields, tokenization, parity thresholds) |
| `candidate_models.py` | the bundle: fp32 reference export, `tokenize_pair` for parity, no ranking |
| `license.json`, `LICENSE.txt`, `NOTICE.txt` | the ADR-0022 licence bundle the emitted manifest declares |

## 1. Licence screen (ADR-0022) — re-verified 2026-11-30

Checked against the Hugging Face API and each model card at the pinned
revision (`/api/models/<repo>?blobs=true` and `/tree/<rev>?recursive=true`).
Metadata only: **no candidate was downloaded.**

| Candidate | Revision | Licence | Licence evidence | ORT path | Verdict |
|---|---|---|---|---|---|
| [`hindsight-ai/hs-rerank-1`](https://huggingface.co/hindsight-ai/hs-rerank-1/tree/6bc7caf42bfcd5873ed76309cd0785cb1f550f51) | `6bc7caf42bfcd5873ed76309cd0785cb1f550f51` | **MIT** | card front matter `license: mit` and a "## License: MIT" section; no separate `LICENSE` file at the revision, so `LICENSE.txt` is reproduced from the declaration (the `bekko-a8m` precedent) | published `onnx/model.onnx` (160,582,339 B) + optional int8 dynamic derived variant; parity vs the exported fp32 reference | **screened — primary** |
| [`Alibaba-NLP/gte-multilingual-reranker-base`](https://huggingface.co/Alibaba-NLP/gte-multilingual-reranker-base/tree/9ba3cad4568fc0c9299265c963d1eb11df23840d) | `9ba3cad4568fc0c9299265c963d1eb11df23840d` | **Apache-2.0** | card `license: apache-2.0`; no separate `LICENSE` file at the revision | no official ONNX; sequence-classification export path verified in WP-0.6 (ADR-0027 proxy), `model.safetensors` 611,934,706 B | **screened — measured proxy/reference** |
| [`BAAI/bge-reranker-v2-m3`](https://huggingface.co/BAAI/bge-reranker-v2-m3/tree/953dc6f6f85a1b2dbfca4c34a2796e7dde08d41e) | `953dc6f6f85a1b2dbfca4c34a2796e7dde08d41e` | **Apache-2.0** | card `license: apache-2.0`; no separate `LICENSE` file at the revision | no official ONNX (community int8 exists, unverified parity); 568M | **ceiling — not screened** (fp32 per-pair cost is far over S6, and it needs an unverified export) |
| `cross-encoder/mmarco-mMiniLMv2-L12-H384-v1` | `1427fd652930e4ba29e8149678df786c240d8825` | Apache-2.0 weights | card `license: apache-2.0`, but trained on `unicamp-dl/mmarco` (MS MARCO-derived) | official ONNX incl. int8 | **excluded — not clearly permissive**: the training-data licence needs the ADR-0022 review; not downloaded |
| `jinaai/jina-reranker-v2-*` / `v3` | — | CC-BY-NC | card | — | **excluded**: non-commercial |

The two screened candidates are the ones with a verified export path and a
clearly permissive declaration. `bge-reranker-v2-m3` is recorded only as a
quality ceiling; the ms-marco MiniLM is the latency-shaped candidate that the
licence gate removes.

## 2. S6 plausibility (projection, not a verdict)

ADR-0027 sets S6 at **1,500 ms p95**, T1-emulated, CPU-only, warm, from query
submission, and requires the K1 check to run in WP-4.8 with `seeky-bench` at a
depth of **at least 10 pairs**. The committed WP-0.6 measurement of the
published `hs-rerank-1` ONNX at depth 50 is 2,285 ms p50 / 4,966 ms p95
(ADR-0027; WP-4.8 report §2.3), i.e. **45.7 ms / 99.3 ms per pair** on the same
T1-emulated profile:

| per-pair basis | pairs affordable in 1,500 ms | 10-pair floor | depth 50 |
|---|---:|---|---|
| p50 (45.7 ms) | ~32 | fits | no (2.3 s) |
| p95 (99.3 ms) | ~15 | **fits** (0.99 s) | no (4.97 s) |

Deployed pairs are truncated to `rerank.token_budget` (192 tokens) against the
180-token fixture that produced those numbers, so the per-pair cost should not
rise, and the integration seam costs ~0.28 ms p95 at depth 50 (report §2.2).
**Conclusion: S6 is plausible at the 10-pair floor with roughly 0.5 s of
headroom for the pre-rerank path, and up to about 15 pairs is marginal.
WP-2.3 is therefore not triggered by this evidence.** It triggers only if the
Q6/S6 run measures a p95 above 1,500 ms at 10 pairs, or if the pack fails
parity on the CPU provider.

If the first measurement misses S6, the same recipe's `int8_dynamic` variant
of the transformer blocks is the next screen; the fp32 proxy
(`gte-multilingual-reranker-base`, ~169–199 ms per pair) is not expected to
meet S6 without that treatment.

## 3. Pack size — an optional pack, outside D2

The reranker is an **optional pack**: per the orchestrator's decision it is not
part of the default installed set, so D2 (≤ 350 MB, [ADR-0037](../../../../docs/adr/0037-d2-default-download-350-mb.md)
and [ADR-0040](../../../../docs/adr/0040-locked-budgets-v1.md)) does not cover it,
and ADR-0037 decision 2 applies — an opt-in pack stays outside D2 and reports
its own total. The budget and the ADRs are unchanged; ADR-0037's measured
305,558,722 B set counts the reranker ONNX as the sizing comparison's artifact,
not as a default download.

Measured artifact sizes at the pinned revision (decimal bytes; the manifest,
load-check parity file, and licence bundle are emitted and pinned when the pack
is built):

| Artifact | Bytes |
|---|---:|
| `onnx/model.onnx` (deployed graph) | 160,582,339 |
| `tokenizer.json` | 34,363,188 |
| `model.json` + `parity_text.jsonl` + `LICENSE.txt` + `NOTICE.txt` | ≈ 200,000 |
| **pack total (measured artifacts)** | **≈ 195.1 MB** |

Report that total with the Q6/S6 row. A smaller int8 variant remains available
if the pack's own download needs to shrink; the default set's budget is not
affected either way.

## 4. Reproducing the pack (offline; orchestrator, not this PR)

Run from the workspace root with the pinned CPU environment
(`tools/model-export/requirements-cpu.txt`: torch 2.11.0+cpu, transformers
5.18.0, onnx 1.19.1, onnxruntime 1.22.0) and the pinned files outside every
worktree:

```powershell
$python   = "python"
$ws       = "$env:LOCALAPPDATA\seeky-dev\wp48"
$recipe   = "tools/model-export/recipes/reranker-hs-rerank-1"
$env:PYTHONPATH            = "tools/model-export/src"
$env:SEEKY_RERANK_MODEL_DIR = "$ws\pinned\hs-rerank-1"   # config.json, tokenizer.json, model.safetensors
$env:HF_HUB_OFFLINE        = "1"

# 1. The fp32 reference graph the parity check measures against (not shipped).
python -m seeky_model_export.cli --workspace $ws export `
  --spec $recipe/candidate.json --out $ws/models/hs-rerank-1

# 2. Ingest the upstream published ONNX as the deployed variant, and derive an
#    int8 dynamic variant of the transformer blocks. `parse_matrix` does not
#    admit `published_mixed` through the CLI, so call the stage directly:
python -c "from pathlib import Path; from seeky_model_export.deadline import Deadline; from seeky_model_export.quantize_run import run_quantize; run_quantize(Path(r'$ws/models/hs-rerank-1'), matrix=('published_mixed','int8_dynamic'), deadline=Deadline(), published=Path(r'$ws/published/hs-rerank-1.onnx'))"

# 3. Parity on the dev split only (a frozen pair dataset built from sdc-smoke
#    dev qrels: {split:"dev", items:[{kind:"pair", query, passage}], qrels}).
python -m seeky_model_export.cli --workspace $ws parity `
  --model-dir $ws/models/hs-rerank-1 `
  --dataset $ws/parity/sdc-smoke.dev.pairs.json --provider cpu

# 4. Emit the Model Manifest v1 with the licence bundle and 8 load-check pairs
#    (every pair is encoded at open, so the count is a startup-cost trade-off).
python -m seeky_model_export.cli --workspace $ws emit-manifest `
  --model-dir $ws/models/hs-rerank-1 `
  --parity-report $ws/models/hs-rerank-1/parity.json `
  --license-dir $recipe --out $ws/manifests/hs-rerank-1 --load-check-records 8
```

The emitted manifest declares one component, `cross_encoder`
(`input_ids`, `attention_mask` → `logits`), `pooling: none`,
`output_activation: none` (raw logits; the engine min-max calibrates reranked
evidence, and parity compares raw logits), `tokenizer.max_tokens: 8192` (the
model's real context; the deployed pair budget is 192), and
`pair_format: tokenizer_pair`.

## 5. The gates the orchestrator runs (PERF QUEUE)

Deployed configuration to measure: `rerank.enabled = true`,
`documents = 5`, `passages_per_document = 2`, `max_pairs = 10`,
`micro_batch = 4`, `token_budget = 192` — the 10-pair floor K1 requires, so the
measurement answers "does the floor fit S6" directly.

1. **Q6 (quality, dev split, never `test`)** — the reranker bake-off harness
   committed with the WP-4.8 report, with the model row added to `RerankWiring`
   (the harness is a scratch crate, so this is a results-directory change, not
   a product change):

   ```powershell
   pwsh -File docs/benchmarks/results/2026-11-29-reranker/run.ps1
   ```

   Q6 passes only if the reranked row gains ≥ 3.0 nDCG@10 over its own
   `rerank-absent` row with a 95 % CI excluding zero on `sdc-smoke` dev.

2. **S6 / K1 (latency at the floor)** — `seeky-bench bakeoff --area reranker
   --stage deploy` on the T1-emulated launcher. The committed
   `tools/seeky-bench/configs/rerank-s6.json` is the configuration above
   (`rerank.enabled = true`, 5 x 2 = 10 pairs) with every other ranking field at
   its default, and `tools/seeky-bench/src/engine.rs` names the pack from
   `SEEKY_RERANK_DIR` through `Engine::set_reranker_pack_for_test` (the bench
   builds the engine in release, where the engine's own path override is
   ignored, SPEC-0013-R22):

   ```powershell
   $env:SEEKY_MODEL_DIR  = "$env:LOCALAPPDATA\seeky-dev\wp212\models\bekko-a8m"
   $env:SEEKY_ORT_LIB    = "$env:LOCALAPPDATA\seeky-dev\wp48\ort\onnxruntime.dll"
   $env:SEEKY_RERANK_DIR = "$env:LOCALAPPDATA\seeky-dev\wp48\manifests\hs-rerank-1"
   cargo build --release -p seeky-bench
   .\tools\seeky-bench\scripts\run-t1-emulated.ps1 `
     -BenchExe .\target\release\seeky-bench.exe `
     -Corpus sdc-smoke `
     -Config tools\seeky-bench\configs\rerank-s6.json `
     -DataDir "$env:LOCALAPPDATA\seeky-dev\wp48\data\sdc-smoke" `
     -Output docs\benchmarks\results\<YYYY-MM-DD>-reranker-s6 `
     -QueriesFile bench\qrels\sdc\drafts\sdc-v1\queries.draft.jsonl `
     -Repetitions 30
   ```

   Pass requires `performance.qualifies_for_budget = true`,
   `S6 ≤ 1,500 ms p95`, and a `rerank: Applied` outcome with the selected pair
   count at 10. A run without `SEEKY_RERANK_DIR` is the `rerank-absent`
   control and must reproduce the fail-open identity.
3. **Decision record** — the outcome (Q6 + S6 + the chosen depth, per
   ADR-0027 decisions 3–5) belongs in a bake-off report and an ADR; this
   recipe only names the candidate and the commands.

## 6. Pinned provenance

| Upstream file | Bytes | Git blob (SHA-1) |
|---|---:|---|
| `onnx/model.onnx` (deployed) | 160,582,339 | `b542a8810eaa1d43223a615264fa9ef3e5ab4bf3` |
| `model.safetensors` (fp32 reference source) | 227,593,826 | `c8bccd6fb4f48d7f2d2f9f8455982bc3bc110099` |
| `tokenizer.json` | 34,363,188 | `56d765858ed38eaabd35cd90759cbb1f89b0baa4` |
| `config.json` | 1,748 | `5604d22f7ccf3da9738a18dab11be8ee8418b507` |
| `tokenizer_config.json` | 524 | `8b7a20c656c11a316932f41e0c46207665c3a31a` |

Base model: `jhu-clsp/mmBERT-small` at `abc32620dd4f6ab06f5fbe905dc25f310618e09f`
(MIT). Model facts from `config.json`: 8 layers, 384 hidden, 6 heads, 256,000
vocabulary, 8,192 positions, CLS classifier pooling, `id2label` has only
`LABEL_0` (one logit per pair).
