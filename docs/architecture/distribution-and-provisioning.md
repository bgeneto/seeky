# Distribution and First-Run Provisioning

| Field | Value |
|---|---|
| Status | Accepted target contract |
| Date | 2026-11-30 (v3, [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md)) |
| Governs | Installer contents, asset hosting, manifest, download/verify/install, offline use, updates |
| Related | [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md) (supersedes [ADR-0011](../adr/0011-slim-first-run-provisioning.md)), [ADR-0018](../adr/0018-lexical-first-availability.md), [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md), [ADR-0022](../adr/0022-permissive-license-gate.md) |

## 1. Decision summary

- The installer is small and contains the app plus the Tier-0 dependencies that
  lexical search needs (for example PDFium), within the installer budget.
- Inference runtimes, models, tokenizers, and optional packs (OCR) are
  downloaded from a public GitHub release of this repository, verified against
  SHA-256 hashes compiled into the app, and cached (ADR-0042).
- **Search works before provisioning completes** (filename + lexical); semantic
  stages activate as assets verify ([ADR-0018](../adr/0018-lexical-first-availability.md)).
- No account, license key, or credentials; downloads carry no user data.
- After provisioning, Seeky runs fully offline.

## 2. Hosting and endpoints

| Item | Value |
|---|---|
| Provider | GitHub Releases of this repository |
| Release | `assets-<manifest_id>`, one per manifest, never edited after publication |
| Asset name | the file's lowercase SHA-256 hex (content-addressed) |
| Access | Public, read-only |
| Client credentials | None embedded |
| Transport | HTTPS only (redirects only to HTTPS), plus per-file SHA-256 pinned in the binary |
| Sources | Compile-time list, default `https://github.com/bgeneto/seeky/releases/download/assets-<manifest_id>`; debug builds may override |

The client fetches only `<source>/<sha256>` for files that the embedded
manifest pins. Because the hash is the identity, a mirror can be added without
changing trust.

## 3. Asset classes

| Class | Examples | When downloaded |
|---|---|---|
| Runtime | ONNX Runtime core library (ADR-0019); NPU execution-provider libraries | First run (core); NPU EPs only on matching hardware |
| Embedding model | Selected multilingual embedder (CPU int8 variant + NPU variants) | First run |
| Reranker | Selected cross-encoder (CPU int8; NPU variant) | First run, after the embedder |
| OCR pack (CPU) | OCR models selected by the OCR bake-off (for example detection + recognition, or a small transcription model) | When the user enables OCR |
| WebGPU acceleration pack (opt-in, ADR-0053) | MIT ONNX Runtime WebGPU EP plugin (`onnxruntime_providers_webgpu`), plus DXC and optional Agility files on Windows; the standard ONNX Runtime 1.32.x core is a normal `Runtime` asset, not part of the pack; each file pinned by SHA-256 in the compiled-in manifest; licence status `allowed`; download ~18 MB Windows x64 / ~7 MB Linux x64, installed size reported, outside D2 | When the user chooses it in Settings, on Windows x64, Linux x64, or macOS arm64 with a supported GPU; removable without a reindex, effective next start |
| GPU OCR pack (opt-in) | Higher-accuracy OCR model and an ONNX Runtime GPU execution provider, only if the OCR bake-off justifies it (ADR-0016) | Only on explicit user opt-in with a supported GPU |
| Visual pack | Vision encoder selected by the visual bake-off, plus the visual channel's text encoder in a specialized design ([ADR-0023](../adr/0023-multimodal-ready-engine.md)); outside D2 | When the user enables image search |
| Notices | LICENSE/NOTICE per asset | With each asset |

GPU runtimes are not part of the default asset set ([ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md)).
The WebGPU pack is fetched from the project's GitHub Releases like every other
asset; there is no second vendor origin and no vendor terms acceptance in 1.0
([ADR-0053](../adr/0053-webgpu-replaces-cuda.md)). CUDA and NVIDIA files are
not part of the product.

## 4. Install layout

Hosted files are flat and named by SHA-256 (§2). The tree below is the
manifest's `path` namespace, the names files take inside the asset cache. It is
not a URL layout. The manifest itself is a repository file,
`crates/seeky-provision/manifests/<channel>.json`, compiled into the app.

```text
runtimes/
  onnxruntime/<version>/<os>-<arch>/...
  ep-openvino/<version>/<os>-<arch>/...
  ep-qnn/<version>/windows-arm64/...
  ep-vitisai/<version>/windows-x64/...
models/
  embedding/<family>/<revision>/   tokenizer.json, <component>_<variant>.onnx, parity.jsonl, model.json
                                   (components such as text and vision are separate assets)
  reranker/<family>/<revision>/    tokenizer.json, model_<variant>.onnx, parity.jsonl, model.json
  ocr/<family>/<revision>/         det/rec models, dictionaries, model.json
licenses/
  <asset-id>/LICENSE.txt
  <asset-id>/NOTICE.txt
```

Offline bundle: `seeky-assets-<manifest_id>-<os>-<arch>.zip`, a ZIP of files
named by SHA-256. It is verified against the embedded manifest and needs no
signature. Published files are immutable; a new revision gets a new manifest
and a new release.

## 5. Manifest

A small JSON document validated against a Rust serde schema. It is committed
to the repository and compiled into the app, which trusts only those bytes. No
manifest, key, or signature is fetched at runtime (ADR-0042). SPEC-0013 §4.1 is
the normative schema; the sketch below predates its `files[]` refinement.

Required fields:

- schema version, channel, generation timestamp, minimum app version;
- target platform (`os`, `arch`) and hardware requirements per asset
  (instruction-set level, NPU vendor/driver minimums);
- per asset: ID, class, version, relative URL, byte size, SHA-256, provider
  (`cpu`, `openvino`, `qnn`, `vitisai`, `coreml`), license and notice paths;
- for models: the full model manifest (`model.json`, see
  [inference-and-models](inference-and-models.md)) or a hash-pinned reference to it;
- default selections per hardware profile.

```json
{
  "schema": 2,
  "channel": "stable",
  "generated_at": "2026-11-27T00:00:00Z",
  "minimum_app_version": "0.5.0",
  "assets": [
    {
      "id": "embed/example-multilingual/int8-cpu",
      "class": "embedding-model",
      "version": "2026.11",
      "url": "models/embedding/example-multilingual/2026.11/model_int8.onnx",
      "size": 123456789,
      "sha256": "…",
      "provider": "cpu",
      "platform": { "os": "any", "arch": "any" },
      "license": "licenses/embed-example-multilingual/LICENSE.txt"
    }
  ]
}
```

## 6. First-run flow

1. App starts; lexical/filename search is available immediately.
2. Detect OS, architecture, CPU features, NPU vendor/driver, RAM, free disk.
3. Read the channel manifest compiled into the app (no network request).
4. Select the **smallest compatible set**: ORT CPU + embedder CPU variant +
   reranker CPU variant; NPU runtime/variants only when a supported NPU and
   driver are present.
5. Skip assets already present with valid hashes.
6. Download to temporary files: HTTP range resume, bounded retries with
   exponential backoff, measured concurrency limit, progress in bytes.
7. Verify each file's SHA-256 against the embedded manifest; reject anything else.
8. Atomically move into the immutable versioned asset cache; write
   `provisioned.json`.
9. Load models, run parity vectors, enable semantic stages; background
   embedding starts filling semantic coverage.

Non-blocking UI: a compact progress indicator, not a wall. If the network is
unavailable, Seeky keeps working lexically and offers retry and **offline bundle
import**.

## 7. Local storage

```text
<app-data>/assets/
  runtimes/<asset-id>/<version>/
  models/<asset-id>/<revision>/
  cache/manifests/
  provisioned.json
```

- `provisioned.json` records manifest version, asset IDs, versions, hashes, and
  install times.
- The last known-good set is retained until a new set is fully verified; a
  failed update never deletes the working set.
- **Repair assets** re-verifies and re-downloads missing/corrupt files.
- PDFium is not in this cache: it ships in the installer at
  `<resource-dir>/resources/pdfium/` because lexical search needs it before any
  provisioned asset exists (§1, SPEC-0013-R24).

## 8. Security

- HTTPS only; reject redirects to non-HTTPS.
- Verify every file hash before use against the manifest compiled into the
  app; never fetch a manifest, key, or signature at runtime.
- Reject path traversal and absolute paths in manifest keys.
- Load native libraries only from the app-controlled asset cache, by absolute
  path; never from `PATH` or user-selected directories.
- No write credentials in the client. Publishing runs in a maintainer-triggered
  CI job with only its own GitHub token; it uploads to a draft release, and the
  maintainer publishes the release and merges the manifest.
- Every license is checked for the commit of a release (SPEC-0015-R25). Nobody
  looks yet for known defects of the native libraries (SPEC-0015-R36).

## 9. Licensing and attribution

- Every asset carries license metadata and notice files; the app exposes a
  minimal **Third-party notices** view.
- Assets must pass [ADR-0022](../adr/0022-permissive-license-gate.md) before
  upload.

## 10. Updates

- An app update embeds a newer manifest; asset revisions are new IDs and a new
  `assets-<manifest_id>` release, published before the app (ADR-0042).
- Compatibility is verified before activation; rollback keeps the previous set.
- A new embedding recipe triggers a background index generation build; the old
  generation serves until promotion ([indexing](indexing.md)).
- No silent self-update of the application binary unless a later ADR adds a
  signed updater.

## 11. Failure modes

| Failure | Behavior |
|---|---|
| Network offline | Lexical search works; retry and offline import offered |
| Asset source unavailable | Keep current assets; retry later or import a bundle |
| Manifest from a non-embedded source (release build) | Refuse; security error surfaced; keep current assets |
| Checksum mismatch | Delete temp file, retry once, then report the asset |
| Disk full | Stop before partial install; show required vs free space |
| Unsupported or failing NPU | Use CPU variants; NPU hidden in diagnostics |
| Corrupt installed asset | Detected on load/parity; repair offered; lexical search continues |
| Version mismatch | Reject asset; keep the previous working set |

## 12. Migration from the PoC

The PoC read CPU/CUDA models, ORT, OpenVINO, and PDFium from a local Gety
installation and bundled an OpenVINO IR via Git LFS (all removed: no Gety
discovery, no bundled IR, no CUDA path, since WP-6.4 and ADR-0053). Migration
(provisioning phase of the plan):

1. Define the manifest schema and signing flow (spec). **Done** (WP-6.1);
   re-done for compile-time pinning by ADR-0042 (SPEC-0013 v0.5).
2. Export, benchmark, and publish the selected models and runtimes.
3. Replace Gety path discovery with the asset resolver; remove env-var paths
   except development overrides. **Path discovery and the release-build
   override are removed** (WP-6.4); the asset-by-asset resolver and capability
   model land in WP-6.3.
4. Remove the bundled OpenVINO IR and its LFS rule. **Done** (WP-6.4): the
   repository holds no model weights and no IR, and
   `apps/desktop/src-tauri/resources/pdfium/` replaces the old `resources/models/`
   payload.
5. Implement the non-blocking provisioning UI, repair, and offline import.
6. Validate on clean VMs: Windows x64 CPU-only, Windows x64 with Intel NPU,
   Windows ARM64 with Qualcomm NPU; macOS/Linux before GA.

PDFium follows the shape the installer contract fixes rather than the asset
cache: it is a Tier-0 library copied into the application directory
(`<resource-dir>/resources/pdfium/<library>`), resolved there by absolute path
and never from `PATH`, the current directory, or a path environment variable of
a release build (SPEC-0013-R22, R24). A debug build may point at a local copy
with `SEEKY_PDFIUM_DLL`; a model is available to a debug build only through the
asset resolver or `SEEKY_DEV_MODEL_DIR`.

## 13. Acceptance criteria

- A clean machine with no Gety installation installs, searches lexically at
  once, provisions, and searches semantically.
- No account, key, or credential is ever requested.
- Interrupted downloads resume or restart without corrupting the cache.
- Hash failures and foreign manifests are rejected and reported.
- The app works offline after provisioning; offline bundle import works.
- A failed update leaves the previous verified assets usable.
- No document content or identifying data appears in any request.
