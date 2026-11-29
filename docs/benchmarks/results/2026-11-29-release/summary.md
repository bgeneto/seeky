# 2026-11-29 - release: installer matrix, artifact identity, and D1

| Field | Value |
|---|---|
| Work package / spec | WP-9.1 / [SPEC-0015](../../../specs/SPEC-0015-release-packaging-and-signing.md) R1-R16 |
| Hypothesis | Making the bundle targets explicit per platform and bundling the notices document plus the pinned PDFium library (SPEC-0013-R24) still fits D1 (<= 25,000,000 bytes per artifact), and the release record can describe every artifact, build, and signature state without a key, a certificate, a host path, or a timestamp. |
| Gate(s) | D1 (installer size, SPEC-0015 section 6.2, per artifact); rebuild equality (reported as `not_run` here, measured by CI only) |
| Decision | Adopt. Windows x86_64 MSI and NSIS are measured **with PDFium and the notice inside** and both pass D1 with headroom; the per-platform bundle targets produce exactly the matrix formats and nothing else. macOS and Linux artifacts are **not measured here** (no pinned runner on this machine) and stay open for the Windows-only claim. |
| Commit | This commit (the report ships with the change) |
| Config hash | Not applicable: packaging and release tooling only, no engine, ranking, or evaluation configuration changed. The release record's `config_hash` is the evaluation snapshot digest (SPEC-0003 R16), not this report's subject. |
| Hardware tier | T1 (x86_64 Windows 11 build host); not a latency measurement |

## 1. Setup

**What changed.**

1. `apps/desktop/src-tauri/tauri.conf.json` no longer carries a `version`
   literal (Tauri falls back to `Cargo.toml`, so `[workspace.package] version`
   is the single source, R8), sets `bundle.targets: []` (bundle nothing on an
   unlisted host) and adds the publisher/category/description metadata.
2. `tauri.windows.conf.json`, `tauri.macos.conf.json`, and
   `tauri.linux.conf.json` name the matrix targets explicitly: `msi,nsis`;
   `dmg`; `appimage,deb` (R1). Windows sets
   `webviewInstallMode: {"type": "skip"}` so the installer never downloads
   WebView2 (R3), and NSIS installs per user (R4). macOS sets
   `minimumSystemVersion: 12.0`; Linux sets the `.deb` `Depends` to
   `libwebkit2gtk-4.1-0, libgtk-3-0` (R6).
3. `bundle.resources` lists only `resources/pdfium`: the PDFium notice (in
   git) and the library staged at packaging time (never committed).
   `src-tauri/.gitignore` keeps the three library names out of git.
4. `tools/seeky-release/` is new: `record` writes `release.json` (schema 1) and
   `SHA256SUMS`; `rebuild` classifies a two-build comparison. Both are offline,
   stdlib only, never shipped, and carry no key, certificate, or host path
   (R7-R16).
5. Signing stays a maintainer step: the tool takes **signature states** only
   (`unsigned` with a reason, or `signed` with kind, public identity,
   timestamped, and macOS notarized + stapled), holds no key material, and
   fails an unknown or absent state (R14, R16).

**Pinned PDFium** (SPEC-0013-R24, SPEC-0015-R2):

| Field | Value |
|---|---|
| Upstream tag | `chromium/8179` (`MAJOR=160 MINOR=0 BUILD=8179 PATCH=0`) |
| Archive | `pdfium-win-x64.tgz`, 4,046,589 bytes |
| Archive SHA-256 | `836a77c9053f624839c66010cddea7b675628a36b8831d2330178bb169d241b6` |
| Staged library | `pdfium.dll`, 7,849,984 bytes |
| Library SHA-256 | `b9324fe77556753e24443b8ff1d03b39a3aa01ccd6e56e7debb82922438e8965` |
| Licence | PDFium BSD-3-Clause; `pdfium-binaries` scripts Apache-2.0 (ADR-0022) |

**Environment.**

| Field | Value |
|---|---|
| OS | Windows 11 Pro 10.0.26200 |
| CPU | Intel Core Ultra 7 265KF, 20 cores / 20 threads |
| Rust | `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, `x86_64-pc-windows-msvc` |
| Node / npm | 26.13.1 / 12.2.3 |
| Python | 3.15.0 (tool only; CI pins 3.12) |
| Tauri CLI | `@tauri-apps/cli` 2.x, Tauri 2.12.7, `tauri-build` 2.7.6 |
| Profile | release (`lto = true`, `codegen-units = 1`, `strip = true`) |

**Command** (from `apps/desktop`, with `SOURCE_DATE_EPOCH` set from the commit
time, R11):

```powershell
$env:SOURCE_DATE_EPOCH = git log -1 --format=%ct   # 1795968859
npm run tauri build
```

`npm run tauri build` runs `npm run build` (tsc + vite, `dist/` = 308,399
bytes) and bundles the two Windows formats. The bundle output lands in the
workspace `target/release/bundle/<format>/`.

**Measured artifacts.**

| Artifact | Bytes | SHA-256 |
|---|---:|---|
| `Seeky_0.1.0_x64_en-US.msi` | 11,186,176 | `e377654f6bb8d770ec06856200156a98508a27de9fb9063f0ae6caf60f2e32e5` |
| `Seeky_0.1.0_x64-setup.exe` (NSIS) | 8,123,921 | `23873783b1611dce5a3ec309968f238aac656275f741e725d9c5f21e2e50d2b9` |

**Payload detail** (uncompressed, inside the installer):

| Component | Bytes |
|---|---:|
| `seeky.exe` (release, stripped) | 18,868,736 |
| web assets (`dist/`, 3 files) | 308,399 |
| `resources/pdfium/NOTICE.txt` | 1,448 |
| `resources/pdfium/pdfium.dll` | 7,849,984 |
| **payload total** | **27,028,567** |

## 2. Results

### D1 (per artifact, exact on-disk bytes)

| Artifact | Bytes | D1 (<= 25,000,000) | Headroom |
|---|---:|---|---:|
| `Seeky_0.1.0_x64_en-US.msi` | 11,186,176 | **pass** | 13,813,824 |
| `Seeky_0.1.0_x64-setup.exe` | 8,123,921 | **pass** | 16,876,079 |

PDFium is inside both artifacts: the MSI file table names `NOTICE.txt` and
`pdfium.dll`; the NSIS installers are fully compressed, so presence is
established by the size delta below rather than by a byte scan.

**Delta against the PDFium-free WP-6.4 measurement** (same host, same
toolchain, same command):

| Artifact | WP-6.4 | Now | Delta |
|---|---:|---:|---:|
| MSI | 7,254,016 | 11,186,176 | +3,932,160 |
| NSIS | 5,073,611 | 8,123,921 | +3,050,310 |

The 7,849,984-byte DLL compresses to 3.93 MB (MSI) and 3.05 MB (NSIS), so the
remaining D1 headroom is still 13.8 MB (MSI) and 16.9 MB (NSIS).

### Matrix coverage

| Build | Target | Formats | Measured here |
|---|---|---|---|
| `windows-x86_64` | `x86_64-pc-windows-msvc` | MSI, NSIS | yes |
| `windows-aarch64` | `aarch64-pc-windows-msvc` | NSIS | no (pinned runner) |
| `macos-aarch64` | `aarch64-apple-darwin` | DMG | no (pinned runner) |
| `macos-x86_64` | `x86_64-apple-darwin` | DMG | no (pinned runner) |
| `linux-x86_64` | `x86_64-unknown-linux-gnu` | AppImage, deb | no (pinned runner) |

### Rebuild equality

Not measured here: one build ran. The recorded status is therefore
`not_run`, never `reproduced` (SPEC-0015 R11, R28). The release workflow builds
the same commit twice in one pinned image, runs `seeky-release rebuild`, and
either records `reproduced` or declares each difference with its cause.

## 3. Analysis

- **D1 is met on Windows with the dependency that mattered.** The pre-PDFium
  measurement left 17.7 MB of MSI headroom; bundling the 7.85 MB library costs
  3.93 MB compressed, so the MSI keeps 13.8 MB. There is no rounding in that
  number: it is the exact file size of the produced artifact.
- **The MSI is 3.06 MB larger than NSIS** because WiX adds its catalog,
  summary information, and per-component metadata; the payload is identical.
- **Explicit targets are what make this reproducible.** `targets: []` in the
  shared configuration plus one platform file per OS means a host can only
  produce the formats the matrix names. The build produced exactly two
  bundles, confirming the platform merge and that no host-dependent `all`
  remains.
- **WebView2 stays an operating-system prerequisite** (SPEC-0015 Q1): the
  bootstrapper would need the network at install time, which R3 forbids and a
  fixed-version runtime (~150 MB) would break D1. The clean-VM check remains
  `[human]`; if a supported Windows image lacks the Evergreen runtime, the
  honest outcome is an install that fails with an actionable message, not a
  download.
- **Threats to validity.** One host, one toolchain, one run. MSI/NSIS
  compression is stable across runs on the same WiX/NSIS versions, but
  byte-identical output across bundler versions is not claimed (SPEC-0015 Q2).
  macOS and Linux figures are unknown until the pinned runners build them, and
  they are different bundlers with different compression.

## 4. Decision and follow-ups

Adopt. D1 is measured and met for the Windows x86_64 MSI and NSIS artifacts
with PDFium and the notices document inside, and the bundle configuration now
names the matrix explicitly. The release record and checksum list are produced
by `tools/seeky-release` and refuse an artifact outside the matrix, a missing
digest, an incomplete provenance block, an undeclared rebuild difference, and
an undeclared or invented signature state.

Follow-ups:

- macOS (Developer ID, notarization) and Linux artifacts need the pinned
  runners; their D1 rows stay unmeasured until the release workflow runs.
- The install/first-run/upgrade/uninstall checks on the oldest supported OS of
  each platform are `[human]` (SPEC-0015 section 6.4 items 6-8).
- The release-trust helper (`seeky-provision` `keys`/`verify`, SPEC-0015
  section 4.9) is a provision-owned addition (Q11); until it lands, the record
  consumes a build-emitted `trusted-keys.json` and the checklist cannot verify
  a manifest.
- D2 remains missed per SPEC-0013 section 6.2; this report neither reopens nor
  hides it.

## 5. Reproduction

1. Stage the pinned library: download `pdfium-win-x64.tgz` for `chromium/8179`
   from `bblanchon/pdfium-binaries`, verify the archive SHA-256 above, and copy
   `bin/pdfium.dll` to `apps/desktop/src-tauri/resources/pdfium/pdfium.dll`.
2. From `apps/desktop`, set `SOURCE_DATE_EPOCH` to the commit time and run
   `npm run tauri build`.
3. Measure `target/release/bundle/msi/Seeky_0.1.0_x64_en-US.msi` and
   `target/release/bundle/nsis/Seeky_0.1.0_x64-setup.exe` with exact bytes and
   SHA-256 (the tool's `sha256_file`, not the platform `sha256sum`, which would
   add a binary marker to the release list).
4. Collect each build entry's bundles and staged library into the layout of
   `tools/seeky-release/README.md` and run
   `python tools/seeky-release/seeky_release.py record ...` to emit
   `release.json` and `SHA256SUMS`.

Raw installer binaries are not committed; the digests above identify them.
