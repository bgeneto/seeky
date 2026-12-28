# Candidate Registry

| Field | Value |
|---|---|
| Status | Living document — refreshed at the start of every bake-off |
| Last refresh | 2026-12-06 (plan `2026-12-06-contextual-document-retrieval` S1.1: Tier 3 learned sparse + Tier 4 conditional contextualizers) |
| Related | [methodology](methodology.md), [ADR-0022](../adr/0022-permissive-license-gate.md), [inference-and-models](../architecture/inference-and-models.md) |

This registry seeds the bake-offs. It is **not** a ranking. Facts marked
*(verify)* must be confirmed from the primary source (model card, license file,
repository) when the bake-off starts; the first task of each bake-off is to
refresh this list with newly released candidates.

Legend — **Role:** `selected` (current decision, validated by a gate),
`baseline` (reference point), `challenger` (shippable if it wins), `probe`
(measured to learn a limit, not expected to ship), `conditional` (enters only if
a stated condition holds), `ceiling` (quality upper bound; too heavy for the
CPU budget, run offline only), `excluded`. **License:** `eligible`, `review`,
`ineligible`.

Candidates are compared as deployed on ONNX Runtime (ONNX variant +
quantization + provider, [ADR-0019](../adr/0019-single-inference-engine.md)),
following the funnel in [methodology §8](methodology.md). During Stage 0,
record every published format and whether an ONNX export path exists:
running on ONNX Runtime with parity is an eligibility criterion; a model that
cannot is priced under the ADR-0019 runtime-cost rule.

## 1. Embedding models

Refreshed 2026-11-28 for the WP-2.6 Stage 0 paper screen. Each row was verified
against the model repository at the pinned revision (Hugging Face API and model
card, 2026-11-28); "maintained" is the repository's last modification date.
The screen, the exclusions, and the Stage A result are in
[`results/2026-11-28-embedding-bakeoff/summary.md`](results/2026-11-28-embedding-bakeoff/summary.md).

| Candidate | Size / dims | License | ONNX and precision variants | Maintained | Role (Stage A) |
|---|---|---|---|---|---|
| `gety-embed-v0` | 118M / 384 | MIT (e5-small lineage) | PoC artifacts only; no public repository | — | excluded: no public weights; Gety artifacts are never copied (clean room) |
| [`intfloat/multilingual-e5-small`](https://huggingface.co/intfloat/multilingual-e5-small/tree/614241f622f53c4eeff9890bdc4f31cfecc418b3) | 118M / 384 | MIT | official `onnx/model.onnx` 470 MB, `_O4` 235 MB, `qint8_avx512_vnni` 118 MB | 2026-04-02 | baseline; screened. Prefix-sensitive (`query:`/`passage:`) |
| [`ibm-granite/granite-embedding-97m-multilingual-r2`](https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2/tree/835ad14087e140460703cf0fae09f97d469d65c2) | 97M / 384, 32k ctx | Apache-2.0 | official `onnx/model.onnx` 390 MB, `quint8_avx2` 98 MB | 2026-05-18 | challenger; screened. ModernBERT, CLS pooling, no prompts, pt listed |
| [`ibm-granite/granite-embedding-311m-multilingual-r2`](https://huggingface.co/ibm-granite/granite-embedding-311m-multilingual-r2/tree/44399559930365213510b1ee2eb15ded83374f0e) | 311M / 768, 32k ctx | Apache-2.0 | official `onnx/model.onnx` 1.25 GB, `quint8_avx2` 313 MB | 2026 | challenger added by this refresh (r2 sibling); screened |
| [`hotchpotch/bekko-embedding-v1-a25m`](https://huggingface.co/hotchpotch/bekko-embedding-v1-a25m/tree/44f0b8af0f487acd0ccf1a7cb7ae7a29a6dfc09c) | 25M active / 384 (MRL 256/128/64), 8k ctx | MIT | official `onnx/model.onnx` 199 MB, `fp16` 297 MB, `fp32` 493 MB, `qint8_avx512`/`arm64` 124 MB | 2026-08-05 | challenger; screened. Mean pooling, no prompts |
| [`hotchpotch/bekko-embedding-v1-a8m`](https://huggingface.co/hotchpotch/bekko-embedding-v1-a8m/tree/c721113d59a1d91b447450324f51c4b3332c924a) | 8M active / 384 (MRL), 8k ctx | MIT | official `onnx/model.onnx` 130 MB, `fp16` 227 MB, `fp32` 424 MB, `qint8_avx512`/`arm64` 106 MB | 2026-08-05 | T0 challenger; screened |
| [`Snowflake/snowflake-arctic-embed-m-v2.0`](https://huggingface.co/Snowflake/snowflake-arctic-embed-m-v2.0/tree/95c2741480856aa9666782eb4afe11959938017f) | 305M / 768 (MRL 256), 8k ctx | Apache-2.0 | official ONNX `fp32` 1.23 GB, `fp16` 613 MB, `int8` 311 MB, `q4` 844 MB, `q4f16` 450 MB | 2025-04-24 | challenger; screened. CLS pooling, `query: ` prompt |
| [`Alibaba-NLP/gte-multilingual-base`](https://huggingface.co/Alibaba-NLP/gte-multilingual-base/tree/6dde5e2ebcac02a5459a3cf310346901fa1dc8ff) | 305M / 768 (elastic), 8k ctx | Apache-2.0 | no published ONNX; exportable via transformers `GteModel` (opset 17) | 2026-11-21 | challenger; screened, export risk for Stage B. CLS pooling, no prompts |
| [`ibm-granite/granite-embedding-278m-multilingual`](https://huggingface.co/ibm-granite/granite-embedding-278m-multilingual/tree/a9cb5338491faf32b73dd17b714a31821c021bbf) | 278M / 768 | Apache-2.0 | official `model.onnx` 1.11 GB, fp32 only (no quantized variant) | 2025-08-19 | challenger; screened (r1, XLMRoberta, 512 positions) |
| [`intfloat/multilingual-e5-base`](https://huggingface.co/intfloat/multilingual-e5-base/tree/d128750597153bb5987e10b1c3493a34e5a4502a) | 278M / 768 | MIT | official `onnx/model.onnx` 1.11 GB, `_O4` 555 MB, `qint8_avx512_vnni` 279 MB | 2026-04-02 | challenger; screened |
| [`minishlab/potion-multilingual-128M`](https://huggingface.co/minishlab/potion-multilingual-128M/tree/73908c3438cf03b6a01bcb9611d62b23d0726f08) | static 128M / 256, unlimited context | MIT | official `onnx/model.onnx` 512 MB, fp32; quantization needs its own export | 2026-04-07 | T0 challenger; screened (mean of static token vectors) |
| [`BAAI/bge-m3`](https://huggingface.co/BAAI/bge-m3/tree/5617a9f61b028005a4858fdac845db406aefb181) | 568M / 1024 | MIT | official `onnx/model.onnx` + 2.27 GB external data, fp32 only | 2024-07-03 | ceiling; screened (offline quality bound) |
| [`Qwen/Qwen3-Embedding-0.6B`](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B/tree/97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3) | 0.6B / 1024 (MRL) | Apache-2.0 | no official ONNX; third-party `int8` 600 MB, `q4f16` 542 MB (below) | 2026-04-20 | ceiling; screened as the upstream fp32 reference. Instruction prefix, last-token pooling |
| [`n24q02m/Qwen3-Embedding-0.6B-ONNX`](https://huggingface.co/n24q02m/Qwen3-Embedding-0.6B-ONNX/tree/dc873d64d6143f27ad68dadbd1f0d9a4371b994e) | 0.6B / 1024 (MRL) | Apache-2.0 | third-party `int8` dynamic 600 MB, `q4f16` (MatMulNBits int4, fp16 activations) 542 MB, opset 21 | 2026-02-18 | as-deployed variant of the row above; Stage B only, not a separate Stage A candidate |
| `nomic-ai/nomic-embed-text-v2-moe` | 475M total / 305M active / 768 (MRL 256) | Apache-2.0 | no published ONNX; `auto_map` requires remote custom code (`nomic-bert-2048`) | 2025-04-01 | excluded: no ONNX path, MoE export unproven — not guessed |
| `google/embeddinggemma-300m` | 308M / 768 (MRL 512/256/128) | Gemma Terms (`license: gemma`, gated `manual`) | no ONNX | 2025-09-25 | excluded: use-policy license, manual gate (ADR-0022 review) |
| [`google/embeddinggemma-2`](https://huggingface.co/google/embeddinggemma-2/tree/f9972ac22e696a105c482202646979e33e4b5a1e) (text component) | 270M / 768 (MRL 128-768) | `license: apache-2.0` tag, no LICENSE file, Gemma-family use policy | no ONNX; card describes text graph exports only | 2026-10-28 | excluded: license review required (ADR-0022), not guessed; revisit at Stage B |
| `Snowflake/snowflake-arctic-embed-l-v2.0` | 568M / 1024 | Apache-2.0 | official ONNX `fp32` 2.27 GB, `fp16` 1.13 GB, `int8` 570 MB, `q4` 1.25 GB, `q4f16` 700 MB | 2025-07-28 | ceiling; not run at Stage A (`bge-m3` carries the ceiling) |
| `jinaai/jina-embeddings-v3` / `v4` / `v5-text-*` | — | CC-BY-NC (and variants) | — | — | excluded: non-commercial license |
| `jinaai/jina-embeddings-v5-text-nano` (and `-retrieval`) | 239M (EuroBERT-210M) / 768 (MRL to 32) | CC-BY-NC-4.0 | official ONNX fp32/fp16/int8/q4/q4f16 | 2026-04-15 | excluded: non-commercial license (re-verified 2026-11-28) |
| `Qwen3-Embedding-4B` / `8B` | 4B / 8B | Apache-2.0 | — | — | excluded: GPU-class; violates CPU-first (P1) |

## 2. Rerankers (cross-encoders)

| Candidate | Size | License | Role | Notes |
|---|---|---|---|---|
| `cross-encoder/mmarco-mMiniLMv2-L12-H384-v1` | 118M | Apache-2.0 weights; trained on mMARCO | baseline | Fast multilingual baseline; **training-data license review** |
| `Alibaba-NLP/gte-multilingual-reranker-base` | 306M (612 MB fp16) | Apache-2.0 | challenger; **WP-0.6 proxy** | Native `transformers>=5.18` sequence-classification export path verified at revision `9ba3cad` on 2026-11-27; no official ONNX file, so Optimum/`torch.onnx.export` required; pt explicitly supported |
| `agentic-in/elephant-rerank-v1-text-small` | small (ModernBERT) | Apache-2.0 | challenger | 2026; custom heads/loader — export risk *(verify)* |
| `BAAI/bge-reranker-v2-m3` | 568M | Apache-2.0 | challenger (NPU) / ceiling | Likely NPU-only on budget; community int8 ONNX exists |
| `mixedbread-ai/mxbai-rerank-base-v2` | 0.5B | Apache-2.0 | ceiling | Decoder-based |
| `Qwen/Qwen3-Reranker-0.6B` | 0.6B | Apache-2.0 | ceiling | Decoder-based; offline reference. As-deployed ONNX export below |
| `n24q02m/Qwen3-Reranker-0.6B-ONNX` | 0.6B | Apache-2.0 | ceiling (as-deployed variant of the row above) | Third-party ONNX export, opset 21, rev `342a8a5`: int8 dynamic 573 MB, q4f16 517 MB, and "yes/no" variants that output only the two scoring logits of the last token (int8 572 MB; a q4f16 yes/no file is listed in the card but absent from the repository at that revision). Pointwise prompt template; parity vs upstream not yet checked |
| Seeky-distilled small reranker | — | MIT (ours) | post-1.0 R&D | Only if no candidate meets Q6 on CPU |
| `jinaai/jina-reranker-v2-*` / `v3` | — | CC-BY-NC | excluded | Non-commercial |

Sources checked 2026-11-27 for the Qwen3 ONNX exports (§1, §2) and
jina-embeddings-v5-text-nano (§1): the Hugging Face model cards and file
listings of
[n24q02m/Qwen3-Embedding-0.6B-ONNX](https://huggingface.co/n24q02m/Qwen3-Embedding-0.6B-ONNX),
[n24q02m/Qwen3-Reranker-0.6B-ONNX](https://huggingface.co/n24q02m/Qwen3-Reranker-0.6B-ONNX),
[jinaai/jina-embeddings-v5-text-nano](https://huggingface.co/jinaai/jina-embeddings-v5-text-nano),
and its `-retrieval` repository. Third-party exports inherit the upstream
license but must pass the manifest parity check against the upstream fp32
model before any result counts.

## 3. Snippet scorers (search-engine "pruner" slot)

| Candidate | License | Role | Notes |
|---|---|---|---|
| Heuristic (lexical overlap, position, sentence quality) | MIT (ours) | baseline | Zero model cost |
| Bi-encoder sentence similarity (active embedder) | inherits | challenger | Visible results only |
| Cross-encoder sentence scoring (active reranker) | inherits | challenger | Visible results only; budget S3 |
| `naver/provence-*`, XProvence | CC-BY-NC | excluded | Non-commercial; LLM-context pruners |

## 4. Learned sparse retrieval (gated)

Refreshed 2026-12-06 for plan [`2026-12-06-contextual-document-retrieval`](../plans/2026-12-06-contextual-document-retrieval/plan.md) (`S1.1`, Tier 3). Revisions and licenses verified via the Hugging Face API (`?blobs=true`) on 2026-12-06.

| Candidate | Size / vocab | License | ONNX and export path | Maintained | Role | Notes |
|---|---|---|---|---|---|---|
| [`opensearch-project/opensearch-neural-sparse-encoding-multilingual-v1`](https://huggingface.co/opensearch-project/opensearch-neural-sparse-encoding-multilingual-v1/tree/1e0f096c2b51) | ~167M / 105,879 sparse dims | Apache-2.0 (`eligible`) | No published ONNX in upstream repo; exportable via Optimum/`AutoModelForMaskedLM` (parity check required) | 2025-06-30 | challenger (Tier 3) | Inference-free query side (tokenizer lookup); document-side expansion in one MLM forward pass; multilingual (`pt` + `en` + MIRACL) |
| [`BAAI/bge-m3`](https://huggingface.co/BAAI/bge-m3/tree/5617a9f61b02) (sparse head) | 568M / 250,002 vocab | MIT (`eligible`) | Official ONNX `fp32` (`onnx/model.onnx` + 2.27 GB external data) | 2024-07-03 | ceiling | Offline quality reference; beyond CPU pack budget |
| SPLADE v3 family (`naver/splade-v3*`) | ~110M | CC-BY-NC-SA (`ineligible`) | — | — | excluded | License fails ADR-0022; English-centric |

## 5. OCR

Two tiers are decided separately: the **CPU default tier** (must meet budgets
O1–O4) and an optional **GPU opt-in pack** (must clear the new-engine/OCR
margin over the CPU tier, [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md)).
Transcription VLMs are eligible only under the
[ADR-0021](../adr/0021-no-generative-models-in-product.md) transcription rule
(deterministic decoding, fixed prompt, hallucination gate). Vendor benchmark
claims are self-reported until reproduced in Stage A.

Priority follows fit with ONNX Runtime: (1) detection + recognition pipelines
and small encoder-decoders already in ONNX, plus OS-native OCR (no engine to
ship); (2) transcription VLMs, only if they export to ONNX and run with parity
as split graphs; (3) models with their own engine (Tesseract, `ocrs`/RTen) or
available only in GGUF, priced under the runtime-cost rule.

| Candidate | Type | Size | License | Tier / role | Formats and engine paths | Notes |
|---|---|---|---|---|---|---|
| PP-OCRv5 mobile det + rec / PP-OCRv6 rec via `oar-ocr` | det + rec | v5 det 4.7 MB + Latin rec 14 MB; v6 rec tiny/small/medium 4.4/20.4/73.3 MB | Apache-2.0 (verified) | CPU: PP-OCRv6 tiny was the default until [ADR-0130](../adr/0130-cpu-ocr-default-sumoocr-tiny.md) | Official Paddle inference → `paddle2onnx` / ONNX; `oar-ocr` 0.11 runs PP-OCRv4–v6 on ONNX Runtime | Latin incl. pt; sizes and export path verified on 2026-11-27 |
| SumoOCR tiny (`docsumo/sumoOCR-tiny`) | det + rec | INT8 det 0.75 MB + rec 1.15 MB | Apache-2.0 (LICENSE and NOTICE read) | CPU: **default** ([ADR-0130](../adr/0130-cpu-ocr-default-sumoocr-tiny.md)), in FP32 | Official ONNX, INT8 QDQ, opset 20; the recipe `sumoocr-tiny` makes the FP32 files from it (4.2 MB). The engine of PP-OCRv6 runs it with another manifest | Revision `09471fb`, checked 2026-12-27; PP-OCRv6 tiny with a recognizer tuned for documents; 756 characters, Latin script only. In FP32 1.3 times as fast on the processor and 1.5 times on the card, with a quarter to a third less energy for a page and at least the same quality ([comparison](results/2026-12-27-ocr-sumoocr/report.md)); search finds scans better with its texts ([effect on search](results/2026-12-28-ocr-search-effect/report.md)). The published INT8 files are slower at full speed on the processor |
| Windows.Media.Ocr | OS-native | 0 MB | OS component | CPU: challenger | OS API (no engine to ship) | Windows only; language packs |
| Apple Vision text recognition | OS-native | 0 MB | OS component | CPU: challenger | OS API (no engine to ship) | macOS only |
| Tesseract 5 | det + rec (LSTM) | small | Apache-2.0 | CPU: challenger | Own engine (C/C++ library); priced under the runtime-cost rule | Broad languages |
| `ocrs` | det + rec | small | MIT / Apache-2.0 | CPU: challenger | Own pure-Rust engine (RTen); priced under the runtime-cost rule | Latin scripts |
| LlamaIndex **OCRia-1 / OCRia-nano-1** | transcription VLM / det + rec + layout | OCRia-1: 5.175B checkpoint (vendor calls it 4B), 10.35 GB BF16; nano: 8.1M, 48.3 MB ONNX | Custom OCRia Model and Code License — **ineligible** | **excluded** (research evaluation only) | OCRia-1: BF16 + GGUF, no official ONNX found; nano: published split ONNX | Exact names and revisions verified on 2026-11-27; **no public OCRia-1.5 weight repository found**. Revenue/funding limits and the competing OCR/product restriction are incompatible with ADR-0022 |
| OpenBMB **MiniCPM-OCR 1.0** | transcription VLM | 1.300B; 2.60 GB BF16 | Apache-2.0 (verified model card + source LICENSE) | GPU pack: challenger; CPU: int4 probe | BF16; official GGUF/AWQ/GPTQ; no official ONNX found, so split export is unverified | Revision `883ca36`, checked 2026-11-27; card declares en/zh, so pt coverage remains an eligibility check |
| SoMark **OXR-1.0** | document parser VLM (Markdown/JSON + layout) | 1.534B checkpoint (vendor calls it 1.3B); 3.07 GB BF16 + 78.8 MB layout | OXR License (Apache-2.0 + commercial/use restrictions) — **ineligible** | **excluded** | BF16 + custom vLLM plugin; no official ONNX export found | Revision `c708407`, checked 2026-11-27; guide requires 24 GB VRAM to start and recommends ≥48 GB; license has revenue/funding and competing hosted-API restrictions |
| PaddleOCR-VL / 1.5 | transcription VLM | 0.959B; 1.917 GB BF16 (both v1 and v1.5) | Apache-2.0 (verified LICENSE) | GPU pack: challenger; CPU: int4 probe | Paddle/safetensors + Transformers; community split-graph ONNX with int4 exists for 1.5; official ONNX not found | Revisions `dae2996` / `1e52160`, checked 2026-11-27; 109-language claim includes multilingual coverage; export parity still requires measurement |
| Florence-2 base / large | encoder-decoder transcription VLM | 0.232B / 0.777B | MIT (verified LICENSE) | CPU: challenger; **large is WP-0.6 ~1B-class proxy** | Official safetensors; `onnx-community` split graphs for base/large (fp32/fp16/int8/q4) verified | Revisions `5ca5edf` / `21a599d`, checked 2026-11-27; OCR task only under ADR-0021; card does not declare pt, so diacritic coverage remains an eligibility check |
| DeepSeek-OCR, dots.ocr | VLM | DeepSeek: 3.336B / 6.67 GB BF16; dots: 3.039B / 6.08 GB BF16 | DeepSeek: MIT (verified LICENSE); dots: MIT + supplemental use policy — **review** | ceiling | Custom Transformers/vLLM reference runtimes; no official ONNX found; split export unverified | Revisions `9f30c71` / `c0111ce`, checked 2026-11-27; GPU quality reference; dots is not license-Allowed for the WP-0.6 portfolio |
| olmOCR-7B-0825 | VLM | 8.292B checkpoint (product name 7B); 16.58 GB BF16 | Apache-2.0 (model card; responsible-use guidance linked) | ceiling | Qwen2.5-VL safetensors via olmOCR/sglang; no official ONNX found | Revision `f146341`, checked 2026-11-27; English card; GPU-class offline reference only |
| `gety-ocr-v0` | — | — | proprietary, encrypted | excluded | — | Not usable or redistributable |

WP-2.11 Stage 0 re-checked every row above at the source on 2026-11-29 and
screened the eligible survivors: the Stage A report is
[`results/2026-11-29-ocr-screening/summary.md`](results/2026-11-29-ocr-screening/summary.md).
Official Paddle ONNX exports exist for all three PP-OCRv6 sizes (tiny, small,
and medium detector plus recognizer, all Apache-2.0), so CPU detection +
recognition no longer depends on a conversion step. The rows that are excluded
from the portfolio, and why, are OCRia (custom licence), OXR-1.0 (restricted
licence), `gety-ocr-v0` (proprietary), dots.ocr (supplemental agreement not
cleared), olmOCR-7B (English-only, outside both tiers' size limit), and — for
Stage A only — Tesseract 5 and `ocrs` (licence allowed, but each needs its own
engine, so both are priced under the ADR-0019 runtime-cost rule instead of run).

Stage 0 primary-source evidence, checked 2026-11-27 (sizes use decimal MB/GB;
parameter counts and file bytes come from the linked repositories and Hugging
Face `?blobs=true` metadata):

- PP-OCR: [official model list](https://github.com/PaddlePaddle/PaddleOCR/blob/main/docs/version3.x/model_list.md),
  [Paddle2ONNX deployment guide](https://github.com/PaddlePaddle/PaddleOCR/blob/main/deploy/paddle2onnx/readme.md),
  [Apache-2.0 LICENSE](https://github.com/PaddlePaddle/PaddleOCR/blob/main/LICENSE),
  the official ONNX exports of the 2026-11-29 re-check —
  [`PP-OCRv6_tiny_det_onnx`](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_det_onnx) `2ba1506`,
  [`PP-OCRv6_tiny_rec_onnx`](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx) `2612ab3`,
  [`PP-OCRv6_small_det_onnx`](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx) `28fe589`,
  [`PP-OCRv6_small_rec_onnx`](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx) `b8f84f0`,
  [`PP-OCRv6_medium_det_onnx`](https://huggingface.co/PaddlePaddle/PP-OCRv6_medium_det_onnx) `6132380`,
  [`PP-OCRv6_medium_rec_onnx`](https://huggingface.co/PaddlePaddle/PP-OCRv6_medium_rec_onnx) `50c7eac` —
  and [`oar-ocr` supported families](https://docs.rs/crate/oar-ocr/latest).
- OCRia: [OCRia-1 card and LICENSE](https://huggingface.co/llamaindex/OCRia-1),
  [OCRia-nano-1 card and LICENSE](https://huggingface.co/llamaindex/OCRia-nano-1),
  and the [LlamaIndex public model listing](https://huggingface.co/api/models?author=llamaindex&search=OCRia&limit=100).
- MiniCPM-OCR: [weight repository/card](https://huggingface.co/openbmb/MiniCPM-OCR-1.0)
  and [source LICENSE](https://github.com/OpenBMB/MiniCPM-OCR/blob/main/LICENSE).
- OXR: [weight repository/card](https://huggingface.co/SoMarkAI/OXR-1.0) and its
  [custom LICENSE](https://huggingface.co/SoMarkAI/OXR-1.0/blob/main/LICENSE).
- PaddleOCR-VL: [v1 card/LICENSE](https://huggingface.co/PaddlePaddle/PaddleOCR-VL),
  [v1.5 card/LICENSE](https://huggingface.co/PaddlePaddle/PaddleOCR-VL-1.5), and the
  [community 1.5 split ONNX conversion](https://huggingface.co/lbm364dl/PaddleOCR-VL-1.5-ONNX).
- Florence-2: [base](https://huggingface.co/microsoft/Florence-2-base),
  [large](https://huggingface.co/microsoft/Florence-2-large), and their
  [base](https://huggingface.co/onnx-community/Florence-2-base) /
  [large](https://huggingface.co/onnx-community/Florence-2-large) ONNX conversions.
- DeepSeek-OCR: [card and MIT LICENSE](https://huggingface.co/deepseek-ai/DeepSeek-OCR);
  dots.ocr: [card](https://huggingface.co/dots-studio/dots.ocr) and
  [supplemental agreement](https://huggingface.co/dots-studio/dots.ocr/blob/main/dots.ocr%20LICENSE%20AGREEMENT);
  olmOCR: [7B-0825 card and license statement](https://huggingface.co/allenai/olmOCR-7B-0825).

## 6. Extractors

| Format | Baseline (as built) | Challengers | Excluded |
|---|---|---|---|
| PDF | PDFium via `pdfium-render` | `lopdf`/`pdf-extract` (speed), other pure-Rust parsers *(verify)* | MuPDF (AGPL) |
| DOCX / PPTX | zip + XML (custom) | `docx-rs`, `kreuzberg` core *(verify license)* | Apache Tika (JVM) |
| XLSX / ODS | `calamine` | — | — |
| ODT, RTF, EPUB, EML/MBOX, HTML | — (to add) | `quick-xml`, `mail-parser`, `html5ever`/`scraper` class | — |

## 7. Lexical engines and analyzers

Stage 0 screened on 2026-11-29 for WP-2.7 (plan §7). The engine is the SQLite
that `rusqlite` bundles — 3.54.1 through `libsqlite3-sys` 0.40.0 — so a
tokenizer is available only if that build ships it; all figures below are
checked against that build, not against documentation alone.

| Candidate | License | Role | Stage 0 notes |
|---|---|---|---|
| SQLite FTS5 `unicode61 remove_diacritics 2` | Public domain ([SQLite](https://sqlite.org/copyright.html)) | baseline | As built; transactional with metadata; implicit AND, phrase and prefix (`*`) queries; folds diacritics at index time; no stemmer, no stopword filter; BM25 by default; one table per lexical instance |
| SQLite FTS5 `unicode61 remove_diacritics 0` | Public domain | ablation | Diacritic-sensitive variant of the same tokenizer; separates `relatorio` from `relatório` in both directions (measured in `crates/seeky-store/tests/lexical_variants.rs`) |
| SQLite FTS5 `porter` | Public domain | ablation | English Snowball stemming only. In SQLite 3.54.1 the tokenizer takes no `remove_diacritics` argument (`error in tokenizer constructor`), so it cannot serve a Portuguese corpus; there is no Portuguese FTS5 stemmer |
| SQLite FTS5 `trigram` | Public domain | challenger | Substring and identifier matching, but every term needs ≥ 3 characters, the `*` prefix operator and `NEAR` are not accepted, `_` is a separator by default, and the index stores 3-grams (larger and slower to build). Adoption needs a query-translation shim in the adapter because the deployed lexical expression is quoted prefix terms |
| Tantivy 0.27.0 ([crate](https://crates.io/crates/tantivy/0.27.0)) | MIT | challenger | Segment-based with mmap; separate index files, so crash consistency runs through the external-component and outbox machinery (SPEC-0006 §4.1/§4.5 and R19; R17 for the outbox replay). Tokenizer pipeline: simple tokenizer → lowercase → ASCII folding → optional stopwords → optional Snowball. `Stemmer` comes from `frostem` 1.20260821.8 (BSD-3-Clause) and covers Portuguese and English; `StopWordFilter` has per-language lists behind the `stopwords` feature. 0.27 has no standalone prefix query type: prefix matching goes through the query grammar or a regex query |
| Stemming / stopwords on vs off per language | — | ablation | The ablation is only partly expressible in FTS5: English stemming via `porter`, nothing for Portuguese, no stopword filter at all. Stopwords and Portuguese stemming can be measured only on the Tantivy side, which is itself evidence about the engine choice |

Formats: FTS5 keeps the index inside the source-of-truth SQLite file, so a
lexical rebuild is transactional with the metadata commit. Tantivy writes its
own files per component; an adopted Tantivy component needs the generation
marker, `GENERATION.json` checksums, rebuild-on-corruption, and disk accounting
of SPEC-0006 §4.1/§4.5 and R19, plus the idempotent outbox replay of R17.

## 8. Filename/path index

Stage 0 screened on 2026-11-29 for WP-2.8 (plan §7): names, licenses, and the
API each candidate needs, checked against the crate sources rather than
documentation alone. The engine is the `rusqlite`-bundled SQLite (3.54.1) for
the baseline and the FTS5 field, and pure Rust for the other two.

| Candidate | License | Role | Stage 0 notes |
|---|---|---|---|
| SQL `instr(lower(title), term) OR instr(lower(path), term)` | — | baseline | As built; transactional with the metadata commit and ranked by the PoC key alone (`modified` seconds DESC, title, id), so it answers "find this file by name" by recency. `lower()` inside SQLite folds ASCII only, so an unaccented query misses an accented name. Measured 0.0946 nDCG@10 on `sdc-smoke` dev |
| FTS5 field (`title`, `rel_path`, `unicode61 remove_diacritics 2`) | Public domain ([SQLite](https://sqlite.org/copyright.html)) | challenger | The tokenizer, the diacritic folding, and the deployed `"term"*` shape that WP-2.7 screened; BM25 ranks. 77 KB and the smallest index here, but a 142 ms rebuild-per-commit and no substring or typo path: 10 of 40 dev queries return nothing. Backend name `fts5-filename` |
| `fst` 0.4.7 ([crate](https://crates.io/crates/fst/0.4.7)) | dual Unlicense/MIT (used under the **MIT** arm; Unlicense is not on the ADR-0022/`deny.toml` allowlist) | challenger | Term dictionary: exact token, prefix enumeration through `Map::range`, bounded edit distance through `fst::automaton::Levenshtein` (feature `levenshtein`). 38 KB, 2 ms to build, but 2.97 ms p95 at 180 documents because the automaton is rebuilt per query term. One dependency, `utf8-ranges` 1.0.5 (dual Unlicense/MIT, deprecated, used under MIT); `fst`'s last release is 2021. Backend name `fst-filename` |
| Trigram/n-gram inverted index (ours, no crate) | ours | challenger | 3-gram postings over the folded text with substring verification, plus a subsequence fallback for a term the table cannot find at all (the fuzzy class `nucleo` provides). 118 KB, 4 ms to build, 0.10 ms p95. Backend name `trigram-filename` |
| `nucleo-matcher` 0.3.1 ([crate](https://crates.io/crates/nucleo-matcher)) | MPL-2.0, file-level copyleft, allowed by ADR-0022 when unmodified | screened, not adopted | Verified eligible. Not taken: the subsequence behavior it provides is small enough to implement in-house, and the component this ADR does not select should not grow the licensed surface. Remains a candidate for a future fuzzy-filename feature |
| `memista` | GPL-3.0 | excluded | Forbidden in shipped artifacts (ADR-0022); recorded in §9 |

Formats: the baseline keeps no index at all (the file table it scans is the
source of truth). The FTS5 field is an external SQLite file with the content
table plus FTS5 shadow tables; the `fst` and trigram components are their own
files with a rows sidecar and an `applied_through` marker. All three external
forms therefore carry the generation marker, `GENERATION.json` checksums,
rebuild-on-corruption, and disk accounting of SPEC-0006 §4.1/§4.5 and R19,
plus the idempotent outbox replay of R17; the in-SQLite baseline gets all of
that from the metadata commit it already performs.

Stage A outcome ([report](results/2026-11-29-filename-bakeoff/report.md)): the
baseline is beaten by 0.46–0.50 nDCG@10; the three challengers are a tie at
n = 40; [ADR-0031](../adr/0031-filename-index.md) is Proposed and names
`trigram-filename` the leading candidate and `fts5-filename` the lower-disk
fallback, with Stage B on T1, a paired test, `modified` in `FileChange`, and a
smoke-gate re-baseline as the preconditions for adoption.

## 9. Vector stores and quantization

Refreshed 2026-11-29 for the WP-2.9 Stage 0 paper screen. Versions, licenses,
and buildability were verified against crates.io and the crate sources at the
pinned version (2026-11-29); the Stage A/B result is in
[`results/2026-11-29-vector-bakeoff/report.md`](results/2026-11-29-vector-bakeoff/report.md).

| Candidate | License | Role | Notes |
|---|---|---|---|
| Exact f32 scan over SQLite BLOBs | — | baseline | As built; loads all vectors per query ([`ExactF32VectorIndex`](../../../crates/seeky-store/src/index.rs)) |
| Flat f32 scan over one buffer | ours | control | Same answers as the baseline, no SQLite round trip; isolates the algorithm from the store |
| Flat int8 scan + optional f32 rescoring (no new dependency) | ours | challenger | One symmetric step per instance; 1 byte/dim, 5 bytes/dim rescored; trivial updates, no graph maintenance |
| Binary (1-bit) Hamming first pass + optional f32 rescoring | ours | challenger | 0.125 byte/dim, 4.125 rescored; needs a wider probe than int8 for the same recall |
| USearch HNSW, `usearch` 2.26.6 | Apache-2.0 (verified 2026-11-29) | challenger | ANN for L-scale; f32 and i8 variants priced, f16 and b1 not (see the report's integration cost); predicate filtering; `restore_view` memory-maps a saved graph; requires `reserve` ahead of insertions |
| sqlite-vec, `sqlite-vec` crate | MIT/Apache-2.0 (verified 2026-11-29) | excluded for this round | The published 0.1.10-alpha.4 crate does not compile on Windows (`sqlite-vec-diskann.c` missing from the package); 0.1.9 compiles but registers through `sqlite3_auto_extension`, an `unsafe` call, and `crates/seeky-store` is `#![forbid(unsafe_code)]` with no audited module in SPEC-0001 §5.3. Re-entry needs either a fixed release or a spec change |
| LanceDB (embedded) | Apache-2.0 | conditional, not entered | The condition is "only if lighter options miss the budget". The flat challengers close the index-disk budget (R4) by 4–20× at 384–768 dimensions with no new dependency, and USearch covers the ANN role, so the condition did not fire |
| Qdrant/Milvus/pgvector servers, FAISS | — | excluded | Server processes or heavy native deps with no benefit at target scale |
| `memista` | GPL-3.0 | excluded | License |

Matryoshka truncation (for example 768 → 256) is evaluated jointly with
quantization, as a distinct space key (the truncated vectors are not comparable
with the untruncated ones).


## 10. Fusion

| Candidate | Role |
|---|---|
| RRF, `k = 60` | baseline |
| RRF `k ∈ {10, 30, 100}`, weighted RRF | challenger |
| Convex combination of normalized scores (min-max, z-score) | challenger |
| Query-class-specific weights (router) | challenger |
| Gety-style fixed raw-score weights (0.2/0.8) | reference only |

## 11. Chunking

| Candidate | Role |
|---|---|
| 1,200 characters / 200 overlap (as built) | baseline |
| Token windows 128 / 256 / 384 × overlap 0 / 32 / 64 | challenger grid |
| Structure-aware (headings, paragraphs, pages, slides, sheets, code blocks) | challenger |
| + in-document heading path as contextual header (never the filename) | ablation |

Measured in the WP-2.10 Stage A screen
([report](results/2026-11-29-chunking-bakeoff/report.md), 2026-11-29) on
`mldr-pt` `dev` (200 queries, 6,569 long documents) and `sdc-smoke` `dev`, with
the deployed lexical channel:

- **Quality is a tie.** Every paired 95 % CI against the as-built window
  contains zero; the point spread is under 1.1 nDCG@10 points and nothing is
  significant. No candidate is adopted on quality.
- **The as-built window and every token window stay under a 512-token model
  maximum** (≤ 0.02 % of chunks over), but neither family is anchored: a window
  chains from the previous window's end, so one edit moves every later
  boundary.
- **The structure-aware chunker overshot its budget on long documents**: 27 % of
  chunks exceeded 512 real tokens at the provisional 384/48 target (67 % at
  512/64) because an oversized sentence was added whole instead of being split
  at the last whitespace before the budget (SPEC-0008 §5.7 step 2). The fix has
  landed: the share is now 0.00 % at 256/32 and 0.01–0.05 % at 384/48. The
  family is the only anchored, structure-aware one and the heading path is cheap
  (+1.5 tokens per chunk when headings exist), so
  [ADR-0033](../adr/0033-chunking-recipe-and-context-header.md) (Proposed)
  proposes 256/32 with the header, keeps 384/48 as viable after the post-fix
  quality re-measure, and keeps the as-built default until it is accepted.
- The heading-path header is unmeasurable in a lexical run (the store indexes
  the chunk text; the header lives only in the embedding input); its retrieval
  benefit is WP-2.6 Stage B work.


## 12. Supporting libraries

| Need | Baseline | Challengers |
|---|---|---|
| Language ID | — | `whatlang` (MIT), `lingua` (Apache-2.0) |
| Sentence segmentation | — | `unicode-segmentation`, ICU4X segmenter (Unicode-3.0) |
| Directory walk | `walkdir` | `ignore` (parallel), `jwalk` |
| Change detection | `notify` | Windows USN journal, macOS FSEvents replay |
| Hashing | `blake3` | — |
| Near-duplicate signatures | — | SimHash, MinHash-LSH (ours or permissive crates) |
| Tokenizers | `tokenizers` (Apache-2.0) | — |

## 13. Inference engines

ONNX Runtime is the single inference engine ([ADR-0019](../adr/0019-single-inference-engine.md)),
validated by the gate in [methodology §8.7](methodology.md). The others are
measured only for a role where a kill criterion fires (plan WP-2.3). Every
engine below can run encoders (embedders, cross-encoder rerankers) and
decoders; the file format does not imply a generative model.

| Candidate | Format | License | Role | Notes |
|---|---|---|---|---|
| ONNX Runtime (`ort` crate) | ONNX | MIT | selected | Runs the PoC; execution providers for Intel (OpenVINO), Qualcomm (QNN), AMD (VitisAI), Apple (CoreML) NPUs; int8/QDQ and int4 `MatMulNBits` |
| llama.cpp / ggml | GGUF | MIT | conditional (WP-2.3) | Compact CPU build; k-quants; encoder embeddings and reranking; multimodal projectors for VLMs; Rust bindings and NPU backends *(verify maturity)* |
| OpenVINO (native API) | OpenVINO IR (reads ONNX too) | Apache-2.0 | conditional (WP-2.3, WP-5.2) | Converts PyTorch/ONNX/TF/Paddle to IR; NNCF int8/int4; CPU plugin on x86-64 and ARM64; strongest on Intel NPU; GenAI pipelines for VLMs *(verify per model)* |
| candle / burn / tract | safetensors / ONNX | MIT / Apache-2.0 | conditional | Joins only if CPU kernels and NPU coverage qualify at Stage 0 |
| vLLM, MLX, TensorRT | various | various | excluded (default path) | Server-, GPU-, or platform-specific; may be priced only for a GPU opt-in pack |

## 14. Visual and multimodal embedders (optional visual pack)

Seeds the visual bake-off (plan Phase 10,
[methodology §8.9](methodology.md)) under
[ADR-0023](../adr/0023-multimodal-ready-engine.md). Configurations compared:
**A** text-only (no pack), **B** unified (one space for text and images),
**C** specialized (default text embedder + a separate visual channel).
Only non-generative embedding encoders are eligible; models that generate
captions or descriptions are excluded by
[ADR-0021](../adr/0021-no-generative-models-in-product.md). All figures are
vendor-reported until reproduced in Stage A; no candidate publishes
Portuguese text-to-image results.

| Candidate | Type | Size | Text context | License | Role | Notes |
|---|---|---|---|---|---|---|
| `google/embeddinggemma-2` (text + vision components) | Unified; images enter the shared backbone as soft tokens | Text 270M, vision 170M (audio 300M, not used). ONNX q8: text 314 MB, vision 195 MB; q4: 175 / 109 MB | 8,192 (shared with image tokens) | Apache-2.0 + Gemma Prohibited Use Policy → **review** | challenger (B; also a §1 text candidate) | 768-d, MRL 512/256/128 (vendor: "close to lossless" to 256; 128 degrades multimodal quality). Visual token budget 70–1120, default 280: an image costs the vision encoder plus the backbone over a few hundred tokens. ONNX export targets Transformers.js; q4 worst-case cosine vs fp32 0.975 (text 0.988). Published: MTEB multilingual v2 mean 61.36 (all tasks, not retrieval-only), MMEB v2 overall 59.01, MMEB v2 visual documents nDCG@5 67.84 |
| `google/siglip2-base-patch16-224` | Two-tower (CLIP-like) | ~375M total *(verify split; large 256k-vocabulary text embedding table)* | 64 | Apache-2.0 | challenger (C: visual channel) | Independent towers: images embedded at index time, short text tower at query time. Multilingual training. Vocabulary pruning to cut pack size is allowed only with parity and pt/en quality checks |
| Other SigLIP 2 sizes (base 256/384, so400m) | Two-tower | larger | 64 | Apache-2.0 | challenger / ceiling | Resolution and size sweep |
| `nomic-ai/nomic-embed-vision-v1.5` + `nomic-embed-text-v1.5` | Vision tower aligned to an existing text space | 92M vision + 137M text | 8,192 | Vision: Apache-2.0 per Nomic (relicensed 2025-01), but the model card was seen listing CC-BY-NC — **verify**; text: Apache-2.0 | probe | English-centric text tower (risk to principle P5, multilingual-first); simple, independent encoders |
| OpenCLIP ViT-B/32 (LAION-2B) | Two-tower | ~151M | 77 | MIT code; weights *(verify)* | baseline (C) | Classic reference point for text-to-image quality and speed |
| `apple/MobileCLIP2-*` | Two-tower | very small | 77 | Apple AMLR (research use) | excluded | License (ADR-0022); community ONNX conversions do not change the terms |
| `jinaai/jina-clip-v2`, `jinaai/jina-embeddings-v5-omni-*` | Two-tower / unified | 0.9B / 1.0B | 8,192 | CC-BY-NC | excluded | Non-commercial license |
| ColPali / ColQwen class | Late-interaction visual document retrieval | 2–3B | — | various | ceiling | Multi-vector; beyond CPU budgets; offline quality reference for visual documents only |

Sources checked 2026-11-27:
[EmbeddingGemma 2 model card](https://huggingface.co/google/embeddinggemma-2),
[developer guide](https://developers.googleblog.com/embeddinggemma-2-the-developer-guide/),
[ONNX exports](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX),
[Nomic Embed Vision announcement](https://home.nomic.ai/blog/posts/nomic-embed-vision),
[nomic-embed-vision-v1.5 card](https://huggingface.co/nomic-ai/nomic-embed-vision-v1.5).
Stage 0 re-verifies every license file and revision.

## 15. Document contextualizers (Tier 4, conditional)

Refreshed 2026-12-06 for plan [`2026-12-06-contextual-document-retrieval`](../plans/2026-12-06-contextual-document-retrieval/plan.md) (`S1.1`). Every row below is **conditional**: shipping any causal LM requires (1) clearing the Wave 2 bake-off gate over Tier 1 (`≥ +3.0` nDCG@10 on `sdc-context-dev`, hallucination/false-positive rate `≤ 2%`, pack `≤ 700 MB`), and (2) a narrow maintainer amendment to `vision.md` P6 / [ADR-0021](../adr/0021-no-generative-models-in-product.md) for invisible, bounded index-time document context extraction (never user-facing text). All models must run on Seeky's single ONNX Runtime engine ([ADR-0019](../adr/0019-single-inference-engine.md)).

Revisions, licenses, and ONNX byte sizes verified via the Hugging Face API (`?blobs=true`) on 2026-12-06:

| Candidate | Params | License | ONNX / quantized variants (decimal MB) | Maintained | Role | Notes |
|---|---|---|---|---|---|---|
| [`Qwen/Qwen3-0.6B`](https://huggingface.co/Qwen/Qwen3-0.6B/tree/c1899de289a0) + [`onnx-community/Qwen3-0.6B-ONNX`](https://huggingface.co/onnx-community/Qwen3-0.6B-ONNX/tree/79346d370dfa) | 0.6B | Apache-2.0 (`LICENSE` verified; `eligible`) | `model_q4f16.onnx` 569.8 MB, `model_int8.onnx` 617.7 MB, `model_q4.onnx` 919.1 MB | 2026-11-11 (ONNX) / 2025-07-26 (base) | challenger (primary Tier 4) | Strong multilingual (`pt` + `en` + 100+ languages); run with thinking disabled (`/no_think`) and greedy `≤ 32`-token cap; parity against upstream fp32 required before shipping |
| [`Qwen/Qwen2.5-0.5B-Instruct`](https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct/tree/7ae557604adf) + [`onnx-community/Qwen2.5-0.5B-Instruct`](https://huggingface.co/onnx-community/Qwen2.5-0.5B-Instruct/tree/22942cb7d7ba) | 0.5B | Apache-2.0 (`LICENSE` verified; `eligible`) | `model_q4f16.onnx` 483.0 MB, `model_int8.onnx` 512.1 MB, `model_q4.onnx` 786.2 MB | 2026-10-07 (ONNX) / 2024-09-25 (base) | challenger (fast Tier 4) | Compact non-thinking multilingual instruct model (`pt` + `en`); lowest latency/bytes among multilingual challengers |
| [`HuggingFaceTB/SmolLM2-360M-Instruct`](https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct/tree/a10cc1512eab) | 0.36B | Apache-2.0 (`eligible`) | Official ONNX in upstream repo: `model_q4f16.onnx` 272.7 MB, `model_int8.onnx` 364.6 MB, `model_q4.onnx` 387.9 MB | 2025-09-22 | probe (CPU lower bound) | Smallest official ONNX export, but English-centric; Portuguese quality is an explicit eligibility gate in Wave 2 |
| [`ibm-granite/granite-3.1-1b-a400m-instruct`](https://huggingface.co/ibm-granite/granite-3.1-1b-a400m-instruct/tree/0da7a48b0276) | 1.3B total / 400M active MoE | Apache-2.0 (`eligible`) | No published ONNX; Optimum export required | 2026-07-07 | conditional | Explicitly supports `pt` and `en`; only exported if Qwen3-0.6B / Qwen2.5-0.5B miss CPU latency or quality gates |
| [`google/gemma-3-270m-it`](https://huggingface.co/google/gemma-3-270m-it/tree/ac82b4e82054) | 0.27B | Gemma Terms (`license: gemma`; `ineligible`) | — | 2025-08-14 | excluded | Use-policy license fails ADR-0022 permissive gate |
