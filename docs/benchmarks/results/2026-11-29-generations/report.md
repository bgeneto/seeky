# 2026-11-29 — generations: background rebuild interference and the build disk estimate

| Field | Value |
|---|---|
| Work package / spec | WP-3.7 / [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md) R31-R40 |
| Hypothesis | A blue/green rebuild of the text generation does not slow the query path: S5 (interference ratio) stays below 1.5 while a new generation is built, promoted, and the old one collected |
| Gate(s) | S5 during a generation rebuild (§6.2); R3 and R4 transient values reported, not gated |
| Decision | Inconclusive for S5 as defined; the engine-side interference is within budget (see §2). R3/R4 not measured (no model assets on this machine) |
| Commit | `HEAD` of `wp/3.7-generations` at the time of the run (`git log --grep "WP-3.7"`) |
| Config hash | default `StoreConfig` and `EngineConfig`; `store.disk.min_free_bytes` = 1 GiB |
| Hardware tier | T1 CPU-only (Windows 11, x86-64, release-profile test binary, no GPU, no NPU) |

## 1. Setup

- **Corpus.** Synthetic, 200 plain-text files × 1 passage (~200 characters each),
  written by the measurement harness itself; no user data. The queries are the
  two Portuguese phrases `renovação do contrato` and `orçamento aprovado`.
- **System under test.** `seeky-engine` opened with a scripted `TextEmbedder`
  (`FakeEmbedder`, 8 dimensions, deterministic f32 vector, no ONNX work). The
  rebuild swaps the scripted model from space A to space B: `BeginGeneration`,
  a background fill by the semantic lane, promotion, and garbage collection of
  the retired generation (SPEC-0006 R34-R37).
- **Command.** 600 queries idle, then 600 queries while the rebuild runs:

  ```text
  SEEKY_S5_CORPUS=200 SEEKY_S5_QUERIES=600 cargo test -p seeky-engine \
    --test generations s5_interference_during_rebuild -- --ignored --nocapture
  ```

  The harness is
  `crates/seeky-engine/tests/generations.rs::s5_interference_during_rebuild`;
  it prints one `SEEKY_S5 {json}` line per run and asserts a non-empty response
  for every query (a search may never fail during a rebuild).

## 2. Results

Two consecutive runs of the same binary and corpus:

| Run | Idle p50 | Idle p95 | During rebuild p50 | During rebuild p95 | p95 ratio (during ÷ idle) |
|---|---:|---:|---:|---:|---:|
| 1 | 2.52 ms | 2.75 ms | 2.18 ms | 2.55 ms | **0.93** |
| 2 | 2.50 ms | 2.73 ms | 2.18 ms | 2.55 ms | **0.93** |

An earlier 300-query run measured 2.51 / 2.75 ms idle and 2.14 / 2.45 ms during
the rebuild (ratio 0.89). Every sampled query returned hits; none failed.

The rebuild had **not** finished within the 600-query window (≈1.3 s per run), so
the "during" sample is entirely inside the build, which is what S5 asks about.
Promotion and collection are covered functionally by
`search_continues_through_model_swap` (SPEC-0006-R36) and the store's
`gc_waits_for_snapshot_release` (R37).

### What this measures, and its limits

- The scripted embedder does no ONNX inference, so these numbers isolate the
  **store, writer, scheduler, and snapshot** interference from inference cost.
  That is the part WP-3.7 changed (promotion, snapshot publication, GC, lane
  bookkeeping); the inference share is SPEC-0007's two-speed work and was
  measured in the I1/I5 reports.
- Gate S5 in `methodology.md` is an *interference ratio of S2 under indexing to
  idle* on `sdc-s` with the model **as deployed** (ONNX Runtime, chosen
  precision, CPU provider). Because the deployed-model half was not run, this
  report calls S5 **not verified**: the measured ratio is well inside the 1.5
  budget for the part WP-3.7 owns, and the remaining half is a follow-up run on
  a machine with the installed model assets.
- R3 (peak RSS with two embedders resident) and R4 (transient disk peak during
  a rebuild) are likewise **not measured** here: both need the deployed model
  and a large corpus (`sdc-m`). The DDL, the shared content-addressed components
  (§4.1 of the spec) and the build estimate below are in place for that run.

### Build disk estimate (provisional, §5.6)

`estimate_build_bytes` prices a build from the recipe and the current unit
counts before it starts (SPEC-0006-R39):

```text
per vector unit  = dimension × element_bytes(encoding) + 64   (row overhead)
build estimate   = Σ_instances per_unit × units + 10 % slack
```

with `element_bytes` = 4 for `f32le`, 1 for `int8`, `ceil(dimension / 8)` for
`binary`. As-built lexical and filename components live inside `seeky.db`, so
their growth is part of the database file the build shares with the active
generation and is not attributed to the candidate. The 200-file run above would
estimate 200 × (8 × 4 + 64) × 1.1 ≈ 21 KiB for the new vector instance. The
formula is provisional until the R4 measurement on `sdc-m`; the pre-flight
refusal and the low-disk pause are exercised by
`build_refused_when_disk_insufficient` and `build_pauses_on_low_disk`.

## 3. Analysis

- The rebuild writes through the single writer actor; the query path takes read
  snapshots and never waits on it, which is why the during-build latency is at
  or below the idle latency (the idle sample includes the first-query warm-up
  of the reader pool and page cache; the during sample runs on a warm process,
  so a ratio slightly under 1 is expected and is not a speed claim).
- Promotion is one SQLite transaction plus one pointer swap; a reader that took
  its snapshot before the swap finishes on the old generation, and GC refuses to
  delete a generation that any open snapshot pins, which is what keeps the
  during-build sample free of errors.
- Threats to validity: a scripted embedder understates the CPU and memory
  interference of a real model swap; a 200-file corpus understates the writer
  and GC cost at scale; one machine, one OS.

## 4. Decision and follow-ups

- No ADR: no default or budget changes.
- S5, R3 and R4 stay **unverified** for the deployed model. Follow-up: rerun
  this harness's engine half and `seeky-bench perf` with the installed model on
  `sdc-m`/`sdc-s` once the assets are present on the benchmark machine
  (hardware/asset dependency, reported in the WP-3.7 PR).
- The `store.disk.min_free_bytes` default (1 GiB) and the estimate formula are
  accepted provisionally per SPEC-0006 §7 Q5 and confirmed here as the WP-3.7
  default; the R4 run may change the constants through an ADR.

## 5. Reproduction

```text
cargo test -p seeky-engine --test generations s5_interference_during_rebuild \
  -- --ignored --nocapture
```

The harness prints the raw JSON above; the raw output is not committed because
it is a single timestamped line per run, and the two runs quoted here are
reproducible with the command.
