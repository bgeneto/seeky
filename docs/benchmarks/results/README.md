# Benchmark results

One folder per run, named `YYYY-MM-DD-<area>-<slug>/`, containing:

```text
summary.md       human report following ../_report-template.md
results.json     machine-readable metrics, environment, and config
config.json      pipeline/engine configuration used
plots/           optional Pareto or latency plots
```

Rules:

- Reports are produced by `tools/seeky-bench` under
  [`../methodology.md`](../methodology.md); hand-edited numbers are not accepted.
- Never commit document content, file names, or paths from private corpora.
- Raw outputs larger than a few MB are regenerated from the recorded commands
  instead of being committed.
- Reports that change a default are cited by an ADR in [`../../adr/`](../../adr/README.md).

The B0 baseline series (plan work package WP-1.7) is in
[`2026-11-30-baseline-b0/`](2026-11-30-baseline-b0/report.md): the T1-emulated
performance baseline, the `sdc-v1` quality half, the SDC mtime addendum, and the
dense-only/filename-only variants.

The first WebGPU validation (ADR-0053) is in
[`2026-11-30-webgpu-bekko/`](2026-11-30-webgpu-bekko/summary.md): model-level
CPU/Vulkan/D3D12 timings and parity for the deployed Bekko A8M graph, the
product-path `hw-tests` check, and an `sdc-smoke dev` CPU-vs-WebGPU smoke
evaluation with identical ranking quality. It is **not** the WP-5.11 gate.

The ADR-0058 large-document budget probe is in
[`2026-12-03-large-documents/`](2026-12-03-large-documents/report.md): a
synthetic 259 MiB / 1,305-page text-layer PDF, the private image-heavy probe,
page/text range checks, and the soft-memory tests. It supports the provisional
512 MiB/1 GiB values; it is not a retrieval-quality gate.

The baseline for a very large index (4.59M passages) is in
[`2026-12-23-large-index-baseline/`](2026-12-23-large-index-baseline/report.md):
opening, status, and coverage reads on a synthetic store, before the plan
`2026-12-22-large-index-responsiveness`. The same measurements after Waves 1 and
2 of that plan are in
[`2026-12-23-large-index-waves-1-2/`](2026-12-23-large-index-waves-1-2/report.md),
and the status and the semantic lane after Wave 3 in
[`2026-12-23-large-index-wave-3/`](2026-12-23-large-index-wave-3/report.md).
All three are latency records, not retrieval-quality gates.

Removing large files and folders, and leaving the app during it, on a real index of
1.23M passages, before and after ADR-0098 and ADR-0099, are in
[`2026-12-23-bounded-fts-merge/`](2026-12-23-bounded-fts-merge/report.md).

What an idle engine costs, before and after ADR-0102, is in
[`2026-12-23-idle-wake-ups/`](2026-12-23-idle-wake-ups/report.md).

How the application finds and orders before the plan `2026-12-25-search-ranking` changes it, on the judged sets, on
`sdc-desk`, and on a copy of a real index, is in
[`2026-12-26-search-reference/`](2026-12-26-search-reference/report.md). The later waves of that plan are compared with
it.

What a release build without link-time optimization costs in size and speed is in
[`2026-12-27-release-without-lto/`](2026-12-27-release-without-lto/report.md).

How many threads each speed mode of indexing gets, on which cores, and what that costs in time and energy is in
[`2026-12-27-indexing-modes/`](2026-12-27-indexing-modes/report.md).

What the economical default saves in the whole engine, and what it costs in time, is in
[`2026-12-27-economical-default/`](2026-12-27-economical-default/report.md).

What both speeds of indexing do at the end of that plan, in time, power, energy, and for a search meanwhile, is in
[`2026-12-28-two-speeds/`](2026-12-28-two-speeds/report.md).
