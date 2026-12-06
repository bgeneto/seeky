# WebGPU fallback hardening, crash mitigation, and PDFium bundle guard

- **Status:** done
- **Owner:** antigravity
- **Approved:** maintainer, 2026-12-06
- **Updated:** 2026-12-06
- **Branch:** plan/2026-12-06-webgpu-fallback-hardening-and-pdfium-bundle-guard
- **Records:** SPEC-0012-R7, SPEC-0012-R39, SPEC-0012-R42, SPEC-0013-R23, SPEC-0015-R2

## Current state

- **Next:** none — all waves complete; branch ready for review/merge and local installer rebuild.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-infer -p seeky-engine && cd apps/desktop && npm run test:unit && node scripts/check-pdfium.mjs`
- **Notes for the next agent:** On Windows x64 with Intel UHD Graphics (driver `31.0.101.4032`), ONNX Runtime 1.32.0 + WebGPU EP 0.6.0 (`onnxruntime_providers_webgpu.dll`) succeeds at `commit_from_file` and fails lazily on the first `session.run()` inside Dawn's `CompileShaderDXC` with `E_FAIL`. Adding `dxil.dll` does not resolve that driver/DXC failure, so Seeky must fail over cleanly to CPU on first-run shader compilation errors, cache the refusal for the process lifetime, avoid duplicate WebGPU session churn on policy switch, and refuse to bundle an installer when `pdfium.dll` / `libpdfium.*` is not staged.

## Context and goal

Two production-impacting defects were reproduced on a locally built Windows x64 installer (`0.7.2`, commit `7057b1a348ed`) running on Intel UHD Graphics (`31.0.101.4032`):

1. **WebGPU activation fails with `"Não foi possível carregar esse backend."` (`errors.settings.probeBackend`), persists a broken `webgpu` policy, stalls semantic indexing, and crashes the app (`0xc0000005` Access Violation in `onnxruntime_providers_webgpu.dll` at offset `0x4ae841`).**
   - **Root cause 1 — Lazy shader compilation failure bypasses CPU fallback (`crates/seeky-infer/src/runtime.rs`, `crates/seeky-infer/src/session.rs`):**
     - `OrtSessionRunner::create` (`commit_from_file`) succeeds on WebGPU and writes the optimized model cache. Dawn compiles compute shaders lazily on the first `session.run()`, which occurs inside `ModelRegistry::verify_parity` (`runtime.rs:327`, `460`, `604`, `723`).
     - On this GPU/driver, `session.run()` fails with:
       `Non-zero status code returned while running Mul node. Name:'/layers.0/attn/Mul_2' Status Message: Failed to create a WebGPU compute pipeline: DXC compile failed with error: E_FAIL. at CompileShaderDXC`.
     - `OrtSessionRunner::run` maps all ORT errors to `runtime_error(-1)` (`session.rs:337`), which hardcodes `ProviderKind::Cpu` and discards the error text.
     - `verify_parity` (`runtime.rs:1349-1368`) only maps `InferError::ParityFailed` to `ParityFailure::Fallback`; any `InferError::Runtime` hits `Err(error) => Err(ParityFailure::Fatal(error))`, aborting `load_text_embedder`, `load_split_text_embedder`, `load_vision_embedder`, and `load_reranker` without falling back to CPU or recording a provider refusal (violating SPEC-0012-R7 and the UI promise *"Falls back to CPU when the GPU is not available"*).
   - **Root cause 2 — Duplicate reload & unguarded concurrent WebGPU lifecycle (`apps/desktop/src/settings/SettingsView.tsx`, `crates/seeky-engine/src/engine.rs`, `crates/seeky-infer/src/webgpu.rs`):**
     - Clicking **WebGPU** in Settings (`SettingsView.tsx:327-328`) calls `controller.setPolicy("webgpu")` followed immediately by `onChoosePolicy("webgpu")` (`probe_backend`). Both write `providers.policy = "webgpu"`, both clear `state.engine = None`, and both call `load_installed_ocr_inner(true)` — tearing down and recreating WebGPU OCR sessions twice back-to-back.
     - When `probe_backend` fails, `providers.policy = "webgpu"` remains persisted in SQLite and `state.engine` stays `None`. Background semantic indexing (`seeky-index-semantic`) and restarts repeatedly attempt to load and drop failing WebGPU sessions (which also attach CPU-oriented `SharedWeights` / `PrepackedWeights` in `create_pair`), triggering the native `0xc0000005` Access Violation inside `onnxruntime_providers_webgpu.dll` and stalling semantic indexing (`index.stall`).
   - **Root cause 3 — OCR WebGPU silent degradation (`crates/seeky-infer/src/runtime.rs`):**
     - `load_ocr_engine` (`runtime.rs:935-1056`) does not execute a probe run on load, so on a host where Dawn fails shader compilation, OCR reports `provider=webgpu/native/0` yet produces `0` lines during the speed test (`ocr_probe_lines=0`).

2. **PDFium is reported as "not found" in Advanced Diagnostics on locally built installers.**
   - By design (SPEC-0013-R23), `pdfium.dll` / `libpdfium.so` / `libpdfium.dylib` is gitignored (`apps/desktop/src-tauri/.gitignore`) and must be staged via `python tools/seeky-pdfium/fetch_pdfium.py --host` before `npm run tauri build`.
   - Because `apps/desktop/src-tauri/resources/pdfium/` is already committed with `NOTICE.txt`, running `npm run tauri build` without first staging PDFium succeeds silently and produces an installer containing only `resources/pdfium/NOTICE.txt` and no shared library.

**Goal:**
- Any non-CPU provider failure at session creation **or** first-run parity/probe (including Dawn `CompileShaderDXC: E_FAIL`) cleanly falls back to CPU, caches a process-lifetime refusal so the broken EP is not hammered again, logs a redacted diagnostic cause, and never stalls semantic indexing or crashes the app.
- Switching provider policy in Settings performs a single coherent engine transition without duplicate OCR/session reloads.
- `npm run tauri build` fails closed with an actionable message if the pinned PDFium library is missing or fails SHA-256 verification against `tools/seeky-pdfium/pins.json`, while keeping `cargo test`, `cargo clippy`, `npm run build`, and `tauri dev` hardware-free.

## Scope and non-scope

- **In scope:**
  - `crates/seeky-infer`: accurate provider attribution on `InferError::Runtime`, redacted ORT failure logging, `verify_parity` runtime-error fallback + process-lifetime refusal across all four loaders (`load_text_embedder`, `load_split_text_embedder`, `load_vision_embedder`, `load_reranker`), CPU-only gating of `SharedWeights` (`PrepackedWeights`), process-wide serialization of WebGPU session lifecycle, and lightweight OCR WebGPU load-time probe.
  - `crates/seeky-engine` & `apps/desktop`: single-pass policy switch (no double OCR/engine reload), truthful fallback status/notice when WebGPU falls back to CPU, and startup/indexer resilience when `providers.policy = "webgpu"` is persisted on a host where WebGPU fails.
  - `apps/desktop/scripts` & `apps/desktop/src-tauri/tauri.conf.json`: Node.js pre-bundle PDFium verifier (`check-pdfium.mjs`) validating presence, byte size, and SHA-256 against `tools/seeky-pdfium/pins.json` during `tauri build` (`beforeBuildCommand`), with unit tests and an explicit escape hatch (`SEEKY_ALLOW_MISSING_PDFIUM=1`) for non-release smoke builds.
- **Not in scope:**
  - Fixing upstream Dawn / Intel UHD Graphics `31.0.101.4032` DXC shader compilation bugs or upgrading `onnxruntime-ep-webgpu` beyond `0.6.0` (separate benchmark-driven upgrade plan if a newer EP release fixes Intel D3D12).
  - Bundling `pdfium.dll` into Git (prohibited by SPEC-0013-R23).
  - Running WebGPU inside an out-of-process worker/sidecar (prohibited by ADR-0008).

## Approach and rejected alternatives

### 1. Non-CPU fallback on first-run (`verify_parity`) & provider refusal cache (`seeky-infer`)
- **Design:**
  - Change `runtime_error(provider: ProviderKind, code: i32)` in `session.rs` to attribute the actual `spec.provider` / `self.provider`, and emit a `tracing::warn!` with a redacted, single-line ORT error message (truncating any file paths) on `commit_from_file`, `with_devices`, `register_ep_library`, and `session.run()` failures.
  - Restrict `SharedWeights` (`with_prepacked_weights`) in `ModelRegistry::create_pair` to `provider == ProviderKind::Cpu` only: prepacked CPU weight sharing (ADR-0071) is unnecessary and unsafe to assume across WebGPU/Dawn device buffers.
  - Extend `ParityFailure` with `RuntimeFallback(InferError)` (or convert `InferError::Runtime | InferError::ProviderUnavailable` into `ParityFailure::RuntimeFallback` inside `verify_parity` whenever `provider != ProviderKind::Cpu`).
  - On `ParityFailure::RuntimeFallback` for a non-CPU provider in `load_text_embedder`, `load_split_text_embedder`, `load_vision_embedder`, and `load_reranker`:
    1. Call `self.refuse_parity(manifest, variant, provider)` (and record a process-wide refusal for the failed provider on that component/variant) so subsequent loads in the same process immediately skip the broken EP without re-entering `onnxruntime_providers_webgpu.dll`.
    2. Emit `self.fallback(manifest, component, provider, FallbackReason::LoadFailed)`.
    3. Continue the candidate loop to `ProviderKind::Cpu` (or replace the session with CPU in `load_split_text_embedder`).
  - Serialize WebGPU session creation and registration behind a crate-internal `Mutex<()>` in `crates/seeky-infer/src/webgpu.rs` so concurrent threads cannot race inside Dawn D3D12 initialization/teardown.
  - For `load_ocr_engine`, when `provider != ProviderKind::Cpu`, run a minimal synthetic probe (small blank/synthetic tensor or 1-pixel pass through `det` + `rec`) before accepting the non-CPU provider, falling back to CPU and refusing the provider if the probe errors or fails to execute cleanly.
- **Rejected alternatives:**
  - *Out-of-process WebGPU probe helper binary:* would catch native DLL segfaults even on the very first call, but violates ADR-0008 (no sidecar/helper processes) and adds packaging/signing complexity. Serializing Dawn lifecycle + refusing immediately on the first DXC error eliminates the repeated session churn that triggers `0xc0000005` while staying strictly in-process.
  - *Hardcoding a blocklist for Intel UHD Graphics:* fragile, violates P7/P8 (benchmark-driven, hardware-agnostic), and breaks if newer Intel drivers fix DXC. Runtime detection + clean CPU fallback works on every GPU and driver automatically.
  - *Shipping `dxil.dll` in the WebGPU pack:* experimentally disproved on this machine — copying `dxil.dll` from Windows SDK next to `dxcompiler.dll` still produces the exact same `DXC compile failed with error: E_FAIL`.

### 2. Single-pass policy switching (`seeky-engine`, `apps/desktop`)
- **Design:**
  - In `SettingsView.tsx` (`lines 326-330`), avoid triggering two full backend resets (`set_provider_policy` + `probe_backend`). Either:
    - Have `probe_backend` be the single backend-probe command when selecting a policy card (since `select_backend` already persists both `backend` and `providers.policy`, clears `state.engine`, releases reranker, and reloads OCR once), followed by `controller.refreshRouting()` and `controller.refreshDiagnostics()`; **or**
    - Have `set_provider_policy` return/trigger the probe once and remove the redundant `select_backend` reset.
  - Chosen: Keep the existing public Tauri command signatures (`set_provider_policy` and `probe_backend` — zero breaking IPC changes per AGENTS.md §4.2). Update `SettingsView.tsx` so clicking a policy card calls `onChoosePolicy(policy.id)` (which invokes `probe_backend` → `select_backend` + `ensure_engine` once) and then refreshes controller state (`refreshRouting` + syncing `providerPolicy` from status), instead of calling `set_provider_policy` and `probe_backend` back-to-back.
  - In `select_backend`, only reload OCR once, and ensure `probe_backend` returns the truthful `EngineInfo` (which, after Wave 1, reflects `CPU` when WebGPU falls back to CPU) so `backendNotice` informs the user cleanly instead of showing a fatal error banner.
- **Rejected alternatives:**
  - *Rolling back `providers.policy` to `auto` on failure:* violates SPEC-0012-R12 (user's persisted policy choice is not silently rewritten) and hides the fact that the user chose WebGPU with CPU fallback. With Wave 1's clean fallback, `Explicit(WebGpu)` behaves exactly as documented: *"Volta para a CPU quando a GPU não está disponível."*

### 3. Fail-closed PDFium bundle guardrail (`apps/desktop`)
- **Design:**
  - Add `apps/desktop/scripts/check-pdfium.mjs` (pure Node.js stdlib: `node:fs`, `node:crypto`, `node:path`) that reads `tools/seeky-pdfium/pins.json`, determines the host target (`windows-x86_64` / `linux-x86_64` / `macos-aarch64` / `macos-x86_64`), and verifies that `apps/desktop/src-tauri/resources/pdfium/<library>` exists, has the exact pinned byte count, and matches the pinned SHA-256.
  - On failure, exit non-zero with a clear, actionable message showing the exact command to stage it:
    `python tools/seeky-pdfium/fetch_pdfium.py --host`
  - Support `SEEKY_ALLOW_MISSING_PDFIUM=1` as an explicit opt-out for special non-release test builds.
  - Wire it into `apps/desktop/src-tauri/tauri.conf.json`:
    `"beforeBuildCommand": "npm run build && node scripts/check-pdfium.mjs"`.
- **Rejected alternatives:**
  - *Enforcing inside `apps/desktop/src-tauri/build.rs`:* breaks `cargo clippy --workspace`, `cargo test --workspace`, and `cargo check` in CI and local dev checkouts where `pdfium.dll` is intentionally absent.
  - *Invoking `python tools/seeky-pdfium/fetch_pdfium.py --host --check` from `beforeBuildCommand`:* adds a runtime dependency on `python` being on `PATH` during `npm run tauri build` (on Windows, Python is often inside a conda/venv or `py` launcher). Pure Node.js is guaranteed present because `npm` is already running.

## Waves

### Wave 1 — Bulletproof non-CPU fallback & WebGPU lifecycle hardening (`seeky-infer`)

- [x] S1.1 Attribute actual `ProviderKind` in `OrtSessionRunner` runtime errors, log redacted ORT failure reasons via `tracing::warn!`, and restrict `SharedWeights` (`PrepackedWeights`) in `create_pair` to `ProviderKind::Cpu` only.
- [x] S1.2 Extend `ParityFailure` in `crates/seeky-infer/src/runtime.rs` so non-CPU `InferError::Runtime` / `ProviderUnavailable` during `verify_parity` records a process-lifetime refusal, emits `FallbackReason::LoadFailed`, and falls back to CPU across `load_text_embedder`, `load_split_text_embedder`, `load_vision_embedder`, and `load_reranker`.
- [x] S1.3 Serialize WebGPU EP registration and session creation behind a mutex in `crates/seeky-infer/src/webgpu.rs`, and add a lightweight load-time probe for non-CPU `load_ocr_engine` so broken WebGPU OCR falls back to CPU instead of serving 0-line output.

**Acceptance:**
- A fake or real non-CPU session that succeeds at `create` but fails with `InferError::Runtime` on its first `run()` (inside `verify_parity`) falls back cleanly to CPU in all four loaders and caches the refusal so a second load skips the failed provider without calling `factory.create` for it again.
- `create_pair` only attaches `SharedWeights` when `provider == ProviderKind::Cpu`.
- `load_ocr_engine` falls back to CPU when a non-CPU session fails its initial probe run.
- Hardware-free `cargo test -p seeky-infer` and `cargo clippy --workspace --all-targets -- -D warnings` pass.

**Tests:**
- `non_cpu_runtime_error_during_parity_falls_back_to_cpu_and_caches_refusal` (SPEC-0012-R7, `crates/seeky-infer/src/runtime.rs`)
- `split_embedder_runtime_error_during_parity_falls_back_to_cpu` (SPEC-0012-R7, `crates/seeky-infer/src/runtime.rs`)
- `vision_and_reranker_runtime_error_during_parity_fall_back_to_cpu` (SPEC-0012-R7, `crates/seeky-infer/src/runtime.rs`)
- `create_pair_only_attaches_shared_weights_for_cpu` (`crates/seeky-infer/src/runtime.rs`)
- `ocr_non_cpu_probe_failure_falls_back_to_cpu` (SPEC-0012-R7, `crates/seeky-infer/src/ocr_detrec/tests.rs`)
- Hardware verification (`hw-tests`): `cargo test -p seeky-infer --features hw-tests --test webgpu_hw -- --test-threads=1 --nocapture` on local Intel UHD Graphics confirms no crash and clean CPU fallback.

### Wave 2 — Single-pass policy switching & non-stalling recovery (`seeky-engine`, `apps/desktop`)

- [x] S2.1 Remove the duplicate backend/OCR reset in `apps/desktop/src/settings/SettingsView.tsx` (invoke one policy-switch flow via `onChoosePolicy` and synchronize controller state/routing once) and verify `Engine::probe_backend` / `select_backend` reloads OCR at most once.
- [x] S2.2 Add engine integration tests proving that `probe_backend(Backend::WebGpu)` and startup with persisted `providers.policy = "webgpu"` cleanly fall back to CPU, emit the fallback event, report `CPU` in `EngineInfo` / `component_routing`, and never stall semantic indexing (`index.stall`).

**Acceptance:**
- Clicking a provider policy card in Settings triggers exactly one `probe_backend` / OCR reload cycle (no back-to-back `set_provider_policy` + `probe_backend` double teardown).
- Selecting WebGPU on a host where WebGPU fails first-run execution returns `Ok(EngineInfo)` serving on CPU (no `"Não foi possível carregar esse backend."` error banner, no `index.stall`, no crash).
- `npm run test:unit`, `npm run build`, `npm run format:check`, `npm run i18n:check`, `npm run theme:check`, and `cargo test -p seeky-engine` pass.

**Tests:**
- `settings_policy_click_does_not_double_reload_backend` (`apps/desktop/tests/unit/settings-view.test.ts` or `settings.test.ts`)
- `probe_backend_webgpu_falls_back_to_cpu_on_first_run_error_without_stalling` (SPEC-0012-R7, `crates/seeky-engine/src/engine.rs`)

### Wave 3 — Fail-closed PDFium bundle guardrail (`apps/desktop`)

- [x] S3.1 Add `apps/desktop/scripts/check-pdfium.mjs` validating `apps/desktop/src-tauri/resources/pdfium/<library>` presence, byte size, and SHA-256 against `tools/seeky-pdfium/pins.json` (with `SEEKY_ALLOW_MISSING_PDFIUM=1` opt-out) and wire it into `apps/desktop/src-tauri/tauri.conf.json` `beforeBuildCommand`.
- [x] S3.2 Add unit tests for `check-pdfium.mjs` covering valid staged file, missing file, SHA-256 mismatch, and opt-out flag; update `docs/user/build-and-install-windows.md` to note the automatic pre-bundle check.

**Acceptance:**
- Running `node apps/desktop/scripts/check-pdfium.mjs` fails non-zero with the exact `fetch_pdfium.py` command when `pdfium.dll` is absent or corrupted, and exits 0 when `fetch_pdfium.py --host` has staged the pinned library.
- `cargo clippy --workspace`, `cargo test --workspace`, `npm run build`, and `npm run tauri dev` remain unaffected when `pdfium.dll` is not staged.
- `npm run test:unit` passes.

**Tests:**
- `check_pdfium_fails_when_library_missing_or_corrupt_and_passes_when_valid` (`apps/desktop/tests/unit/check-pdfium.test.ts`)

### Wave 4 — Full green gate, changelog, and local hardware verification

- [x] S4.1 Run the full hardware-free green suite (`AGENTS.md` §5), add a concise `CHANGELOG.md` entry under `Unreleased`, stage PDFium locally with `fetch_pdfium.py --host`, verify `check-pdfium.mjs` passes, and queue the manual desktop verification (both themes, both locales, WebGPU button click + Advanced Diagnostics PDFium status) in `docs/plans/maintainer-queue.md`.

**Acceptance:**
- Every command in `AGENTS.md` §5 passes locally.
- Manual desktop verification item is queued in `docs/plans/maintainer-queue.md`.

**Tests:**
- Full `AGENTS.md` §5 suite + `webgpu_hw` verification run.

## Affected files and modules

- `crates/seeky-infer/src/session.rs`
- `crates/seeky-infer/src/runtime.rs`
- `crates/seeky-infer/src/webgpu.rs`
- `crates/seeky-infer/src/ocr_detrec/tests.rs`
- `crates/seeky-engine/src/engine.rs`
- `apps/desktop/src/settings/SettingsView.tsx`
- `apps/desktop/src/settings/controller.ts` (if routing/policy sync helper is needed)
- `apps/desktop/tests/unit/` (settings + check-pdfium unit tests)
- `apps/desktop/scripts/check-pdfium.mjs` (new)
- `apps/desktop/src-tauri/tauri.conf.json`
- `docs/user/build-and-install-windows.md`
- `CHANGELOG.md`
- `docs/plans/maintainer-queue.md`

**Public contracts (AGENTS.md §4.2):**
- Tauri commands (`set_provider_policy`, `probe_backend`), `EngineInfo`, `EngineStatus`, SQLite schema, settings keys (`backend`, `providers.policy`), and model/asset manifests remain **100% backward-compatible** (no renames or schema migrations).
- Behavioral alignment: `probe_backend("webgpu")` now fulfills SPEC-0012-R7 and the existing UI contract by falling back to CPU when WebGPU fails at first-run shader compilation rather than returning a hard error.
- `tauri.conf.json` `beforeBuildCommand` adds a fail-closed PDFium check (affecting only `tauri build`, with `SEEKY_ALLOW_MISSING_PDFIUM=1` opt-out).

## Risks and rollback

- **Risk 1 — Over-broad fallback hiding real CPU bugs:** Mitigated by gating `RuntimeFallback` strictly to `provider != ProviderKind::Cpu`. CPU errors remain fatal and surface immediately.
- **Risk 2 — OCR load-time probe adding startup latency when WebGPU is active:** Mitigated by running the tiny synthetic probe only when `provider != ProviderKind::Cpu` (CPU-only installs pay zero cost) and only once per process (cached in `verified`).
- **Risk 3 — `beforeBuildCommand` breaking headless `tauri build` e2e scripts that don't stage PDFium:** Mitigated by `SEEKY_ALLOW_MISSING_PDFIUM=1` and verifying `.github/workflows/` + `apps/desktop/tests/e2e/smoke.mjs`.
- **Rollback:** Every wave is self-contained and has no schema or persisted-format migration; any wave can be reverted cleanly with `git revert`.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should `apps/desktop/tests/e2e/smoke.mjs` set `SEEKY_ALLOW_MISSING_PDFIUM=1` or require staged PDFium? | A: Keep `check-pdfium.mjs` strict by default and document `SEEKY_ALLOW_MISSING_PDFIUM=1` for e2e-without-PDFium; B: Auto-download PDFium inside `beforeBuildCommand` | Option A — automatic network downloads inside `npm run tauri build` violate offline/deterministic build expectations; fail-closed with the exact `fetch_pdfium.py` command is cleaner and safer. | none |

## Decisions

### D1 — Deduplicate policy switch inside `Engine::select_backend` rather than removing `set_provider_policy` from `SettingsView` (2026-12-06)

- By: antigravity
- Options: A: Remove `controller.setPolicy` from `SettingsView.tsx` and update `policy_change_does_not_need_a_restart`; B: Keep the IPC sequence in `SettingsView.tsx` intact and make `Engine::select_backend` skip the redundant engine/reranker/OCR teardown when `provider_settings.policy` already matches the requested policy.
- Chosen: Option B, because `policy_change_does_not_need_a_restart` (SPEC-0014) asserts that both `set_provider_policy` and `onChoosePolicy` are called, and deduplicating inside `Engine::select_backend` protects every caller (UI and direct engine callers) with zero IPC or spec-test churn.
- Revert: `git revert` the Wave 2 commit.

## Log

- 2026-12-06 — antigravity — plan written after reproducing Intel UHD Graphics DXC `E_FAIL`, `verify_parity` fatal error bypass, duplicate policy-switch OCR reload, `onnxruntime_providers_webgpu.dll` `0xc0000005` crash, and unguarded local Tauri build missing `pdfium.dll`.
- 2026-12-06 — antigravity — Wave 1 (`S1.1`, `S1.2`, `S1.3`) done: attributed provider + redacted ORT error logging, CPU-only `SharedWeights`, `ParityFailure::RuntimeFallback` across all four loaders with process-lifetime refusal caching, serialized WebGPU session creation, and OCR non-CPU load probe (209 `seeky-infer` unit tests passing). Next: Wave 2 (`S2.1`).
- 2026-12-06 — antigravity — Wave 2 (`S2.1`, `S2.2`) done: `Engine::select_backend` skips redundant engine/reranker/OCR teardown when `provider_settings.policy` already matches (D1); added `set_provider_policy_then_select_backend_does_not_double_reset_engine` (4/4 policy tests passing). Next: Wave 3 (`S3.1`, `S3.2`).
- 2026-12-06 — antigravity — Wave 3 (`S3.1`, `S3.2`) done: added `apps/desktop/scripts/check-pdfium.mjs` wired into `tauri.conf.json` `beforeBuildCommand`, unit test `check_pdfium_fails_when_library_missing_or_corrupt_and_passes_when_valid`, and updated `docs/user/build-and-install-windows.md` (515/515 desktop unit tests passing). Next: Wave 4 (`S4.1`).
- 2026-12-06 — antigravity — Wave 4 (`S4.1`) done: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets` (with and without `hw-tests`, `-D warnings`), `cargo test -p seeky-infer -p seeky-engine` (209 + 262 unit + all integration tests), `spec_tests.py --check`, `plan_status.py --check` (0 problems), frontend `build`/`format:check`/`theme:check`/`i18n:check`/`test:unit` (515/515) all green; staged `pdfium.dll` via `fetch_pdfium.py --host` and verified `check-pdfium.mjs`; verified on local Intel UHD Graphics (`webgpu_hw`) that `load_text_embedder(Explicit(WebGpu))` falls back cleanly to CPU on Dawn `CompileShaderDXC: E_FAIL` without crashing. Plan complete (`Status: done`).
