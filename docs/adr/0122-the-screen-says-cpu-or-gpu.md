# ADR-0122 — The screen says whether the CPU or the GPU does the work

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-27
- **Related:** [ADR-0012](0012-two-themes-minimal-ui-en-pt.md) (one consequence amended here), [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md), [ADR-0097](0097-status-is-read-not-computed.md), [ADR-0103](0103-the-cpu-takes-over-from-a-busy-card.md), SPEC-0007 R2, R3, R49 and R76, SPEC-0012 R62 and R64, SPEC-0014 R102, R130, R149 and §4.8.1, plan `2026-12-27-cpu-or-gpu-badge`

## Context

A person who chooses Auto or WebGPU cannot see where the work runs. The cards of
**Indexing status** show counts, a rate, and the page that OCR reads, and no word about
the processor (report of the maintainer, 2026-12-27). The answer is in Settings >
Diagnostics, because ADR-0012 says that "backend/model internals live behind an advanced
diagnostics surface". The status bar speaks only after the CPU replaced the GPU (ADR-0103).

The status payload seems to have the answer, `governor.indexing_provider`. It says `cpu`
in every build, because the engine is made with a selector that knows no other provider.
No screen reads it, and the local log repeats it. One value for the whole engine could not
answer anyway: OCR and embeddings share a lane, and each can run on another processor.

## Decision

1. **The class of the processor, CPU or GPU, is not an internal.** The indexing surface
   says it for work that runs now, beside that work. This amends the second consequence of
   ADR-0012. The provider, the model, the variant, and the device stay in Diagnostics.
2. **The engine says it, and the screen only shows it.** The worker of a lane writes the
   class with its activity, from the provider that the model reports in force, so a
   fallback is included.
3. **Reading the status asks no model.** A batch can hold a model for seconds, and the
   status is read every two seconds.
4. **What is not known is not shown.** A lane without work, a page of a pass without
   an OCR engine, and a provider that does not ship have no class.
5. **The field that says `cpu` in every build leaves**, with the selector that fills it,
   and leaves the log record `governor.changed` too.

## Consequences

- The badge can be wrong for a while: a fallback inside a batch or a page shows at the next
  one, and the batches that measure the CPU (ADR-0103) run there under a GPU badge.
- A new provider needs a class before it ships. An NPU gets a third one with the plan that
  ships it.
- Forbidden: a provider, model, or device name in the status payload; a class that the
  screen works out by itself.
- Nothing about where work runs changes. An older payload without the field loads.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep it in Diagnostics only | Three pages away from the question, and the person has to know that it is there |
| Fill `governor.indexing_provider` with the real provider | One value cannot tell OCR from embeddings, and a mode change writes it, not the work |
| Show the provider ("WebGPU") | The name of a technology; the question is "CPU or GPU?" |
| Name the graphics card in the tooltip | Needs a device name in the status payload. It helps only with two cards (decision of the maintainer, 2026-12-27) |

## Evidence

The code, read on 2026-12-27: `crates/seeky-engine/src/engine.rs` makes the governor with
`CpuOnlyProvider`, the only `ProviderSelector` outside tests. No budget changes: the worker
takes a free lock once more for each batch or page. No benchmark was run.
