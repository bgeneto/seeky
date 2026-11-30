# H1 security review: fuzz hours, dependencies, path handling, CSP, and asset loading

| Field | Value |
|---|---|
| Work packages / specs | WP-8.2, WP-8.4 / [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) R16-R19, [SPEC-0008](../specs/SPEC-0008-document-extraction.md) R12, [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) R57 |
| Date | 2026-11-30 |
| Branch / commit | `wp/8.2-8.4-hardening`, based on `main` at `4b96cdb` |
| Reviewer | AI agent (worker session, Lane H1), not the author of the code under review |
| Host | Intel Core Ultra 7 265KF, 20 logical CPUs, 64 GB RAM, Windows 10.0.26200, MSVC 19.51 |
| Toolchain | `rustc 1.99.1` stable for the workspace; `rustc 1.102.0-nightly (6181cc4f0 2026-11-28)` + `cargo-fuzz 0.13.2` for fuzzing; `cargo-deny 0.22.1` |

This record is the WP-8.4 review lane. It collects the evidence a release
review needs: a **bounded, actually executed** fuzz session with its exact
hours, the dependency audit output, and an inspection of path handling, the
Content Security Policy, and asset loading. It is not a benchmark report and
claims no quality or latency result. Findings are recorded whether or not this
lane may fix them: changes to `crates/seeky-store/src`, `crates/seeky-engine/src`,
and `apps/**` are outside the H1 owned paths and are proposed as follow-ups.

## 1. Fuzz-hour budget run (SPEC-0008-R12)

### 1.1 What was run

All nine committed targets were built with AddressSanitizer and run for
**100 s each, single worker**, with the committed seed corpus copied to a
scratch directory so the reviewed corpus stayed clean:

```powershell
cd crates/seeky-extract/fuzz
$env:RUSTFLAGS = "-Clink-arg=/LIBPATH:<asan-lib> -Clink-arg=/FORCE:UNRESOLVED"
$env:PATH = "<asan-bin>;$env:PATH"
cargo +nightly fuzz build text
foreach ($family in @("text","markdown","html","office","sheets","rtf","epub","mail","pdf")) {
  Copy-Item -Recurse "corpus\$family" "%TEMP%\seeky-fuzz-h1\corpus-$family"
  cargo +nightly fuzz run $family "%TEMP%\seeky-fuzz-h1\corpus-$family" -- `
    -max_total_time=100 -workers=1 -rss_limit_mb=2048 -print_final_stats=1
}
```

`<asan-lib>` and `<asan-bin>` are the VS 2022 14.44 toolset's
`lib\x64` and `bin\Hostx64\x64` directories (the active VS 18/14.51 toolset
ships no ASan runtime; the WP-3.5 report documented the same Windows gap).
A directory junction without spaces was used because `RUSTFLAGS` splits on
spaces. `-workers=1` makes CPU time equal wall time, so the recorded hours are
not inflated by parallel workers.

### 1.2 Result

All nine runs exited 0. No crash, leak, timeout, out-of-memory, panic, or
AddressSanitizer report appeared, and no artifact file was written.

| Target | Wall (s) | Executions | Exec/s | Peak RSS (MB) | Result |
|---|---:|---:|---:|---:|---|
| `text` | 101 | 73,314 | 725 | 510 | clean |
| `markdown` | 101 | 51,223 | 507 | 502 | clean |
| `html` | 101 | 70,647 | 699 | 505 | clean |
| `office` | 101 | 105,878 | 1,048 | 504 | clean |
| `sheets` | 101 | 105,789 | 1,047 | 519 | clean |
| `rtf` | 101 | 81,628 | 808 | 494 | clean |
| `epub` | 101 | 128,373 | 1,271 | 541 | clean |
| `mail` | 101 | 84,525 | 836 | 500 | clean |
| `pdf` | 101 | 107,171 | 1,061 | 493 | clean |
| **Total** | **909** | **808,548** | - | ~541 | **0 findings** |

Counters are libFuzzer's `stat::number_of_executed_units`,
`stat::average_exec_per_sec`, and `stat::peak_rss_mb` from each run's
`-print_final_stats` output.

### 1.3 Exact CPU-hours and the budget

- Per family: 101 s = **0.0281 CPU-hours** (single worker, so CPU ≈ wall).
- Whole session: 909 s = **0.2525 CPU-hours** across nine families.
- The provisional budget is 12 CPU-hours per format family per month
  ([WP-3.5 report](../benchmarks/results/2026-11-29-extraction-hardening/report.md)
  §2.4): 108 CPU-hours for all nine. This session is **0.23 %** of it.

**This run does not close SPEC-0008-R12.** R12 asks for the targets, the seed
corpus, a time-boxed CI run, and the recorded budget, with no crash found by
fuzzing; the plan's remaining evidence is the first *budgeted* CI soak
(the nightly 6-minute, weekly 45-minute, and pre-release 5.5-hour tranches of
the WP-3.5 report). This record contributes an executed, post-fix bounded
session on a second day: 808,548 executions, zero findings, exact commands and
hours above. R12 stays `Open` until the scheduled budget is consumed.

### 1.4 Limitations

- The `pdf` target ran without `SEEKY_PDFIUM_DLL`, so it exercised format
  detection, the encryption marker, and the typed refusals, not the PDFium
  text path. The PDFium path is `hw-tests` and needs the provisioned library.
- Windows uses the ASan runtime of a different MSVC toolset than the linker;
  the Linux CI runner is the supported sanitizer environment.
- The corpus is synthetic and deliberately unkind, not a real-document corpus,
  and the run is one window per family rather than the monthly tranches.

## 2. Dependency audit

`cargo deny check` (all features, workspace) exits **0**:

```text
advisories ok, bans ok, licenses ok, sources ok
```

- Licences are the ADR-0022 allowlist plus three maintainer-approved
  exceptions recorded in `deny.toml` (`libbz2-rs-sys`, `target-lexicon`,
  `xxhash-rust`).
- Four advisories are ignored in `deny.toml`, each with a maintainer approval,
  a reason, and a removal condition (RUSTSEC-2024-0370, -0429, -0436,
  RUSTSEC-2026-0370). They are transitive through calamine, Tauri's GTK stack,
  tokenizers, and zbus 5; none enters the product path directly.
- Non-failing warnings remain: duplicate crate versions (a resolution fact, not
  a defect) and two unmatched `deny.toml` wrappers that are expected until the
  PoC code is fully moved.
- This lane adds **no dependency**: the hardening and path tests use existing
  workspace crates (`rusqlite`, `tempfile`), and the maintenance and soak
  tooling is Python/PowerShell/shell-free.

## 3. Path handling

| Property | Evidence | Verdict |
|---|---|---|
| Registered roots are canonical, absolute, and free of `..` | `registered_roots_are_canonical` (`crates/seeky-engine/tests/path_handling.rs`); `Engine::add_root`/`index_path` call `std::fs::canonicalize` | **Pass** |
| The walker does not follow directory symlinks | `scan_root` uses `WalkDir::follow_links(false)`; `symlinked_directory_outside_the_root_is_not_indexed` indexes one inside file and returns no hit for an outside file behind a link | **Pass** |
| A watcher-supplied root-relative path cannot escape the root | `RelPath::is_safe_root_relative` rejects empty, `.`/`..`, leading-separator, backslash, and drive/UNC forms; `ingest_change` refuses them (`rel_path_rejects_every_root_escape_form`, `watcher_events_cannot_escape_the_root`) | **Pass** (F-2 closed, `dabf7f5`) |
| Network (UNC/device) roots are refused | `add_root`/`index_path` canonicalize whatever path the caller gives; no `Component::Prefix` check exists; the shell even converts `\\?\UNC\…` back to `\\server\share` for opening (`apps/desktop/src-tauri/src/lib.rs`) | **Finding F-1**, closed by ADR-0052 |

### Finding F-1 - a UNC root makes the engine read document content over the network (Medium, privacy)

**Status: Closed** (2026-11-30, D-0147,
[ADR-0052](../adr/0052-network-roots-are-refused.md)). `add_root` and
`index_path` refuse a UNC, verbatim-UNC, device, or non-disk verbatim prefix
before canonicalizing, and refuse a canonical path that resolves to a share,
with `EngineError::NetworkRoot`; the shell shows a localized message
(`errors.folders.networkRoot`), and `openable_path` no longer rewrites a path
into UNC form. Tests: `unc_root_is_refused`, `device_root_is_refused`,
`index_path_refuses_a_network_root`, `local_root_still_accepted`
(`crates/seeky-engine/tests/path_handling.rs`),
`network_root_maps_to_a_stable_command_error`,
`openable_path_strips_only_the_verbatim_disk_prefix`, and
`network_root_refusal_shows_a_localized_message`. Known limit: a share mapped
to a drive letter is not detected (ADR-0052).

**Evidence.** `Engine::add_root` canonicalizes the path and registers it
without inspecting its prefix (`crates/seeky-engine/src/engine.rs`, `add_root`
and `index_path`), `scan_root` then walks the registered root, and the shell's
`openable_path` explicitly rewrites `\\?\UNC\` back to a UNC path, so network
roots are an intended shape somewhere. On Windows, canonicalizing a UNC path
contacts the server before any consent is asked; the first scan then transfers
file content over SMB.

**Why it matters.** P3 says no document content leaves the machine. Reading a
remote share is content crossing the network, even though Seeky itself sends
nothing. A user can currently add such a folder by mistake (for example a
mapped or remembered network location), and an indexing run then reads every
supported file over the link.

**Recommendation.** Refuse a root whose first component is a
`Component::Prefix` UNC/device path in `add_root` and `index_path`, with a typed
error and a localized message; if a later release wants network folders, that is
an explicit opt-in with an ADR and a warning in the UI. This is a
`crates/seeky-engine/src` change outside this lane, proposed for the engine
owner.

### Finding F-2 - a root-relative path is not validated against `..` or an absolute form (Low, defense in depth)

**Status.** Closed (`dabf7f5`). The notes below are the original finding.

**Evidence.** `RelPath` wraps a `String` with no validation
(`crates/seeky-core/src/indexing.rs`). The only production producer is the OS
watcher, whose event paths are rooted at the watched directory, and
`relative_rel_path` keeps `strip_prefix` output for inside paths; a path outside
the root keeps its absolute form. Nothing then rejects a `ParentDir`, `RootDir`,
or `Prefix` component before `prepare_file` joins it to the root, where
`Path::join` with an absolute argument discards the root.

**Why it is Low.** Reaching it needs a hostile or buggy watcher event, not a
user action, and the store round-trip keeps the `rel_path` as text rather than
executing it. It is still cheap to close and it protects the invariant from a
future producer (reconcile, CLI tooling, a worker transport).

**Recommendation.** Validate in the ingress path: reject a `RelPath` with any
`ParentDir`, `RootDir`, or `Prefix` component, and reject an empty path, with a
typed `Skipped` reason. A validation constructor in `seeky-core` plus one check
in `process_watch_batch` is enough. Proposed for the engine owner.

### Finding F-3 - no integrity check on store open (Medium, reliability)

**Status.** Closed (`dabf7f5`). `Store::open` runs `PRAGMA quick_check(1)` on an existing database. The notes below are the original finding.

`Store::open` validates the header (`PRAGMA user_version`), inspects the schema,
and verifies index instances, but it does not run `PRAGMA quick_check`.
SPEC-0006 §5.2 deliberately deferred that to WP-8.2. This lane proves the check
works and discriminates (`quick_check_detects_a_truncated_database`), and that a
crash at each commit boundary reopens into a store where `quick_check`,
`integrity_check`, `foreign_key_check`, the FTS5 integrity check, and an orphan
passage scan all pass (`kill_points_around_the_commit_leave_a_consistent_store`,
`recovery_after_a_kill_is_idempotent`), but it cannot wire the check into
`Store::open` because `crates/seeky-store/src` is outside its owned paths.

**Recommendation.** After `apply_pragmas` and before schema inspection, run
`PRAGMA quick_check` on a database that already exists (skip a brand-new empty
file), map a non-`ok` result to `StoreError::Corrupt { component: Database }`
without modifying any file, and let the caller invoke
`quarantine_and_recreate`. One connection round trip on open; the cost is a
cold-start read that R5 already accepts. Proposed for the store owner, with
this review's tests as the acceptance evidence.

## 4. Content Security Policy after WP-7.9

`apps/desktop/src-tauri/tauri.conf.json` ships a strict policy for the built
app (production `csp`, not `null`):

```text
default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline';
img-src 'self' asset: data:; font-src 'self';
connect-src 'self' ipc: http://ipc.localhost;
object-src 'none'; base-uri 'self'; form-action 'none'; frame-ancestors 'none'
```

- No `unsafe-eval`, no inline script, no remote `script`/`style`/`font`/`img`/
  `connect` origin, no `http:`/`https:` script source, no `object`, no framing.
- The only residual is `style-src 'unsafe-inline'`, kept for React style
  attributes and Tauri's injected styles; SPEC-0014 §7 decision 10 records it
  as a documented residual risk, not a 1.0 blocker. A nonce/hash policy is a
  later hardening item.
- `devCsp` adds `http://localhost:1420` and its websocket for the Vite dev
  server only; it is not the built-app policy.
- Capabilities stay narrow (`core:default`, the window/theme setters the shell
  needs, and `dialog:default`); no filesystem or opener scope is granted.
- Tests: `csp_is_not_null_and_allows_no_remote_origin` and
  `csp_allows_no_unsafe_eval_or_inline_script` in
  `apps/desktop/tests/unit/csp.test.ts`. The real-webview matrix check
  (`csp_blocks_a_remote_request_and_eval`) remains a manual WP-7.9 item in the
  maintainer queue; it needs a person and a display, which this lane does not
  have.

**Verdict:** no CSP finding. R57's code half holds; the manual half is
outstanding and already recorded in the conformance audit (A8).

## 5. Asset loading

- **Provisioned runtime and model assets.** `seeky-provision` fetches each file
  from an `https://` source by its pinned SHA-256 (`asset_url`), verifies the
  size and digest (`verify_file`) before the file can be renamed into place,
  stages through `tmp/`, and caches by digest. Tests cover wrong bytes, zeros,
  oversized bodies, and the exact request URL (`download.rs` unit tests).
- **PDFium.** `tools/seeky-pdfium/fetch_pdfium.py` accepts only `https://`
  URLs from `pins.json`, verifies archive and library size and SHA-256, and
  stages atomically; the release checklist pins the library per platform.
- **No model weights or private assets** are committed: the repository hygiene
  test rejects committed weights and Gety paths, and `deny.toml` + `NOTICE.md`
  cover licences.
- **No network in the product search path.** The webview's `connect-src` is
  local, the frontend makes no `fetch`/`WebSocket` call, and provisioning runs
  only on an explicit install/repair action.

**Verdict:** no asset-loading finding. The trust root is the pinned manifest
digest; a compromised CDN cannot substitute bytes without breaking the digest
check.

## 6. WP-8.2 store-hardening evidence produced in this lane

| Test | What it proves |
|---|---|
| `kill_points_around_the_commit_leave_a_consistent_store` | A child process killed before the WAL commit, right after it, or refused by `sqlite_full` reopens with only the resolved submissions, no partial file, no orphan passage, and a clean `quick_check`/`integrity_check`/`foreign_key_check`/FTS check |
| `recovery_after_a_kill_is_idempotent` | Two consecutive opens after a kill converge to the same rows and roots |
| `quick_check_detects_a_truncated_database` | The maintenance integrity gate discriminates a healthy store from a truncated one |
| `idle_maintenance_compacts_without_losing_rows` | `wal_checkpoint(TRUNCATE)` + `VACUUM` reclaim free pages, keep every surviving row and lexical entry, and leave an empty WAL |
| `store-maintenance.py` | The same procedure runs against a real data directory, refuses a missing or in-use store, and reports content-free sizes and counts |

The full accelerated 4,320-minute (72 simulated hours) watcher-churn run
passes on 2026-11-30 after the removal fix: see
[`results/2026-11-30-h1-soak/report.md`](../benchmarks/results/2026-11-30-h1-soak/report.md).
The first full run failed at simulated minute 510 (a removed document came
back); the cause was a stale-snapshot removal racing an in-flight lane commit,
fixed by the atomic `RemovePath` and the `StaleJob` guard. The real wall-clock
72 h run remains a PERF QUEUE item; the accelerated run uses the same code path.

## 7. Findings summary

| ID | Area | Severity | State |
|---|---|---|---|
| F-1 | UNC/network roots are accepted and read over the network | Medium (privacy) | **Closed**: ADR-0052 (D-0147); `add_root`/`index_path` refuse UNC/device prefixes before canonicalizing with `EngineError::NetworkRoot` (`unc_root_is_refused`, `device_root_is_refused`, `index_path_refuses_a_network_root`, `local_root_still_accepted`); mapped drive letters are a known limit |
| F-2 | `RelPath` is unvalidated against `..`/absolute forms | Low (defense in depth) | **Closed**: `RelPath::is_safe_root_relative` rejects empty, `.`/`..`, leading-separator, backslash, and drive/UNC forms; `ingest_change` refuses them with `IndexerError::InvalidRelPath` (`rel_path_rejects_every_root_escape_form`, `watcher_events_cannot_escape_the_root`) |
| F-3 | `Store::open` does not run `quick_check` | Medium (reliability) | **Closed**: `Store::open` runs `PRAGMA quick_check(1)` on an existing database before schema inspection and maps a non-`ok` result to `StoreError::Corrupt { Database }` (`open_refuses_a_truncated_database`) |
| R-1 | `style-src 'unsafe-inline'` residual | Low (documented) | Accepted residual, SPEC-0014 §7 item 10 |
| - | Fuzzing | - | 808,548 executions, 0 findings; R12 budget run still queued |
| - | Dependencies | - | `cargo deny check` green with four approved ignores |
| - | CSP | - | Code half green; manual webview matrix outstanding (already queued) |
| - | Asset loading | - | Digest-pinned HTTPS, size + SHA-256 verified, atomic staging |

## 8. Reproduction

```powershell
# Dependency audit
cargo deny check

# Store hardening + maintenance
cargo test -p seeky-store --test hardening

# Path handling
cargo test -p seeky-engine --test path_handling

# Accelerated soak slice (the 72 h run is the orchestrator's)
cargo test -p seeky-engine --test soak_watcher_churn

# Maintenance against a real, closed data directory
python tools/seeky-bench/scripts/store-maintenance.py --data-dir <data-dir> --full
python tools/seeky-bench/scripts/store-maintenance.py --data-dir <data-dir> --vacuum

# Fuzz session (Windows ASan workaround described in section 1.1)
cd crates/seeky-extract/fuzz
cargo +nightly fuzz run rtf "%TEMP%\seeky-fuzz-h1\corpus-rtf" -- `
  -max_total_time=100 -workers=1 -rss_limit_mb=2048 -print_final_stats=1
```
