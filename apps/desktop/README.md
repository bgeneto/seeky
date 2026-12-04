# Seeky desktop shell

The Tauri application: the window, the React UI, and the command/event bridge to
the engine. Seeky is an engine first and a desktop app second
([ADR-0015](../../docs/adr/0015-engine-first-architecture.md)): every search,
index, store, and inference behaviour lives in [`crates/`](../../crates/), and
this app is a thin adapter over `Engine`.

**What the shell must never do** (AGENTS.md §6): touch SQLite or the store,
load a model or an ONNX Runtime library itself, or read the user's files. It
calls engine commands and forwards engine events.

## Layout

```text
apps/desktop/
  src/                React 19 + TypeScript UI
    api/              the typed bridge: one function per shell command
    search/           query field, result list, filters
    preview/          passage preview and locators
    indexing/         roots, progress, pause / full speed
    provisioning/     optional-pack download and install surfaces
    settings/         Settings: providers, models, packs, notices, advanced
    i18n/             en + pt catalogs (every user-facing string)
    theme/            the two themes (light/dark)
  src-tauri/
    src/lib.rs        the Tauri builder, the command set, event forwarding
    src/projections.rs  projections of engine state for the UI
  tests/              unit tests (node --test) and an e2e smoke script
  demo/               five-file smoke corpus
```

## Running it

```powershell
cd apps\desktop
npm install          # also installs the versioned Git hooks
npm run tauri dev    # the app, with the frontend dev server
```

The full Windows build and install procedure (toolchain, PDFium staging, MSI and
NSIS output, first-run checks) is in
[`docs/user/build-and-install-windows.md`](../../docs/user/build-and-install-windows.md).

Checks (the same ones CI runs; see [`AGENTS.md`](../../AGENTS.md) §5):

```powershell
npm run build        # tsc + vite build
npm run format:check
npm run i18n:check   # en/pt catalog parity
npm run theme:check  # exactly two themes
npm run test:unit
```

## Where the engine gets its runtime, model, and PDFium

A **release build** resolves the ONNX Runtime runtime asset, the embedder pack,
PDFium, the reranker, and the WebGPU plugin by asset ID: from what the
provisioner installed, or — for PDFium — the copy the installer bundles
([SPEC-0013](../../docs/specs/SPEC-0013-provisioning-and-distribution.md) R22,
R43; WP-6.8). `plan_first_run`/`apply_first_run` report and install the missing
default set. The first public asset set is still a maintainer publish step (plan
§16 maintainer queue), so a locally built installer can start, index, and search
**lexically** and report the semantic model as not ready until that set is
available.

A **debug build** may point at local files instead. These overrides are
compiled in only for debug, and a release build ignores them:

| Variable | What it names |
|---|---|
| `SEEKY_MODEL_DIR` | a directory holding a model pack (`model.json` + graph + tokenizer) |
| `SEEKY_ORT_LIB` | the ONNX Runtime shared library for the platform |
| `SEEKY_WEBGPU_LIB` | the WebGPU execution-provider plugin, when testing it |
| `SEEKY_PDFIUM_DLL` | a PDFium library, instead of the staged bundle resource |

PDFium ships with the build through [`tools/seeky-pdfium`](../../tools/seeky-pdfium).

## The optional WebGPU pack

GPU acceleration is an opt-in pack, never a requirement: the same models run
through ONNX Runtime's native WebGPU execution provider, and CPU stays the
default and the fallback ([ADR-0053](../../docs/adr/0053-webgpu-replaces-cuda.md)).
Settings shows a pack row on Windows x64, Linux x64, and macOS arm64 when a
supported GPU is present, with its download and installed size, the MIT licence,
install and remove actions, and a restart notice. There is no vendor terms
acceptance and no reindex.

## Related documents

- [`docs/product/vision.md`](../../docs/product/vision.md) — what Seeky is and is not.
- [`docs/specs/SPEC-0014`](../../docs/specs/SPEC-0014-desktop-experience.md) — the desktop requirements (i18n, themes, filters, preview, settings, security).
- [`docs/user/getting-started.md`](../../docs/user/getting-started.md) — the user guide.
- [`docs/plans/seeky-implementation-plan.md`](../../docs/archive/plans/seeky-implementation-plan.md) §15 — what is actually done.
