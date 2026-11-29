# ADR-0032 - Release builds unwind so extraction panics stay contained

- **Status:** Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)
- **Date:** 2026-11-29
- **Related:** [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md)
  R8, [SPEC-0008](../specs/SPEC-0008-document-extraction.md) R10-R12,
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) job outcomes,
  [ADR-0015](0015-engine-first-architecture.md),
  [ADR-0029](0029-autonomous-agent-operation.md),
  [WP-3.5 report](../benchmarks/results/2026-11-29-extraction-hardening/report.md)

## Context

The PoC set `panic = "abort"` in the release profile (SPEC-0001-R8). The engine
now isolates extraction with `catch_unwind` so a malformed file cannot take the
indexer or the app down (SPEC-0008-R10). Under `panic = "abort"` that isolation
is inert: `catch_unwind` compiles, but the first panic aborts the process
before the guard runs.

WP-3.5 found the conflict while fuzzing the extraction seam: the parser
panics are contained (typed `PanicContained`, previous version kept) in
test/debug builds, while the release profile makes them fatal. Its report
records the minimized RTF slice panic (`start byte index 8 is not a char
boundary`, fixed by converting to a char boundary) and the release-profile
observation, and is on `main` at `dff82f6`. The conflict is between two
Accepted requirements — SPEC-0001-R8 (`panic = "abort"`) and SPEC-0008-R10
(in-process isolation) — so it is resolved here, not by adding a
conformance-audit row (the audit's maintenance rule keeps new deviations out
of it).

The alternative — running extraction in a same-binary worker process — is the
transport SPEC-0008 Q2 defers until evidence requires it. The evidence now
exists, but a worker adds supervision, IPC, and a second failure surface; the
release profile change is smaller and can land first.

## Decision

1. The release profile uses `panic = "unwind"`. `codegen-units = 1`, `lto =
   true`, `opt-level = 3`, and `strip = true` stay.
2. The extraction guard keeps `catch_unwind`; a caught panic becomes the typed
   `PanicContained` error, the previous document version is kept, and the job
   continues (SPEC-0008-R10).
3. SPEC-0001-R8 is amended in **SPEC-0001 v0.3** in the same change:
   `panic = "unwind"`, the other profile values unchanged, with a version and
   changelog row, and §7 open question 1 closed against this ADR.
4. The proving gate is a **non-test `release` binary** — an example or
   `[[bin]]` target, never a `tests/` target: `cargo run --release` on a binary
   that installs a deliberately panicking extractor (the `Scripted { panic =
   true }` double, or a tiny `PanicExtractor`) and asserts typed
   `PanicContained` / `skipped: Panic`, plus a `cargo build --release` profile
   inspection. The ten-byte RTF seed from F1 is the regression input and now
   extracts as typed `Empty`; it cannot drive this gate. `cargo test --release`
   cannot serve: Cargo ignores the `panic` setting for test, bench,
   build-script, and proc-macro units, so a release test always unwinds and
   would not catch a revert to `panic = "abort"`.
5. The cost is measured before the 1.0 gate and reported at
   `docs/benchmarks/results/<date>-release-unwind/report.md`: installer and
   engine binary bytes (D1 is reported as a miss, never silently relaxed) and
   query/index latency on the same fixtures. The report is a WP-9.4 GA-gate
   deliverable, using the WP-3.5 extraction harness. If it finds the cost
   unacceptable against the locked budgets, the fallback is the same-binary
   worker transport (SPEC-0008 Q2) and a superseding ADR; the report owns that
   call with its numbers.
6. `panic = "abort"` may return only with a same-binary worker transport that
   makes in-process isolation unnecessary, recorded in a new ADR.

## Consequences

- Malformed input cannot abort the app in a shipped build; the fuzz gate's
  "no crash" requirement is meaningful in release, not only in tests.
- Unwind tables add binary size (expected a few percent on the engine, measured
  by decision 5) and panics become slightly more expensive; extraction panics
  are an error path, so the cost is paid only on malformed files.
- SPEC-0001-R8 moves to v0.3; SPEC-0008-R10's panic-isolation claim becomes true
  in every profile, and the release-binary gate proves it.
- `abort` on allocation failure and fatal runtime errors is unchanged.

## Alternatives

- **Keep `panic = "abort"` and make every parser total.** Rejected: fuzzing
  already found a reachable slice panic in a parser; totality is not
  verifiable for every future format and third-party container edge.
- **Same-binary worker process now.** Rejected for this step: larger change,
  and SPEC-0008 Q2 wants the in-process path first. It remains the named
  fallback if decision 5's measurement fails the budgets.
- **Per-crate panic strategy.** Rejected: Cargo profiles are workspace-wide,
  so a per-crate setting cannot express this.
