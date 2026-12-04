# Notice and scope

Seeky source code is licensed under the **MIT License** (see [`LICENSE`](LICENSE)).
Seeky is an independent local search engine. Its design was informed by
clean-room reverse engineering of the installed Gety desktop application; the
research notes live in [`docs/research/gety/`](docs/research/gety/README.md).

This repository does **not** contain Gety source code, Gety binaries, private
keys, or Gety's encrypted OCR weights.

## Distribution model

The target product ships as a small installer. Inference runtimes, model
weights, tokenizers, and optional asset packs are downloaded from the project's
public GitHub Releases, verified against the embedded manifest, cached, and
used offline afterward ([ADR-0042](docs/adr/0042-pinned-asset-manifest-on-github-releases.md)).
Filename and lexical search work before any download. No account, activation,
or license key is required.

The PoC-era dependency on a local Gety installation, the bundled OpenVINO IR,
and the Git LFS rule that tracked it are **removed** (SPEC-0013-R22, R23):

- no code resolves a model, runtime, or tokenizer through another application's
  installation, and a release build ignores every path override;
- the repository contains no model weights and no OpenVINO IR; a model reaches a
  developer build only through the asset resolver or an explicitly named
  external directory (`SEEKY_DEV_MODEL_DIR`);
- PDFium, the Tier-0 extraction dependency lexical search needs, is bundled in
  the installer and loaded from the application directory (SPEC-0013-R24). It is
  Apache-2.0 build tooling over the Chromium project's BSD-3-Clause PDFium, and
  ships with its own notice at `apps/desktop/src-tauri/resources/pdfium/`.

## What was inspected (research phase)

- Installed Gety binaries under `%LOCALAPPDATA%\Gety`.
- Public strings, PE metadata, SQLite schema and aggregate counts, runtime logs,
  WebView2 cache, and local model files.
- No document content was read; the SQLite database was inspected read-only for
  schema and aggregate counts.

## Licensing

- **Gety application:** proprietary. Do not redistribute its binaries.
- **`gety-embed-v0`:** MIT per the Hugging Face model card of
  `gety-ai/gety-embed-v0` (base model `intfloat/multilingual-e5-small`, MIT).
  Verified 2026-11-27. It is a benchmark baseline only; Seeky neither commits
  nor redistributes its weights — a model is a provisioned asset.
- **`gety-ocr-v0`:** encrypted/private. Not used or redistributed by Seeky.
- **PDFium:** bundled in the installer (SPEC-0013-R24); BSD-3-Clause (Chromium),
  with Apache-2.0 binaries from `bblanchon/pdfium-binaries`; notice in
  `apps/desktop/src-tauri/resources/pdfium/`.
- **OpenVINO IR:** no longer tracked or bundled; an NPU model is a provisioned
  asset like any other (SPEC-0013-R23, superseding ADR-0007).
- **Models, runtimes, and libraries adopted by Seeky:** must pass the
  permissive-license gate ([ADR-0022](docs/adr/0022-permissive-license-gate.md));
  every provisioned asset carries its own license and notice files.
- **Unicode Character Database data:** `crates/seeky-extract/src/unicode/tables.rs`
  is generated data from UCD 17.0.0, used under the
  [Unicode License v3](https://www.unicode.org/license.txt) (permissive,
  `Unicode-3.0` in `deny.toml`). The file is data, not third-party code.
- **Evaluation datasets:** downloaded by scripts for internal benchmarking; data
  with research-only terms is never redistributed in this repository.
- **Screenshots:** `docs/assets/screenshots/gety/` are user-provided and may
  contain local file names; review before publishing.
  `docs/assets/screenshots/seeky/` are captured from the demo corpus.

## Clean-room guidance

The research describes interfaces, schemas, and algorithms. Implement them
independently. Do not copy Gety source, decompiled code, private model weights,
API keys, or user data. SQL under `docs/research/gety/sql/` reconstructs the
observed schema shape for documentation; it is not Gety source.

## Privacy

Documentation avoids personal document content and personal paths; local paths
are written as `%APPDATA%`, `%LOCALAPPDATA%`, `%USERPROFILE%`, or `<repo>`.
Seeky itself sends no document content anywhere and has no telemetry.
