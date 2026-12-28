# Indexing Architecture

| Field | Value |
|---|---|
| Status | Accepted target architecture |
| Date | 2026-11-27 |
| Governs | Filesystem intelligence, document intelligence, indexing pipeline, embedding reuse, index generations |
| Related | [overview](overview.md), [ADR-0005](../adr/0005-incremental-watcher.md), [ADR-0018](../adr/0018-lexical-first-availability.md), [ADR-0019](../adr/0019-single-inference-engine.md) |

Indexing is where a semantic desktop search engine differs most from a RAG
pipeline: the corpus is a dynamic filesystem of heterogeneous, duplicated,
constantly changing files that the user never "prepares". The indexer must
behave like a search-engine crawler for one machine — continuous, incremental,
resumable, and invisible.

## 1. Core idea: two-speed indexing

On CPU, neural embedding costs orders of magnitude more than extraction and
lexical indexing. Therefore:

| Lane | What it builds | Latency goal | Notes |
|---|---|---|---|
| **Fast lane** | Metadata, filename/path index, lexical index, duplicate signatures | Seconds | Makes a file findable by name and words almost immediately |
| **Semantic lane** | Passage embeddings (and optional sparse/learned representations) | Background, prioritized | Fills in meaning; coverage is reported per folder |
| **Visual lane** (optional pack) | Visual-unit embeddings ([ADR-0023](../adr/0023-multimodal-ready-engine.md)) | Background, lowest priority | Never delays text semantic coverage; visual coverage reported separately |

A file is **lexically searchable** after the fast lane commits and
**semantically searchable** after its embeddings commit. Search results merge
both transparently ([ADR-0018](../adr/0018-lexical-first-availability.md)).

## 2. Pipeline

```text
discover ─► change set ─► jobs (SQLite, durable) ─► extract ─► normalize ─► chunk
   ▲                                                                         │
   │  watcher (live)                                                         ▼
   │  reconcile (startup / resume)                         ┌── fast lane commit ──┐
   │  manual reindex                                       │  metadata, filename, │
   │                                                       │  lexical, signatures │
   │                                                       └──────────┬───────────┘
   │                                                                  ▼
   │                                       embed queue (priority) ─► cache lookup
   │                                                                  │ miss
   │                                                                  ▼
   │                                                   batched embedding (CPU/NPU)
   │                                                                  ▼
   └──────────────────────────────────────────── semantic lane commit (vectors)
```

### 2.1 Discovery

- **Initial scan:** parallel directory walk (`ignore`/`jwalk` class, benchmark
  decides) with exclusion rules applied during the walk.
- **Live watching:** one recursive watcher per enabled root; debounce and path
  dedupe; rename/move handling; directory events trigger subtree scans
  ([ADR-0005](../adr/0005-incremental-watcher.md)).
- **Startup reconcile (required):** on launch and on watcher resume, compare the
  filesystem with stored signatures and enqueue differences. Baseline is a
  parallel stat walk; OS change journals (Windows USN journal, macOS FSEvents
  event-ID replay) are benchmark-gated accelerators. Linux uses the stat walk.
- **Exclusions:** default ignore set (VCS metadata, dependency/build folders,
  caches, OS/system folders, temp files), optional `.gitignore` honoring,
  per-type size caps, binary detection. User exclusions per root.

### 2.2 Jobs

- Durable rows in `jobs` keyed by `(root, path)`; latest change wins; jobs are
  idempotent and safe to replay after a crash.
- Priority: user-opened/recently-modified files and small files first; bulk
  initial-index files last.
- Attempts and backoff for transient failures; permanent failures recorded in
  health with the reason (encrypted, corrupt, too large, unsupported).

### 2.3 Extraction (document intelligence)

- Extractors implement a common trait returning **structured text**: blocks
  with kind (heading, paragraph, list, table cell, code, slide, sheet row),
  locators (page, slide, sheet/row/col, line), and byte/char offsets.
- Untrusted input: every extractor runs with timeouts, memory caps, panic
  isolation, and fuzzing in CI. If fuzzing shows crashes that cannot be
  contained in-process, extraction moves to a same-binary worker process under a
  dedicated ADR ([ADR-0008](../adr/0008-no-sidecar-no-http-api.md)).
- **Bounded partial extraction** ([ADR-0058](../adr/0058-large-document-work-budgets.md)):
  a soft character, page, deadline, or memory budget stops at a block/page
  boundary or keeps the largest fitting prefix, commits what it covered with a
  `Coverage` record, keeps the filename entry, and resumes at the next range.
  Only binary, encrypted, malformed, or over-input-cap files are permanent
  skips; a memory overrun with no block that fits remains the typed fallback.
  A partial file remains visible as partial: its search hit carries
  `partial_reason`, `Engine::document` returns the persisted `Coverage`, the
  channel coverage carries the per-reason `files_truncated` breakdown, and the
  desktop shows a localized label with the reason in results, preview, and
  Folders health. A completed OCR pass is the extraction path for an image-only
  file, so it makes that file's coverage complete and clears a legacy
  `hard_skip` row; a file with no indexable content is counted under its typed
  `JobErrorKind` in `files_skipped`/`skipped_reasons`, not as partial. An
  unchanged file is never replaced by a pass that would cover less.
- Normalization: Unicode NFC (NFKC for matching keys), whitespace and hyphenation
  repair, boilerplate markers (repeated headers/footers).
- Language identification per document and per block (for analyzers and
  evaluation slices).
- OCR: optional asset pack; applied to image-only PDF pages and images; runs in
  the semantic lane's priority scheme so it never blocks lexical indexing of
  text documents. OCR text records the OCR engine and revision as provenance,
  so an engine change re-OCRs only affected files.
- **Visual units** (only when the visual pack is enabled,
  [ADR-0023](../adr/0023-multimodal-ready-engine.md)): image files, slides,
  embedded figures, and pages with little extractable text are recorded as
  visual units with locators and content hashes. Selection is adaptive and
  rule-based (the rules are benchmark-owned): a text-only page gets no visual
  unit, and the pages of a document are never all rendered for embedding. An
  image can carry both OCR passages and a visual unit; they are complementary
  representations of the same file.

### 2.4 Chunking

Goal: **discriminative passages that localize information precisely**, not
self-contained context for an LLM.

- Structure-aware: never split inside a sentence when avoidable; respect
  headings, pages, slides, sheets, and code blocks.
- Token-budgeted with a **model-independent** estimator (a documented, versioned
  script-aware chars-per-token upper bound; target size and overlap chosen by
  benchmark, candidate grid in the methodology), so chunking works before any
  model exists (ADR-0018) and a model swap re-embeds without re-chunking. The
  active model's tokenizer validates at generation build time; a passage above
  the model maximum is truncated by the manifest rule and the truncated fraction
  is reported. Per-format estimator constants and the chunker's recipe live in
  SPEC-0008 (R20, R21). *(Corrected 2026-11-29: the earlier text said "using the
  active embedding model's tokenizer", which contradicts lexical-first
  chunking; decision log D-0016.)*
- **Stable boundaries**: chunk boundaries depend on local structure, not on
  global offsets, so an edit re-chunks only the affected region.
- **Embedding input recipe** = optional in-document heading path + passage text.
  The heading path is stored on the passage; the filename and folder path are
  **never** part of the embedding input, so renames and moves never invalidate
  embeddings; filename relevance is handled by the filename retriever.
- **Deployed recipe:** the as-built `poc-v1` 1,200-character / 200-overlap window
  ([ADR-0069](../adr/0069-defer-structure-chunking-default.md)). The structure-aware
  windows `structure-384-48` ([ADR-0068](../adr/0068-structure-aware-chunking-default.md)) and
  `structure-256-32` can be selected for measurements with
  `seeky-bench` through `SEEKY_CHUNK_PROFILE`. They lost
  5.4 and 5.3 points of nDCG@10 against it, so it stays
  ([report](../benchmarks/results/2026-12-26-search-wave-8/report.md)).
- Chunker version is part of the index generation.

### 2.5 Fast-lane commit

One store-writer transaction per batch (bounded by size and ≤ ~500 ms): file
row, passages, lexical postings, filename entry, content hash, SimHash, and
length statistics. After commit, the file is lexically searchable.

### 2.6 Semantic lane

- **Content-addressed embedding cache:** key = embedding space key +
  `blake3(embedding input recipe output)`. Identical passages across copies,
  versions, renames, and generations of the same space are embedded once.
- **Dynamic batching** by token length to minimize padding; batch size tuned per
  execution provider (CPU vs NPU static-shape buckets).
- **Resource governor:** a thread plan for each mode
  ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md)): a few
  threads on efficient cores by default, all cores at full speed; preemption
  by interactive search (the query pool always wins; after a search a
  lane waits for 300 ms without one, at most 3 s, ADR-0132); optional pause on battery;
  memory ceiling.
- Commit vectors in batches to the active generation's vector index.
- **Data files get no vectors** (`json`, `xml`, `csv`, `log`, and others:
  [ADR-0116](../adr/0116-data-files-are-found-by-their-words.md)). They are
  found by their text and name, and count as complete. Vectors that an older
  version made for them leave in the background after an update.
- **Per-pass semantic budget** ([ADR-0058](../adr/0058-large-document-work-budgets.md)):
  one file embeds at most 4,000 cache-missing passages per pass; the job stays
  pending and the next pass continues with the remaining passages. The fast
  lane's lexical passages remain searchable throughout.
- **Visual lane** (optional pack): visual units are decoded, resized, and
  embedded in a separate queue below text passages in priority, with its own
  throughput session and budgets (V1–V2 in the methodology). Image decoding
  runs inside the governed pool, because it can cost as much as the model.
  Visual units use the same content-addressed cache, so copies and renames are
  never re-embedded.

## 3. Index generations (blue/green)

An index generation is identified by its **recipe**: embedding model ID +
revision + dimension + parity group, tokenizer revision, chunker version,
embedding input recipe version, and the lexical, filename, and vector backend
choices. Precision variants that pass vector parity share one parity group and
hence one generation (ADR-0019 decision 7). Each index component has a build
key; generations with equal build keys share the instance
([SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) §4.1,
§4.3).

- Changing any recipe element creates a new generation built in the background
  while the current generation keeps serving.
- The embedding cache is keyed by embedding space, so a new generation of the
  same space reuses every cached vector; components whose build key is
  unchanged (for example the lexical index on a model swap) are shared, not
  rebuilt.
- When the new generation has caught up, passes integrity checks, and covers
  at least as much as the active one per component, it is atomically
  promoted; the old one is garbage-collected later. In the steady state this
  means full coverage; after a lexical-only start, the first model is promoted
  at once and semantic coverage grows in place (ADR-0018).
- Vectors from different generations are never compared.
- **One lineage per embedding channel**
  ([ADR-0023](../adr/0023-multimodal-ready-engine.md)). The text channel's
  generation owns the lexical, filename, and text-vector indexes; a visual
  channel's generation (specialized design only) owns only visual vectors and
  records the visual recipe (model, revision, dimension, preprocessing,
  visual-unit selection rules). Rebuilding one channel never rebuilds another.
  With a unified model, image vectors live in the text channel's generation
  and are reused through the embedding cache when only text-side recipe
  elements (for example the chunker) change.

## 4. Failure semantics

| Event | Behavior |
|---|---|
| Extraction failure | Keep the previous version of the document; record health with reason |
| Soft extraction/OCR budget | Commit the covered range with `Coverage::Partial`, keep the file searchable, and resume the next range; never a permanent skip |
| File vanished mid-job | Drop the job; delete stale entries |
| Embedding failure | Retry with backoff; document stays lexically searchable |
| Crash or power loss | Replay durable jobs; derived indexes verified by generation markers |
| Watcher failure | Mark root degraded; fall back to periodic reconcile; surface in health |
| Disk full | Pause indexing and say why; keep serving search; go on by itself when there is room, and look at every folder again |
| Too little room for a new generation | Only its build waits; the active one serves |
| Model assets missing/corrupt | Semantic lane pauses; lexical lane continues; repair flow offered |
| Visual pack missing/corrupt | Visual lane pauses; text lanes and text search are unaffected; repair flow offered |
| Undecodable or oversized image | No visual unit; file stays findable by name (and OCR text, if any); health records the reason |

**A damaged database.** An open that meets damage returns the same typed error,
also for a page that cannot be read, and leaves a marker that makes the next open
check every page. After an unclean stop, one background check reads the pages; if
it finds damage, indexing stops for the run and health says so
([ADR-0096](../adr/0096-background-store-verification.md)). Nothing watches the
database while Seeky is idle. Nothing rebuilds by itself: after the user confirms
the action on the startup screen, the folders and settings are read from the
damaged file into a new database, with one commit point, and everything else is
made again from the files
([ADR-0123](../adr/0123-a-damaged-index-is-rebuilt-on-request.md),
[SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md)-R82).

## 5. Metrics (owned by the benchmark program)

- Files/s and MB/s extracted per format; passages/s embedded per provider;
  images/s embedded including decode (visual pack) and visual coverage.
- Time-to-lexically-searchable and time-to-semantically-searchable.
- Re-embedding avoided by the cache (hit rate) on rename/copy/edit workloads.
- Search latency under concurrent indexing (interference ratio).
- Peak/idle RSS, disk per 1k passages, CPU share, energy per 1k passages (NPU vs
  CPU).
- Index freshness after offline edits (reconcile correctness and duration).
