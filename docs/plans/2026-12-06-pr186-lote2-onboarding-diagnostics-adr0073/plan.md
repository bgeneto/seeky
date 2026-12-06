# PR #186 Post-Merge Fixes — Batch 2 (Onboarding Navigation, ADR-0073 Compliance & Advanced Diagnostics)

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-06
- **Updated:** 2026-12-06
- **Branch:** `plan/2026-12-06-pr186-lote2-onboarding-diagnostics-adr0073`
- **Records:** none (restores full compliance with Accepted `ADR-0073`, `SPEC-0012`, `SPEC-0013`, `SPEC-0014`)

## Current state

- **Next:** none (all 4/4 steps complete; ready for PR review and merge into `main`, plus manual both-theme/both-locale check queued in `S6.4`).
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - This plan implements **Batch 2 (Lote 2)** of [`docs/audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md`](../../audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md): findings `C3`, `C4`, `C5`, `A13`, `A14`, `M13`, `M14`.
  - Branched on top of Batch 1 (`d5842ab`) so both batches compose cleanly without merge conflicts.
  - Because UI changes touch `en.json`/`pt.json` and onboarding/settings views, run `npm run format:check`, `npm run i18n:check`, `npm run theme:check`, `npm run test:unit`, and `npm run build` alongside the full Rust §5 suite.

## Context and goal

The post-merge audit of PR #186 (`b04b8c9`) in [`docs/audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md`](../../audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md) uncovered three critical onboarding/ADR-0073 failures and four high/medium diagnostics/backend bugs:

1. **`C3` — Completing `calibrate` breaks onboarding navigation:** `App.tsx:213-222` recomputes `calibrate = calibrateOffered({ ..., measured })` live on every render. When `benchmark_providers()` finishes, `measured` flips `true` and `calibrate` flips `false` while `step === "calibrate"`. `Onboarding.tsx:67-68` shrinks `steps` to 4 items, making `steps.indexOf("calibrate") === -1` -> `index = 0`, so clicking **Next** jumps backwards to `"search"` instead of advancing to `"folder"`.
2. **`C4` — `Skip (use CPU)` violates ADR-0073 Decision 6:** `skipCalibration()` (`Onboarding.tsx:129-131`) only advances React state. It does not cancel `benchmark_providers()` or discard measurements written by the calibration run, so WebGPU still activates under `Auto`.
3. **`C5` — `download` step violates ADR-0073 Decision 3:** `Onboarding.tsx:258-291` renders only the summed byte count and a generic string without itemizing the WebGPU GPU-acceleration pack and its own byte count before download begins.
4. **`A13` — `mergeProviderDiagnostics` drops `measured_for_current_fingerprint`:** `apps/desktop/src/settings/diagnostics.ts:718-750` omits `measured_for_current_fingerprint` on every channel push event or refresh.
5. **`A14` — `set_provider_policy` leaves `self.inner.backend` stale; `select_backend` omits reranker/OCR reload:** `crates/seeky-engine/src/engine.rs:3303-3341, 4175-4207`.
6. **`M13` — Advanced Diagnostics races & refresh gaps:** `SettingsView.tsx:326-327` fires `setPolicy` and `probeBackend` concurrently (leaving routing stale at `READY`); `runProviderBenchmark` does not call `readDiagnostics()`; indexing mode changes (`pause`/`resume`/`toggleFullSpeed`) do not refresh routing; overlapping `readDiagnostics()` replies lack sequence ordering.
7. **`M14` — ADR-0073 Decisions 4 & 8:** Calibration summary in `Onboarding.tsx:134-171` leaks `modelId`, `%` speedup scores, and `GPU #0` index (violating Vision §5.2 / ADR-0073 Decision 8); WebGPU failure in `apply_first_run` logs a refusal without recording capability state (ADR-0073 Decision 4).

**Goal:** Fix all seven Batch 2 defects with regression tests across Rust and TypeScript so onboarding navigation, literal `Skip (use CPU)`, itemized WebGPU download consent, capability-level calibration summary, and live Advanced Diagnostics all pass cleanly and satisfy ADR-0073.

## Scope and non-scope

- **In scope:** `C3`, `C4`, `C5`, `A13`, `A14`, `M13`, `M14` across `seeky-engine`, `apps/desktop/src-tauri`, and `apps/desktop/src`.
- **Not in scope:** Batch 3 (Search handoff privacy/key `A3`/`A4`, snippet reuse `A5`, live-search trailing space `A6`, reranker budget sort/EWMA `M3`, `Promote`+`CollectGarbage` race `A12`, `snapshot_cache` TOCTOU `M10`, `quarantine/` cleanup `M12`) — separate follow-up plan.

## Approach and rejected alternatives

1. **Calibration cancellation / discard (`C4`):**
   - **Design:** Add `calibration_epoch: AtomicU64` and `calibration_snapshot: Mutex<Option<MeasurementTable>>` on `Engine`'s `Inner`. `benchmark_providers()` captures the epoch and snapshots the current `MeasurementTable` before measuring; before persisting measurements, if `calibration_epoch` changed, it skips persisting and leaves the table untouched. `Engine::discard_calibration(&self)` increments `calibration_epoch`, restores the pre-calibration snapshot (or removes current-fingerprint records if none was snapshotted) and persists `measurements.json`, and clears resident sessions so `Auto` stays on CPU. Expose as Tauri command `discard_calibration` and wire into `DesktopApi.discardCalibration()` -> `SettingsController.discardCalibration()` -> `Onboarding` `Skip (use CPU)`.
   - **Rejected alternative — only hiding the report in React state:** Violates ADR-0073 Decision 6 ("Skip discards the records the calibration run wrote so the label is literal").

2. **Pinning onboarding `calibrate` step (`C3`) & itemizing WebGPU (`C5`) & capability-level summary (`M14`):**
   - **Design:** In `Onboarding.tsx`, pin `calibrate` via `useState` initialized from the prop (or keep `"calibrate"` in `steps` whenever `step === "calibrate"`) so `steps` never shrinks mid-step when `measured` flips `true`. Extend `DownloadView` (`onboarding.ts`) with optional `webgpuBytes: number | null` derived from `FirstRunPlanView.assets` (`assetClass === "execution-provider"`), rendering an explicit GPU acceleration item row with its own byte count in `en.json` and `pt.json` before starting download. In `Onboarding.tsx`, render capability-level calibration rows (`role` + `CPU` / `GPU` without `modelId`, `%`, or `GPU #0`), and hide `Skip (use CPU)` when `phase === "done"`.
   - **Rejected alternative — changing `FirstRunPlanView` wire schema:** Unnecessary; `FirstRunPlanView` already carries `assets` with `asset_class` and `bytes`.

3. **Backend sync (`A14`) & diagnostics sequencing (`A13`, `M13`):**
   - **Design:** Update `self.inner.backend` inside `Engine::set_provider_policy`, align `Engine::select_backend` to release idle reranker and reload OCR, and record WebGPU failure in capability state in `apply_webgpu_companion`. In `diagnostics.ts`, preserve `measured_for_current_fingerprint` in `mergeProviderDiagnostics`. In `settings/controller.ts`, guard `readDiagnostics()` with a monotonic `diagnosticsSeq` and invoke `readDiagnostics()` after `runProviderBenchmark`. In `SettingsView.tsx` / `App.tsx`, run `await controller.setPolicy(...)` then `await onChoosePolicy(...)` then `await controller.refreshRouting()`, and refresh routing after `pause`/`resume`/`toggleFullSpeed`.

## Waves

### Wave 1 — Engine backend sync, capability state & calibration discard (`A14`, `C4` backend, `M14` capability)

- [x] S1.1 Synchronize `self.inner.backend` in `Engine::set_provider_policy`, release/reload reranker and OCR in `Engine::select_backend`, and record WebGPU companion failure in capability state during `apply_first_run` (`crates/seeky-engine/src/engine.rs`).
- [x] S1.2 Add `Engine::discard_calibration(&self)` with epoch-guarded `benchmark_providers()` snapshot/restore (`crates/seeky-engine/src/engine.rs`) and expose Tauri command `discard_calibration` (`apps/desktop/src-tauri/src/lib.rs`).

**Acceptance:** Subsequent `engine.status()` and `component_routing()` immediately reflect the new backend after `set_provider_policy`; `select_backend` releases/reloads reranker and OCR consistently; WebGPU failure in `apply_first_run` is visible in capability state; calling `discard_calibration` discards measurements written by calibration and prevents an in-flight calibration from persisting results.
**Tests:**
- `set_provider_policy_updates_stored_backend_for_subsequent_status` (`crates/seeky-engine/src/engine.rs`)
- `select_backend_releases_resident_reranker` (`crates/seeky-engine/src/engine.rs`)
- `discard_calibration_removes_current_fingerprint_measurements` (`crates/seeky-engine/src/engine.rs`)

### Wave 2 — Frontend Diagnostics & Onboarding `calibrate` / `download` (`C3`, `C4` UI, `C5`, `A13`, `M13`, `M14` UI)

- [x] S2.1 Preserve `measured_for_current_fingerprint` in `mergeProviderDiagnostics` (`apps/desktop/src/settings/diagnostics.ts`), add monotonic sequence ordering and post-benchmark/discard refresh in `settings/controller.ts`, and sequence policy switching (`setPolicy` -> `probeBackend` -> `refreshRouting`) in `SettingsView.tsx`.
- [x] S2.2 Wire `discardCalibration` in `apps/desktop/src/api/` (`types.ts`, `tauri.ts`, `desktop.ts`), pin `calibrate` in `Onboarding.tsx` so **Next** always advances to `"folder"`, wire **Skip (use CPU)** to `discardCalibration()` and hide it once `done`, itemize the WebGPU pack and its byte count in `downloadView()` / `Onboarding.tsx` (`en.json`, `pt.json`), render capability-level calibration summary without `modelId`/`%`/`GPU #0`, and refresh routing on indexing mode changes in `App.tsx`.

**Acceptance:** Completing calibration in `Onboarding` advances to `"folder"` on **Next**; **Skip (use CPU)** invokes `discardCalibration()` and advances to `"folder"`; `download` itemizes the WebGPU pack and its bytes before starting when planned; calibration summary contains no model IDs, percentages, or GPU index; `mergeProviderDiagnostics` retains `measured_for_current_fingerprint`; policy switch and indexing mode changes leave **Model & device routing** up to date; `npm run format:check`, `npm run i18n:check`, `npm run theme:check`, `npm run test:unit`, and `npm run build` all pass.
**Tests:**
- `mergeProviderDiagnostics_preserves_measured_for_current_fingerprint` (`apps/desktop/tests/unit/settings-routing-diagnostics.test.ts`)
- `settings_controller_ignores_stale_out_of_order_diagnostics_and_refreshes_after_benchmark` (`apps/desktop/tests/unit/settings-routing-diagnostics.test.ts`)
- `onboarding_next_advances_to_folder_after_calibration_flips_measured_true` (`apps/desktop/tests/unit/onboarding.test.ts`)
- `onboarding_download_itemizes_webgpu_pack_and_bytes_before_start` (`apps/desktop/tests/unit/onboarding.test.ts`)
- `onboarding_skip_calibration_discards_measurements_and_summary_is_capability_level` (`apps/desktop/tests/unit/onboarding.test.ts`)

## Affected files and modules

- **Engine & Tauri:**
  - `crates/seeky-engine/src/engine.rs`
  - `apps/desktop/src-tauri/src/lib.rs`
- **Desktop frontend:**
  - `apps/desktop/src/api/{types.ts, tauri.ts, desktop.ts}`
  - `apps/desktop/src/settings/{diagnostics.ts, controller.ts, SettingsView.tsx}`
  - `apps/desktop/src/onboarding/{onboarding.ts, Onboarding.tsx}`
  - `apps/desktop/src/{App.tsx, App.css}`
  - `apps/desktop/src/i18n/locales/{en.json, pt.json}`
  - `apps/desktop/tests/unit/{onboarding.test.ts, settings-routing-diagnostics.test.ts}`
- **Public contracts (`AGENTS.md` §4.2):**
  - Additive Tauri command `discard_calibration` and additive optional method `DesktopApi.discardCalibration`; all existing commands and wire shapes remain backward-compatible.

## Risks and rollback

| Risk | How it surfaces | Mitigation & rollback |
|---|---|---|
| `discard_calibration` called when user skips while `benchmark_providers` is mid-run | In-flight benchmark finishes a few seconds later | Epoch check prevents late write to `measurements.json`; rollback: revert `S1.2`. |
| `SettingsView` awaiting `onChoosePolicy` delays UI feedback on slow WebGPU load | Policy button waits for `probeBackend` | `setPolicy` still updates optimistic selected pill immediately while `probeBackend` runs; rollback: revert `S2.1`. |
| Itemized WebGPU row in `download` breaks theme/i18n check | `npm run theme:check` or `i18n:check` fails | Use existing CSS tokens and matching `en.json`/`pt.json` keys; rollback: revert `S2.2`. |

## Open questions

None.

## Decisions

None yet.

## Log

- 2026-12-06 — antigravity — plan written and approved by maintainer direction ("siga para Lote 2"), started on `plan/2026-12-06-pr186-lote2-onboarding-diagnostics-adr0073` stacked on Batch 1 (`d5842ab`).
- 2026-12-06 — antigravity — `S1.1` & `S1.2` done: `set_provider_policy` updates `Inner.backend`, `select_backend` releases/reloads reranker and OCR, `apply_webgpu_companion` records refusal state, and `discard_calibration` is wired in `Engine` and Tauri IPC.
- 2026-12-06 — antigravity — `S2.1` done: preserved `measured_for_current_fingerprint` in `mergeProviderDiagnostics`, guarded `readDiagnostics` with `diagnosticsSeq`, refreshed diagnostics after benchmark/discard, and sequenced policy switching in `SettingsView`.
- 2026-12-06 — antigravity — `S2.2` done and plan closed (`4/4`): fixed onboarding `calibrate` navigation, wired literal `Skip (use CPU)` -> `discard_calibration`, itemized WebGPU pack bytes in `download`, rendered capability-level calibration summary (`en`/`pt`), and refreshed routing on indexing mode changes. Full Rust + Frontend §5 suite green (`cargo fmt`, `clippy` with/without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py`, `plan_status.py`, `npm run format:check`/`i18n:check`/`theme:check`/`test:unit` 508/508/`build`).
