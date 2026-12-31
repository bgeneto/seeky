# Build and install Seeky on Windows

The Seeky 0.8.1 release candidate is installed by building it from source on
Windows x64: no signed installer is published yet. This page builds the MSI and
NSIS packages, installs one, and verifies the result. It also covers running the
app directly from the source tree while developing.

| | |
|---|---|
| Applies to | Seeky 0.8.1 release candidate, Windows 10/11 x64 |
| Result | `Seeky_0.8.1_x64_en-US.msi` and `Seeky_0.8.1_x64-setup.exe` |
| Time | The first release build takes several minutes; later builds are faster |
| Not covered | macOS (not in the public release) and Windows ARM64 (not shipped in 1.0). Linux x86_64 is published by the release workflow; see below |

## What you need

| Requirement | Notes |
|---|---|
| Windows 10/11 x64 | The platform this guide builds. Linux x86_64 packages are published by the release workflow |
| Visual Studio Build Tools 2022 | Select **Desktop development with C++**, which provides the MSVC v143 toolset and the Windows SDK. A full Visual Studio installation works too |
| Rust via [rustup](https://rustup.rs) | The repository's `rust-toolchain.toml` pins `1.99.1` and rustup selects it automatically. The `x86_64-pc-windows-msvc` target must be installed |
| Node.js 20 or newer | CI uses Node 24. Confirm with `node --version` |
| WebView2 Evergreen Runtime | Windows 11 includes it. Windows 10 may need the runtime from Microsoft. Seeky does not bundle it |
| Git and Git LFS | The extraction fuzz fixtures are LFS objects; the build does not need them, the full test suite does |
| Python 3.12 or newer | Standard library only; used by the PDFium staging script and the repository checkers |

The first build downloads Rust crates, npm packages, Tauri's WiX and NSIS
tooling, and the pinned PDFium archive, so it needs a network connection. Later
builds reuse the local caches. The Rust build cache under `target\` grows to
several gigabytes; keep enough free disk space.

## 1. Get the source

```powershell
git clone https://github.com/bgeneto/seeky.git
cd seeky
git lfs install
git lfs pull
```

`git lfs install` is per user. Without the LFS files, the application still
builds; only fuzz-corpus tests cannot read their fixtures.

## 2. Check the toolchain

Run these from the repository; rustup reads `rust-toolchain.toml` and switches
to the pinned toolchain automatically:

```powershell
rustc --version     # 1.99.1 (58cf8f9c3 ...)
cargo --version
node --version      # v20 or newer
python --version    # 3.12 or newer
```

If `rustc` is not the pinned version, install it once:

```powershell
rustup toolchain install 1.99.1
```

## Linux packages

The tag-triggered **Release** workflow publishes Linux x86_64 packages alongside
the Windows installers:

- `Seeky_<version>_amd64.AppImage`
- `Seeky_<version>_amd64.deb`
- `Seeky-<version>-1.x86_64.rpm`

They are unsigned. The declared minimum is Ubuntu 24.04 (glibc 2.39); RPM
dependencies are `webkit2gtk4.1` and `gtk3`. The Linux packages are not
clean-machine verified. Download them from the
[latest release](https://github.com/bgeneto/seeky/releases/latest).

## 3. Build the Windows installers

From the repository root, stage the PDFium library that the installer ships:

```powershell
cd <repo>
python tools\seeky-pdfium\fetch_pdfium.py --host
python tools\seeky-pdfium\fetch_pdfium.py --host --check
```

The script downloads the pinned upstream archive, verifies both the archive and
the extracted library against `tools\seeky-pdfium\pins.json`, and writes
`pdfium.dll` to `apps\desktop\src-tauri\resources\pdfium\`. The `--check` call
re-verifies what is staged and exits non-zero on a mismatch.

Then build from `apps\desktop`:

```powershell
cd apps\desktop
npm install          # first time only; npm ci gives the exact lockfile
npm run tauri build
```

What this does:

- `npm install` installs the frontend dependencies and enables the repository's
  Git hooks.
- `npm run tauri build` runs `npm run build` (TypeScript and Vite) into
  `apps\desktop\dist`, verifies that the pinned `pdfium.dll` is staged and
  matches `tools\seeky-pdfium\pins.json` (`scripts\check-pdfium.mjs` fails
  closed if it is missing or corrupted), compiles the Rust workspace in the
  release profile, and bundles the Windows installers.
- The Windows configuration selects MSI and NSIS, and configures the NSIS
  package for a per-user install.
- Tauri downloads WiX and NSIS on the first bundle build. Their failure is
  almost always a network or proxy problem.

When preparing a candidate for distribution, generate the third-party notices
from the locked dependency graph and the embedded asset manifest. Run these
commands from the repository root:

```powershell
$metadataFile = Join-Path ([IO.Path]::GetTempPath()) ("seeky-metadata-" + [guid]::NewGuid() + ".json")
cargo metadata --locked --format-version 1 > $metadataFile
cargo run --locked -p seeky-publish --bin seeky-notices -- `
    --manifest crates/seeky-provision/manifests/stable.json `
    --metadata $metadataFile `
    --output apps/desktop/src-tauri/resources/notices.md
```

Set the commit timestamp and the compiler options of the release workflow from
the repository root, then build with the configuration that bundles the notices:

```powershell
$env:SOURCE_DATE_EPOCH = git log -1 --format=%ct
$repoRoot = (Get-Location).Path
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else {
    Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo'
}
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "--remap-path-prefix=$repoRoot=/src"
    "--remap-path-prefix=$cargoHome=/cargo"
    "-Clink-arg=/Brepro"
) -join [char]31
Set-Location apps/desktop
npm run tauri -- build --ci --config src-tauri/tauri.release.conf.json
```

Build output, relative to the repository root:

| Path | What it is |
|---|---|
| `target\release\bundle\msi\Seeky_0.8.1_x64_en-US.msi` | Windows Installer package |
| `target\release\bundle\nsis\Seeky_0.8.1_x64-setup.exe` | NSIS setup program |
| `target\release\seeky.exe` | The release binary |

The raw `seeky.exe` is not a portable build: it expects the resources that the
bundler places next to an installed application.

Do not run `cargo build --release` instead of `npm run tauri build`. Cargo alone
does not build the frontend, copy bundle resources, or produce installers.

## 4. Install

1. Run `Seeky_0.8.1_x64-setup.exe` for a per-user install without administrator
   rights, or `Seeky_0.8.1_x64_en-US.msi` for a standard Windows Installer
   package, which may ask for elevation.
2. The installers are unsigned. Windows SmartScreen may show "Windows protected
   your PC"; choose **More info**, then **Run anyway**. This warning is expected
   for a locally built installer and is not a build failure.
3. Start **Seeky** from the Start menu. The target machine needs the WebView2
   Evergreen Runtime; the installer does not include it.
4. To upgrade, build a newer version and run its installer over the installed
   one. To uninstall, use **Settings → Apps → Installed apps → Seeky**.

Uninstalling removes the application but keeps the index and settings in
`%APPDATA%\ai.seeky.desktop`. To remove those too, close Seeky and delete that
directory.

## 5. First run and smoke test

1. Seeky opens on **Search**.
2. Choose **Add folder** and select `apps\desktop\demo` from the repository for
   a quick test, or any folder of your own.
3. Click **Index** next to the folder. A new folder is watched immediately but
   is not searchable until it has been indexed.
4. Search for `contract renewal notice`. Filename and word results appear as
   soon as the first pass finishes.
5. Open a result to see the preview, then use **Open file** to launch it in its
   usual application.
6. Create, rename, and delete a file in the indexed folder and confirm that the
   result list follows.

Seeky keeps its data in `%APPDATA%\ai.seeky.desktop`: the index is `seeky.db`,
and provisioned assets live under `assets\`. Only one Seeky process may write to
a data directory at a time.

### Semantic search on a local build

Filename, word, and PDF-content search work immediately and need no model. The
semantic stage needs the provisioned ONNX Runtime and embedding model. The
**Folders** screen shows the first-run plan, its download size, and its licence,
and starts the verified download when the published asset set is available.

The asset set `assets-stable-2026.12.28.1` is published on GitHub Releases: the
first-run download fetches the ONNX Runtime 1.32 runtime, the embedding model,
and the CPU OCR pack (about 192 MB, each file checked against its pinned
SHA-256). Until that download finishes, results say `BM25 only`; nothing about
lexical or PDF search depends on it.

A **debug** build may point at local files instead; a release build ignores
these variables by design
([SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md) R22):

| Variable | What it names |
|---|---|
| `SEEKY_MODEL_DIR` | A model pack directory (`model.json` + graph + tokenizer) |
| `SEEKY_ORT_LIB` | The ONNX Runtime shared library for the platform |
| `SEEKY_RERANK_DIR` | A reranker pack directory |
| `SEEKY_WEBGPU_LIB` | The WebGPU execution-provider plugin, when testing it |
| `SEEKY_PDFIUM_DLL` | A PDFium library instead of the staged bundle resource |

## 6. Run from source instead

For development, the Tauri dev server rebuilds the frontend and starts the app:

```powershell
cd apps\desktop
npm run tauri dev
```

The first debug build compiles the whole workspace and takes several minutes.
The app uses the same `%APPDATA%\ai.seeky.desktop` data directory as an installed
build, so stop one before starting the other.

If PDF extraction is unavailable in a debug run, confirm that
`apps\desktop\src-tauri\resources\pdfium\pdfium.dll` exists and is the pinned
library (`fetch_pdfium.py --host --check`), or name a copy with
`SEEKY_PDFIUM_DLL`.

## 7. Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `link.exe not found` or a linker error | The MSVC C++ workload is missing, or the terminal predates the installation. Install **Desktop development with C++**, then open a new terminal |
| `tauri::generate_context!` complains about `dist` | The frontend has not been built. Run `npm run build` in `apps\desktop`, or build through `npm run tauri build` |
| The bundle step cannot download WiX or NSIS | Network, proxy, or firewall. Retry; Tauri caches the tools under `%LOCALAPPDATA%\tauri` |
| Vite fails because port 1420 is in use | Another `tauri dev` or Vite instance is running. Stop it; the port is fixed |
| The window is blank or fails to start | Install or repair the WebView2 Evergreen Runtime |
| SmartScreen blocks the installer | Expected for an unsigned local build. **More info → Run anyway** |
| PDFs are found by name but not by content | PDFium was not staged before bundling, or the installed copy is missing. Run `fetch_pdfium.py --host --check`, rebuild, and reindex. **PDFium** in **Settings › Diagnostics › Engine and paths** should show a path |
| "Indexing is already running for this data directory" | Another Seeky process holds the write lock. Close it, then retry |
| The build fails with a path-length error | Enable Windows long paths, or move the clone closer to the drive root |
| The first release build is very slow | Expected: the release profile optimizes every crate with one codegen unit. Later builds reuse the cache |

## 8. Verify the toolchain like CI

The Windows build and install are covered by the repository's checks; see
[`CONTRIBUTING.md`](../../CONTRIBUTING.md#checks) for the full list. The relevant
ones from the repository root and `apps\desktop` are:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cd apps\desktop
npm run build
npm run format:check
npm run i18n:check
npm run theme:check
npm run test:unit
```

## Related

- [`apps/desktop/README.md`](../../apps/desktop/README.md) — the shell, runtime
  paths, and the debug overrides.
- [`tools/seeky-pdfium/README.md`](../../tools/seeky-pdfium/README.md) — the
  pinned PDFium release and its verification rules.
- [`docs/user/getting-started.md`](getting-started.md) — the first run, search,
  filters, and settings.
- [`docs/user/troubleshooting.md`](troubleshooting.md) — errors after install.
- [`docs/benchmarks/results/2026-11-29-release/summary.md`](../benchmarks/results/2026-11-29-release/summary.md)
  — the measured Windows bundle sizes and digests.
