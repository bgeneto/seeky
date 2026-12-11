# Seeky

**Find anything. By meaning.**
High-performance neural file search — instant, CPU-first, private, offline.

Seeky is a cross-platform, CPU-first, **local neural information retrieval
engine**, delivered as a lightweight Tauri desktop application. It provides
fast, accurate, multilingual semantic search across your files without a
dedicated GPU, cloud services, or generative language models.

Seeky is built as **a search engine that has a desktop interface — not a
desktop app that has a search engine.**

![Seeky search results (PoC)](docs/assets/screenshots/seeky/results.png)

## Principles

| | |
|---|---|
| **CPU-first** | A dedicated GPU is never required. |
| **NPU-ready** | Optional acceleration on low-power NPUs (Intel, Qualcomm, AMD, Apple). |
| **Local-first** | Content, indexes, and inference stay on your computer. No telemetry. |
| **Performance-first** | Latency and throughput budgets are architecture, not afterthoughts. |
| **Multilingual-first** | Portuguese and English first, without limiting other languages. |
| **Search-only** | No chatbot, agents, MCP, connectors, or generative RAG. |
| **Benchmark-driven** | Every model and index engine is chosen by reproducible bake-off. |
| **Model-agnostic core** | Models can be replaced without rewriting the engine. |

Also: MIT-licensed, no account or license key, slim installer with first-run
model download, light/dark themes, English and Portuguese UI. Full product
definition: [`docs/product/vision.md`](docs/product/vision.md).

## How it searches

```text
query ─► analysis & routing ─► filename · BM25 · dense (parallel) ─► fusion
      ─► document aggregation · near-duplicate collapsing · length correction
      ─► cross-encoder reranking (bounded, adaptive) · diversity
      ─► extractive snippets with highlights
         results stream progressively: Instant → Hybrid → Refined
```

Indexing is two-speed: files become findable by name and words within seconds,
and by meaning as background embedding catches up. See
[`docs/architecture/`](docs/architecture/README.md).

## Status

**Working toward 1.0; the repository is at the 0.7.5 release candidate, and
[0.7.4](https://github.com/bgeneto/seeky/releases) is the latest published
Windows and Linux release.** The engine crates implement the store and its generations, the
extraction pipeline with OCR for scanned PDFs, model-agnostic inference over
ONNX Runtime, the progressive ranking stages, and the two-speed indexer. The
Tauri shell provides search with history and preview, folder management,
settings and diagnostics, and first-run provisioning of the runtime and
model assets.

Ongoing work is tracked as plans in [`docs/plans/`](docs/plans/README.md),
each with its own status and next step; what is released is in
[`CHANGELOG.md`](CHANGELOG.md). The phased plan that took Seeky from the
proof of concept to here is closed and archived.

Model and runtime assets are provisioned, never committed: the repository holds
no weights. PDFium ships with the build. GPU acceleration is an opt-in WebGPU
pack and CPU stays the default and the fallback (ADR-0053); the NPU paths are
deferred past 1.0 (ADR-0038).

## Quick start

Prerequisites: Windows 10/11 x64, Node.js 20+, Rust stable (MSVC) with Visual
Studio Build Tools, WebView2, and Git LFS (only for small extraction fuzz-corpus
fixtures). No other application's installation is needed: PDFium ships in the
installer, and a developer build may point at a local copy or model artifact
with the documented overrides in
[`apps/desktop/README.md`](apps/desktop/README.md).

```powershell
git lfs install
cd apps\desktop
npm install
npm run tauri dev
```

Smoke test: add `apps\desktop\demo` as a folder, click **Index**, search
`contract renewal notice`, then create/rename/delete a file in that folder and
watch the index update.

Step-by-step Windows build and install (prerequisites, MSI/NSIS output,
first-run checks): [`docs/user/build-and-install-windows.md`](docs/user/build-and-install-windows.md).

## Documentation

| Start here | |
|---|---|
| [`AGENTS.md`](AGENTS.md) | How AI agents and humans work in this repo (plans, specs, ADRs, benchmarks) |
| [`docs/product/vision.md`](docs/product/vision.md) | Vision, principles, scope, product decisions |
| [`docs/plans/`](docs/plans/README.md) | Plans in progress and done, and the maintainer queue |
| [`docs/architecture/`](docs/architecture/README.md) | Engine architecture, indexing, retrieval, inference, provisioning |
| [`docs/adr/`](docs/adr/README.md) | Architecture decision records |
| [`docs/benchmarks/`](docs/benchmarks/README.md) | Benchmark methodology, budgets, candidates, results |
| [`docs/specs/`](docs/specs/README.md) | Spec process and spec index with status |
| [`docs/README.md`](docs/README.md) | Full documentation map |

## Repository layout

```text
crates/          the engine, with no UI dependency: seeky-core, seeky-extract,
                 seeky-infer, seeky-store, seeky-search, seeky-engine,
                 seeky-provision, seeky-eval
apps/desktop/    the Tauri 2 + React 19 shell: commands and event forwarding only
tools/           internal tooling, never shipped: the two workspace members
                 seeky-bench and seeky-publish (which also builds the
                 seeky-notices binary); asset tools model-export, seeky-release,
                 and seeky-pdfium; evaluation-data tools dataset-fetch,
                 pool-drafter, qrels-drafter, sdc-generator, and sdc-v2; record
                 checkers plan-status and spec-tests
bench/           evaluation corpora, qrels, and benchmark inputs
docs/            product, architecture, ADRs, specs, benchmarks, plans, validation, research
site/            static landing page published to bgeneto.github.io/seeky
AGENTS.md        agent operating manual (CLAUDE.md imports it)
CONTRIBUTING.md  contributor workflow
NOTICE.md        third-party, clean-room, and privacy notes
```

## Non-goals

Chat, generated answers, agents, MCP, public REST API or CLI, external
connectors, cloud sync, accounts, telemetry, GPU requirements, plugin or theme
marketplaces. Seeky is a precise local search engine, not a RAG platform.

## License

Seeky source code is [MIT-licensed](LICENSE). Third-party libraries, runtimes,
and model weights keep their own licenses — see [`NOTICE.md`](NOTICE.md). No
account or license key is required to use Seeky.
