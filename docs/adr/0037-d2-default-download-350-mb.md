# ADR-0037 — Default first-run download budget D2 is 350 MB

- **Status:** Accepted (maintainer decision, 2026-11-29)
- **Date:** 2026-11-29
- **Related:** [methodology](../benchmarks/methodology.md) §5.3 (D2);
  [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md) §6.2, §7 Q4;
  [ADR-0011](0011-slim-first-run-provisioning.md);
  [ADR-0016](0016-cpu-first-npu-ready-execution.md);
  [ADR-0029](0029-autonomous-agent-operation.md); decision log D-0026, D-0076;
  WP-0.6 gate report `docs/benchmarks/results/2026-11-27-ort-gate/summary.md`

## Context

D2 caps the default first-run download — the ONNX Runtime CPU runtime, the
CPU embedder variant, and the CPU reranker variant — at 250 MB (methodology
§5.3; plan §1 success criterion 4). No measured set meets it:

- the WP-0.6 report's smallest parity-passing set is `bekko-a8m`
  published-default (130,099,079 B) + `hs-rerank-1` published-default
  (160,582,339 B) + the ORT CPU runtime (14,877,304 B) = 305,558,722 B,
  about 305.6 MB, 1.22× D2 (D-0026);
- the WP-2.6 Stage B recommendation for the compact embedder is `bekko-a8m`
  (D-0076), the same model as in that set.

Meeting 250 MB would need a smaller embedder or reranker than any that passes
parity today, at a quality cost no bake-off has measured. The budget exists to
keep the first run quick and the product slim (ADR-0011); it is a product
choice, not a physical limit, and a locked budget changes only by ADR.

## Decision

1. **D2 is ≤ 350 MB** for the default CPU set (runtime + embedder +
   reranker), on every platform SPEC-0013 §6.2 lists. Bytes are decimal:
   350 MB = 350,000,000 B.
2. The definition of what D2 counts is unchanged: opt-in packs (OCR, visual,
   GPU tier, hardware-conditional execution-provider libraries) stay outside
   D2 and report their own totals.
3. The measured set above fits with about 44.4 MB (12.7 %) of headroom. A
   selected default set that exceeds 350 MB is a missed budget and is reported
   as missed, not raised again silently.
4. Plan §1 success criterion 4, methodology §5.3, and SPEC-0013 §6.2 carry the
   new value; the WP-6.1 report remains the evidence that a release meets it.

## Consequences

- Phase 6's exit evidence ("D1/D2 met") is no longer contingent on an
  unmeasured smaller model; the WP-2.6 and WP-4.8 selections can be judged on
  quality within a realistic size.
- First-run download grows by up to 100 MB over the earlier target: on a
  20 Mbit/s link that is about 40 s more. Lexical search still works before
  provisioning (ADR-0018), so the user can search while models download.
- The bake-offs still record artifact size, so a smaller set of equal quality
  wins the tie-breaker.
- Forbidden: counting an opt-in pack toward the default set to stay under the
  cap, or excluding a default asset from D2 to meet it.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep 250 MB and pick smaller models | No parity-passing set fits; it would trade unmeasured quality for size |
| Keep 250 MB and accept the miss | A budget that every release misses stops informing decisions |
| Raise to 300 MB | The measured set (305.6 MB) still misses; no headroom for runtime or manifest growth |
| Remove D2 | Abandons the slim first-run principle of ADR-0011 |

## Evidence

- WP-0.6 gate report: `docs/benchmarks/results/2026-11-27-ort-gate/summary.md`
  (supplementary parity-passing rows).
- Decision log D-0026 (miss reported), D-0076 (Stage B compact recommendation),
  [D-0080](../archive/plans/decision-log.md#d-0080--d2-raised-to-350-mb-2026-11-29)
  (this decision).
