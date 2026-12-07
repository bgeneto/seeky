# Non-breaking dependency and PDFium upgrades

- **Status:** done
- **Owner:** antigravity
- **Approved:** 2026-12-07 (maintainer)
- **Updated:** 2026-12-07
- **Branch:** `plan/2026-12-07-non-breaking-dependency-and-pdfium-upgrades`
- **Records:** none

## Current state

- **Next:** none (plan complete; ready for PR merge).
- **Work in progress:** none
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:** ONNX Runtime (`1.32.0`), WebGPU EP (`0.6.0`), and `ort` (`2.0.0-rc.15`) are already at their latest releases. Keep major/breaking upgrades (`rust-toolchain` `1.100.1`, `typescript` `7.x`, `calamine` `0.40`, `fs4` `1.1`, `sha2` `0.11`, `windows` `0.101`) out of this plan. Note: `serde_json 1.0.157` already landed on `origin/main` in `1ac9d2b`.

## Context and goal

A dependency audit on 2026-12-07 found a set of non-breaking, semver-compatible upgrades across the Rust workspace, desktop npm packages, and the pinned PDFium native library, plus a newly published RustSec advisory (`RUSTSEC-2026-0649` on `serde_json 1.0.154`).

Goal: upgrade all non-breaking Rust crates, desktop npm packages, and the pinned PDFium native binary (`chromium/8179` → `chromium/8193`) with zero application code changes, keeping `cargo deny check`, all Rust/frontend tests, and cross-platform CI green.

## Scope and non-scope

- In scope:
  - Semver-compatible Rust crate upgrades in `Cargo.lock` (and matching minimum versions in `Cargo.toml` where pinned explicitly), including:
    - Tauri v2 stack (`tauri` `2.12.7` → `2.13.0`, `tauri-build`/`tauri-plugin` `2.7.6` → `2.8.0`, `tauri-plugin-dialog` `2.8.4` → `2.9.0`, `tray-icon` `0.25.1` → `0.27.0`, `wry` `0.57.4` → `0.58.2`, `tao` `0.37.3` → `0.38.0`)
    - `pdfium-render` `0.9.6` → `0.9.7`, `ureq` `3.5.2` → `3.6.0`, `zip` `9.8.2` → `9.9.0`, `blake3` `1.8.8` → `1.8.9`, `serde_json` `1.0.154` → `1.0.157` (fixes `RUSTSEC-2026-0649`), and compatible transitive updates
  - Semver-compatible frontend npm package upgrades in `apps/desktop/package.json` and `apps/desktop/package-lock.json`:
    - `@tauri-apps/api` `2.12.5` → `2.13.0`, `@tauri-apps/cli` `2.12.6` → `2.13.0`, `@tauri-apps/plugin-dialog` `2.8.4` → `2.9.0` (aligned with Rust Tauri `2.13.0`)
    - `vite` `8.4.0` → `8.4.1`, `@vitejs/plugin-react` `6.3.0` → `6.3.1`, `prettier` `3.10.1` → `3.10.2`, `@testing-library/user-event` `14.6.13` → `14.6.14`
  - Pinned PDFium native library upgrade from `chromium/8179` to `chromium/8193` (BSD-3-Clause / Apache-2.0) in `tools/seeky-pdfium/pins.json` (all 5 targets with verified archive & library byte sizes and SHA-256 digests) and `.github/workflows/smoke-gate.yml` (Linux x64 pin).
- Not in scope:
  - Breaking / major upgrades that require code changes or dedicated review (`rust-toolchain.toml` `1.99.1` → `1.100.1`, `typescript` `6.0.3` → `7.0.2`, `calamine` `0.39` → `0.40`, `fs4` `0.13` → `1.1`, `sha2` `0.10` → `0.11`, `windows` `0.62` → `0.101`).
  - Provisioned ML runtimes (`onnxruntime` `1.32.0`, `onnxruntime-ep-webgpu` `0.6.0`, `ort` `2.0.0-rc.15`) — already at latest.
  - Any `deny.toml` license or advisory exceptions.

## Approach and rejected alternatives

- **Chosen:** Split into three clean, independently revertible waves — Rust crates + `Cargo.lock` (Wave 1), matching desktop npm packages (Wave 2), and PDFium `chromium/8193` pins (Wave 3) — verifying `cargo deny check`, `cargo clippy` (with/without `hw-tests`), `cargo test --workspace`, `fetch_pdfium.py`, and all desktop checks after each wave.
- **Rejected alternative — Bundling major upgrades (`typescript 7`, `windows 0.101`, `calamine 0.40`, Rust `1.100.1`) into the same PR:** Violates minimal blast radius and `rust-toolchain.toml`'s own-PR rule, and introduces code-change risk unrelated to routine maintenance.

## Waves

### Wave 1 — Semver-compatible Rust crates

- [x] S1.1 Run `cargo update` to upgrade semver-compatible crates (`tauri 2.13.0` stack, `pdfium-render 0.9.7`, `ureq 3.6.0`, `zip 9.9.0`, `blake3 1.8.9`, `serde_json 1.0.157`, and transitives), align explicit patch pins in `Cargo.toml` where appropriate, and verify `cargo deny check`, `cargo clippy --workspace --all-targets -- -D warnings` (with and without `--features hw-tests`), and `cargo test --workspace`.

**Acceptance:** Zero Rust code changes needed, `cargo deny check` reports `advisories ok, bans ok, licenses ok, sources ok`, and all workspace tests and clippy checks pass.
**Tests:** Full `cargo test --workspace` and `cargo deny check`.

### Wave 2 — Semver-compatible desktop npm packages

- [x] S2.1 Upgrade `@tauri-apps/api`, `@tauri-apps/cli`, `@tauri-apps/plugin-dialog`, `vite`, `@vitejs/plugin-react`, `prettier`, and `@testing-library/user-event` to their latest semver-compatible versions in `apps/desktop/package.json` and `apps/desktop/package-lock.json`, and run `npm run format:check`, `npm run theme:check`, `npm run i18n:check`, `npm run build`, and `npm run test:unit`.

**Acceptance:** Frontend Tauri packages match Rust Tauri `2.13.0` / `plugin-dialog 2.9.0`, zero TS/JS code changes needed, Prettier formatting holds under `3.10.2`, and all frontend unit tests and build pass.
**Tests:** `apps/desktop` `format:check`, `theme:check`, `i18n:check`, `build`, `test:unit`.

### Wave 3 — PDFium `chromium/8193` pin update, verification, and docs

- [x] S3.1 Download and hash-verify all 5 `bblanchon/pdfium-binaries` `chromium/8193` archives and extracted libraries, update `tools/seeky-pdfium/pins.json` and `.github/workflows/smoke-gate.yml`, and verify `python tools/seeky-pdfium/fetch_pdfium.py --host --check` and `tools/seeky-pdfium` unit tests.
- [x] S3.2 Update `CHANGELOG.md` (`Unreleased`), run the full green verification suite, and close the plan.

**Acceptance:** All 5 target archive and extracted library SHA-256 digests and byte sizes in `pins.json` match upstream `chromium/8193`, `fetch_pdfium.py --host --check` passes on Windows, `smoke-gate.yml` matches the `linux-x64` digest, and the full green suite passes.
**Tests:** `python tools/seeky-pdfium/fetch_pdfium.py --host --check`, `python -m unittest discover -s tools/seeky-pdfium`, `cargo test --workspace`, `cargo deny check`, and all `apps/desktop` checks.

## Affected files and modules

- `Cargo.toml`, `Cargo.lock`
- `apps/desktop/package.json`, `apps/desktop/package-lock.json`
- `tools/seeky-pdfium/pins.json`, `.github/workflows/smoke-gate.yml`
- `CHANGELOG.md`

Compatibility: no public contract, persisted format, Tauri command, or schema changes.

## Risks and rollback

- **Transitive license or duplicate regression under `cargo update`:** Caught immediately by `cargo deny check`. Rollback: revert Wave 1 commit.
- **`prettier 3.10.2` formatting diff:** If `3.10.2` changes formatting on existing files, either keep `3.10.1` or verify `format:check` cleanly. Rollback: revert Wave 2 commit.
- **PDFium `chromium/8193` ABI or extraction regression:** Verified by `fetch_pdfium.py --host --check` and CI's `WP-1.8 smoke gate` (which runs `sdc-smoke-v1` with the pinned Linux `libpdfium.so`). Rollback: revert Wave 3 commit.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | None. | — | — | — |

## Decisions

## Log

- 2026-12-07 — antigravity — draft plan written for maintainer approval.
- 2026-12-07 — antigravity — approved by maintainer; started Wave 1 (`S1.1`) in isolated worktree `T:/seeky-worktrees/non-breaking-dependency-and-pdfium-upgrades`.
- 2026-12-07 — antigravity — completed `S1.1`: `cargo update` upgraded 91 crates (`tauri 2.13.0`, `tauri-plugin-dialog 2.9.0`, `pdfium-render 0.9.7`, `ureq 3.6.0`, `zip 9.9.0`, `blake3 1.8.9`, etc.), aligned explicit versions in `Cargo.toml`, and verified `cargo fmt --all --check`, `cargo deny check`, `cargo clippy` (with and without `hw-tests`), `cargo test --workspace`, `plan_status.py --check`, and `spec_tests.py --check` all green.
- 2026-12-07 — antigravity — completed `S2.1`: upgraded desktop npm packages (`@tauri-apps/api 2.13.0`, `@tauri-apps/cli 2.13.0`, `@tauri-apps/plugin-dialog 2.9.0`, `vite 8.4.1`, `@vitejs/plugin-react 6.3.1`, `prettier 3.10.2`, `@testing-library/user-event 14.6.14`), and verified `format:check`, `theme:check`, `i18n:check`, `build`, and `test:unit` (530/530 passed).
- 2026-12-07 — antigravity — completed `S3.1`: downloaded and hash-verified all 5 `bblanchon/pdfium-binaries` `chromium/8193` (`PDFium 160.0.8193.0`) targets, updated `tools/seeky-pdfium/pins.json` and `.github/workflows/smoke-gate.yml`, and verified `fetch_pdfium.py --host --check`.
- 2026-12-07 — antigravity — completed `S3.2`: updated `CHANGELOG.md`, verified full green suite (Rust fmt/deny/clippy/test, desktop format/theme/i18n/build/test:unit, PDFium host check, plan-status/spec-tests checks), and closed plan.
