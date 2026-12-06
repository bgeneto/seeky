# 2026-12-06 — search, Auto routing, storage, and benchmark hardening: partial hardware run

| Field | Value |
|---|---|
| Plan | [`2026-12-06-performance-auto-storage-and-bench-hardening`](../../plans/2026-12-06-performance-auto-storage-and-bench-hardening/plan.md) |
| Specs | SPEC-0002, SPEC-0003, SPEC-0005, SPEC-0006, SPEC-0007, SPEC-0009, SPEC-0010, SPEC-0012, SPEC-0013, SPEC-0014 |
| ADR | [ADR-0073](../../adr/0073-first-run-webgpu-and-onboarding-calibration.md) |
| Status | **Partial, exploratory.** No budget is claimed, passed, or missed here; the remaining arms are queued in [`maintainer-queue.md`](../../plans/maintainer-queue.md) |

## 1. What this run establishes

The `seeky-bench` changes of Wave 2 work end to end on the maintainer
workstation (Windows 11 x64, RTX 3090, ONNX Runtime 1.32.0, WebGPU plugin
0.6.0, `bekko-a8m` `c721113d`, `hs-rerank-1` `6bc7caf4`, `ppocrv6-tiny`
`2ba1506c-2612ab37`, PDFium from the installed app):

- `seeky-bench index` indexes the committed `sdc-smoke` corpus with the real
  embedder and the CPU backend: **174 documents / 183 chunks in 3,563 ms**.
- `seeky-bench perf --suite search --query-cache cold` runs and reports the
  stage it executed, with `--stage instant` and `--stage refined` producing
  measured executions (40 and 30 executions in a 2-repetition smoke run).
- The run refuses a budget verdict it cannot support: every warning is emitted
  rather than hidden, and the run is marked not budget-eligible for the stated
  reasons (tier, quiet window, sample minimums).
- Per-stage latency rows, the per-role `execution.routing` array, and the
  `stage_latency_ms` breakdown are present in `results.json` and `summary.md`.

## 2. What this run does not establish

- **No budget, gate, or speedup is claimed.** `S1`, `S2`, `S5`, `S6`, `R1`,
  `R3`, `I3`, `Q1`, `Q2`, and `Q5` are not measured here. This report is
  evidence that the harness is truthful, not that any optimization paid off.
- **`--stage reranked` produced no results** on `sdc-smoke` with the default
  ranking configuration: the harness reported
  `search reranked warm_idle unavailable: no results received`, while
  `instant` and `refined` executed normally. Either the rerank pack is not
  registered for this adapter path or the `Reranked` emission is not delivered
  for this request; the hardware-free reranked-emission tests all pass, so the
  failure is in the harness wiring or in the request shape, not in the ranking
  pipeline as tested. This blocks the wave's benchmark gate and is queued.
- **`perf` reports the OCR pack as unavailable** (`no OCR pack is installed`)
  even with `SEEKY_OCR_DIR` pointing at a valid installed pack, so the OCR role
  of the `measured_auto` route is not exercised by `perf` yet. `seeky-bench
  ocr --backend` itself parses and routes.
- **The real-corpus arms are unavailable here**: the `mldr-pt` and
  `beir-scifact` documents are not materialized in this checkout (manifests
  only), so the chunking and `int8`-only `Q5` bake-off cannot run.

## 3. How to reproduce the part that ran

```text
export SEEKY_ORT_LIB=<assets>/runtime/runtime/onnxruntime/1.32.0-windows-x64/1.32.0/onnxruntime.dll
export SEEKY_WEBGPU_LIB=<assets>/execution-provider/ep/webgpu/0.6.0-windows-x64/0.6.0/onnxruntime_providers_webgpu.dll
export SEEKY_MODEL_DIR=<assets>/embedding-model/embed/bekko-a8m/c721113d
export SEEKY_RERANK_DIR=<assets>/reranker-model/rerank/hs-rerank-1/6bc7caf4
export SEEKY_OCR_DIR=<assets>/ocr-pack/ocr/ppocrv6-tiny/2ba1506c-2612ab37
export SEEKY_PDFIUM_DLL=<app>/resources/pdfium/pdfium.dll

seeky-bench index --corpus sdc-smoke --data-dir <dir> --config cpu.json --output <out>
seeky-bench perf  --corpus sdc-smoke --config cpu.json --data-dir <dir> --output <out> \
                  --suite search --stage refined --query-cache cold --repetitions 2 --queries 20
```

`cpu.json` is `{"schema_version":1,"name":"cpu","backend":"cpu","semantic":true}`.

## 4. Follow-up

Everything this run could not establish is one queued item in
[`maintainer-queue.md`](../../plans/maintainer-queue.md): the reranked and OCR
arms of `seeky-bench perf`, the `WebGPU` and `Auto` backends, the real-corpus
bake-off, and the both-theme/both-locale desktop check of the new onboarding
step. None of them blocks the code that shipped with the plan.
