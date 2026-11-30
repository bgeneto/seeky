# 2026-11-30 - distribution: per-platform installers and D1

| Field | Value |
|---|---|
| Work package / spec | WP-9.4 (D1 evidence) / [SPEC-0015](../../../specs/SPEC-0015-release-packaging-and-signing.md) R1, R2, R5, R9, R14 (§4.1 matrix, §6.2 D1) |
| Hypothesis | Every installer of the §4.1 matrix, built unsigned on public runners with the pinned PDFium library staged, stays inside D1 (`release.installer_budget_bytes` = 25,000,000 bytes per artifact), so the Windows-only 7.25 MB / 5.07 MB measurement of [2026-11-29](../2026-11-29-distribution/summary.md) generalises to macOS and Linux |
| Gate(s) | D1 (installer size) per artifact. D2 is read-only here and unchanged ([ADR-0037](../../../adr/0037-d2-default-download-350-mb.md), 350,000,000 bytes): D2 caps the first-run provisioned download, not the installer, and is owned by [SPEC-0013](../../../specs/SPEC-0013-provisioning-and-distribution.md) |
| Decision | **D1 passes for five of six artifacts and is missed by the Linux AppImage.** The MSI, NSIS, both DMGs, and the `.deb` are inside D1 with 12.98-16.59 MB of headroom; `Seeky_0.1.0_amd64.AppImage` measures 89,856,504 bytes (3.59x D1) because the Tauri AppImage bundler deploys the app's whole shared-library closure, WebKitGTK included. The miss is reported as a miss; the fix is a packaging decision for the orchestrator (see §4), not a hidden budget change |
| Commit | `9fe4bd4` — the commit the artifacts were built from. This report is committed on top of it, with no source change between the two |
| Config hash | Not applicable: packaging and CI only. No engine, ranking, or evaluation configuration changed, and no `seeky-bench` configuration snapshot is involved |
| Hardware tier | Not a latency run. T1 build hosts: GitHub-hosted `windows-latest` (image `win25-vs2026/20261123.321.1`), `macos-latest` (image `macos26/20261123.0526.1`, arm64 host cross-building x86_64), `ubuntu-24.04` (image `ubuntu24/20261122.23.1`) |

## 1. Setup

**What was added.** `.github/workflows/release-bundles.yml`, a
`workflow_dispatch`-only workflow (never on `push` or `pull_request`) that
builds the unsigned [SPEC-0015 §4.1](../../../specs/SPEC-0015-release-packaging-and-signing.md)
installer matrix on public runners, records the exact byte count and SHA-256 of
every bundle, and uploads each bundle as a workflow artifact:

1. a `plan` job resolves the matrix (the Windows ARM64 entry is opt-in, so the
   job-level opt-in is decided before the matrix exists);
2. one `bundle` job per entry: pinned Rust toolchain, `rustup target add`, Node
   24, Python 3.12, Tauri's Linux system dependencies on Linux, `npm ci`, the
   pinned PDFium fetch plus `--check` (`tools/seeky-pdfium`, `chromium/8179`),
   an assertion that `apps/desktop/src-tauri/resources/models` does not exist,
   then `npm run tauri -- build --ci --target <triple> --bundles <formats>`;
3. a measurement step writes `measure.json` (bytes, SHA-256, D1 verdict,
   signature state, commit, run id, `SOURCE_DATE_EPOCH`, runner image, and
   toolchain versions) and copies the bundles into the upload directory;
4. the D1 assertion step fails the job when any artifact exceeds the budget, and
   the upload runs with `if: always()` so the numbers survive a missed gate;
5. a `summary` job downloads every `measure.json` and prints the D1 table.

**Build matrix used by this run** (the targets are explicit per platform, so the
host-dependent `"targets": []` of `tauri.conf.json` is not relied on):

| Build | Runner | Target triple | Bundles | PDFium pin |
|---|---|---|---|---|
| `windows-x86_64` | `windows-latest` | `x86_64-pc-windows-msvc` | `msi`, `nsis` | `windows-x64` |
| `macos-aarch64` | `macos-latest` | `aarch64-apple-darwin` | `dmg` | `macos-arm64` |
| `macos-x86_64` | `macos-latest` | `x86_64-apple-darwin` | `dmg` | `macos-x64` |
| `linux-x86_64` | `ubuntu-24.04` | `x86_64-unknown-linux-gnu` | `appimage`, `deb` | `linux-x64` |

Windows ARM64 (`aarch64-pc-windows-msvc`, NSIS only) is part of the §4.1 matrix
but stays behind the `include_windows_aarch64` input because its runner path is
unverified; it is not measured here (see §4).

**What the workflow deliberately does not do.** No code signing, no
notarization, no tag, no GitHub release, no upload to a download location, and
no secret (SPEC-0015 R13, R14, R33). Every artifact is declared `unsigned` with
a reason, in the exact `--signatures` shape `tools/seeky-release record`
consumes; [signatures.json](signatures.json) is that declaration and §5 shows it
being validated by the tool's own loader.

**Environment.** One run, one commit, one runner image per platform:

| Run | `46343425644` (<https://github.com/bgeneto/seeky/actions/runs/46343425644>), attempt 1 |
|---|---|
| Rust | `rustc 1.99.1 (58cf8f9c3 2026-10-13)` (pinned `rust-toolchain.toml`) on all four builds |
| Node / npm | `v24.22.3` / `11.19.1` |
| Python | `3.12.16` (Linux), `3.12.10` (Windows, macOS) |
| `SOURCE_DATE_EPOCH` | `1796007069` (commit time, SPEC-0015-R11), recorded per build |
| PDFium | `160.0.8179.0`, archive and library pinned by byte size and SHA-256 in `tools/seeky-pdfium/pins.json` |

**Commands.**

```powershell
gh workflow run release-bundles.yml --ref wp/9.4-distribution
gh run download <run-id> -n release-bundles-summary    # the D1 table below
gh run download <run-id> -n release-bundle-linux-x86_64 # a bundle + measure.json
```

## 2. Results

### D1 per artifact (exact bytes, 25,000,000-byte budget)

| Build | Format | File | Bytes | D1 | Headroom | SHA-256 |
|---|---|---|---:|---|---:|---|
| `linux-x86_64` | `appimage` | `Seeky_0.1.0_amd64.AppImage` | 89,856,504 | **fail** | -64,856,504 | `9528155469639e3984190e1ce7e4aae9947d10476a315b09ffaf467676bfaa21` |
| `linux-x86_64` | `deb` | `Seeky_0.1.0_amd64.deb` | 12,021,262 | pass | 12,978,738 | `57b5bb3cd4557a4223c9c8ae00aebd19d48049d2a1841875f234b86864b98470` |
| `macos-aarch64` | `dmg` | `Seeky_0.1.0_aarch64.dmg` | 10,094,006 | pass | 14,905,994 | `3b88bccb4a9767e39c4f99448a926fa9b4da7d4cd4dfddc1fccb1795dc9d873f` |
| `macos-x86_64` | `dmg` | `Seeky_0.1.0_x64.dmg` | 10,818,142 | pass | 14,181,858 | `b499361ba0979499e156c71007dcf378caa03240b32a39cebd6e46e8c8e67195` |
| `windows-x86_64` | `msi` | `Seeky_0.1.0_x64_en-US.msi` | 11,599,872 | pass | 13,400,128 | `32ac41f615b72a5edc3f86a336d0bcc9851ba17b9b48b0d66d5bbd2fcd6e2005` |
| `windows-x86_64` | `nsis` | `Seeky_0.1.0_x64-setup.exe` | 8,408,055 | pass | 16,591,945 | `a0867461251fcf8c6b885c5ce67e8246c9a94d74ec468ce40a1bc520a1c0ad27` |

Five artifacts, 52,941,337 bytes in total, are inside D1; the AppImage alone is
3.59x the budget. Every digest is the exact file on disk, recomputed from the
uploaded artifact (SPEC-0015-R9), not taken from a bundler report.
[results.json](results.json) is the summary job's machine-readable output for
this table (raw `measure.json` per build is inside each artifact) and
[d1.md](d1.md) is the table as CI printed it.

### Why the AppImage is 89.9 MB

The AppImage extracted on a Linux host (`--appimage-extract`) contains the
application and the **whole GTK/WebKit shared-library closure**:

| Component inside the AppImage | Size |
|---|---:|
| `usr/lib` (deployed libraries, 174 entries) | 251 MB |
| `usr/bin` (the `seeky` binary and `AppRun`) | 19 MB |
| `squashfs-root` total | 271 MB |
| of which `usr/lib/libwebkit2gtk-4.1.so.0` | 91 MB |
| of which `usr/lib/libjavascriptcoregtk-4.1.so.0` | 32 MB |
| of which `usr/lib/libgtk-3.so.0` | 8.0 MB |
| of which `usr/lib/librsvg-2.so.2` | 6.5 MB |

`linuxdeploy`, which Tauri drives for the `appimage` format, deploys the binary's
dependency closure and therefore copies WebKitGTK, JavaScriptCore, GTK 3,
librsvg, ICU, and the rest (the directory also holds unversioned and versioned
copies of the same library). The `.deb` declares those as `Depends`
(`libwebkit2gtk-4.1-0`, `libgtk-3-0`, SPEC-0015-R6) and stays at 12.0 MB.
The application payload is the same in both formats, so the 77.8 MB difference
is bundled system libraries, not Seeky.

### Cross-check against the earlier Windows measurement

[2026-11-29-distribution](../2026-11-29-distribution/summary.md) measured
7,254,016 B (MSI) / 5,073,611 B (NSIS) **without** PDFium, and the WP-9.1
measurement with PDFium recorded 11,186,176 B / 8,123,921 B. This run measures
11,599,872 B / 8,408,055 B on a newer tree: the PDFium delta and the format
ranking are unchanged, and the small growth is code and runner-image drift, not
a packaging regression.

A pair of runs on the same source tree (`46339727039` and `46341941882`, which
differ only in this workflow file) produced 11,530,240 B / 8,367,612 B,
10,033,469 B, 10,749,236 B, 11,931,822 B, and 89,528,824 B: the same order and
the same AppImage miss. Three artifacts had byte-identical sizes across that pair
(MSI, `.deb`, AppImage) while NSIS grew by 3,000 B and the DMGs by 13 B and
23 B. That pair is **not** a rebuild comparison — each commit carries its own
`SOURCE_DATE_EPOCH`, so a difference cannot be attributed to the bundler alone
(SPEC-0015-R11 stays open, see §4).

## 3. Analysis

- The macOS and Windows artifacts are comfortable: the largest is 11.6 MB, and
  even the DMG, which carries the whole `.app` bundle, stays 14.2 MB below the
  budget. This confirms the prediction that bundling PDFium (7.6-8.3 MB
  uncompressed on these platforms, about 3-4 MB compressed) keeps D1 met.
- The AppImage miss is structural and format-specific, not a code-size problem:
  the same binary and resources produce a 12.0 MB `.deb`. Any fix must change
  what the AppImage *contains*, not what Seeky *is*.
- `webviewInstallMode: skip` on Windows and the macOS "WKWebView ships with the
  OS" rule (R6) are what keep those formats small; the AppImage is the only
  format in the matrix that silently switches to bundling the browser engine.
- Threats to validity:
  - one run per build (attempt 1); no same-commit rebuild comparison yet, so the
    R11 reproducibility verdict is unmeasured;
  - the Linux artifacts were built on `ubuntu-24.04`, which raises the binary's
    glibc floor above the provisional "Ubuntu 22.04, glibc 2.35" minimum of
    §4.1; an earlier run of this workflow on `ubuntu-22.04` built both formats
    successfully, so the declared minimum is buildable — the release must pin
    that image (or the §4.1 row changes by ADR);
  - `macos-x86_64` is a cross-build on an arm64 runner; it runs on x86_64 only
    after the clean-VM check (§6.4 item 6, `[human]`), which is out of scope;
  - the artifacts are unsigned, so nothing here says anything about
    Authenticode, Developer ID, notarization, or stapling;
  - installer bytes are not D2 and say nothing about the first-run download.

## 4. Decision and follow-ups

- **D1: pass on Windows x86_64 (MSI, NSIS), macOS aarch64 and x86_64 (DMG), and
  Linux x86_64 (`.deb`); miss on Linux x86_64 (AppImage), reported above with its
  measured bytes and digest.** The GA gate (WP-9.4) cannot close with the
  AppImage in this shape.
- Options for the AppImage, in order of preference (all need an owner decision
  and, for the first two, an ADR — this worker must not change a locked budget
  or the §4.1 matrix):
  1. **Exclude the system libraries from the AppImage** (`linuxdeploy`
     `--exclude-library` for WebKitGTK/JavaScriptCore/GTK, or the Tauri
     equivalent) and declare them as runtime dependencies exactly as the `.deb`
     does. The AppImage then holds Seeky plus PDFium, about 12-13 MB, and D1 is
     met. This changes the "AppImage is self-contained" assumption, so R6 and
     the notes must say the AppImage needs WebKitGTK 4.1 and GTK 3 like the
     `.deb`.
  2. **Drop the AppImage from the matrix** (R1 change; the `.deb` remains the
     Linux download). Loses the distro-agnostic single file.
  3. **A per-format D1 exception** for the AppImage — a locked-budget change,
     so an ADR, and the honest statement that the Linux AppImage ships an
     engine-sized payload.
- Windows ARM64 NSIS stays unmeasured; adding it needs a verified
  `windows-11-arm` runner path and the clean-VM check first.
- SPEC-0015-R11 (rebuild equality) still needs two builds of **one commit in one
  image**; dispatching this workflow twice on the same commit produces exactly
  that pair and is the cheapest next step.
- The publishing `release.yml` of §4.2/§6.4 remains a maintainer step (R33);
  this workflow only produces artifacts and evidence.
- D2 is untouched: 350,000,000 bytes per ADR-0037, measured by SPEC-0013 and not
  by an installer size.

## 5. Reproduction

```powershell
# 1. Build and measure (workflow_dispatch only, ~20 min for four builds)
gh workflow run release-bundles.yml --ref wp/9.4-distribution
gh run list --workflow release-bundles.yml --limit 1

# 2. The D1 table the summary job prints, and the raw numbers
gh run download <run-id> -n release-bundles-summary -D out/summary
gh run download <run-id> -n release-bundle-windows-x86_64 -D out/win
#    every artifact directory holds the bundle, its .sha256, and measure.json

# 3. The AppImage contents (Linux host; no FUSE needed)
./Seeky_0.1.0_amd64.AppImage --appimage-extract
du -sh squashfs-root squashfs-root/usr/lib squashfs-root/usr/bin
du -sh squashfs-root/usr/lib/libwebkit2gtk-4.1.so.0
```

The uploaded artifacts expire after 14 days; the byte counts and digests above
are the durable record. `measure.json` per build also carries the commit, run
id, `SOURCE_DATE_EPOCH`, runner image label and version, and the Rust/Node/npm/
Python versions, which is what the `builds[]` provenance of a release record
needs (SPEC-0015-R10).

The target list the workflow passes is the one the repository configures, not a
host default (SPEC-0015-R1). The three platform configs Tauri merges into
`tauri.conf.json` (whose own list is empty) are the authority, and the CLI
confirms them on the build host:

```powershell
# tauri.windows.conf.json -> "targets": ["msi", "nsis"]
# tauri.macos.conf.json   -> "targets": ["dmg"]
# tauri.linux.conf.json   -> "targets": ["appimage", "deb"]
cargo tauri build --help   # on Windows: --bundles [possible values: msi, nsis]
```

The unsigned declaration in [signatures.json](signatures.json) is validated by
`tools/seeky-release` itself (its own loader, not a re-implementation):

```bash
python - <<'PY'
import json, sys
from pathlib import Path

sys.path.insert(0, "tools/seeky-release")
import seeky_release as sr

config = sr.load_config(Path("tools/seeky-release/release.config.json"))
artifacts = [
    {"build": "windows-x86_64", "format": "msi", "file": "Seeky_0.1.0_x64_en-US.msi"},
    {"build": "windows-x86_64", "format": "nsis", "file": "Seeky_0.1.0_x64-setup.exe"},
    {"build": "macos-aarch64", "format": "dmg", "file": "Seeky_0.1.0_aarch64.dmg"},
    {"build": "macos-x86_64", "format": "dmg", "file": "Seeky_0.1.0_x64.dmg"},
    {"build": "linux-x86_64", "format": "deb", "file": "Seeky_0.1.0_amd64.deb"},
    {"build": "linux-x86_64", "format": "appimage", "file": "Seeky_0.1.0_amd64.AppImage"},
]
decl = json.loads(
    Path("docs/benchmarks/results/2026-11-30-distribution/signatures.json").read_text(
        encoding="utf-8"
    )
)
blocks, warnings, date = sr.load_signatures(decl, artifacts=artifacts, config=config)
print(json.dumps(blocks, indent=2, sort_keys=True))
print("warnings:", warnings, "release_date:", date)
PY
```

It prints an `unsigned` block with the recorded reason for all six artifacts, no
warning, and `release_date: 2026-11-30`. Nothing in this run read, generated, or
needed a key, certificate, or secret.
