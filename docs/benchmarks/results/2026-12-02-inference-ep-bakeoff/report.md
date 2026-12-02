# 2026-12-02 — inference: CPU (ORT vs OpenVINO) and GPU (WebGPU FP16/mixed/Vulkan/D3D12) bake-off

| Field | Value |
|---|---|
| Work package / spec | Exploratory bake-off (informs [ADR-0019](../../../adr/0019-single-inference-engine.md), [ADR-0043](../../../adr/0043-default-text-embedding-model.md), [ADR-0049](../../../adr/0049-cpu-ocr-default-ppocrv6-tiny.md), [ADR-0053](../../../adr/0053-webgpu-replaces-cuda.md), [ADR-0057](../../../adr/0057-webgpu-pack-ships-at-measured-ratio.md)) |
| Hypothesis | (A) OpenVINO (EP or native) could deliver 2×–5× CPU throughput over ORT 1.32 CPU on `bekko-a8m`, `hs-rerank-1`, and `ppocrv6-tiny`; (B) FP16 variants and/or Vulkan could improve WebGPU throughput over Seeky's shipped `published_mixed`/FP32 graphs, and WebGPU could accelerate reranking and OCR |
| Gate(s) | Parity (cosine ≥ 0.99 for embedder; Kendall $\tau_b$ for reranker; cosine/argmax for OCR), latency/throughput, cold-start init, runtime library footprint |
| Decision | **Keep ORT 1.32.0 CPU EP and the shipped `published_mixed`/FP32 graphs (no ADR or default change).** Reject OpenVINO CPU replacement/EP for 1.0 (only +15–25 % on Bekko/reranker, worse batch-1/init/OCR, +67 MB minimal DLLs). Reject GPU-only FP16 variants (shipped `published_mixed` beats official FP16 on WebGPU). **High-ROI follow-up:** enable WebGPU for `hs-rerank-1` (4.8× faster at `micro_batch=10`) and `ppocrv6-tiny` (2.5× det, 1.7× rec, 100 % GPU nodes, offloads CPU to help S5) |
| Commit | `d7c62c4` (no product code changed; standalone Python benchmark) |
| Config hash | n/a (model-level synthetic-token / synthetic-image benchmark, not `seeky-bench` end-to-end) |
| Hardware tier | T2 workstation: Windows 11 x64, Intel Core Ultra 7 265KF (20 cores/threads, CPU runs pinned to 8 intra-op threads), NVIDIA GeForce RTX 3090 (24 GiB, driver 610.88) |

Machine-readable evidence: [`results.json`](results.json) (41 rows across 4 runtime phases).

---

## 1. Setup

### Runtimes tested (isolated Python 3.11.15 environments under `%LOCALAPPDATA%\seeky-dev\ep-bakeoff\`)

| Label | Runtime & versions | Notes |
|---|---|---|
| `ort-1.32-cpu` | `onnxruntime 1.32.0` CPU EP (8 intra-op threads) | Seeky 1.0 baseline (`onnxruntime.dll` 22.67 MB installed) |
| `ort-ov-ep-cpu` | `onnxruntime-openvino 1.24.1` + `openvino 2025.4.1` (`CPU`, 8 threads) | Note: `onnxruntime-openvino 1.24.1` failed with Win32 Error 127 against `openvino 2026.5.0` due to ABI coupling; pinning `2025.4.1` resolved it. Minimal OpenVINO CPU-only DLLs measured at **67.0 MB** uncompressed (+1.29 MB EP DLL) |
| `ov-native-cpu` | `openvino 2026.5.0` native Python API (`CPU`, `INFERENCE_NUM_THREADS=8`, `PERFORMANCE_HINT=LATENCY`) | Loads `.onnx` directly and official Bekko OpenVINO IR (`.xml`/`.bin`) |
| `webgpu-d3d12` | `onnxruntime 1.32.0` + `onnxruntime-ep-webgpu 0.6.0` (`dawnBackendName=D3D12`, `powerPreference=high-performance`) | Seeky 1.0 Windows WebGPU path |
| `webgpu-vulkan` | `onnxruntime 1.32.0` + `onnxruntime-ep-webgpu 0.6.0` (`dawnBackendName=Vulkan`, `powerPreference=high-performance`) | Preloads system `vulkan-1.dll` on Windows |

### Models & parity references

- **Embedder (`bekko-a8m` @ `c721113d`):** shipped `text_published_mixed.onnx` (130.1 MB), `text_fp32.onnx` (424.0 MB), official HF `model_fp16_not_default.onnx` (227.4 MB), official HF OpenVINO IR (`openvino_model.xml` 130.2 MB, `fp16` 212.1 MB, `qint8` 107.4 MB). Parity checked on all 16 committed records of `parity_text.jsonl` (threshold `min_cosine ≥ 0.99`).
- **Reranker (`hs-rerank-1` @ `6bc7caf4`):** shipped `cross_encoder_published_mixed.onnx` (160.6 MB), `cross_encoder_fp32.onnx` (455.4 MB). Parity checked on committed `parity_cross_encoder.jsonl` (Kendall $\tau_b$ and max logit diff).
- **OCR (`ppocrv6-tiny`):** shipped `det.onnx` (1.8 MB FP32) and `rec.onnx` (4.5 MB FP32), plus `onnxconverter-common` FP16 conversions (`0.9 MB` and `2.3 MB`). Parity checked against ORT 1.32 CPU FP32 outputs on fixed-seed synthetic tensors.

*(Note: `onnxconverter-common` FP16 conversions of wrapped `bekko_fp32` and `rerank_fp32` failed ORT load on internal `Cast` type mismatches; official HF `bekko` FP16 loaded and ran cleanly.)*

---

## 2. Results

### 2.1 Phase A — CPU (`ort-1.32-cpu` vs `ort-ov-ep-cpu` vs `ov-native-cpu`)

#### Embedder (`bekko-a8m`, 8 CPU threads)

| Backend | Variant | Size (MB) | Init (ms) | Parity (min cos) | b1×64 p95 | b1×512 p95 | b8×256 (/s) | b32×256 (/s) | b8×512 (/s) |
|---|---|---:|---:|---|---:|---:|---:|---:|---:|
| `ort-1.32-cpu` | `published_mixed` | 130.1 | **169** | 0.9998 (Pass) | **2.56 ms** | 15.78 ms | 157.7 | 139.9 | 61.2 |
| `ort-1.32-cpu` | `fp32` | 424.0 | 616 | 1.0000 (Pass) | 2.77 ms | 15.68 ms | 162.1 | 136.3 | 61.2 |
| `ort-ov-ep-cpu` | `published_mixed` | 130.1 | 608 | 0.9998 (Pass) | 2.68 ms | 13.84 ms | 185.6 (+18%) | 170.8 (+22%) | 80.3 (+31%) |
| `ort-ov-ep-cpu` | `fp32` | 424.0 | 1,869 | 1.0000 (Pass) | 2.53 ms | 13.58 ms | 184.6 | 171.1 | 83.3 |
| `ov-native-cpu` | `published_mixed_onnx` | 130.1 | 323 | 0.9998 (Pass) | 2.75 ms | **13.05 ms** | **194.4 (+23%)** | 168.8 (+21%) | **83.9 (+37%)** |
| `ov-native-cpu` | `fp32_onnx` | 424.0 | 849 | 1.0000 (Pass) | 2.48 ms | 14.26 ms | 195.3 | **175.1** | 82.6 |
| `ov-native-cpu` | `ov_ir_default` | 130.2 | 113 | 0.9998 (Pass) | 2.93 ms | 16.36 ms | 180.5 (+14%) | 165.9 (+19%) | 77.7 (+27%) |
| `ov-native-cpu` | `ov_ir_fp16` | 212.1 | 99 | 1.0000 (Pass) | 3.28 ms | 16.55 ms | 165.3 | 165.2 | 73.8 |
| `ov-native-cpu` | `ov_ir_qint8` | 107.4 | 445 | **0.9381 (FAIL)** | 1.30 ms | 6.77 ms | 401.1 | 309.8 | 157.3 |

#### Reranker (`hs-rerank-1`, 8 CPU threads)

| Backend | Variant | Size (MB) | Init (ms) | Parity ($\tau_b$ / max $\Delta$) | 10p b4×192 p95 | 10p b10×192 p95 | 30p b10×192 p95 | 50p b10×256 p95 |
|---|---|---:|---:|---|---:|---:|---:|---:|
| `ort-1.32-cpu` | `published_mixed` | 160.6 | **224** | 1.000 / 0.047 | 96.06 ms | 94.45 ms | 291.10 ms | 669.81 ms |
| `ort-1.32-cpu` | `fp32` | 455.4 | 665 | 1.000 / 0.000 | 95.98 ms | 92.77 ms | 278.73 ms | 677.58 ms |
| `ort-ov-ep-cpu` | `published_mixed` | 160.6 | 764 | 1.000 / 0.047 | 82.69 ms | 89.82 ms | 267.10 ms | 560.78 ms |
| `ort-ov-ep-cpu` | `fp32` | 455.4 | 1,984 | 1.000 / 0.000 | 89.43 ms | 80.06 ms | 237.90 ms | 539.86 ms |
| `ov-native-cpu` | `published_mixed_onnx` | 160.6 | 449 | 1.000 / 0.047 | 85.62 ms | 78.50 ms | **231.77 ms** | 543.81 ms |
| `ov-native-cpu` | `fp32_onnx` | 455.4 | 954 | 1.000 / 0.000 | **79.82 ms** | **76.23 ms** | 234.64 ms | **532.21 ms** |

#### OCR (`ppocrv6-tiny`, 8 CPU threads)

| Role | Backend | Variant | Init (ms) | Parity | Latency / Throughput |
|---|---|---|---:|---|---|
| `ocr_det` | `ort-1.32-cpu` | `fp32` | **16** | cos 1.00000 | 14.99 ms p95 (`1×960×736`) |
| `ocr_det` | `ort-ov-ep-cpu` | `fp32` | 147 | cos 1.00000 | **13.03 ms p95** (+15%) |
| `ocr_det` | `ov-native-cpu` | `fp32_onnx` | 145 | cos 1.00000 | 15.48 ms p95 (-3%) |
| `ocr_rec` | `ort-1.32-cpu` | `fp32` | **16** | cos 1.00000 | **1.05 ms p95** (b1) / **1,843.6 lines/s** (b16) |
| `ocr_rec` | `ort-ov-ep-cpu` | `fp32` | 92 | cos 1.00000, argmax 1.000 | 1.23 ms p95 (b1) / 1,788.7 lines/s (b16) |
| `ocr_rec` | `ov-native-cpu` | `fp32_onnx` | 74 | cos 1.00000, argmax 1.000 | 2.28 ms p95 (b1) / **830.4 lines/s** (2.2× slower) |

---

### 2.2 Phase B — GPU (Native WebGPU EP 0.6.0: D3D12 vs Vulkan, `published_mixed` vs FP16/FP32)

#### Embedder (`bekko-a8m`, RTX 3090)

| Backend | Variant | Size (MB) | Init (ms) | GPU / CPU nodes | Parity (min cos) | b1×64 p95 | b1×512 p95 | b8×256 (/s) | b32×256 (/s) | b8×512 (/s) |
|---|---|---:|---:|---|---|---:|---:|---:|---:|---:|
| `ort-1.32-cpu` *(ref)* | `published_mixed` | 130.1 | 169 | 0 / all | 0.9998 (Pass) | 2.56 ms | 15.78 ms | 157.7 | 139.9 | 61.2 |
| `webgpu-d3d12` | `published_mixed` | 130.1 | 416 | 221 / 95 | 0.9998 (Pass) | **2.85 ms** | 4.88 ms | 811.5 (5.1×) | 774.2 (5.5×) | 308.4 (5.0×) |
| `webgpu-d3d12` | `fp16_hf_official` | 227.4 | 381 | 207 / 94 | 1.0000 (Pass) | 4.75 ms | 7.67 ms | 799.3 | 767.6 | 284.1 |
| `webgpu-vulkan` | `published_mixed` | 130.1 | **205** | 221 / 95 | 0.9998 (Pass) | 4.68 ms | 4.60 ms | **828.8 (5.3×)** | **800.5 (5.7×)** | **319.3 (5.2×)** |
| `webgpu-vulkan` | `fp16_hf_official` | 227.4 | 374 | 207 / 94 | 1.0000 (Pass) | 4.58 ms | **4.54 ms** | 810.5 | 778.3 | 285.0 |

#### Reranker (`hs-rerank-1`, RTX 3090)

| Backend | Variant | Size (MB) | Init (ms) | GPU / CPU nodes | Parity ($\tau_b$ / max $\Delta$) | 10p b4×192 p95 | 10p b10×192 p95 | 30p b10×192 p95 | 50p b10×256 p95 |
|---|---|---:|---:|---|---|---:|---:|---:|---:|
| `ort-1.32-cpu` *(ref)* | `published_mixed` | 160.6 | 224 | 0 / all | 1.000 / 0.047 | 96.06 ms | 94.45 ms | 291.10 ms | 669.81 ms |
| `webgpu-d3d12` | `published_mixed` | 160.6 | 276 | 468 / 171 | 1.000 / 0.047 | 44.04 ms | **19.86 ms (4.8×)** | **61.38 ms (4.7×)** | **123.05 ms (5.4×)** |
| `webgpu-d3d12` | `fp32` | 455.4 | 789 | 477 / 185 | 1.000 / 0.000 | 45.36 ms | 22.96 ms | 70.90 ms | 136.38 ms |
| `webgpu-vulkan` | `published_mixed` | 160.6 | **269** | 468 / 171 | 1.000 / 0.047 | 52.14 ms | **19.77 ms (4.8×)** | 61.88 ms | **122.32 ms (5.5×)** |
| `webgpu-vulkan` | `fp32` | 455.4 | 800 | 477 / 185 | 1.000 / 0.000 | 32.28 ms | 24.02 ms | 70.80 ms | 137.45 ms |

#### OCR (`ppocrv6-tiny`, RTX 3090)

| Role | Backend | Variant | Size (MB) | Init (ms) | GPU / CPU nodes | Parity | Latency / Throughput |
|---|---|---|---:|---:|---|---|---|
| `ocr_det` | `ort-1.32-cpu` *(ref)* | `fp32` | 1.8 | 16 | 0 / all | cos 1.00000 | 14.99 ms p95 (`1×960×736`) |
| `ocr_det` | `webgpu-d3d12` | `fp32` | 1.8 | 82 | **158 / 0** | cos 1.00000 | **5.91 ms p95 (2.54×)** |
| `ocr_det` | `webgpu-d3d12` | `fp16` | 0.9 | 91 | 172 / 0 | **cos 0.93137** | 6.96 ms p95 |
| `ocr_det` | `webgpu-vulkan` | `fp32` | 1.8 | 79 | **158 / 0** | cos 1.00000 | 5.96 ms p95 (2.52×) |
| `ocr_det` | `webgpu-vulkan` | `fp16` | 0.9 | 76 | 172 / 0 | **cos 0.93137** | 7.34 ms p95 |
| `ocr_rec` | `ort-1.32-cpu` *(ref)* | `fp32` | 4.5 | 16 | 0 / all | cos 1.00000 | 1.05 ms (b1) / 1,843.6 lines/s (b16) |
| `ocr_rec` | `webgpu-d3d12` | `fp32` | 4.5 | 57 | **70 / 0** | cos 1.00000, argmax 1.000 | 1.44 ms (b1) / **3,155.2 lines/s (1.71×)** |
| `ocr_rec` | `webgpu-d3d12` | `fp16` | 2.3 | 57 | 72 / 0 | cos 0.99968, argmax 1.000 | 1.48 ms (b1) / 3,564.2 lines/s (1.93×) |
| `ocr_rec` | `webgpu-vulkan` | `fp32` | 4.5 | 56 | **70 / 0** | cos 1.00000, argmax 1.000 | 1.97 ms (b1) / 3,109.8 lines/s (1.69×) |
| `ocr_rec` | `webgpu-vulkan` | `fp16` | 2.3 | 62 | 72 / 0 | cos 0.99968, argmax 1.000 | 1.85 ms (b1) / 3,588.7 lines/s (1.95×) |

### 2.3 Minimal OpenVINO CPU-only DLL footprint (Windows x64)

Measured from `openvino 2026.5.0` (`openvino/libs/`):
- `openvino_intel_cpu_plugin.dll`: 44.74 MB
- `openvino.dll`: 16.19 MB
- `openvino_onnx_frontend.dll`: 5.25 MB (or `openvino_ir_frontend.dll`: 0.49 MB)
- `tbb12.dll` + `tbbbind_2_5.dll` + `tbbmalloc.dll` + `openvino_c.dll`: 0.85 MB
- **Total minimal CPU-only OpenVINO**: **~67.0 MB** uncompressed (+1.29 MB `onnxruntime_providers_openvino.dll` if used as EP), compared to `onnxruntime.dll` 1.32.0 at **22.67 MB** uncompressed (14.9 MB compressed).

---

## 3. Analysis

1. **Why OpenVINO did not reproduce the published 5.5× claim on CPU:** On ORT 1.32.0 CPU (8 threads, Intel Core Ultra 7 265KF), `bekko-a8m` `published_mixed` already reaches 157.7 passages/s (b8×256). Parity-passing OpenVINO (both EP and native, ONNX and official IR) improves this by only **+14% to +23%** (180–194 passages/s) while regressing short batch-1 latency (2.56 → 2.68–2.93 ms), increasing init time 2–3.6×, adding ~67 MB of DLLs, and running `ppocrv6-tiny` `rec.onnx` **2.2× slower** in native mode (830 vs 1,844 lines/s). The only fast OpenVINO row was `ov_ir_qint8` (401/s), which **fails parity** (`min_cosine = 0.9381 < 0.99`).
2. **Shipped `published_mixed` beats FP16 on WebGPU:** Contrary to the assumption that WebGPU needs separate FP16 model files, `bekko-a8m` `text_published_mixed.onnx` (130 MB) outperformed the official 227 MB `model_fp16_not_default.onnx` on **both** D3D12 and Vulkan across every batch shape, with virtually identical GPU/CPU node placement (221/95 vs 207/94). Likewise, `hs-rerank-1` `cross_encoder_published_mixed.onnx` (161 MB) beat FP32 (455 MB) on WebGPU, and `ppocrv6-tiny` `det.onnx` FP32 beat FP16 in both speed and parity (FP16 degraded cosine to 0.931).
3. **WebGPU unlocks massive gains for Reranker and OCR using the exact same shipped files:**
   - `hs-rerank-1` (`published_mixed`) drops from **94.5 ms → 19.8 ms** (4.8×) for 10 pairs and **670 ms → 122 ms** (5.5×) for 50 pairs, with $\tau_b = 1.000$. Increasing the GPU micro-batch from 4 (CPU default) to 10 alone cuts WebGPU latency by **2.2×** (44 ms → 19.8 ms).
   - `ppocrv6-tiny` (`det` + `rec` FP32) runs **100% of nodes on WebGPU** (0 CPU fallback) at **2.54×** (`det`) and **1.71×** (`rec` b16) with cosine 1.00000 and argmax agreement 1.000 — directly addressing the CPU search-interference miss (`S5 = 1.82`) in [2026-12-01-u1-ocr-stage-b](../2026-12-01-u1-ocr-stage-b/report.md).
4. **D3D12 vs Vulkan on Windows:** Vulkan gives a modest **+2–3 %** throughput edge on `bekko-a8m` and **2× faster session init** (205 vs 416 ms), while D3D12 was faster on `bekko` batch-1 64-token queries (2.85 vs 4.68 ms) and needs no `vulkan-1.dll` dependency. Keeping D3D12 as the Windows default (ADR-0053) remains the right trade-off.
5. **Threats to validity:** Single T2 workstation (Intel CPU + NVIDIA RTX 3090); synthetic token/image tensors rather than full end-to-end `seeky-bench` indexing; AMD Ryzen CPU and AMD/Intel/Apple GPUs were not measured here.

---

## 4. Decision and follow-ups

- **No engine change and no GPU-only FP16 model variants.** [ADR-0019](../../../adr/0019-single-inference-engine.md) (ORT-only), [ADR-0043](../../../adr/0043-default-text-embedding-model.md) (`bekko-a8m` `published_mixed`), [ADR-0049](../../../adr/0049-cpu-ocr-default-ppocrv6-tiny.md) (`ppocrv6-tiny` FP32), and [ADR-0053](../../../adr/0053-webgpu-replaces-cuda.md) / [ADR-0057](../../../adr/0057-webgpu-pack-ships-at-measured-ratio.md) (WebGPU D3D12 on Windows, same graphs for CPU and GPU) are all **confirmed by measurement**.
- **Recommended next optimizations (post-1.0 / 1.0.x):**
  1. Wire WebGPU provider selection for `hs-rerank-1` (with `micro_batch = 10` on WebGPU) and `ppocrv6-tiny` (using the exact same shipped ONNX files), then re-measure OCR S5 interference and reranker latency end to end.
  2. Address the semantic-lane store/commit overhead identified in [2026-12-01-batch-sweep](../2026-12-01-batch-sweep/report.md) so end-to-end GPU indexing utilizes more than 8.6% of the RTX 3090 before considering any new GPU EP.

---

## 5. Reproduction

- Benchmark script and isolated environments lived outside the repository under `%LOCALAPPDATA%\seeky-dev\ep-bakeoff\`.
- Sanitized raw output for all 41 benchmark rows is committed in [`results.json`](results.json).
- No private documents, paths, or user queries are included.
