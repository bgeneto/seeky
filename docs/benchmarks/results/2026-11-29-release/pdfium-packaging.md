# 2026-11-29 - release: pinned PDFium for the installer (D1 delta)

| Field | Value |
|---|---|
| Work package / spec | WP-6.4 remainder (PDFium in the installer) / [SPEC-0013](../../../specs/SPEC-0013-provisioning-and-distribution.md) R24, R22; [SPEC-0015](../../../specs/SPEC-0015-release-packaging-and-signing.md) R2, R5, R26 |
| Hypothesis | One pinned, verified fetch of the PDFium shared library per platform - staged into `apps/desktop/src-tauri/resources/pdfium/`, the directory the bundle ships and the engine resolves by absolute path - costs about 3-4 MB compressed per installer, so D1 (<= 25,000,000 bytes per artifact) keeps its headroom, and the payload is reproducible from pins rather than from a developer's manual download. |
| Gate(s) | D1 (installer size, SPEC-0015 section 6.2, per artifact). The delta was measured on Windows x86_64 and estimated per platform; the absolute macOS and Linux artifact sizes stay unmeasured until the pinned runners build them. |
| Decision | Adopt. The fetch is pinned (archive and extracted library, byte size and SHA-256), no binary is committed, and the Windows D1 measurement already proves the bundled artifact fits with 13.8 MB (MSI) / 16.9 MB (NSIS) of headroom. |
| Commit | This commit (the report ships with the change) |
| Config hash | Not applicable: packaging and tooling only; no engine, ranking, or evaluation configuration changed. |
| Hardware tier | T1 (x86_64 Windows 11 build host) for the measured Windows delta; not a latency measurement |

## 1. Setup

**What changed.**

1. `tools/seeky-pdfium/` is new: `pins.json` (schema 1) pins the upstream
   release and, per target, the archive **and** the extracted library by byte
   size and SHA-256; `fetch_pdfium.py` downloads one pinned `https://` URL,
   verifies size and digest, re-verifies a cache hit, reads only the named
   archive member, verifies the extracted bytes, and atomically renames the
   library into `apps/desktop/src-tauri/resources/pdfium/`. Stdlib Python,
   internal tooling, never a workspace member, never shipped (ADR-0008).
2. The staging directory is exactly what `tauri.conf.json` already lists as
   `bundle.resources: ["resources/pdfium"]` and what
   `crates/seeky-engine` resolves as `<resource-dir>/resources/pdfium/<library>`
   (SPEC-0013-R24). `src-tauri/.gitignore` keeps the three library names out of
   git; only `NOTICE.txt` is committed.
3. `--dry-run` prints the plan (version, sizes, digests) and touches nothing;
   `--check` verifies a staged library and exits `1` when it is missing or
   stale; `--json` emits one canonical document for a CI assertion. A
   `tools/seeky-release` build id (`windows-x86_64`, `macos-aarch64`, ...) is
   accepted as a target alias so one matrix value names the same platform in
   both tools.
4. Absent is a supported state, not a crash: with no staged library the bundle
   ships no PDFium, filename and lexical search keep working, PDF extraction
   reports the typed `Unsupported` error, and `seeky-release record` refuses a
   build entry whose `pdfium/<library>` is missing - so a release cannot
   silently drop PDF extraction.

**Pinned release** (`tools/seeky-pdfium/pins.json`):

| Field | Value |
|---|---|
| Upstream | `bblanchon/pdfium-binaries`, tag `chromium/8179` |
| Release name | PDFium 160.0.8179.0 (`MAJOR=160 MINOR=0 BUILD=8179 PATCH=0`) |
| Licence | PDFium BSD-3-Clause; `pdfium-binaries` scripts Apache-2.0 (ADR-0022) |
| Notice | `apps/desktop/src-tauri/resources/pdfium/NOTICE.txt` (committed) |

| Target | Archive | Archive bytes | Archive SHA-256 | Library | Library bytes | Library SHA-256 |
|---|---|---:|---|---|---:|---|
| `windows-x64` | `pdfium-win-x64.tgz` | 4,046,589 | `836a77c9053f624839c66010cddea7b675628a36b8831d2330178bb169d241b6` | `pdfium.dll` | 7,849,984 | `b9324fe77556753e24443b8ff1d03b39a3aa01ccd6e56e7debb82922438e8965` |
| `windows-arm64` | `pdfium-win-arm64.tgz` | 3,738,799 | `9c659bf0cd9bdefcbf7ec0e4b1675c2961e0fdfd4ce097b411efd9742832fe06` | `pdfium.dll` | 7,073,280 | `c46794087ccaa8023e7960743482820140341bf3a7a1650dec33d2af0619a114` |
| `macos-arm64` | `pdfium-mac-arm64.tgz` | 3,643,140 | `44b7c6f55dd33454d0909728bd0adf6c86a8e141b36f07a6b6f50e228e1dfb46` | `libpdfium.dylib` | 7,579,216 | `fa68216ccec6dbdd3b9f46d7a8c921ebfdf942dd542c8f816738b87fcd0018b8` |
| `macos-x64` | `pdfium-mac-x64.tgz` | 3,873,695 | `b29bbfe37efcad5b443fa3556c0485ec96fc1992d5b19d84df49d48fbed1d0d2` | `libpdfium.dylib` | 8,044,624 | `8e88cab152d9ea18c1d59135ecfca2e3235ddb896c1c564cd720f9a6f08c67fc` |
| `linux-x64` | `pdfium-linux-x64.tgz` | 3,953,118 | `b4766a6bf2856efbcc6c3cc7d6ae9022bdc6bb36ddc1acdd92d1f1873f773f4b` | `libpdfium.so` | 8,283,704 | `2132a56ef078b6f27ba38849ac7ea13cac80f808e9f054dc5a8450075397a393` |

Archive digests are the upstream ones (GitHub publishes a SHA-256 per release
asset); the extracted-library digests were measured from those archives, and
the `windows-x64` library pair is the payload of the WP-9.1 measurement in
[`summary.md`](summary.md). Both are pinned, so a re-tagged archive and an
archive that packages a different library than the reviewed one are refused.

**Environment.**

| Field | Value |
|---|---|
| OS | Windows 11 Pro 10.0.26200 |
| Python | 3.15.0 (tool only; CI pins 3.12) |
| Tool | `tools/seeky-pdfium` at this commit |
| Network | one `GET` per archive, `https://github.com/bblanchon/pdfium-binaries` only |
| Cache | `target/pdfium-cache` (build output; re-hashed on every run) |

**Commands.**

```powershell
# The reproducibility check of this report
python tools/seeky-pdfium/fetch_pdfium.py --all --dry-run --json
python -m unittest discover -s tools/seeky-pdfium/tests

# The measured end-to-end run (staged outside the repository, then into it before a bundle)
python tools/seeky-pdfium/fetch_pdfium.py --target windows-x64 --dest <stage> --cache <cache>
```

The end-to-end run downloaded `pdfium-win-x64.tgz`, verified
`836a77c9...d241b6`, extracted and verified
`b9324fe7...e8965` (7,849,984 bytes), staged it, re-ran from the cache without
a download, and re-downloaded after the cache file was corrupted.

## 2. Results

### D1 measured on Windows x86_64

From [`summary.md`](summary.md) (same host, same toolchain, same command; the
PDFium-free WP-6.4 build versus the build with the library and the notice
inside):

| Artifact | Without PDFium | With PDFium | Delta | D1 (<= 25,000,000) | Headroom |
|---|---:|---:|---:|---|---:|
| `Seeky_0.1.0_x64_en-US.msi` | 7,254,016 | 11,186,176 | +3,932,160 | **pass** | 13,813,824 |
| `Seeky_0.1.0_x64-setup.exe` (NSIS) | 5,073,611 | 8,123,921 | +3,050,310 | **pass** | 16,876,079 |

The 7,849,984-byte library compresses to 3.93 MB in the MSI and 3.05 MB in the
NSIS installer, i.e. compressed ratios of 0.5009 and 0.3886.

### D1 expected delta per platform

macOS and Linux artifacts are not measured here (no pinned runner on this
machine; SPEC-0015 section 6.2 leaves them to the release workflow). The
expected delta is the library's compressed contribution, bounded by the two
measured Windows ratios - NSIS is the lower bound, MSI the upper bound. It is
an **estimate**, labelled as such, never a D1 verdict for those platforms:

| Target | Library bytes | Expected delta low (NSIS ratio 0.3886) | Expected delta high (MSI ratio 0.5009) | Expected delta |
|---|---:|---:|---:|---|
| `windows-x64` | 7,849,984 | 3,050,310 | 3,932,160 | **measured** (above) |
| `windows-arm64` | 7,073,280 | 2,748,502 | 3,543,099 | ~2.75-3.54 MB |
| `macos-arm64` | 7,579,216 | 2,945,096 | 3,796,529 | ~2.95-3.80 MB |
| `macos-x64` | 8,044,624 | 3,125,942 | 4,029,658 | ~3.13-4.03 MB |
| `linux-x64` | 8,283,704 | 3,218,843 | 4,149,416 | ~3.22-4.15 MB |

So the expected D1 delta is **about 3-4 MB compressed per platform**, and up to
about 4.15 MB for the largest (Linux) library. The measured Windows artifacts
keep 13.8-16.9 MB of D1 headroom after bundling.

### Payload accounting

| Component | Bytes |
|---|---:|
| `pdfium.dll` (Windows x64, uncompressed) | 7,849,984 |
| `NOTICE.txt` (committed, shipped) | 1,448 |
| Archive download (build-time only, not shipped) | 4,046,589 |
| Archive in the build cache after the fetch | 4,046,589 |

The archive is build input; only the library and the notice reach the
installer.

## 3. Analysis

- **The cost is real but small relative to D1.** PDFium is the one Tier-0
  extractor the product cannot provision: lexical search must work before any
  network asset exists (SPEC-0013-R24, ADR-0018). Bundling it costs ~3-4 MB of
  compressed installer against a 25 MB ceiling, and the measured Windows
  headroom is 13.8 MB (MSI) / 16.9 MB (NSIS).
- **A pin is not a version string.** Pinning only `chromium/8179` would accept
  whatever the tag served next; pinning the archive digest rejects a swapped
  upload, and pinning the extracted library rejects an archive that is
  correctly signed but packages a different build. Both are checked before the
  bytes reach the bundle, and the cache is re-hashed so a restored CI cache is
  never trusted on existence.
- **The tool cannot drift from the app.** The staging path is the bundled
  resource path, and the engine resolves that path by absolute path - never
  `PATH`, the current directory, or another installation (SPEC-0013-R22). The
  tests read the real `tauri.conf.json`, the real `.gitignore`, and the release
  tool's `release.config.json` version, so a rename or a re-pin that forgets a
  consumer fails a test instead of a release.
- **Absence stays honest.** No library means no PDF extraction, not a panic and
  not a silent dependency on the build host: the typed `Unsupported` error is
  the behavior, and `seeky-release record` refuses a build entry without its
  staged library.
- **Reproducibility.** Same pins and same cache hit produce the same staged
  bytes; the archive is fetched once per pinned digest. Installer-level
  determinism is unchanged from WP-9.1 (SPEC-0015 Q2) and is not claimed here.
- **Threats to validity.** The per-platform deltas are extrapolations from two
  Windows bundlers (MSI/NSIS) and are not a measurement of DMG, AppImage, or
  `.deb` compression; a macOS or Linux artifact could compress differently. The
  absolute artifact sizes for macOS, Linux, and Windows ARM64 stay unmeasured
  until a pinned runner builds them, so only the Windows x86_64 D1 verdict is
  evidence.

## 4. Decision and follow-ups

Adopt. PDFium is fetched from one pinned release, verified twice (archive and
library), and staged into the bundled resource directory by a stdlib tool whose
failure modes are typed; the Windows x86_64 installers still fit D1 with the
library inside, and the expected per-platform delta is ~3-4 MB.

Follow-ups:

- Measure D1 for macOS (DMG), Linux (AppImage, `.deb`), and Windows ARM64 on the
  pinned runners; replace the estimates with exact byte counts in the release
  record (SPEC-0015 R5).
- The CI step text is proposed in
  [`tools/seeky-pdfium/README.md`](../../../tools/seeky-pdfium/README.md); it is
  not applied here because `.github/` belongs to the orchestrator.
- The CVE review required by SPEC-0015-R26 records this version's review date
  and open advisories; the pinned version makes that review refer to exact
  bytes.

## 5. Reproduction

1. `python tools/seeky-pdfium/fetch_pdfium.py --all --dry-run --json` prints
   every pin; nothing is downloaded.
2. `python tools/seeky-pdfium/fetch_pdfium.py --host` (or `--target`) downloads
   only if the cache misses, verifies the archive digest, extracts and verifies
   the library digest, and renames it into
   `apps/desktop/src-tauri/resources/pdfium/`.
3. `python tools/seeky-pdfium/fetch_pdfium.py --host --check` reports `ok` with
   the exact bytes and digest, or exits `1` when the staged library is missing
   or stale.
4. From `apps/desktop`, with `SOURCE_DATE_EPOCH` set from the commit time, run
   `npm run tauri build` and measure the produced artifacts with exact bytes
   and SHA-256 (the WP-9.1 procedure in [`summary.md`](summary.md) section 5).
5. Compare the artifact size with the same build without the staged library to
   reproduce the delta rows above.

Downloaded archives and installers are not committed; the digests identify
them.
