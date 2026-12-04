# ADR-0061 — Provider speed tests measure a stable median, and a tie keeps CPU

- **Status:** Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029)
- **Date:** 2026-12-04
- **Refines:** [ADR-0053](0053-webgpu-replaces-cuda.md) decision 7 and
  [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md) decision 1
  (selection stays measured): it defines how the measurement is taken and
  when a measured difference counts. It does not change which providers are
  eligible, the power policy, parity, or the fallback to CPU.
- **Related:** [vision](../product/vision.md) P1, P2, P4, P7;
  [SPEC-0012](../specs/SPEC-0012-execution-providers-and-npu.md) R4, R43,
  R48, R50; [methodology](../benchmarks/methodology.md) (a difference inside
  the confidence interval is a tie); [ADR-0022](0022-permissive-license-gate.md)
  (probe assets); [ADR-0060](0060-incremental-ocr-passes.md) (an OCR pass
  stops between pages as a counted partial); plan
  [`2026-12-04-indexing-ocr-and-provider-speed`](../plans/2026-12-04-indexing-ocr-and-provider-speed/plan.md)
  (Wave 3, decisions D3, D8, D9).

## Context

`Auto` picks an accelerator for a workload when its measured metric beats
CPU by `providers.auto_min_improvement` (default 0.10). The measurement
behind that comparison is not stable enough to carry it. On one RTX 3090
workstation, back-to-back runs of "Test speed (CPU vs GPU)" swung 2.25–3×:
text indexing `CPU +49%` → `WebGPU +50%`, reranking `GPU +152%` → `CPU +17%`,
OCR `GPU +43%` → `CPU +70%` (plan §Context, Group B). Four causes, all in
the code today:

- **Too little warmup, a mean of 2–3 runs.** `time_mean_ms(warmup = 1,
  runs = 2..3)` in `crates/seeky-infer/src/benchmark.rs` times 15–45 ms in
  total. A fresh WebGPU session, the GPU's idle-to-boost clock ramp, and one
  scheduler hiccup each dominate a 2-run mean.
- **Unrepresentative probes.** The embedder's indexing probe is 8 short
  sentences (~9 ms on CPU), so GPU launch and readback latency is measured
  instead of throughput; the OCR probe is a blank white page, so the
  detector finds nothing and the recognizer, most of real OCR, never runs.
- **Background indexing keeps running** during the test and loads the CPU
  that is being timed.
- **No notion of spread.** A 10% threshold on two noisy means picks a
  "winner" that the next run reverses, and the winner decides which
  provider indexes the user's files until the next test.

Seeky's own methodology already says a difference inside the confidence
interval is a tie, and P1 says CPU is the default: a tie must not move work
to a GPU.

## Decision

1. **Warmup is time-bounded.** Before timing, each (component, workload,
   provider) runs until at least `3` warmup runs **and** `250 ms` have
   passed, and stops at `1,500 ms` after at least one run.
2. **The metric is the median of at least 3 samples.** Timing runs until at
   least `5` samples **and** `400 ms`, and stops at `2,500 ms` or `15`
   samples, whichever comes first, but never with fewer than **3** samples.
   Time caps win over sample minimums, except the 3-sample floor, so a slow
   probe overruns the time cap by at most 3 iterations. The record carries
   the median, the 25th and 75th percentiles, the sample count, and whether
   a cap cut it short (`capped`). These numbers are provisional; Wave 3's
   hardware check confirms or changes them by a follow-up ADR.
3. **A tie keeps CPU.** Under `Auto`, an accelerator is chosen for a
   workload only when its median beats CPU's by at least
   `providers.auto_min_improvement` **and** the two interquartile ranges do
   not overlap. Otherwise the result is a tie: CPU serves, the refusal is
   `NotFasterThanCpu`, and Settings shows "about the same" instead of a
   percentage winner. A record with no spread (written by an older build)
   is judged by the threshold alone.
4. **Probes are representative and synthetic.** Each probe exercises the
   work the workload does in production: query workloads at batch 1;
   indexing workloads at production batch sizes and passage lengths; the
   reranker at production depth and micro-batches; OCR on a generated text
   page that makes both the detector and the recognizer run, checked during
   warmup (at least 10 recognized lines, else the measurement fails as
   unrepresentative rather than recording a no-op). Probes are generated in
   code from synthetic text; they use no user data and no files, and any
   embedded glyph data is authored for Seeky or verifiably public domain
   (ADR-0022).
5. **The test runs alone.** While a speed test runs, an internal guard stops
   the indexing lanes from claiming work; an in-flight OCR pass stops before
   its next page as a counted partial (ADR-0060) and an embedding job yields
   between windows. The guard is not the user's pause: it is never
   persisted, never shown as "Paused", and is released on every exit path.
   If the lanes have not yielded within about 2 s, the test runs anyway and
   records that it was contended.
6. **Measurement files stay compatible.** The new fields are optional with
   defaults, so a measurement file written by an older build still loads
   (its records have no spread, item 3). A file that cannot be parsed means
   "not measured", never a startup error.

**Forbidden by this ADR:** choosing an accelerator on a difference inside
the measured spread; a speed test that records a metric from a probe that
skipped part of the model (a zero-box OCR page); timing while indexing lanes
run unguarded; pausing indexing for a test through the user's persisted
pause; logging probe text with anything but counts and timings.

## Consequences

- **Positive:** back-to-back tests agree; `Auto` moves work to a GPU only on
  a real, repeatable gain; OCR and indexing are measured on the work they
  actually do, so a GPU that helps real indexing is no longer measured as
  3× slower; the CPU default holds on ties (P1).
- **Negative:** a full speed test takes longer, roughly 15–25 s on a
  workstation and up to about 45 s on a 4-core laptop (to be measured, not
  promised); indexing stops for that time; a tie can keep CPU where a
  slightly faster GPU exists; measurement records grow by four fields.
- **Spec amendments:** SPEC-0012 v0.11 (plan step S1.3): R57 (warmup and
  median with cap precedence, spread fields, measurement-file
  compatibility, a counts-only log record), R58 (the tie rule), R59
  (representative probes), and R60 (the lane guard), beside R55–R56
  (component workloads and paused selection) from the same plan. R4, R43,
  and R48 keep their text and carry a note that R58 adds the IQR condition
  next to `auto_min_improvement`. SPEC-0009 v0.7 R34 (the guard stops an OCR
  pass between pages as a counted partial) is amended with ADR-0060 (plan
  step S1.5).
- **Verification:** hardware-free unit tests for the harness and the tie
  rule (plan Wave 3); a hardware check of 5 back-to-back runs on a GPU
  workstation: the same verdict (CPU, WebGPU, or tie) per component on 5/5
  runs, a switch between a winner and a tie only within
  `auto_min_improvement` of the threshold, and medians within ±10%.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| More runs of the arithmetic mean | One spike still moves the mean; no notion of spread, so the threshold still flips. |
| Raise `auto_min_improvement` only | Hides noise for large gaps and still flips near the new threshold; a real 20% gain on a quiet machine could be lost. |
| Confidence interval by bootstrap | Sound, but needs more samples than a 2.5 s budget gives on a slow CPU; IQR overlap is cheap and conservative. |
| Keep the old probes, add warmup | The blank OCR page and the tiny embedder batch measure the wrong work; no amount of repetition fixes that. |
| Pause indexing through the user's pause | Persists across restarts and shows "Paused by user" for something the user did not do. |
| Specify the rule only in SPEC-0012 | It changes the selection rule ADR-0053 decision 7 states; a spec cannot change an ADR (AGENTS.md §3). |

## Evidence

- Field measurements and logs summarized in the plan's Context, Group B
  (counts, timings, and provider ids only).
- `crates/seeky-infer/src/benchmark.rs` at the time of writing:
  `time_mean_ms(warmup, runs, f)`, the 8-sentence `PROBE_PASSAGES`, and the
  all-white OCR probe image.
- `providers.auto_min_improvement` defaults to 0.10
  (`crates/seeky-engine/src/provider/tests.rs`, SPEC-0012 R4).
- The confirming hardware report is plan step S3.7 and is linked here when
  it lands.
