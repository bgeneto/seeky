# 2026-12-01 - release: unsigned Windows dry run and R11 rebuild equality

| Field | Value |
|---|---|
| Work package / spec | WP-9.1, WP-9.4 / [SPEC-0015](../../../specs/SPEC-0015-release-packaging-and-signing.md) R5, R9, R11 (§4.1 matrix, §6.2 D1) |
| Hypothesis | Two unsigned builds of one commit, on one pinned runner image with one toolchain and one `SOURCE_DATE_EPOCH`, produce byte-identical Windows installers (R11 `reproduced`) inside D1 |
| Gate(s) | D1 (installer size, 25,000,000 bytes per artifact) and the R11 rebuild classification. No search, index, resource, or quality gate is touched |
| Decision | **D1 passes for every Windows and macOS artifact of both runs. R11 is not met: every artifact differs between the two builds (`undeclared`, `E_NOT_REPRODUCIBLE`).** The Windows cause is isolated to the MSVC linker: the app binary differs only in its link timestamps and PDB GUID. The fix is outside this lane's paths and is proposed below. Nothing was signed, tagged, or published |
| Commit | `7dc0c0e` — both runs built this exact commit (branch `wp/9.4-unsigned-dryrun` at `origin/main`, no source change) |
| Config hash | Not applicable: packaging only; no `seeky-bench` configuration snapshot is involved |
| Hardware tier | Not a latency run. Build host: GitHub-hosted `windows-latest`, image `win25-vs2026/20261123.321.1`, for both runs. macOS: `macos-latest` |

## 1. Setup

Two `workflow_dispatch` runs of `.github/workflows/release-bundles.yml` (the
unsigned, no-publish bundle workflow of
[2026-11-30-distribution](../2026-11-30-distribution/summary.md)) on the same
commit:

| Run | Attempt | Windows job | Notes |
|---|---|---|---|
| [`46675893288`](https://github.com/bgeneto/seeky/actions/runs/46675893288) | 1 | success | reference run |
| [`46675918488`](https://github.com/bgeneto/seeky/actions/runs/46675918488) | 2 | success | attempt 1's Windows job failed before building, on a transient PDFium download error (`E_DOWNLOAD`, HTTP); only the failed jobs were re-run |

Both Windows builds record the same runner image, `rustc 1.99.1
(58cf8f9c3 2026-10-13)`, Node `v24.22.3`, npm `11.19.1`, Python `3.12.10`, and
`SOURCE_DATE_EPOCH=1796137284` (commit time). The Linux job of both runs fails
its D1 assertion on the AppImage, the known miss already reported in
2026-11-30 (a maintainer decision). Windows ARM64 is opt-in and was not built.

Comparison and digests use `tools/seeky-release` itself (`compare_builds`,
`sha256sums_text`, `d1_verdict`) over the downloaded bundles arranged in the
tool's `<build>/<format>/` layout:

```powershell
gh workflow run release-bundles.yml --ref wp/9.4-unsigned-dryrun   # twice
gh run download <run> -n release-bundle-windows-x86_64              # per run and build
python tools/seeky-release/seeky_release.py rebuild --first <b1> --second <b2> --reference-run 46675893288 --version 0.1.0 --out rebuild.json
```

The `rebuild` command exits 3 with `E_NOT_REPRODUCIBLE: a rebuild difference
has no declared cause` and writes no file, as R11 requires. The committed
[`rebuild.json`](rebuild.json) is the same comparison taken from the tool's
`compare_builds` function, so the differences are on record.

## 2. Results

### D1 per artifact (exact bytes, 25,000,000-byte budget) — [`d1.json`](d1.json)

| Build | Format | Run 1 bytes | Run 2 bytes | D1 |
|---|---|---:|---:|---|
| `windows-x86_64` | `msi` | 12,197,888 | 12,201,984 | pass / pass |
| `windows-x86_64` | `nsis` | 8,845,073 | 8,843,631 | pass / pass |
| `macos-aarch64` | `dmg` | 10,613,403 | 10,613,413 | pass / pass |
| `macos-x86_64` | `dmg` | 11,404,973 | 11,404,975 | pass / pass |

Headroom on the largest artifact (the MSI) is 12.8 MB. The MSI grew by
598,016 bytes over the 2026-11-30 measurement (11,599,872 at `9fe4bd4`), in
line with the engine growth between the two commits.

### SHA256SUMS — [`SHA256SUMS.run1`](SHA256SUMS.run1), [`SHA256SUMS.run2`](SHA256SUMS.run2)

Emitted with the tool's R9 formatter (sorted, LF, file name only). Each line was
re-verified against the bytes on disk and against the digest the workflow's
`measure.json` recorded.

### R11 rebuild equality — [`rebuild.json`](rebuild.json): **`undeclared`**

| Build | Artifact | Run 1 SHA-256 | Run 2 SHA-256 |
|---|---|---|---|
| `windows-x86_64` | `Seeky_0.1.0_x64_en-US.msi` | `2beef73b…` | `8c4d64df…` |
| `windows-x86_64` | `Seeky_0.1.0_x64-setup.exe` | `e6003c1a…` | `59b8ebb3…` |
| `macos-aarch64` | `Seeky_0.1.0_aarch64.dmg` | `ad5a7272…` | `510a422d…` |
| `macos-x86_64` | `Seeky_0.1.0_x64.dmg` | `98a01f05…` | `aacb8341…` |

**Windows cause, isolated.** An administrative extraction of both MSIs
(`msiexec /a`, no installation) yields the same four files. Only two differ: the
app binary `seeky.exe` (21,377,536 bytes in both) and the MSI database itself.
The two `seeky.exe` files differ in **24 bytes, in 5 runs, all in metadata**:

| Offset | Bytes | Field |
|---|---:|---|
| PE header +8 | 2 | COFF `TimeDateStamp` (link time: 1796138592 vs 1796140154; neither is `SOURCE_DATE_EPOCH`) |
| debug directory entries 0-2 | 3 × 2 | per-entry `TimeDateStamp` (CodeView, VC feature, POGO) |
| CodeView `RSDS` record | 16 | PDB GUID |

Every code and data byte is identical, the bundled PDFium library is
identical, and the binary contains **no absolute build path**: the embedded PDB
path is the bare `seeky.pdb`. The difference is MSVC `link.exe`
non-determinism. It also breaks R11's "embed no wall-clock timestamp", because
the COFF stamp is the link time. The standard remedy is the linker's `/Brepro`
switch, which makes the stamps and the GUID content hashes. The MSI database
then differs by its WiX package/product codes and summary-information times. The
NSIS installer compresses the differing binary, so it differs for the same
reason; its own header was not isolated (no extractor on the analysis host).

**macOS.** Both DMGs differ by a few bytes (10 and 2). The cause was not
isolated because it needs a macOS host. Candidates are the DMG container
timestamps and the Mach-O `LC_UUID`.

### Checklist

`seeky-release record` and `checklist` were **not** run on these artifacts, and
no record is claimed. `record` requires provenance for every §4.1 matrix
entry, so it would stop with `E_PROVENANCE_INCOMPLETE` on Windows ARM64, which
is not built. The rebuild item would then fail with `E_NOT_REPRODUCIBLE` on the
differences above. Both are expected blockers of a real release run, not tool
defects. The checklist itself is covered by the tool's 89 unit tests, including
a new R29 regression test for a quoted `--helper-command` path.

## 3. What this changes

- **D1**: confirmed again for the Windows MSI/NSIS and both macOS DMGs at
  `7dc0c0e`. No budget value changes.
- **R11**: measured for the first time, and **missed**. The miss is reported as
  a miss. Proposed fix, for the orchestrator because it touches paths outside
  this lane:
  1. Pass `-C link-arg=/Brepro` for `*-pc-windows-msvc` release builds, either
     in a root `.cargo/config.toml` `[target.'cfg(all(windows, target_env = "msvc"))']`
     `rustflags` or in the bundle workflow's `RUSTFLAGS`. Then re-measure R11.
  2. Pin the WiX product/package codes from the version (Tauri `bundle.windows.wix`),
     or declare the MSI database difference with its cause under the R11
     declared-difference path.
  3. Analyse the DMG differences on a macOS host.
- Until then, a release record would carry `reproducibility.status` =
  `undeclared` for these builds, and the checklist blocks the release.

## 4. Privacy and scope

The committed files hold only public run IDs, public runner labels, artifact
file names, sizes, and digests. There is no host path, user name, token, or
document content. Nothing was signed, notarized, tagged, uploaded, or published
(SPEC-0015 R13, R14, R33; AGENTS.md §4 hard stops).
