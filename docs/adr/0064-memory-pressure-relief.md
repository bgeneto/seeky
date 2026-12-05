# ADR-0064 — Memory-pressure relief and the R3 budget at 1.75 GB

- **Status:** Accepted (delegated: llm:deepseek-v4.1-flash-fast@revision-unavailable, 2026-12-05, ADR-0029; same-model-family limitation recorded) — decisions 2, 3, and 5 and runtime-ceiling coupling superseded by [ADR-0071](0071-memory-footprint-and-pressure-liveness.md); R3 at 1.75 GB (benchmark gate), full-speed non-bypass, and no-override rule remain binding
- **Date:** 2026-12-05
- **Related:** [ADR-0040](0040-locked-budgets-v1.md) (supersedes its R3 value
  only), [ADR-0062](0062-installer-budget-200-mb.md) (the same decimal-budget
  pattern), [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md)
  (full speed), [ADR-0056](0056-indexing-batch-window-default.md) (indexing
  window), [methodology §5.3](../benchmarks/methodology.md); SPEC-0007-R31/R50,
  §5.8; SPEC-0005-R11/R31; SPEC-0009-R26

## Context

A root with thousands of pending semantic jobs reaches the configured memory
ceiling, and the Folders view stays at `paused: memory pressure` indefinitely.
The fast lane and search keep running, but the semantic and visual lanes stay
parked until the app restarts. Toggling **Full speed** resumes indexing for a few
seconds and then the same pause returns.

The cause is not a missing garbage collector. `Governor::observe_memory`
(`crates/seeky-engine/src/indexing/governor.rs`) only records a lane pause; it
never releases a session. `OrtTextEmbedder` keeps a query session and an
indexing session for the life of the loaded embedder
(`crates/seeky-infer/src/embedder.rs`), and ONNX Runtime's default CPU arena
retains the high-water mark of the indexing batches. Once the two sessions plus
the arena cross the ceiling, the process stays above the recovery threshold
while idle, so the governor has no way to clear the pause. The 2026-11-30 B0
report measured 750 MB idle, of which about 700 MB is the model session; the
gap above the 130 MB published graph is ORT session/arena retention
(`docs/benchmarks/results/2026-11-30-baseline-b0/report.md` §3 item 3), and
SPEC-0005 risk R-a records that the two sessions duplicate model weights.

The full-speed path accidentally frees the sessions once:
`rebuild_sessions_for_governor_mode` replaces the cached embedder on a mode
change, dropping both sessions; the lane resumes, reloads both sessions, grows
the arena again, and re-crosses the ceiling. That is the observed "starts
quickly, then stops", not a recovery mechanism.

Two product decisions meet here. P4 requires an enforced memory budget, and
ADR-0040 locked R3 at 1.5 GB. That figure leaves too little headroom for two
resident ORT sessions, SQLite's reader window, and ADR-0056's 128-passage /
32,768-token window; starting the relief at 1.5 GB would release and reload the
indexing session so often that indexing could not make progress. The budget must
stay enforced, but it needs enough headroom for the relief mechanism to work.

## Decision

1. **R3 is 1,750,000,000 bytes** (decimal GB, the ADR-0062 convention) for peak
   RSS during indexing on `sdc-m`, and the governor's default memory ceiling
   uses the same value. This supersedes ADR-0040 decision 1 **for R3 only**;
   every other locked budget is unchanged. The methodology and the gate tables
   that quote R3 follow the new value.
2. **Memory pressure releases indexing-only resources.** When the ceiling is
   exceeded, the engine releases the text embedder's indexing ORT session and
   any loaded OCR session, while the query session stays resident. The released
   session is rebuilt lazily on the next indexing window with the same model,
   variant, fallback wrapper, fallback state, and input recipe, and with the
   provider selected for the indexing workload under the current hint. A
   memory-pressure release keeps the current provider; a governor-mode change
   may re-select it as ADR-0025 and SPEC-0012-R52 require. The load-time parity
   check is not repeated. Search never waits for the release or the rebuild.
3. **A latched soft band controls the next window.** Above 80 % of the ceiling,
   and after any `MemoryPressure` pause, the indexing batch caps are halved.
   They return to 100 % only after at least one indexing window completes with
   the indexing session loaded and usage at or below 70 % of the ceiling. The
   90 % recovery threshold is unchanged. The latch is control hysteresis, not a
   user setting; it exists because dropping the session can pull RSS below the
   relax threshold before the session is reloaded. If the benchmark later
   changes the 80/70 percentages, the change is recorded in a superseding ADR
   or an accepted amendment, never by editing this decision.
4. **Full speed never bypasses the ceiling.** It remains a throughput mode
   (ADR-0025), not a memory-policy override. A full-speed change may re-select
   the indexing provider under the new hint; when it does, the engine keeps the
   existing whole-embedder rebuild so the selection takes effect, and the query
   session may be reloaded. A memory-pressure release never drops the query
   session.
5. **The ORT CPU arena stays on by default.** The plan measures
   `with_cpu_mem_arena(false)` and any exposed extend/shrink strategy on the
   indexing session. An arena option is adopted only if R3 improves and indexing
   throughput does not regress outside the confidence interval; the evidence is
   recorded in the plan's benchmark report. If it is adopted, the default change
   is recorded in a superseding ADR or an accepted amendment, not by editing
   this decision.
6. **No user-facing escape hatch.** There is no "ignore memory pressure"
   setting, no ceiling setting, and no UI copy change. The existing
   `memory_pressure` pause reason remains accurate.

## Consequences

- The memory ceiling becomes reachable and recoverable: a large root pauses,
  releases the indexing and OCR sessions, resumes at reduced caps, and returns
  to full caps only after a proven low-memory window.
- The indexer pays one model load on the first window after a release. The
  reduced caps lower throughput near the ceiling; that is the intended trade
  for keeping search responsive and staying inside R3.
- A memory-pressure release or a thread-only hint keeps the query session warm;
  a full-speed change that re-selects the indexing provider still rebuilds the
  embedder, as ADR-0025 and SPEC-0012-R52 require.
- The R3 budget is larger by 250,000,000 bytes. A release/reload cycle must not
  be mistaken for a budget pass; the benchmark report records peak RSS and the
  number of releases.
- Forbidden: dropping the query session to relieve pressure; treating full speed
  as a memory-policy override; releasing the indexing session without rebuilding
  it on the next window; changing R3, the 80/70 band, or the arena default
  outside a superseding ADR or an accepted amendment.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep R3 at 1.5 GB and only add the release | Two resident ORT sessions, the reader window, and one large batch leave too little margin; the release/reload cycle would thrash and indexing would not make progress. |
| Raise R3 to 1.75 GB without the release | Only delays the same permanent pause by a few batches; the governor still cannot lower memory. |
| Drop the whole cached embedder on pressure | Frees the query session too, so search reloads, and the reload recreates both sessions and the arena; this is the observed thrash. |
| Disable the CPU arena only | May help but is not sufficient when the two sessions already sit near the ceiling, and it may cost throughput; measured as a complement in the plan. |
| Trim the OS working set (`EmptyWorkingSet`/`malloc_trim`) | Trims resident pages without releasing the arena; the next batch faults them back and it needs a platform-specific unsafe path. |
| Kill and restart the indexing process | Violates the no-sidecar architecture and loses warm caches, watcher state, and the current commit. |
| A "keep indexing anyway" user override | Changes a rule and a budget without evidence; the correct action is to reduce memory first. |

## Evidence

- The user-reported permanent `paused: memory pressure` on a large root, with a
  restart or full-speed toggle as the only temporary recovery.
- Code: `governor.rs` `observe_memory`; `scheduler.rs` `lane_loop`;
  `embedder.rs` session fields; `runtime.rs` `create_pair`; `engine.rs`
  `rebuild_sessions_for_governor_mode`; SPEC-0005 risk R-a.
- [2026-11-30 B0 report](../benchmarks/results/2026-11-30-baseline-b0/report.md)
  §3 item 3: ~750 MB idle RSS from ORT session/arena retention.
- The plan [`2026-12-05-memory-pressure-relief`](../plans/2026-12-05-memory-pressure-relief/plan.md):
  the benchmark report for R3/R1/I3/S5 and the arena experiment is the
  verification evidence for this ADR.
