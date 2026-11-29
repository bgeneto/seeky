# ADR-0032 - Release builds unwind so extraction panics stay contained

- **Status:** Proposed
- **Date:** 2026-11-29
- **Related:** [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md)
  R8, [SPEC-0008](../specs/SPEC-0008-document-extraction.md) R10-R12,
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) job outcomes,
  [ADR-0015](0015-engine-shell-boundary.md), [ADR-0029](0029-autonomous-agent-operation.md),
  [WP-3.5 report](../benchmarks/results/2026-11-29-extraction-hardening/report.md),
  [conformance audit](../validation/poc-conformance-audit.md) finding 1

## Context

The PoC set `panic = "abort"` in the release profile (SPEC-0001-R8). The engine
now isolates extraction with `catch_unwind` so a malformed file cannot take the
indexer or the app down (SPEC-0008-R10). Under `panic = "abort"` that isolation
is inert: `catch_unwind` compiles, but the first panic aborts the process
before the guard runs. The conformance audit already records this conflict
(finding 1), and WP-3.5 measured it while fuzzing: every seeded parser panic is
contained in `debug`/test builds and fatal in `release`.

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
3. `panic = "abort"` may return only with a same-binary worker transport that
   makes in-process isolation unnecessary, recorded in a new ADR.
4. The size and runtime cost is measured on the release build before the 1.0
   gate and reported; the profile values are not otherwise tuned here.

## Consequences

- Malformed input cannot abort the app in a shipped build; the fuzz gate's
  "no crash" requirement is meaningful in release, not only in tests.
- Unwind tables add binary size (expected a few percent on the engine, to be
  measured) and panics become slightly more expensive; extraction panics are
  an error path, so the cost is paid only on malformed files.
- SPEC-0001-R8 must be amended (v0.2) in the same change that updates the
  profile; the conformance-audit finding closes with the proving test.
- `abort` on allocation failure and fatal runtime errors is unchanged.

## Alternatives

- **Keep `panic = "abort"` and make every parser total.** Rejected: fuzzing
  already found a reachable slice panic in a parser; totality is not
  verifiable for every future format and third-party container edge.
- **Same-binary worker process now.** Rejected for this step: larger change,
  and SPEC-0008 Q2 wants the in-process path first. It remains the option if
  measurement shows the unwind cost is unacceptable.
- **Per-crate panic strategy.** Rejected: Cargo profiles are workspace-wide,
  so a per-crate setting cannot express this.
