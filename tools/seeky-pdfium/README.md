# seeky-pdfium

Fetches, verifies, and stages the pinned PDFium shared library that a Seeky
installer ships as a Tier-0 extraction dependency (SPEC-0013-R24,
SPEC-0015-R2). Filename and lexical search therefore work on a machine with no
network and no provisioned asset, and PDF extraction never depends on `PATH`,
the current directory, or another application's installation
(SPEC-0013-R22; the engine resolves `<resource-dir>/resources/pdfium/<library>`
by absolute path).

The library is **not committed**. It is downloaded at packaging time from a
release whose archive *and* extracted library are pinned by byte size and
SHA-256 in [`pins.json`](pins.json), verified, and written to
`apps/desktop/src-tauri/resources/pdfium/`, which `tauri.conf.json` lists as
`bundle.resources` entry `resources/pdfium`.

Stdlib Python 3.12, offline except for one `GET` of a pinned `https://` URL,
internal tooling only: never a workspace member, never shipped (ADR-0008).

```powershell
python -m unittest discover -s tools/seeky-pdfium/tests
```

## Pinned release

| Field | Value |
|---|---|
| Upstream | [`bblanchon/pdfium-binaries`](https://github.com/bblanchon/pdfium-binaries), tag `chromium/8179` |
| Release name | PDFium 160.0.8179.0 |
| Source | <https://pdfium.googlesource.com/pdfium/> |
| Licence | PDFium BSD-3-Clause; the `pdfium-binaries` scripts Apache-2.0 (ADR-0022) |
| Notice | [`apps/desktop/src-tauri/resources/pdfium/NOTICE.txt`](../../apps/desktop/src-tauri/resources/pdfium/NOTICE.txt) |

Both the downloaded archive and the library extracted from it are pinned, so a
re-tagged archive, a tampered download, and an archive that packages a
different library than the reviewed one all fail closed. The archive digest is
the upstream one — GitHub publishes a SHA-256 for every release asset — and the
library digest is the reviewed payload of the WP-9.1 measurement.

| Target | Archive | Archive bytes | Archive SHA-256 | Library in archive | Library bytes | Library SHA-256 |
|---|---|---:|---|---|---:|---|
| `windows-x64` | `pdfium-win-x64.tgz` | 4,046,589 | `836a77c9053f624839c66010cddea7b675628a36b8831d2330178bb169d241b6` | `bin/pdfium.dll` → `pdfium.dll` | 7,849,984 | `b9324fe77556753e24443b8ff1d03b39a3aa01ccd6e56e7debb82922438e8965` |
| `windows-arm64` | `pdfium-win-arm64.tgz` | 3,738,799 | `9c659bf0cd9bdefcbf7ec0e4b1675c2961e0fdfd4ce097b411efd9742832fe06` | `bin/pdfium.dll` → `pdfium.dll` | 7,073,280 | `c46794087ccaa8023e7960743482820140341bf3a7a1650dec33d2af0619a114` |
| `macos-arm64` | `pdfium-mac-arm64.tgz` | 3,643,140 | `44b7c6f55dd33454d0909728bd0adf6c86a8e141b36f07a6b6f50e228e1dfb46` | `lib/libpdfium.dylib` → `libpdfium.dylib` | 7,579,216 | `fa68216ccec6dbdd3b9f46d7a8c921ebfdf942dd542c8f816738b87fcd0018b8` |
| `macos-x64` | `pdfium-mac-x64.tgz` | 3,873,695 | `b29bbfe37efcad5b443fa3556c0485ec96fc1992d5b19d84df49d48fbed1d0d2` | `lib/libpdfium.dylib` → `libpdfium.dylib` | 8,044,624 | `8e88cab152d9ea18c1d59135ecfca2e3235ddb896c1c564cd720f9a6f08c67fc` |
| `linux-x64` | `pdfium-linux-x64.tgz` | 3,953,118 | `b4766a6bf2856efbcc6c3cc7d6ae9022bdc6bb36ddc1acdd92d1f1873f773f4b` | `lib/libpdfium.so` → `libpdfium.so` | 8,283,704 | `2132a56ef078b6f27ba38849ac7ea13cac80f808e9f054dc5a8450075397a393` |

The expected D1 (installer size) delta is about 3–4 MB compressed per platform;
the measured Windows deltas and the per-platform estimates are in
[`docs/benchmarks/results/2026-11-29-release/pdfium-packaging.md`](../../docs/benchmarks/results/2026-11-29-release/pdfium-packaging.md).

## Commands

```text
fetch_pdfium.py [--target ID[,ID...]] [--all | --host] [--dest DIR] [--cache DIR]
                [--pins FILE] [--dry-run | --check] [--json]
```

| Flag | Effect |
|---|---|
| `--host` | The build host's target (the default when nothing else is selected). |
| `--target ID` | One or more targets; repeatable and comma-separated. A `tools/seeky-release` build id (`windows-x86_64`, `macos-aarch64`, …) is accepted and maps to the pin id. |
| `--all` | Every pinned target (used only to inspect the table; a bundle builds one platform). |
| `--dest DIR` | Staging directory, default `apps/desktop/src-tauri/resources/pdfium`. |
| `--cache DIR` | Verified archive cache, default `target/pdfium-cache` (build output, never committed). |
| `--dry-run` | Print the plan — versions, byte counts, digests — and fetch nothing. |
| `--check` | Verify the staged library against the pin; exit `1` when it is missing or stale. |
| `--json` | One canonical JSON document instead of lines, for a CI assertion. |

Examples:

```powershell
# Before a local `npm run tauri build`
python tools/seeky-pdfium/fetch_pdfium.py --host

# What would a macOS ARM build download?
python tools/seeky-pdfium/fetch_pdfium.py --target macos-aarch64 --dry-run

# Did the staging step leave the reviewed library?
python tools/seeky-pdfium/fetch_pdfium.py --host --check
```

Exit codes: `0` success, `1` a digest, library, or `--check` rule failed, `2`
usage, `3` an input could not be read or written. Failures are typed
(`E_DIGEST_MISMATCH`, `E_MEMBER_MISSING`, `E_DOWNLOAD`, `E_CHECK_FAILED`, …) and
never print a host path.

## Cache and verification rules

1. A cached archive is re-hashed on every run. A cache that does not match the
   pin is deleted and re-downloaded; existence alone never counts as a hit.
2. The download is written to a `.part` file and renamed only after its size and
   SHA-256 match, so an interrupted run leaves no half-verified archive.
3. Only the one named archive member is read — no whole-archive extraction — so
   a hostile archive cannot write outside the staging directory; the extracted
   bytes are then verified against the library pin before the atomic rename.
4. The request carries a fixed product token and no user, machine, or
   installation identifier, and a redirect away from `https://` is refused.

## Proposed release-workflow step (for the orchestrator)

`.github/` is owned by the orchestrator; this is the text to insert **before**
`npm run tauri build` in each build entry of `.github/workflows/release.yml`.
The cache key is the pin table digest, so a changed pin is never served a stale
archive, and the fetch step still re-hashes whatever the cache restores.

```yaml
    steps:
      # ... checkout, toolchain, npm ci ...
      - name: Restore the pinned PDFium archive cache
        uses: actions/cache@v4
        with:
          path: ${{ runner.temp }}/pdfium-cache
          key: pdfium-${{ runner.os }}-${{ runner.arch }}-${{ hashFiles('tools/seeky-pdfium/pins.json') }}

      - name: Fetch and verify the pinned PDFium library
        shell: bash
        env:
          PDFIUM_TARGET: ${{ matrix.pdfium_target }}
        run: |
          python tools/seeky-pdfium/fetch_pdfium.py \
            --target "$PDFIUM_TARGET" \
            --dest apps/desktop/src-tauri/resources/pdfium \
            --cache "${{ runner.temp }}/pdfium-cache" \
            --json

      - name: Build the installers
        run: npm run tauri build
```

with one matrix field per build entry:

| Build entry | `matrix.pdfium_target` |
|---|---|
| `windows-x86_64` | `windows-x86_64` |
| `windows-aarch64` | `windows-aarch64` |
| `macos-aarch64` | `macos-aarch64` |
| `macos-x86_64` | `macos-x86_64` |
| `linux-x86_64` | `linux-x86_64` |

`tools/seeky-release` expects the same library under
`<artifacts>/<build-entry>/pdfium/<library>`, so the release job also copies the
staged file there before `record` runs.

A packaging job that forgets the step still fails closed: with no staged
library the bundle ships no PDFium (filename and lexical search keep working,
PDF gets the typed `Unsupported` error), and `seeky-release record` refuses a
build entry whose `pdfium/<library>` is missing, so a release cannot silently
drop PDF extraction.

## Tests

`python -m unittest discover -s tools/seeky-pdfium/tests` — 19 hardware-free
tests over synthetic tarballs, an injected fetcher, and the committed tree.
They assert the pin shapes, the release-matrix coverage, digest and member
rejection, cache hit/redownload, `--check` for the present and absent cases,
`--dry-run` touching nothing, the release-tool alias, and repository hygiene
(no library committed, every staged file name git-ignored, `resources/pdfium`
still the bundled resource, no `PATH`/environment lookup in the tool). Nothing
downloads and nothing needs a model, PDFium, a VM, or a network.

The runtime side is covered by
`crates/seeky-engine/tests/repository_hygiene.rs`,
`crates/seeky-engine/src/engine.rs::pdfium_loads_from_app_dir_not_path`, and
`crates/seeky-engine/tests/engine_api.rs::config_resolves_explicit_locations`
(a fake library file in `resources/pdfium`, and the absent case as `None` with
the typed `Unsupported` extraction error).
