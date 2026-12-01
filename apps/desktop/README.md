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

Checks (the same ones CI runs; see [`AGENTS.md`](../../AGENTS.md) §5):

```powershell
npm run build        # tsc + vite build
npm run format:check
npm run i18n:check   # en/pt catalog parity
npm run theme:check  # exactly two themes
npm run test:unit
```

## Where the engine gets its runtime, model, and PDFium

A **release build** must resolve all three from the installed asset set, by
asset ID ([SPEC-0013](../../docs/specs/SPEC-0013-provisioning-and-distribution.md)
R22, R43). That wiring — the ONNX Runtime runtime asset, the embedder pack, and
the first-run default-set plan/apply command — is the open release blocker
(WP-6.8): a release build today starts, indexes, and searches **lexically**,
and reports the semantic model as not ready.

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
- [`docs/plans/seeky-implementation-plan.md`](../../docs/plans/seeky-implementation-plan.md) §15 — what is actually done.
