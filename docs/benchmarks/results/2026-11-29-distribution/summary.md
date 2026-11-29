# 2026-11-29 - distribution: Gety removal, bundled IR removal, and D1

| Field | Value |
|---|---|
| Work package / spec | WP-6.4 / [SPEC-0013](../../../specs/SPEC-0013-provisioning-and-distribution.md) R22-R24 |
| Hypothesis | Removing the bundled OpenVINO IR and the dependency on another application's installation shrinks the installer payload by about 119.3 MB (pre-compression) and keeps D1 (installer ≤ 25 MB) satisfied, with PDFium as the only remaining Tier-0 native library to bundle |
| Gate(s) | D1 (installer size; SPEC-0013 6.2, SPEC-0015 6.2: ≤ 25,000,000 bytes per artifact) |
| Decision | Adopt the removal. D1 is **provisionally met** by the measured artifacts; the final D1 verification stays with WP-9.4 / SPEC-0015 because the PDFium library itself is bundled at packaging time and is not yet present in this measurement |
| Commit | This commit (the report ships with the change) |
| Config hash | Ranking and engine config unchanged |
| Hardware tier | Not a latency run. Build host: Windows 11 x64, MSVC 19.51, `rust-toolchain.toml` pinned toolchain, release profile (`lto = true`, `codegen-units = 1`, `strip = true`) |

## 1. Setup

**What changed.**

1. `apps/desktop/src-tauri/resources/models/` (the `gety-embed-v0` OpenVINO IR:
   `model.xml` 689,144 B + `model.bin` 118,572,517 B = **119,261,661 B**) is
   removed, and `tauri.conf.json` no longer lists it as a bundle resource.
2. The `*.bin` / `*.onnx` Git LFS rules are gone; only the pre-existing
   extraction fuzz-corpus blobs stay LFS-tracked so existing clones resolve.
3. Every runtime, model, and tokenizer path is provisioned or named by a
   debug-only development override; the `%LOCALAPPDATA%\Gety` and
   `%APPDATA%\ai.gety` discovery is removed.
4. PDFium moves to the installer path: it is resolved from
   `<resource-dir>/resources/pdfium/<library>` and never from `PATH` or another
   installation (SPEC-0013-R24). The repository ships its notice, not the
   library.

**Measured artifacts** (Tauri 2 bundling, `npm run tauri -- build`):

| Artifact | Bytes | D1 (≤ 25,000,000) | Headroom |
|---|---:|---|---:|
| `Seeky_0.1.0_x64_en-US.msi` | 7,254,016 | pass | 17,745,984 |
| `Seeky_0.1.0_x64-setup.exe` (NSIS) | 5,073,611 | pass | 19,926,389 |

**Payload detail** (uncompressed, before bundling):

| Component | Bytes |
|---|---:|
| `seeky.exe` (release, stripped) | 18,786,816 |
| web assets (`dist/`, 4 files) | 308,399 |
| bundled resource: `resources/pdfium/NOTICE.txt` | 1,448 |
| **payload total** | **19,096,663** |

## 2. Results

- The removed payload is 119,261,661 B of model weights/IR; the installer no
  longer carries any model, and the whole pre-compression payload is now
  19.1 MB — 6.2x smaller than the removed IR alone.
- Both installer formats are far inside D1 with the D1 measurement taken
  without PDFium. The remaining risk is the PDFium shared library (about 9-12 MB
  uncompressed for the pinned Chromium/8179 Windows x64 build), which
  compresses in both formats; the smallest headroom (17.7 MB on the MSI) is the
  number to watch.

## 3. Analysis

- The large win is structural, not a build-flag change: no model weights are
  committed, so the installer cannot regress to ~120 MB through a repository
  payload.
- D1 is not final here. The PDFium library is deliberately not committed
  (SPEC-0013-R23) and is placed in `apps/desktop/src-tauri/resources/pdfium/`
  by the packaging work package; the notice bundled today is the placeholder
  the packaging step extends. WP-9.4 / SPEC-0015 must re-measure both artifacts
  with PDFium, the icons, the notices document, and any updater payload present.
- Threats to validity: one platform (Windows x64), one toolchain, and the
  Electron/WebView2 runtime is not part of either artifact (as designed).
  macOS and Linux artifacts must be measured by WP-9.4.

## 4. Decision and follow-ups

- D1: **provisional pass** on Windows x64 without PDFium; final verification in
  WP-9.4 / SPEC-0015 with PDFium bundled.
- Follow-up: WP-9.4 records the per-platform D1 table; if a platform exceeds
  25,000,000 bytes with PDFium, that is a reported miss, not a hidden one
  (SPEC-0013-R28).

## 5. Reproduction

From `apps/desktop` on Windows x64:

```powershell
npm install
npm run tauri -- build
Get-ChildItem ..\..\target\release\bundle\msi\*.msi, ..\..\target\release\bundle\nsis\*.exe |
  Select-Object Name, Length
```

The pre-change size is not reproducible from this tree (the IR is deleted); the
removed payload's byte count is the exact size of the two deleted LFS-tracked
files, recorded in the table above.
