# Memory-pressure relief: release the indexing session and scale batches

- **Status:** done
- **Owner:** deepseek-v4.1-flash-fast
- **Approved:** maintainer, 2026-12-05
- **Updated:** 2026-12-05
- **Branch:** `plan/2026-12-05-memory-pressure-relief`
- **Records:** ADR-0064 (new; supersedes ADR-0040's R3 value only: 1.5 GB → 1.75 GB); `docs/adr/0040-locked-budgets-v1.md` status line; `docs/benchmarks/methodology.md` §5.3 (`R3 ≤ 1.75 GB`); SPEC-0007 R50 (new, refines R31) and §5.8/§6.1; SPEC-0005 R31 (new, refines R11) and §6.1; SPEC-0006/SPEC-0008/SPEC-0010/SPEC-0012 gate rows; `docs/specs/README.md` version rows

## Current state

- **Next:** none — code, tests, specs, ADR, changelog, and the green PR are complete. The semantic R3 benchmark is queued for the maintainer (the code makes no R3 claim without it).
- **Work in progress:** none. The `sdc-s` corpus and semantic index used for the exploratory arm are in `T:\Temp\opencode\seeky-perf-memory` (outside the repo) and are disposable.
- **Verify before continuing:** `cargo test --workspace`; `cargo clippy --workspace --all-targets -- -D warnings` and the same with `--features hw-tests`; `cargo deny check`; `python tools/spec-tests/spec_tests.py --check`; `python tools/plan-status/plan_status.py --check`; in `apps/desktop`, `npm run build`, `npm run format:check`, `npm run theme:check`, `npm run i18n:check`, `npm run test:unit`.
- **Notes for the next agent:** The semantic R3 gate is **not measured**: the maintainer stopped the perf suite and will run it later (queued in [`maintainer-queue.md`](../maintainer-queue.md)). The lexical exploratory arm (`ci-smoke-lexical`, `sdc-s`) measured 84.87 chunks/s, idle RSS 63.4 MB, peak RSS 104.8 MB, but was not budget-eligible (quiet window not verified) and is not an R3 claim. The app assets used for the semantic index were `SEEKY_MODEL_DIR=%APPDATA%\ai.seeky.desktop\assets\embedding-model\embed\bekko-a8m\c721113d`, `SEEKY_ORT_LIB=%APPDATA%\ai.seeky.desktop\assets\runtime\runtime\onnxruntime\1.32.0-windows-x64\1.32.0\onnxruntime.dll`, and `SEEKY_PDFIUM_DLL=%LOCALAPPDATA%\Seeky\resources\pdfium\pdfium.dll`. Rerun the semantic `perf` arm when the benchmark environment is quiet.

## Context and goal

A large root (thousands of pending semantic jobs) reaches the configured memory ceiling and the Folders view stays at `paused: memory pressure` indefinitely. The fast lane keeps running; the semantic and visual lanes are parked. Restarting the app or toggling **Full speed** resumes indexing for a few seconds, then the same pause returns. The user has to restart the app to make progress, which is not acceptable.

The current code explains both halves:

1. **The governor only records the pause.** `Governor::observe_memory` (`crates/seeky-engine/src/indexing/governor.rs:322-374`) inserts `PauseReason::MemoryPressure` on the semantic and visual lanes when process RSS exceeds `effective_memory_ceiling()` and removes it below `memory_recovery_percent` (default 90 %). It never releases memory; it has no reference to the embedder, sessions, or arenas.
2. **The lane only parks.** `lane_loop` (`crates/seeky-engine/src/indexing/scheduler.rs:1483-1503`) flushes the in-flight commit, clears the prefetch queue, calls `on_idle`, and polls every `poll_ms`. `FileLaneExecutor::on_idle` only releases OCR sessions after their idle timeout (`crates/seeky-engine/src/indexing/lanes.rs:1262-1268`); nothing releases the text embedder.
3. **The indexing session is permanent.** `OrtTextEmbedder` holds `query: Mutex<Box<dyn SessionRunner>>` and `indexing: Mutex<Box<dyn SessionRunner>>` for the life of the loaded embedder (`crates/seeky-infer/src/embedder.rs:92-96`), and the runtime creates both eagerly (`crates/seeky-infer/src/runtime.rs:1105-1131`). `TextEmbedder` has no release/unload method (`crates/seeky-core/src/infer.rs:844-867`).
4. **ORT retains the high-water mark.** The CPU session is built without an arena policy (`crates/seeky-infer/src/session.rs:220-259`), so ORT's default CPU arena keeps freed batch buffers instead of returning them to the OS. The 2026-11-30 B0 report measured 750 MB idle, of which about 700 MB is the model session; the gap above the 130 MB published graph is ORT session/arena retention, and SPEC-0005 risk R-a records that the query and indexing sessions duplicate model weights in RAM (`docs/specs/SPEC-0005-model-manifest-and-ort-adapter.md:1418`). Two sessions plus the indexing arena can cross 1.5 GB on their own; once crossed, they keep the process above the 90 % recovery threshold forever.
5. **Full speed does not bypass the ceiling; it accidentally releases the sessions once.** `Governor::set_mode` only changes the mode and wakes the lanes (`governor.rs:178-201`); it never clears a lane pause, and `observe_memory` runs in every mode. Entering or leaving full speed calls `rebuild_sessions_for_governor_mode` (`crates/seeky-engine/src/engine.rs:928-941`), which sets the cached text embedder to `None`, dropping both ORT sessions and their arenas. RSS falls below the recovery threshold, the lane resumes, the embedder reloads both sessions, the first batches grow the indexing arena again, and the ceiling is crossed again. That is exactly the observed "starts quickly, then stops".
6. **The batch caps do not react to pressure.** `inference_hint` scales only statically by the configured ceiling (`crates/seeky-engine/src/indexing/lanes.rs:1193-1209`), and `OrtTextEmbedder::apply_governor_hint` only updates the caps and thread bookkeeping (`crates/seeky-infer/src/embedder.rs:641-660`). A resumed lane uses the same caps that produced the pressure.

**Goal:** a memory-pressure pause always performs a relief action that lowers process RSS, and the semantic lane resumes automatically without a restart or a full-speed toggle, while the fast lane and search keep running and R3 still holds. The engine must not rely on the OS, a garbage collector, or the user to free the indexing session.

## Scope and non-scope

- **In scope:**
  - Raising the R3 peak indexing RSS budget and default memory ceiling from 1.5 GB to **1.75 GB** (`1_750_000_000` bytes), superseding ADR-0040's R3 value only (maintainer direction, matching the ADR-0062 pattern for D1), and keeping `methodology.md`, `GovernorCeilings::R3_BUDGET_BYTES`, and `seeky-bench` aligned.
  - A releasable, indexing-only ORT session in `seeky-infer` and a defaulted `TextEmbedder::release_indexing_session()` capability in `seeky-core`; the query session stays resident.
  - A lane-level memory-pressure hook in `seeky-engine` that immediately releases both the loaded embedder's indexing session and any loaded OCR session (without waiting for `ocr.session_idle_seconds`) before parking, without triggering a model load.
  - A latched soft pressure band (**80 % soft / 70 % relax**) that halves indexing batch caps while RSS is above 80 % of the ceiling or after a `MemoryPressure` pause, and restores 100 % only after at least one indexing window completes with the indexing session loaded below 70 %, so dropping the session cannot prematurely reset caps to 100 % before reload.
  - Full speed remains subject to the ceiling; the governor-mode hook releases only the indexing session instead of dropping the whole embedder.
  - Regression tests with fake gauges and fake sessions, a benchmark report for R3/R1/I3/S5 (including the ORT arena experiment), and the spec/ADR records.
- **Not in scope:**
  - Disabling the memory ceiling or changing the 90 % recovery threshold.
  - Lowering idle RSS by never creating the indexing session until the first indexing window (R1). The release mechanism makes that follow-up easy, but it changes the load-time parity path and is a separate plan.
  - Changing the model, variant, provider selection, chunking, or embedding recipe.
  - The visual retrieval pack; the visual lane uses the same relief hook when its executor exists, but no visual pack ships in 1.0.
  - A settings toggle for the ceiling, "ignore memory pressure", or a user-facing pause override.
  - A sidecar/child process for indexing (ADR-0008) or OS working-set trimming as the primary fix.
  - UI copy changes: `folders.pause.memoryPressure` already names the condition and remains accurate.

## Approach and rejected alternatives

### Chosen approach

1. **A releasable indexing session, not a releasable embedder.**
   - Add `fn release_indexing_session(&self) {}` to `TextEmbedder` in `seeky-core` with a default no-op, so every existing implementer and test fake compiles unchanged. `OrtTextEmbedder` overrides it.
   - `OrtTextEmbedder` stores the `SessionSpec` and a rebuild closure for the indexing session; `release_indexing_session` replaces the session with `None` and drops the old runner, freeing its weights and arena. The query session and its lock are untouched. `embed_passages` rebuilds lazily on the next window with the same model, variant, fallback wrapper, fallback state, and input recipe, and with the provider selected for the indexing workload under the current hint (a memory-pressure release keeps the current provider), and does not re-run the load-time parity check.
   - `release_indexing_session` is idempotent and must not wait indefinitely for an active batch: use `try_lock`/defer at a lane boundary; the lane already flushes the in-flight commit before parking.

2. **The lane performs the relief at the pause boundary (text indexing + OCR).**
   - Extend the internal `LaneExecutor` trait (`crates/seeky-engine/src/indexing/mod.rs:420-438`) with `fn on_memory_pressure(&self, _lane: Lane) {}`.
   - `FileLaneExecutor` receives a non-loading "loaded embedder" closure built in `engine.rs` from the same engine slot as `embedder_source`. `on_memory_pressure` calls `release_indexing_session` on the cached embedder if one is loaded; it must never call `ensure_engine` or load a model just to release it.
   - `on_memory_pressure` also immediately unloads any loaded OCR engine via a new `OcrLane::release_now()` / `OcrPass::release_now()` helper (`crates/seeky-engine/src/indexing/ocr_lane.rs`, `ocr.rs`, extending SPEC-0009-R26 to the pause boundary without waiting for `ocr.session_idle_seconds`).
   - In `lane_loop`, when the lane's primary pause is `MemoryPressure`, call `executor.on_memory_pressure(lane)` after `flush_commit` and before parking. The fast lane has no such pause; search holds no governor token (SPEC-0007-R18/R31).
   - The governor stays a pure constraint layer: it does not learn about ORT or sessions.

3. **A latched soft pressure band controls the next window.**
   - `Governor` records the last gauge reading and a `pressure_scale_latched` flag, and exposes an internal `indexing_batch_scale()`:
     - `used > ceiling`: pause (existing R31 behavior) and set `pressure_scale_latched = true` (scale becomes 50 %).
     - `used > soft * ceiling / 100`: 50 % cap scale (engages early enough to dampen arena growth before a single large batch crosses 100 %).
     - `used <= relax * ceiling / 100`: restores 100 % scale **only when `pressure_scale_latched` is false**.
     - After a `MemoryPressure` pause, dropping the indexing session can pull RSS well below `relax` *before* the session is reloaded; clearing the latch on that transient drop would reload at 100 % caps and re-cross the ceiling. Instead, the semantic lane calls `governor.note_indexing_window_completed(used_bytes)` after a window runs with the indexing session loaded; if `used_bytes <= relax * ceiling / 100`, the latch clears and the next window returns to 100 %.
     - The initial values are `soft = 80` and `relax = 70` (with `recovery = 90` unchanged); ADR-0064 records them, and a later change is a superseding ADR or an accepted amendment. This is control hysteresis, not a new user setting.
   - `inference_hint` applies the scale to the **final** cap after the provider recommendation clamp (otherwise full speed's larger hint would be clamped back to the 32-passage/8192-token recommendation and the scale would have no effect). Floors: one passage and 512 padded tokens.
   - `sync_embedder_hint` pushes the same scaled hint to `apply_governor_hint`, so the embedder's internal micro-batch caps match the lane's window. Full speed uses the same scale; it is never a bypass.

4. **Raise R3 and the default memory ceiling from 1.5 GB to 1.75 GB.**
   - Per maintainer direction, ADR-0064 supersedes ADR-0040's R3 value only: `R3 ≤ 1.75 GB` (`1_750_000_000` bytes, decimal GB matching ADR-0062).
   - Update `GovernorCeilings::R3_BUDGET_BYTES` (`crates/seeky-core/src/indexing.rs:705`), `R3_PEAK_RSS_BYTES` (`tools/seeky-bench/src/bakeoff.rs:36`), `docs/benchmarks/methodology.md` §5.3, and `docs/specs/SPEC-0007-indexing-pipeline.md`.
   - At 1.5 GB, two ORT sessions plus SQLite and ADR-0056's 128-passage/32k-token window leave too little margin and risk frequent release/reload thrash even with the relief fix; 1.75 GB gives practical headroom while the relief mechanism and arena tuning guarantee the ceiling is enforced rather than wedged.

5. **A full-speed change releases only the indexing session.**
   - `rebuild_sessions_for_governor_mode` currently sets the whole cached text embedder to `None` to apply a new thread hint. Change it to call `release_indexing_session` on the loaded embedder and let the lazy rebuild apply the new `GovernorHint`; the query session stays warm. This removes the accidental "full speed frees everything" behavior and keeps search latency stable across the toggle.
   - The OCR reload in that hook is unchanged (SPEC-0012-R55).

6. **The ORT arena policy is measured, not assumed.**
   - The first implementation keeps ORT's default CPU arena and relies on the release to free it. Wave 4 measures `with_cpu_mem_arena(false)` (and, where exposed by the `ort` binding, arena extend strategy `kSameAsRequested` or `shrink_memory_arena`) on the indexing session only; an arena change is adopted only if R3 improves and indexing throughput does not regress outside the confidence interval; a superseding ADR or an accepted amendment records the decision.

### Rejected alternatives

- **Raise or remove the ceiling *without* fixing the wedge.** Raising 1.5 GB to 1.75 GB alone only delays the same permanent pause by a few batches; the relief mechanism is required either way. Removing the ceiling entirely violates P4 and leaves low-RAM machines unprotected.
- **Unlatched 90 %/80 % soft band.** Starting to scale at 90 % leaves only 150–175 MB of headroom (less than one large batch spike), and an unlatched relax threshold resets caps to 100 % the moment dropping the indexing session pulls RSS below 80 %, causing a release → reset → reload → pause oscillation loop.
- **Drop the whole cached embedder on pressure** (what the full-speed hook does today). Frees both sessions, including the query session; search then reloads, and the reload recreates both sessions and the arena, so the pause returns immediately. This is the observed thrash, not a recovery.
- **Disable the CPU arena only.** Plausible as a complement, but not sufficient when the two resident sessions already sit near the ceiling, and it may cost throughput. Measured in Wave 4; not the primary mechanism.
- **Trim the OS working set (`SetProcessWorkingSetSize`/`EmptyWorkingSet`/`malloc_trim`).** Trims resident pages but does not release ORT's arena or committed allocations; the next batch faults the pages back. It is not a deterministic release and would need a platform-specific unsafe path.
- **Kill and restart the indexing process.** Violates the no-sidecar architecture and loses warm caches, watcher state, and the current commit; unacceptable UX.
- **A "keep indexing anyway" user override.** Changes a rule and a budget without evidence; the right behavior is to reduce memory first, not to ignore the ceiling.

## Waves

### Wave 1 — Records and acceptance

- [x] S1.1 Write `docs/adr/0064-memory-pressure-relief.md` from [`_template.md`](../../adr/_template.md), status Proposed: a releasable indexing-only ORT session, immediate release of both the text indexing session and any loaded OCR session on memory pressure, a latched 80 %/70 % soft band for batch caps, the query session resident, 90 % recovery unchanged, and R3 raised from 1.5 GB to 1.75 GB (`1_750_000_000` bytes, superseding ADR-0040's R3 value only). Update `docs/adr/README.md`, the supersession note in `docs/adr/0040-locked-budgets-v1.md`, and `docs/benchmarks/methodology.md` §5.3 (`R3 ≤ 1.75 GB`).
- [x] S1.2 Amend SPEC-0007: add R50 (memory-pressure relief: release indexing + OCR sessions, latched soft band) after R31, update §5.8's memory bullet and the R3 ≤ 1.75 GB reference, add the §6.1 test row, and update the changelog/version and the SPEC-0007 row in `docs/specs/README.md`. R50 is Open until S4.3.
- [x] S1.3 Amend SPEC-0005: add R31 (releasable, lazily rebuilt indexing session; query session resident) after R30, add the §6.1 test row, and update the changelog/version and the SPEC-0005 row in `docs/specs/README.md`. R31 is Open until S4.3.
- [x] S1.4 Records review by a separate session that did not write this plan (ADR-0029): review ADR-0064 and both amendments against the vision, ADR-0040/ADR-0025/ADR-0062, SPEC-0007-R18/R31, SPEC-0009-R26, and SPEC-0005-R11; set the ADR Accepted and the spec amendments Accepted, or return them with findings. Done: the reviewer returned B1–B3; all are fixed, and the same-model-family limitation is recorded.
- [x] S1.5 Propagate `R3 ≤ 1.75 GB` to the living gate tables that still quote the old value: SPEC-0006, SPEC-0008, SPEC-0010, and SPEC-0012 (§6.2 and any R25/gate row); only R25's R3 value and the gate rows change, no behavior or test-name change. SPEC-0005 is part of S1.3.

**Acceptance:** ADR-0064 is Accepted; SPEC-0007 and SPEC-0005 carry the new requirements as Open with named tests; the plan and spec checks pass; no code changed.
**Tests:** `python tools/spec-tests/spec_tests.py --check` (Open rows exempt), `python tools/plan-status/plan_status.py --check`.

### Wave 2 — A releasable indexing session in `seeky-infer`

- [x] S2.1 Add `TextEmbedder::release_indexing_session()` as a default no-op in `crates/seeky-core/src/infer.rs`, documented as indexing-only and safe to call when no session is loaded; add a unit `default_indexing_session_release_is_a_noop` and make every fake compile.
- [x] S2.2 Store the indexing `SessionSpec` and a rebuild closure in `OrtTextEmbedder`; change the indexing field to a releasable slot; implement `release_indexing_session` to drop the runner and `embed_passages` to rebuild lazily with the same model, variant, fallback wrapper, fallback state, and input recipe, with the provider selected for the indexing workload under the current hint, without re-running parity. Tests: `indexing_session_release_rebuilds_lazily`, `indexing_session_rebuild_keeps_provider_and_spec`, `query_session_survives_indexing_release`.
- [x] S2.3 Make `apply_governor_hint` rebuild the indexing session when the thread limits change, using the stored factory, instead of only updating `SessionLimits` bookkeeping. This is required for the full-speed path and removes the misleading "rebuild lazily" comment. Test: `governor_hint_change_rebuilds_the_indexing_session_with_new_threads`.
- [x] S2.4 Test release during an active batch with a fake session parked on a barrier (no sleeps): `release_during_an_active_batch_defers_until_the_run_returns`; the release must not deadlock and must not drop a session mid-run.

**Acceptance:** `cargo test -p seeky-core --lib` and `cargo test -p seeky-infer --lib` pass; the query path has no new locking or reload; clippy with `-D warnings`.
**Tests:** the named unit tests above; existing parity, fallback, and split-session tests unchanged.

### Wave 3 — Governor and lane relief in `seeky-engine`

- [x] S3.1 Update `GovernorCeilings::R3_BUDGET_BYTES` to `1_750_000_000` (`crates/seeky-core/src/indexing.rs`) and `R3_PEAK_RSS_BYTES` (`tools/seeky-bench/src/bakeoff.rs`) to `1_750_000_000`. Track the last gauge reading and `pressure_scale_latched` in the governor, add the internal `indexing_batch_scale()` with the latched 80 %/70 % bands, and add `note_indexing_window_completed(used_bytes)` to clear the latch only after a loaded window finishes below 70 %. Tests with a fake gauge: `memory_soft_band_scales_indexing_batches`, `memory_scale_restores_below_the_relax_threshold`, `memory_pressure_latches_scale_until_loaded_window_completes_below_relax`, `unknown_memory_never_scales`.
- [x] S3.2 Add `LaneExecutor::on_memory_pressure`, pass the non-loading loaded-embedder closure into `FileLaneExecutor`, add `OcrLane::release_now()` / `OcrPass::release_now()`, and call the hook from `lane_loop` while `MemoryPressure` is active (even when another reason is primary) so both the text indexing session and any loaded OCR session are released immediately. Tests: `memory_pressure_releases_the_indexing_session_and_resumes` (the fake gauge falls only when the fake session is dropped), `memory_pressure_releases_ocr_session_immediately`, `memory_pressure_release_is_idempotent`, `memory_pressure_never_loads_a_missing_embedder`, `memory_pressure_keeps_the_fast_lane_running`, `memory_pressure_is_active_when_user_pause_is_primary`.
- [x] S3.3 Apply `indexing_batch_scale()` to the final caps in `inference_hint`, push the scaled hint through `sync_embedder_hint`, and call `governor.note_indexing_window_completed(used_bytes)` after an indexing window finishes with the session loaded. Tests: `pressure_scale_reduces_the_next_window`, `scale_restores_below_the_relax_threshold`, `full_speed_does_not_bypass_memory_pressure`, `pressure_scale_never_increases_a_small_cap`.
- [-] S3.4 Change `rebuild_sessions_for_governor_mode` to release only the indexing session for a full-speed change — dropped: a full-speed change can re-select the indexing provider under ADR-0025/SPEC-0012-R52, and releasing only the indexing session would bypass that selection. Keep the existing whole-embedder rebuild when the mode change can move the provider; the memory-pressure path still releases indexing only. The existing full-speed provider tests (`full_speed_may_select_discrete_gpu_for_indexing`, `full_speed_allows_fastest_validated_provider`) stay green. See D6.

**Acceptance:** the hardware-free engine tests prove the wedge is gone: pressure → release (text indexing + OCR) → the fake gauge falls → resume at 50 % scale (latched) → restore 100 % only after a loaded window completes below 70 %; pressure with no loaded embedder is a no-op; search and the fast lane never wait. `cargo test -p seeky-engine --lib` and the relevant integration tests pass; clippy with `-D warnings`.
**Tests:** the named tests; `memory_ceiling_pauses_semantic_lane_not_search`, `semantic_lane_resumes_below_recovery_threshold`, and the existing full-speed provider tests stay green; S3.4 is dropped because the provider change requires the whole-embedder rebuild.

### Wave 4 — Benchmark, records, and release

- [-] S4.1 Capture before/after `seeky-bench` runs on `sdc-m` T1 CPU-only (or the approved T1-emulated profile) — dropped: the maintainer stopped the perf suite and will run the semantic R3 gate later; the lexical exploratory arm is recorded in Current state and is not an R3 claim. Queued in `maintainer-queue.md`.
- [-] S4.2 Measure the indexing session with `with_cpu_mem_arena(false)` (and, if exposed by the `ort` binding, arena extend strategy `kSameAsRequested` or `shrink_memory_arena`) against the default-arena arm on the same corpus — dropped: requires the same semantic benchmark environment; queued with S4.1.
- [x] S4.3 Mark SPEC-0007-R50 and SPEC-0005-R31 Implemented with the exact test names; update both spec rows in `docs/specs/README.md`; run `python tools/spec-tests/spec_tests.py --check`.
- [x] S4.4 Add the `CHANGELOG.md` entry under `Unreleased`, run the full `AGENTS.md` §5 suite, update this plan's **Current state** and **Log**, set `Status: done`, and open the PR with the plan and the report. A field confirmation on the large root is recommended; queue only a check that needs a person and blocks release, not the code.

**Acceptance:** R3 holds or the miss is reported with the measured number; R1/I3/S5 are recorded; the full suite is green; the spec checks pass; the plan, CHANGELOG, and report agree; no uncommitted work.
**Tests:** the benchmark gates above plus the full §5 suite; `python -m unittest discover -s tools/plan-status/tests` and `-s tools/spec-tests/tests`.

## Affected files and modules

- **Records:** `docs/adr/0064-memory-pressure-relief.md` (new), `docs/adr/0040-locked-budgets-v1.md` (R3 supersession note), `docs/adr/README.md`, `docs/benchmarks/methodology.md` (§5.3 R3 = 1.75 GB), `docs/specs/SPEC-0006-storage-index-backends-and-generations.md`, `docs/specs/SPEC-0007-indexing-pipeline.md`, `docs/specs/SPEC-0008-document-extraction.md`, `docs/specs/SPEC-0010-ranking-pipeline.md`, `docs/specs/SPEC-0012-execution-providers-and-npu.md`, `docs/specs/SPEC-0005-model-manifest-and-ort-adapter.md`, `docs/specs/README.md`.
- **Core contract:** `crates/seeky-core/src/infer.rs` (`TextEmbedder::release_indexing_session`, default no-op), `crates/seeky-core/src/indexing.rs` (`GovernorCeilings::R3_BUDGET_BYTES = 1_750_000_000`). Source-compatible: existing implementers compile unchanged; no serialized payload changes.
- **Inference:** `crates/seeky-infer/src/embedder.rs` (releasable indexing slot, rebuild closure, lazy rebuild, scaled caps), `src/runtime.rs` (pass the spec/rebuild closure), `src/session.rs` (arena experiment; no default change until S4.2).
- **Engine:** `crates/seeky-engine/src/indexing/governor.rs` (last gauge, latched 80 %/70 % scale bands, `note_indexing_window_completed`), `indexing/lanes.rs` (scaled hint, pressure hook releasing text indexing + OCR, non-loading loaded-embedder accessor), `indexing/ocr_lane.rs` and `indexing/ocr.rs` (`release_now`), `indexing/scheduler.rs` (call the hook when paused), `indexing/mod.rs` (`LaneExecutor::on_memory_pressure`), `engine.rs` (wire the loaded-embedder closure; indexing-only mode-hook release).
- **Tests:** module tests in the files above; `crates/seeky-engine/tests/indexing_pipeline.rs` and the existing full-speed/session tests; any `seeky-infer` test fakes that construct `OrtTextEmbedder`.
- **Benchmark:** `tools/seeky-bench/src/bakeoff.rs` (`R3_PEAK_RSS_BYTES = 1_750_000_000`); `docs/benchmarks/results/<YYYY-MM-DD>-memory-pressure-relief/` (report and raw results).
- **Release:** `CHANGELOG.md`.

**Public contracts:** the new `TextEmbedder` method is defaulted and additive; `LaneExecutor` is internal to `seeky-engine`. No Tauri command, event payload, `GovernorStatus`/`LaneStatus` field, SQLite schema, setting key, persisted format, model manifest, or pack layout changes. The user-visible behavior changes only in that the semantic/visual lanes now recover from memory pressure without a restart or a full-speed toggle.

## Risks and rollback

- **Throughput regression from the release/reload and the reduced caps.** A release costs one model load on resume; the 50 % cap is active only near the ceiling. S4.1 measures I1/I3; if a regression is outside the CI, adjust the band percentages in a superseding ADR or an accepted amendment, or reduce the scale, never hide it.
- **Oscillation** (release → resume → re-cross). The soft band and the reduced caps are the mitigation; the fake-gauge test `memory_pressure_releases_the_indexing_session_and_resumes` must fail if the resume path re-uses the old caps. If oscillation persists on the field, lower the relax threshold or keep the scale until the next full window below `relax`, and record it in the ADR.
- **Search regression.** The query session must never be dropped by this path; `query_session_survives_indexing_release` and the S5 gate cover it. If the lazy rebuild accidentally touches the query lock, the test fails before merge.
- **Provider or fallback drift on rebuild.** The rebuild closure must reproduce the original `ResilientRunner` wrapper and shared fallback state; `indexing_session_rebuild_keeps_provider_and_spec` covers it. A provider change still goes through the existing mode/provider hooks.
- **Release while a batch runs.** The lane releases only at a pause boundary after `flush_commit`; `release_during_an_active_batch_defers_until_the_run_returns` covers the lock behavior. A release must never drop an uncommitted batch.
- **Non-ORT memory dominates.** If the process remains above the ceiling after the indexing session is dropped, the remaining holder is outside this plan (SQLite mmap, heap, a pack). The report's R3 breakdown and the `index.summary` RSS figure identify it; do not raise the ceiling as a workaround. Open a follow-up with the measurement.
- **Rollback:** each wave is a separate commit. Revert S3.3 to restore 100 % caps; revert S3.2/S3.4 to stop releasing; revert S2.x to the eager session. No schema, setting, or persisted-format migration is involved, so rollback needs no data step. The arena change (S4.2) is a one-line session option and is reverted the same way.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Exact soft/relax percentages for the latched cap bands | 80/70; 85/75; a measured curve | Start at 80/70 (latched across a pressure pause until a loaded window finishes below 70 %); adjust only from the S4.1 measurement | S3.1 |
| 2 | Is the indexing session created eagerly at load or lazily at the first window? | Keep eager (this plan); make it lazy as a follow-up for R1 | Keep eager in this plan so the load-time parity path and R17/R55 are untouched; the release still frees the session. Revisit lazy creation in a separate R1 plan | S2.2 |
| 3 | Disable or tune the ORT CPU arena for the indexing session? | Keep the default arena; disable (`with_cpu_mem_arena(false)`); extend/shrink strategy if exposed by `ort` | Keep the default in the code; S4.2 decides with R3 and throughput evidence | S4.2 |
| 4 | Does the visual lane need a separate release implementation? | Reuse the generic hook; add a visual-specific one | Reuse the generic `LaneExecutor` hook; the visual executor is a stub today and the optional pack is not in 1.0 | S3.2 |
| 5 | Should the scale be visible in status or logs? | No new field; a trace field only | No public payload change; the existing `LanePaused`/`index.summary` events and the benchmark report are enough | S3.1 |

## Decisions

### D1 — New requirement IDs rather than rewriting the implemented memory and session requirements (2026-12-05)

- By: deepseek-v4.1-flash-fast
- Options: (A) edit SPEC-0007-R31 and SPEC-0005-R11 in place; (B) add SPEC-0007-R50 and SPEC-0005-R31 as refinements and leave the implemented text stable.
- Chosen: (B), because R31 and R11 are Implemented with named tests and the repository's recent amendments added new IDs for new behavior (SPEC-0007 R46-R49); §5.8 and the changelog explain the refinement. AGENTS.md §4.4 allows an amendment either way; keeping the old requirements stable makes the history auditable.
- Revert: fold R50 into R31 and R31 into R11 in the same amendment commit and renumber the §6.1 rows.

### D2 — Raise R3 to 1.75 GB and use a latched 80 %/70 % soft band (2026-12-05, revised)

- By: maintainer direction (recorded in plan revision)
- Options: keep 1.5 GB with 90/80 unlatched band; raise to 1.75 GB alone without relief; raise R3 to 1.75 GB paired with indexing+OCR release and a latched 80/70 soft band.
- Chosen: raise R3 and `GovernorCeilings::R3_BUDGET_BYTES` from 1.5 GB to **1.75 GB** (`1_750_000_000` bytes, superseding ADR-0040's R3 value only, while keeping 90 % recovery), paired with the release mechanism and a **latched 80 %/70 % soft band**. At 1.5 GB, two ORT sessions + SQLite + ADR-0056's 128-passage/32k-token window leave too little margin and risk frequent release/reload thrash; starting the soft band at 80 % acts before a single batch spike crosses 100 %, and latching across a pressure pause until a loaded window finishes below 70 % prevents dropping the session from resetting caps to 100 % before reload.
- Revert: restore `R3_BUDGET_BYTES` to `1_500_000_000` and return `indexing_batch_scale()` to 100 %.

### D3 — Full speed never bypasses memory pressure; the mode hook releases indexing only (2026-12-05)

- By: deepseek-v4.1-flash-fast
- Options: let full speed ignore the ceiling; keep dropping the whole embedder on a mode change; release only the indexing session.
- Chosen: release only the indexing session. ADR-0025 makes full speed a throughput mode, not a memory-policy override; SPEC-0007-R31 applies in every mode and R18 keeps search off the indexing lock. Keeping the query session also avoids the current search reload on every full-speed toggle.
- Revert: restore the whole-embedder drop in `rebuild_sessions_for_governor_mode` and remove the full-speed pressure test.

### D4 — Release any loaded OCR session immediately on `MemoryPressure` (2026-12-05)

- By: maintainer direction (recorded in plan revision)
- Options: leave OCR release to `on_idle` (`ocr.session_idle_seconds`); unload OCR immediately in `on_memory_pressure`.
- Chosen: unload OCR immediately in `on_memory_pressure` via `OcrLane::release_now()` / `OcrPass::release_now()`, extending SPEC-0009-R26 to the pause boundary so recently used OCR ORT sessions do not hold hundreds of MB while the semantic lane is paused for memory pressure.
- Revert: remove the `ocr.release_now()` call from `FileLaneExecutor::on_memory_pressure`.

### D5 — Propagate the R3 value to every living spec gate table (2026-12-05)

- By: deepseek-v4.1-flash-fast
- Options: leave the other specs at 1.5 GB and rely on the methodology; update every living gate table.
- Chosen: update every living spec gate table (S1.5). ADR-0064 supersedes R3 globally, and AGENTS.md §3 makes a stale 1.5 GB row a conflict; historical benchmark reports and accepted ADRs stay as measured/decided. Only R25's R3 value and the gate rows changed; no behavior or test-name change. Each row links ADR-0064.
- Revert: restore the old value in the four specs if ADR-0064 is rejected.

### D6 — Keep the whole-embedder rebuild for a full-speed provider change (2026-12-05)

- By: deepseek-v4.1-flash-fast, after the S1.4 review (B2)
- Options: make `rebuild_sessions_for_governor_mode` release only the indexing session and re-select the provider inside the embedder; keep the whole-embedder rebuild when the provider can change, and release indexing only for memory pressure.
- Chosen: keep the whole-embedder rebuild. `GovernorHint.allow_discrete_gpu` changes on full speed, and the engine's provider selection (`session_decision_for` → `load_text_embedder`) only runs when the embedder is rebuilt. A provider-aware indexing-session swap would change the `TextEmbedder` contract and the engine/provider seam; it is out of this plan's scope. The memory-pressure path still releases the indexing session and keeps the query session, and ADR-0064/SPEC-0005-R31 qualify the provider rule. The existing full-speed provider tests remain the guard.
- Revert: drop this decision if a later plan adds a provider-aware indexing-session swap.

### D7 — Defer the semantic R3 benchmark to the maintainer (2026-12-05)

- By: deepseek-v4.1-flash-fast, at the maintainer's direction
- Options: block the PR until the semantic benchmark runs; merge the green code with the benchmark queued; claim R3 from the exploratory lexical arm.
- Chosen: merge the green code with the semantic R3 benchmark queued in `maintainer-queue.md`. The hardware-free tests prove the relief behavior, and the lexical exploratory arm is recorded without a budget claim. Claiming R3 from a lexical run or a quiet-window-ineligible run would be false; the maintainer will run the semantic T1 arm and update the report/plan.
- Revert: none (a benchmark run adds evidence; no code or budget changes).

## Log

- 2026-12-05 — deepseek-v4.1-flash-fast — plan written at `86e3abd`; no code changed. Next: S1.1 ADR-0064.
- 2026-12-05 — maintainer + review revision — updated draft plan: raised R3 / default ceiling to 1.75 GB (`1_750_000_000` bytes, superseding ADR-0040's R3 only), switched soft band to latched 80 %/70 % (clearing only after a loaded window completes below 70 %), added immediate OCR release in `on_memory_pressure`, and expanded S4.2 to check ORT arena extend/shrink options alongside `with_cpu_mem_arena(false)`. Next: S1.1 ADR-0064.
- 2026-12-05 — deepseek-v4.1-flash-fast — approved by the maintainer; took ownership and opened `plan/2026-12-05-memory-pressure-relief`. Starting S1.1.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.1 done: ADR-0064 written (Proposed), indexed, ADR-0040's status notes the R3 supersession, and methodology §5.3 now reads R3 ≤ 1.75 GB. Next: S1.2 SPEC-0007 R50.
- 2026-12-05 — deepseek-v4.1-flash-fast — plan edit (D5): added S1.5 to propagate R3 ≤ 1.75 GB to SPEC-0006/0008/0010/0012, because ADR-0064 supersedes the value globally. Next: S1.2.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.2 done: SPEC-0007 v0.14 adds R50 (release indexing + OCR, latched 80/70 scale, full-speed no bypass), §5.8/§6.1/R3 rows updated; R50 is Open. Next: S1.3 SPEC-0005 R31.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.3 done: SPEC-0005 v1.3 adds R31 (releasable indexing session, lazy rebuild, query resident), the trait sketch, §6.1 row, R3 and risk R-a; R31 is Open. Next: S1.4 records review.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.5 done (before S1.4 so the review sees every R3 row): SPEC-0006/0008/0010/0012 now quote R3 ≤ 1.75 GB and link ADR-0064; SPEC-0012 v0.13 records the R25 value change. Next: S1.4 review.
- 2026-12-05 — deepseek-v4.1-flash-fast — S1.4 done: separate-session review returned B1–B3; fixed R50's pause/latch split, qualified the provider rule and dropped S3.4 (D6), and repaired the SPEC-0012 changelog/version and ADR links. ADR-0064, SPEC-0007 v0.14, and SPEC-0005 v1.3 are Accepted with R50/R31 Open; same-model-family limitation recorded. Next: S2.1 trait stub.
- 2026-12-05 — deepseek-v4.1-flash-fast — S2.1 done: `TextEmbedder::release_indexing_session()` default no-op + `default_indexing_session_release_is_a_noop`; all existing fakes compile. Next: S2.2 releasable indexing slot.
- 2026-12-05 — deepseek-v4.1-flash-fast — S2.2-S2.4 done: `OrtTextEmbedder` holds an optional indexing session + rebuild closure; release is non-blocking and drops only that session; `embed_passages` rebuilds lazily with the current limits/fallback state; the runtime rebuilds from the same spec and re-installs the closure after split-parity fallback. 192 `seeky-infer` tests and clippy pass. Next: S3.1 governor scale.
- 2026-12-05 — deepseek-v4.1-flash-fast — S3.1/S3.3 done: R3/default ceiling are 1.75 GB; the governor has the latched 80/70 scale and loaded-window release, and the lane applies the 50 % cap scale after the provider clamp, including full speed. Governor and lane tests plus clippy pass. Next: S3.2 pressure hook (text + OCR release).
- 2026-12-05 — deepseek-v4.1-flash-fast — S3.2 done: `LaneExecutor::on_memory_pressure`; the executor releases the loaded embedder's indexing session without loading and calls `OcrLane::release_now()`; `lane_loop` calls it on `MemoryPressure` after flushing. The scheduler liveness test proves the gauge falls and the semantic lane resumes; 212 engine lib + 38 OCR-scheduling tests and clippy pass. Next: S4.1 benchmark.
- 2026-12-05 — deepseek-v4.1-flash-fast — S4.3 done: SPEC-0007-R50 and SPEC-0005-R31 read Implemented with the S2/S3 tests; spec-tests `--check` passes (1347 names, 1266 present, 81 excused). Workspace tests pass. The `sdc-s` corpus was regenerated for S4.1; the lexical arm is running, while the semantic arm is blocked by the missing ORT runtime and `sdc-m`.
- 2026-12-05 — deepseek-v4.1-flash-fast — handoff: the maintainer asked to stop the perf suite and run it later. The code, tests, specs, and ADR are complete and pushed; S4.1/S4.2 (semantic benchmark and arena experiment) and S4.4 remain. The exploratory lexical `sdc-s` numbers are in the Current state notes; the semantic index is built but `perf` was not run. Owner set to unassigned.
- 2026-12-05 — deepseek-v4.1-flash-fast — resumed for the final patch: `lane_has_pause` makes the relief run whenever `MemoryPressure` is active even if `UserPaused` is primary; `apply_pressure_scale` no longer raises a cap below the 512-token floor. Tests `memory_pressure_is_active_when_user_pause_is_primary` and `pressure_scale_never_increases_a_small_cap` pass. Next: S4.4 record and PR.
- 2026-12-05 — deepseek-v4.1-flash-fast — done: rebased onto `origin/main`; full hardware-free suite green (`cargo fmt --check`, clippy with and without `hw-tests`, `cargo test --workspace`, `cargo deny check`, spec/plan checks and their unit tests, frontend build/format/theme/i18n/unit 484). S4.1/S4.2 dropped to the maintainer queue (semantic R3 gate unmeasured; no claim); S4.4 done with the changelog entry. PR opened against `main`.
