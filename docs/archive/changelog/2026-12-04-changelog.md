> **Archived 2026-12-04 — history only.** Every change from 0.1.0 up to 2026-12-04, including the released 0.6.0 and 0.6.1 (all under `Unreleased` below). The live changelog is [`CHANGELOG.md`](../../../CHANGELOG.md) (plan [`2026-12-04-plan-driven-process`](../../plans/2026-12-04-plan-driven-process/plan.md), D8).

# Changelog

All notable changes to Seeky are recorded here.

Entries go under **Unreleased** in the same commit as the change
([`AGENTS.md`](../../../AGENTS.md) §8): anything a user, contributor, or agent would
notice, including product decisions and process rules; pure internal
refactors need none. When a version is released, the maintainer moves the
Unreleased entries under that version, with the date.

## Unreleased

### Added
- A static landing page in `site/`, published to
  <https://bgeneto.github.io/seeky/> by the Pages workflow. It presents the
  current Windows build, the local-only model, supported formats, privacy, and
  download links; the page has no analytics and no build step.
- Seeky now keeps a local log. Every run writes to
  `%LOCALAPPDATA%\ai.seeky.desktop\logs` (Windows; the platform log folder
  elsewhere): one line per engine event, rolled daily and at 10 MiB, kept for
  7 days and at most 50 MiB. Paths are replaced by per-install tokens such as
  `<path:1a2b3c4d.pdf>`, a panic writes a `crash-*.log` file, and `SEEKY_LOG`
  (for example `warn,seeky_engine=debug`) sets the levels. Nothing is ever
  uploaded. Before, release builds discarded every warning and error
  (SPEC-0017 R1–R3, R5, R9; WP-8.6).
- The log now opens each run with one `startup` line (app version, build,
  git commit, OS and OS version, CPU ISA and cores, total and available RAM,
  GPUs, NPUs, power, ORT version, provider policy and available providers,
  the loaded model, store schema version, root/file/passage counts with
  embedding coverage, and free disk space on the data volume), reports real
  process RSS on Windows in `index.summary`, and warns `index.stall` when
  files have no vector and no queued embedding job, the state behind field
  bug F2 (SPEC-0017 R7, R10, R12; WP-8.6).
- The log now records what changed and how indexing and search perform:
  model loads and load failures (by error kind), provider choices and
  refusals, governor mode and power changes, and index generations begun,
  promoted, and collected; an `index.summary` line at most once a minute
  while work is queued (per-lane pending, in flight, failed, settled and
  rate, passages embedded, coverage, mode, power, memory); a
  `search.summary` line every 15 minutes of searching and at shutdown
  (count, failures, p50/p95 per stage); and an `index.root_unscanned`
  warning for a folder never scanned 5 minutes after it was added
  (SPEC-0017 R8, R10, R11, R13; WP-8.6).
- Settings › Advanced diagnostics now has a Logs block: a "Detailed
  logging" switch (Seeky's debug events for this run only), "Open logs
  folder", and "Copy diagnostics", which copies the startup record, the
  latest indexing and search summaries, and the last 200 warnings and
  errors, all already redacted, to the clipboard; nothing is sent. Error
  messages and folder notices the app shows are logged by message key
  only. A full test session proves no document text, file name, query,
  path, user, or host name reaches the log (SPEC-0017 R4, R6, R14–R16;
  WP-8.6).
- Single-instance enforcement on desktop via `tauri-plugin-single-instance`.
  Launching Seeky while an instance is already running now restores and focuses
  the existing main window (including from the system tray or taskbar) instead
  of opening a second process.
- Removing a folder now asks first. The ✕ on a folder card opens a dialog
  that names the folder, says how many indexed documents leave the search
  index, and that files on disk are not touched; focus starts on Cancel,
  and Escape or a click outside cancels (en and pt). Before, one click
  removed the folder and its index at once.
- Search results show the icon your operating system uses for each file
  type (Windows and macOS), in place of the generic file glyph. Seeky asks
  the OS by extension only, so no file is opened and no path leaves the
  shell; each type is looked up once per run. Linux keeps the generic glyph
  for now (SPEC-0014 R88–R92, WP-7.13).
- Time remaining per indexing lane in the folders view ("about 2 minutes
  left at this speed"; en and pt). The engine offers `LaneStatus::eta_s`
  only while it can stand behind it: the lane has been busy for 5 s with at
  least 5 jobs settled, its speed was steady across that span, it is not
  paused, no folder walk can still add files, and (for the semantic lane)
  the fast lane has nothing ready. Otherwise nothing is shown. The figure is
  the jobs ready now over the measured rate, rounded up, and shown as coarse
  minutes or hours, never seconds (SPEC-0007-R44, SPEC-0014-R35 v0.8).
- Quick CPU-vs-WebGPU hardware speed check (`Engine::benchmark_providers`,
  `benchmark_providers` Tauri command, and Settings "Test speed (CPU vs
  GPU)" action in `en`/`pt`): benchmarks installed models (embedder 60%,
  reranker 25%, OCR 15%, renormalized via weighted geometric mean),
  persists real `WorkloadMeasurement` rows into `MeasurementStore` so
  `Auto` uses measured local hardware data (SPEC-0012-R4, R5), reloads
  active OCR and reranker sessions on policy change without restart, and
  displays a plain percentage/factor summary for users.
- Opt-in progressive reranker pack (`rerank/hs-rerank-1/6bc7caf4`, MIT,
  ~195 MB `published_mixed` ONNX) pinned in `stable.json` outside the
  first-run default download (D-0177). Settings now offers a one-click
  "Install & enable" button in Search options when the pack is not
  installed, switches to an instant on/off toggle once installed (no
  restart required), and allows removing the pack in Optional packs.

### Changed
- **Development process (ADR-0059).** The phased work-package plan is closed
  and archived in `docs/archive/plans/` with its agent briefs, the
  2026-12-01 audit, the performance plan, and the decision log; open work
  packages were closed as Done, and those never started as Dropped.
  Substantial changes now start from an approved plan in
  `docs/plans/<YYYY-MM-DD>-<slug>/plan.md` (template in
  `docs/plans/_template.md`). A plan is required for refactors,
  architecture, more than three files, dependencies, public contracts,
  defaults, and hard-to-undo work; obvious local fixes go straight to `main`.
  Progress is recorded one step per commit with `Plan:`/`Step:` trailers and
  a **Current state** block, so an interrupted or handed-off plan can be
  resumed from the repository alone. Plan work uses `plan/<slug>` branches;
  decisions live in each plan; the maintainer queue is
  `docs/plans/maintainer-queue.md`. `AGENTS.md`, `CONTRIBUTING.md`,
  `README.md`, and the docs, specs, and plans indexes describe the new
  process; ADR-0059 supersedes ADR-0017 decision 1 and ADR-0029 decisions 3
  and 6.
- Folders › Index health now shows only the neutral counts and no longer
  prints the per-reason partial-indexing and not-indexed lines in warning
  yellow, where a healthy index full of encrypted or image-only files read as
  broken. The reason breakdown moved to Settings › Advanced diagnostics as
  informational detail, shown only when the engine reports something (en and
  pt; SPEC-0014-R36 v0.17).
- Folders › Index health no longer shows a bare **Cancel** button beside the
  INDEXING badge, where it read as cancelling the panel. The one-shot action
  now sits with Pause/Resume/Full speed in Indexing status, is labeled
  **Cancel indexing**, and appears only while a reindex runs. Pause remains the
  persistent mode; Cancel ends the current run after the current file and
  leaves unfinished work queued (en and pt; SPEC-0014-R35 v0.16).
- The first-run welcome tour uses clearer copy. It now says Seeky finds
  documents by what is inside them even when the filename is forgotten, calls
  the privacy point "Private and local" and spells out that there is no
  account, cloud upload, or usage tracking, and says a dedicated graphics card
  is not required while a GPU can speed things up. English and Portuguese
  catalogs both updated.
- Large documents are no longer dropped by a global 25 MiB guard. The engine
  applies the per-format cap (PDF 512 MiB, Office/e-book 128 MiB, mail 256 MiB,
  text 32 MiB), reads only a bounded PDF prefix and tail before PDFium loads the
  file, and keeps a filename entry when a supported file is a permanent skip
  (ADR-0058; SPEC-0008 R7/R26/R27).
- Large documents now index in bounded passes. Text and PDF extraction stop at
  5,000,000 characters or 2,000 pages, commit what they covered with a
  `file_coverage` row, and continue from the next range; the semantic lane
  embeds at most 4,000 cache-missing passages per pass and the OCR lane at most
  500 candidate pages per pass, leaving the job pending for the next pass. An
  extraction whose memory cap is crossed keeps the largest prefix that fits and
  records the next range, or keeps a small result marked partial; the typed
  `MemoryLimit` remains only when no block fits (ADR-0058; SPEC-0008 R10/R25/R28,
  SPEC-0007 R45, SPEC-0009 R30).
- The hardcoded 2,000-chunk cap is retired; `max_chunks_per_file` defaults to
  `0` (disabled), so the extraction budget is the content bound and semantic
  work is bounded by its own per-pass budget. The index schema gains
  `file_coverage` (schema version 6), coverage health counts
  (`files_truncated`) with a per-reason breakdown, and two additive optional
  projections on a partial file: `partial_reason` on a search hit and `coverage`
  on the document view. Both are omitted when absent, so the v1 payload is
  unchanged for complete files. The result row, preview, and Folders health
  panel show a localized English/Portuguese "partially indexed" label with the
  typed reason, and an unchanged file is never replaced by a pass that would
  cover less than the stored version (ADR-0058; SPEC-0008 R29/R30).
- Folders › Indexing status: Full speed is now a toggle. While it runs, the
  button stays enabled and pressed; pressing it again returns indexing to the
  default speed instead of leaving you at full CPU until the backlog drains or
  the charger is unplugged. The note under the buttons says so, and the mode
  still comes from the engine (en and pt; SPEC-0014-R35 v0.14).
- Folders › Supported formats now splits plain text (`TXT` / `LOG`,
  subtitles, calendar and contacts) from markup (`MARKUP`: Markdown, RST,
  LaTeX, Typst, AsciiDoc), making the light-markup formats the engine
  already indexes visible (en and pt).
- Advanced diagnostics now say what each refusal is about. Every
  "not used" reason names the model, component and workload it was decided
  for ("bekko-a8m · text · Query: Not measured yet"), and a provider card
  lists the latest reason per scope under "Refusals" instead of one
  "Last refusal" note. A provider that was never measured reads "Not
  measured yet"; "Measured, but not faster than the CPU" is kept for one
  that was measured and lost (en and pt). The speed test's probe sessions
  no longer show up as the provider in use; afterwards the embedder is
  reloaded under the configured policy, and only WebGPU results that really
  ran on WebGPU, on the variant the selection looks up, are recorded.
  Diagnostics schema 2 numbers every event (`first_seq`), so a repeated
  choice after a reload is shown and the read and the live stream never
  double-list an event (SPEC-0012 R47–R51, SPEC-0014 R98–R100, WP-5.12).
- Folders refreshes less often while idle, pauses its status checks in the
  system tray, and refreshes immediately when the window returns.
- Desktop settings, folder changes, preview actions and search history run off
  the window thread. Startup resumes semantic work on the indexing scheduler.
- Automatic inference can use different providers for text queries and
  indexing on the same model graph. The speed test shows both measured winners.
- Exact dense search retains only its requested top results while scanning.
  Clean-shutdown recovery and semantic backfill use fewer startup queries.
- Search results tag each match kind in its own colour: keyword (blue),
  semantic (green), and filename (amber), as small pills that reuse the
  file-type badge's light and dark tint pairs. The label still names the
  kind, so colour is never the only cue.
- Advanced diagnostics: the provider section is readable. Speed measurements
  are grouped by model, with CPU and GPU side by side for each workload, and a
  repeated speed test replaces the values instead of adding lines. The
  provider currently loaded reads "In use", and an earlier refusal shows as a
  "Last refusal" note instead of overriding the badge. "Chosen for" names the
  model. Query latency is shown in milliseconds, and when the computer has no
  energy counter one sentence says so instead of "Not measured" on every line
  (SPEC-0014 R93–R97, WP-7.14). Right after a speed test, "In use" can name
  the test's last load until the next search; the engine fix is recorded for
  SPEC-0012.
- Search results show the file type as a coloured badge (PDF red, Word
  violet, spreadsheets green, presentations orange, everything else neutral)
  instead of plain text. The badge reuses the contrast-checked semantic
  token pairs, adds no palette, and still spells out the format.
- Installing the WebGPU pack takes effect without restarting Seeky; the
  "Restart Seeky to use the GPU" notice is gone (SPEC-0012-R39 v0.8,
  SPEC-0014-R81 v0.9, D-0188). Removing the pack still applies at the next
  start.
- Reworked the desktop search workspace with compact top navigation, a
  search-only query bar, denser result rows, and a resizable preview.
  Search history is available before typing and Ctrl+K or Command+K
  focuses the search field from any view. Search tips sit in the status
  bar. Local Files gives folder management priority over the optional
  semantic model download.
- Folder and provider confirmations now appear in a nine-second toast with
  a countdown bar that pauses while hovered or focused.
- Indexing SQL, O(1) unit counts, and job-queue optimizations
  (`crates/seeky-store`, `crates/seeky-engine`): replaced O(N²)
  `file_ids_under_path` table scans and N+1 companion probes with indexed
  `file_id_by_rel_path`, `ready_semantic_jobs`, and
  `ready_semantic_companions` SQL queries; batched `walk_root`
  `EnqueueJobs` into 256-job transactions; replaced O(N²)
  `SELECT COUNT(*)` scans in `apply_units` with O(1) incremental
  `WriterState` counts; added queue-epoch fast-lane claim prefetch
  (`Store::job_queue_seq`), single-snapshot root+signature lookup in
  `fast()`, zero-allocation `job_from_row`, and `prepare_cached` on hot
  queries. Measured on `sdc-s` (8,110 docs / 8,344 chunks, RTX 3090 +
  Core Ultra 7 265KF): WebGPU indexing dropped from 29.45 s to **22.58 s**
  (**-57.0% / 2.32×** vs original 52.47 s baseline, 369.5 chunks/s) and
  CPU indexing dropped from 73.77 s to **61.70 s** (**-26.0% / 1.35×** vs
  original 83.33 s baseline); see
  `docs/benchmarks/results/2026-12-02-indexing-sql-and-queue-opt/report.md`.
- Semantic indexing pipeline and SQLite writer throughput optimizations
  (`crates/seeky-engine`, `crates/seeky-store`): whole companion files
  bundled into a semantic window now commit in a single multi-file
  `CommitEmbeddings` transaction with 1-deep asynchronous overlap between
  inference and SQLite writes, `collect_companions` batches `roots` and
  `lookup_embeddings` queries per window, and the SQLite writer sets
  `temp_store=MEMORY` and `cache_size=-32000`. Measured on `sdc-s`
  (8,110 docs / 8,344 chunks, RTX 3090 + Core Ultra 7 265KF): WebGPU
  end-to-end indexing dropped from 52.47 s to **29.45 s** (**1.78×**
  faster, 283.3 chunks/s) and CPU indexing dropped from 83.33 s to
  **73.77 s** (**1.13×** faster); see
  `docs/benchmarks/results/2026-12-02-semantic-pipeline-opt/report.md`.
- WebGPU acceleration now runs on the shipped CPU-declared ONNX graphs
  (`bekko-a8m`, `hs-rerank-1`, and `ppocrv6-tiny`) without manifest edits
  (ADR-0053 decisions 1, 6, 11); `Engine::load_installed_ocr` honors the
  active provider policy instead of hardcoding `SessionConfig::default()`,
  `Engine::set_provider_policy` reloads an active reranker on policy
  change, and WebGPU cross-encoder reranking batches up to 10 pairs per
  dispatch (`seeky-search`, 2.2× faster than 4-pair CPU micro-batches on
  RTX 3090, 4.8× faster than CPU).
- Desktop UI copy and capability cleanup: removed unshipped NPU and
  unavailable visual chips from Search capabilities on Local Files,
  retired dead NPU/OpenVINO strings from the `en`/`pt` catalogs, updated
  the Local Files supported-formats panel to reflect all 9 indexed format
  groups (`PDF` with OCR, `DOCX`/`ODT`/`RTF`, `XLSX`/`XLS`/`CSV`, `PPTX`,
  `EPUB`, `EML`/`MBOX`, `TXT`/`MD`/`RST`, `HTML`/`JSON`/`YAML`/`XML`, and
  opt-in `CODE`), aligned CPU/OCR copy with engine behavior, and refined
  search hero and keyword-tag wording.
- First run opens a short welcome tour: what Seeky does, how to search
  (phrases, AND/OR, +/-, `ext:`, `in:`, dates), one Download button with
  one progress bar for the whole default set, and adding the first
  folder. It can be closed at any step and opens by itself only while
  the search model is missing. "Search tips" on the search page reopens
  it. The Local Files page replaces its per-file download tables with a
  compact setup card (components and licences under "What's included"),
  shown only while something is missing.
- Settings redesign: on/off settings (code indexing, OCR, reranking,
  search history, GPU background indexing) are real switches beside their
  description instead of text buttons. When the GPU pack is not installed,
  the WebGPU card downloads it in one click and then asks for a restart.
  The GPU notice uses plain wording ("Show GPU tips again" instead of
  "Reset offer") and its reset link appears only after a dismissal.
  Pack, dialog, and diagnostics buttons are styled and sized consistently,
  and the advanced-diagnostics icon is sized to the row.
- The application version is 0.7.0. Release 0.6.1 shipped the welcome
  tour, the Settings redesign, and the semantic-indexing fix; 0.6.0 was
  the first Windows release. The published asset manifest requires at
  least 0.6.0. Installers are `Seeky_0.7.0_x64-setup.exe` and
  `Seeky_0.7.0_x64_en-US.msi`.
- The opt-in WebGPU acceleration pack is offered in 1.0 (ADR-0057). The
  WP-5.11 gate on an RTX 3090 measured `sdc-s` indexing at 1.65× the CPU
  speed (95 % CI 1.54–1.71) against ADR-0053's 2.0×, with parity, search
  interference (1.21) and cold start (2.63 s) passing. The maintainer chose
  to ship it; the gate's throughput criterion is now a 1.5× floor
  (SPEC-0012 v0.7 R46). No speedup above 1.65× is claimed.
- The default indexing window is 128 passages and 32,768 tokens (was 32 and
  8,192), chosen by the `sdc-s` batch sweep (ADR-0056): from 8 to 128,
  throughput rises on CPU and WebGPU, then stays flat. The embedder still
  splits each window into micro-batches of 32 passages, as measured.
- Semantic indexing is about 3.8× faster on `sdc-s`: picking the next job
  no longer recounts every passage's vectors (`coverage()`) on each claim,
  which made indexing quadratic in the number of files; it reads only the ids
  of building generations, and the per-candidate job reads use cached
  statements. Measured on the batch-sweep report.
- Semantic indexing batches across files (SPEC-0007-R19 v0.6, D-0182): when a
  file's cache-missing passages do not fill an `embed_passages` window, the
  window is topped up with passages of the next ready files of the same
  generation and no lower priority. Their vectors fill the embedding cache only,
  so every file still commits on its own. Small files no longer cost one model
  call each. `SEEKY_INDEX_BATCH_SIZE` lets `seeky-bench` sweep the batch size.

### Fixed

- Onboarding, Folders, asset repair, and optional packs show the same download
  bar, byte count, percentage, and installation state. Progress keeps completed
  files and assets in the total across retries and long transfers
  (SPEC-0014 R34/R61/R81).
- Index health now names why files are not indexed instead of saying only
  "the content could not be indexed": the Folders panel groups files with no
  content by their typed result (`encrypted`, `empty`, `image_only`, and the
  other fast-lane reasons) and shows the count for each. Image-only PDFs that
  OCR completed no longer stay marked as partially indexed, including rows left
  by earlier builds, and a v2 reindex updates "Last indexed" and the activity
  state without a restart. Semantic coverage now shows its percentage on every
  measurable row, including `100 %` (SPEC-0007 v0.12, SPEC-0008-R29 v0.12,
  SPEC-0014 R32/R36 v0.15, D-0217).
- Folder removals discard descendant jobs and results. A late extraction pass
  cannot publish after its path has been removed, and a changed or cancelled
  pass leaves the job pending. Resuming a large document preserves all its
  committed passages through the final range (SPEC-0007 R12/R16/R42,
  SPEC-0008 R25).
- Watched paths and result opening check for links below registered roots
  before reading or handing files to the system (ADR-0006).
- The v1 indexing path can build a lexical index before a model or runtime is
  installed. Provisioning checks each redirect before following it
  (SPEC-0013 R15/R17/R24).
- Release bundle builds carry the generated third-party notices and remap the
  checkout and Cargo dependency paths in compiled Rust diagnostics
  (SPEC-0015 R2/R11/R25).
- In Settings, Auto confirms automatic runtime selection. The CPU vs. GPU
  speed test can use a text model installed during the current session, shows
  actionable alerts when a prerequisite is missing, and logs a redacted failure
  reason. Its overall timing summary is separate from per-workload choices.
- Startup diagnostics report basic hardware before ONNX Runtime is installed
  and distinguish an unavailable adapter probe from an empty adapter list.
- Indexing power gating now falls back to the probed hardware power state when
  the live governor power source is `Unknown` and checks every GPU (not only
  `device_index == 0`) for discrete adapters; transient CPU fallback sessions
  are released when AC power returns (SPEC-0012-R9/R52, D-0209).
- The Settings speed-test panel now keeps the overall speedup headline (and the
  GPU-unavailable message when WebGPU fails to run) alongside the independent
  Query/Indexing embedder winners; `set_backend`, `set_search_history_enabled`,
  and the tray Pause/Resume action share the serialized async settings path.
- `walk_root` now computes missing files immediately before `PruneMissing` so
  concurrent fast-lane inserts during a walk cannot undercount removed files.
- Explicit `Store::shutdown` now always attempts a `TRUNCATE` WAL checkpoint so
  the clean-shutdown stamp is written reliably after heavy indexing.
- Model packs no longer repeat their model directory inside the asset cache.
  The pack files (`model.json`, tokenizer, ONNX, parity) now sit directly
  under `assets/embedding-model/<id>/<version>/` and
  `assets/reranker-model/<id>/<version>/`, while `licenses/` keeps its own
  path. A cache written the old way is compacted in place when the app opens,
  before the engine resolves a model from it.
- `seeky-bench perf` records latency at the requested progressive search
  emission and uses Hybrid for the corresponding indexing interference run.
  Use `--interference-corpus` to measure a separate background indexing corpus.
- Update Calamine to 0.39.0 for RustSec advisory RUSTSEC-2026-0628,
  which covers crashes and excessive memory use while reading malformed spreadsheets.
- A folder nothing has been indexed from no longer reads "fully embedded
  100 %". With no indexed document, its card now says "no documents indexed
  yet" (pt: "nenhum documento indexado ainda"), with no percentage, bar, or
  counts; a folder whose documents have no text still reads complete (field
  bug F3, SPEC-0014-R32 v0.13, D-0205).
- Search results no longer repeat the same file multiple times with different
  scores when several chunks of one file match (`crates/seeky-search`,
  SPEC-0010-R9). When the document layer is enabled (`document.enabled = true`),
  every emission (`Instant`, `Hybrid`, `Refined`, `Reranked`, and blocking) now
  hydrates the full fused pool so multi-chunk files cannot starve `limit`,
  collapses hits to one representative passage per document (preferring
  quoted-phrase matches per R14 and reranked passages when a cross-encoder ran),
  and unions match tags (`keyword`, `semantic`, `filename`) across the
  document's matching chunks. The frozen v1 path (`document.enabled = false`)
  is unchanged.
- File-watcher events on Windows no longer get silently dropped when a
  canonicalized root carries a `\\?\C:\…` verbatim disk prefix and the watcher
  emits a plain `C:\…` path (or different casing): `relative_rel_path`,
  `is_ignored_under`, and `root_relative` now normalize Windows verbatim disk
  prefixes before stripping the root, so newly added or modified files in
  watched folders are indexed automatically without clicking Reindex.
- The Folders view now refreshes semantic coverage and lane counts live as
  indexing runs or resumes after restart. `createIndexingController` previously
  ignored `job_finished`, `progress`, `backlog_drained`, `lane_paused`,
  `lane_resumed`, and `reconcile_finished` on `"index-event"`, leaving the UI
  frozen on its startup snapshot until the user clicked Reindex.
- Semantic indexing resumes reliably after restart or crash without racing
  initialization: `Engine::open` now binds `engine_state` before starting the
  scheduler threads, resumes interrupted `building` generations in addition to
  backfilling active ones, and clears any lazy-load failure cooldown and
  re-arms `ModelUnavailable` jobs when provisioning attaches or finishes
  installing/repairing assets.
- Semantic indexing throughput and scaling: `WriterState` now maintains O(1)
  cached per-instance `vector_entries` counts instead of running
  `SELECT COUNT(*)` over `vector_entries` on every `CommitEmbeddings`
  transaction, `commit_embeddings` / `write_cache` use `prepare_cached`,
  and `FileLaneExecutor` / `ensure_engine` now pass `GovernorHint` batch-size
  and thread budgets (including Full Speed) to
  `TextEmbedder::apply_governor_hint`.
- Semantic coverage could read more passages embedded than exist ("12,750
  of 11,841 embedded"). Deleting passages left their index rows behind:
  removing a folder kept every vector and keyword-index row of its files,
  an OCR re-run kept the replaced text's vectors, and an embedding batch
  could land after its file was re-indexed. Since passage ids were reused,
  new text could inherit an old passage's vector or keywords. Each path now
  removes the rows with the passage, passage ids are never reused, a
  superseded embedding batch leaves its job pending so the current text is
  embedded, and opening the store repairs rows an older build leaked (it
  logs counts only).
- Adding a folder now indexes it. Before, the folder was only registered and
  watched, so the files already in it were never scanned and the folder sat
  at "0 documents · ready to index" until a manual Reindex or a restart. Add
  folder now starts the same scan as Reindex, in the background, and the
  notice says indexing has started (en and pt; field bug F1, D-0196).
- A result's score no longer shows as a huge negative number such as
  -6,270,081,996,917.73. When the reranker scored every hit below zero, the
  engine divided by a near-zero maximum; such a list is now min-max
  normalized, so the best hit reads 1.00 and every score lies between 0 and
  1. Lists of positive scores, and the order of every list, are unchanged
  (D-0195).
- Semantic search now covers files that were indexed before the embedding
  model was installed. Those files got keyword indexing only, and nothing
  ever queued them for embedding: semantic coverage stopped at the few files
  that changed later (0.7 % on one 4,930-file folder), and Reindex could not
  help because it skips unchanged files. Every engine open and every model
  load now queues each file that has no vector in the active generation;
  files already queued are left alone (field bug F2, D-0194).
- The spec-named test check (`tools/spec-tests`) now enforces names it used
  to skip without saying so. It reads every table in a spec's §6.1, including
  those under `####` subheadings (SPEC-0014's v2 tables, WP-7.3 onward, were
  never checked). It reads names out of annotated rows (a `†` marker, a
  parenthesised note, a `; gate …` tail, or a `+ inspection` part), skips
  only "Manual check" tables, and counts a Rust `tests/<name>.rs` target as
  the test `<name>`. 260 more names are enforced (1,214 in all). Five
  existed under other names and their specs now name them (SPEC-0006,
  SPEC-0007-R23 and R25, SPEC-0014-R52 and R56; D-0203). The four that did
  not exist are now written: the desktop grants no opener, filesystem, or
  shell permission (SPEC-0014-R52); a killed engine process releases the
  index lock (SPEC-0007-R13); and query analysis stays under its 1 ms p95
  budget (SPEC-0010-R21).
- Choosing Auto, CPU, or WebGPU in Settings no longer fails with "Couldn't
  load that backend", and the configuration snapshot reads again. The
  installed-asset resolver returned the asset root as the model directory,
  but the published packs keep `model.json` under
  `models/<kind>/<name>/<revision>/`, so no model could load. The embedder and
  reranker directories now resolve to the folder holding `model.json`.
- WebGPU is offered on machines with a supported GPU. `get_status` reported
  only `cpu`, and the WebGPU loader treated the default probe's unknown GPU
  field as "no compatible GPU", so an installed pack showed "Restart to use"
  forever, even after a restart.
- The per-lane rate in the folders view no longer overstates the queue's
  speed. With `3,582 pending` it read `1,197.6/s` while the lane took
  minutes: it averaged each job's own speed (so many tiny jobs outweighed one
  slow file, the time between jobs was left out, and passages were added to a
  figure meant for files) and it never fell back when the lane stalled or
  drained. It is now the jobs that left the queue per wall-clock second over
  the last 10 s, in the same unit as `pending`, never above the real drain
  rate, and `0` when the lane is idle or paused (SPEC-0007 §4.4 v0.7).
- Installing the optional WebGPU pack from Settings (either via the "Install
  GPU pack" button or the WebGPU backend card) no longer fails when ONNX
  Runtime is not yet provisioned: `Engine::install_webgpu_pack` now plans
  against `first_run_profile()` instead of calling `detect_hardware()` (which
  required a loaded runtime). Failed installs from the WebGPU backend card
  also surface their error alert inside the Compute backend panel.
- Semantic indexing no longer stalls with "model_unavailable" failures.
  The semantic lane only read an already-loaded model, and a backend or
  provider-policy change empties that slot, so every file it claimed
  failed until a search happened to reload the model. The lane now loads
  the model itself (retrying a failed load every 30 s), and files that
  failed only for that reason are queued again once the model loads.
- The first-run download no longer crashes the app: the HTTPS transport now
  selects the platform TLS stack (SChannel on Windows) and the OS trust store
  explicitly. Before, ureq fell back to its default Rustls provider, which
  this build does not compile in, and panicked on the first request. Checked
  against the published `assets-stable-2026.12.01` release: the 194 MB
  default set (runtime, model, OCR pack) downloads, verifies, and installs.
- OCR now actually runs in the app: the engine loads the installed PP-OCRv6
  tiny pack (`Engine::load_installed_ocr`) at startup (off the startup path),
  after first-run provisioning, and when OCR is switched back on. Before this,
  the OCR step had no production loader and scanned pages stayed `ImageOnly`.
- First-run downloads no longer miss the ONNX Runtime library: the
  `runtime/onnxruntime/1.32.0` files for Windows x64, Linux x64, and macOS arm64
  are uploaded to the draft `assets-stable-2026.12.01` release the manifest
  points at.

### Added
- Strict Boolean and exact-phrase search ([ADR-0055](../../adr/0055-strict-boolean-and-phrase-search.md),
  SPEC-0010 v0.4 R14, R59–R62): explicit uppercase `AND`/`OR`, unary `+term`,
  `-term`/`-"phrase"`, `"exact phrase"`, and `(...)` trigger document-scope
  strict lexical candidate gating pushed down as `UnitFilter::Files` to all
  retrievers (lexical, dense, filename) with zero tolerance for missing
  mandatory terms or present excluded terms, while keeping semantic similarity
  for ranking survivors and leaving plain queries unchanged.
- The PP-OCRv6 tiny CPU OCR pack (ADR-0049) in the `stable` manifest
  (`ocr/ppocrv6-tiny/2ba1506c-2612ab37`, Apache-2.0, 6.3 MB) with its pack
  recipe (`tools/model-export/recipes/ppocrv6-tiny/`), so first run installs it
  with the default set.
- `seeky-bench ocr`: the OCR Stage B measurement on the product OCR engine
  (O1 page p95, O2 added RSS, O4b on a fixed-seed synthetic no-text slice, and
  S2/S5 while OCR runs on an existing index). It never records file names,
  paths, or recognized text.
- A Windows build and install guide: prerequisites, PDFium staging, MSI/NSIS
  output, install and first-run checks, and troubleshooting
  ([`docs/user/build-and-install-windows.md`](../../user/build-and-install-windows.md)).
- CPU OCR pack surface checks and Settings OCR switch (WP-3.8 slice 4):
  `InstalledAssets::ocr_pack_dir()` asset-ID resolution, SPEC-0009-R6 manifest
  licence/O3/forbidden-candidate tests, persisted `ocr.enabled` toggle (default
  on per ADR-0049), `get_ocr_enabled`/`set_ocr_enabled` shell commands, and
  localized `en`/`pt` Settings switch ([PR #163](https://github.com/bgeneto/seeky/pull/163)).
- WebGPU pack Settings completion (WP-7.12 / audit U3): `installed_bytes` on
  `OptionalPack` (R80), `TauriProvisionSink` forwarding byte-level
  `provisioning-progress` (`received`/`total`) and `capabilities-changed` events
  (R81), `get_use_gpu_for_background_indexing` + Settings background-GPU switch
  with AC-power rule hint (R83), and SPEC-0014 R80–R84 component tests
  ([PR #161](https://github.com/bgeneto/seeky/pull/161)).
- Local search history in the desktop shell and UI: six one-call Tauri commands
  (`record_search`, `list_search_history`, `delete_search_history`,
  `clear_search_history`, `search_history_enabled`, `set_search_history_enabled`),
  the keyboard-accessible History disclosure in Search, the Settings toggle with
  turn-off confirmation dialog, 18 en/pt catalog keys, and all SPEC-0014 R72–R79
  named tests (WP-7.10, ADR-0045, audit U2/B7,
  [PR #159](https://github.com/bgeneto/seeky/pull/159)).
- Semantic-lane OCR scheduling and provenance (WP-3.8 slice 3): typed per-page
  and per-file OCR outcomes, schema migration step 5 (`user_version` 5)
  provenance tables, transactional `source='ocr'` passage persistence,
  governor/concurrency/session lifecycle, `JobFinished.ocr` event summaries, and
  all 32 SPEC-0009 R11–R15/R19–R22/R25–R28 named tests (audit U1,
  [PR #158](https://github.com/bgeneto/seeky/pull/158)).
- Engine-supplied `QueryEnvironment` on both `Engine::search_ranked` and the
  progressive session path: resolves UTC `now` from the engine clock seam,
  distinct indexed `files.ext` values cached per store commit sequence, and
  registered roots from `Engine::list_roots` so inline `ext:`, `in:`, and
  pt/en relative-date filters work in the app (WP-4.2, SPEC-0010 R13–R22,
  audit B2, [PR #157](https://github.com/bgeneto/seeky/pull/157)).
- Opt-in progressive reranking toggle in Settings (`10×1` cross-encoder pass,
  off by default): persisted in `seeky-engine` under `search.reranking_enabled`,
  exposed through `get_reranking_enabled` / `set_reranking_enabled` Tauri
  commands, and surfaced in Settings with localized `en` and `pt` copy (WP-4.8 /
  U5, D-0177).
- A release build can run semantic search: the committed manifest pins the ONNX
  Runtime 1.32.0 runtime asset for Windows x64, Linux x64, and macOS arm64, each
  rebuilt byte for byte from a pinned upstream wheel by a committed recipe, and
  the engine resolves the runtime, the model pack, PDFium, the reranker, and the
  WebGPU plugin from the installed asset set by asset ID with no environment
  variable (SPEC-0013-R22, R43; audit B1,
  [PR #149](https://github.com/bgeneto/seeky/pull/149)). Nothing is published:
  the manifest change waits in the maintainer queue.
- First-run provisioning: `plan_first_run` reports what the default set needs,
  its size, and its licence; `apply_first_run` installs only what is missing;
  the Folders screen shows the plan and starts the download while filename and
  keyword search stay usable (ADR-0018).
- The R43 hardware check the spec names: `cpu_provider_of_1_32_matches_previous_reference`
  re-embeds the pack's reference vectors on the 1.32 CPU provider with
  SPEC-0005's tolerance, compiled only under `hw-tests`.
- The eight WebGPU tests the 2026-12-01 audit listed as missing now exist
  hardware-free, with fakes for the plugin, the adapter, and the session:
  plugin registration failure and absence, no device, parity reuse and
  per-component disabling, `Auto` keeping the CPU for queries, the pack notice
  and per-platform size rows, the Settings pack row, and the gate verdict
  (SPEC-0012 R39-R45, SPEC-0013 R39-R42/R44, SPEC-0014 R82/R85/R86; audit B5,
  [PR #150](https://github.com/bgeneto/seeky/pull/150)).
- The Settings pack row, provider override, refusal guidance, and PoC-string
  retirement each have the Settings test their spec names, and an explicit
  `npu` request keeps its typed refusal
  (`explicit_npu_request_keeps_a_typed_refusal`).

### Changed
- `RerankConfig::default()` now defaults to opt-in `10×1` (`enabled: false`,
  `documents: 10`, `passages_per_document: 1`, `max_pairs: 10`,
  `latency_budget_ms: None`), moving the default schema-2 ranking config hash to
  `d65a09106850b0462b9d70a471592375dbf1415308ffe61c302fa6b7aef30db5` (WP-4.8 /
  U5, D-0177).
- The ranked tie order stays what SPEC-0010-R8 specifies for the 1.0 release
  candidate: ADR-0041's checkout-independent order is Proposed, needs a
  `seeky-core` field and an R8 amendment, and runs after the release (D-0172).
  Phase 10, the optional visual pack, is the maintainer's open scope question
  in plan §16 rather than an agent-deferred row.
- A missing runtime, model, or PDFium is a typed `asset unavailable: <asset>`
  error, localized in English and Portuguese, instead of a message naming an
  environment variable; a debug build keeps its documented overrides, and a
  provisioned PDFium asset now takes precedence over the installer's bundled
  copy (SPEC-0013-R22, R24).
- A 1.0 build no longer offers the NPU provider option or an "OpenVINO IR"
  diagnostics row: `npu` stays a wire value on the policy and the status
  payload so the post-1.0 bake-off can reuse it, and the engine is untouched
  (ADR-0038, D-0175).

### Fixed
- Six findings from the [2026-12-01 desktop validation](../../validation/2026-12-01-desktop-manual-validation.md)
  are fixed, each with a regression test: F1 the search field accepted no
  typing or paste under React Strict Mode's effect replay, so Enter never ran a
  query ([#151](https://github.com/bgeneto/seeky/pull/151)); F2 a root with no
  semantic generation showed "0 %" instead of the localized unavailable state
  ([#152](https://github.com/bgeneto/seeky/pull/152)); F3 the filter report
  counted pre-dedupe hits rather than the rows it shows
  ([#153](https://github.com/bgeneto/seeky/pull/153)); F4 the list, count,
  empty state, and preview could disagree after clearing or switching views,
  and a late document reply could repaint a discarded preview
  ([#154](https://github.com/bgeneto/seeky/pull/154)); F6 filter bounds clipped
  digits at the default window size and used the wrong date convention
  ([#155](https://github.com/bgeneto/seeky/pull/155)); F7 unavailable provider
  explanations failed contrast in their disabled rendering
  ([#156](https://github.com/bgeneto/seeky/pull/156)). F5 (locators) and F8
  (the WebView's own query suggestion) stay open in that validation record.
- The user guide no longer sends people to a local Gety installation or an
  OpenVINO IR file for the model, ONNX Runtime, or PDFium. Both languages now
  say what the build really resolves: PDFium staged by
  [`tools/seeky-pdfium`](../../../tools/seeky-pdfium/README.md) where the engine looks for
  it under the application's `resources/pdfium/`, and the model and runtime from
  the explicit paths in
  [`apps/desktop/README.md`](../../../apps/desktop/README.md), with the debug-only
  `SEEKY_*` overrides. Nothing is read from another application's installation
  (audit N1).

### Added
- A committed [soak runbook](../../benchmarks/soak-runbook.md): the deterministic
  accelerated harness that is already green, and the wall-clock 72-hour run with
  its samples, pass criteria, and where its report goes. The 72-hour run stays
  queued in the PERF QUEUE (WP-8.2).
- A CI check that every test a spec names for an **Implemented** requirement
  exists (`tools/spec-tests`, job `Spec-named tests exist`). It reads the §6.1
  tables and each requirement's status, counts a name as present only when code
  defines it or a test registers it, and keeps the known gaps in
  `tools/spec-tests/known-missing.txt` with a reason each — a file that fails
  the build when it grows or when it lists a test that now exists (audit C-S4;
  184 gaps at 853 enforced names, 17 flagged as likely renames).
- **Refreshed `sdc-v3` dev judgment set and same-index Q1/Q2 evaluation (D-0169):**
  published `bench/qrels/sdc/sdc-v3/` (`pool_unjudged: 0`, +2,398 document /
  +2,706 passage judgments over `sdc-v2` covering the 8,110-doc structured
  extractor index, `test` untouched) and updated `tools/sdc-v2` to carry over
  prior pools and `excluded_queries`. Same-index evaluation at `0.00%` unjudged
  confirms Q1 (`q1-mmr-off` 51.92 vs BM25-only 44.62 and dense-only 35.70) and
  isolates true cross-lingual RRF dilution (`dense-only` 48.16 vs RRF 12.80).

### Changed
- **Query-class-weighted RRF (`u0b-cand-b`) is now the 1.0 progressive fusion default (ADR-0054, maintainer-approved 2026-12-01):**
  `FusionConfig::default()` now uses `FusionKind::QueryClassWeighted` (`k = 60`,
  `Conceptual: dense=3.0 / lexical=1.0 / filename=0.1`,
  `Identifier: dense=1.0 / lexical=1.0 / filename=0.1`, `Mixed`/`Navigational`:
  equal `1.0`). Measured `+8.93 [+5.74, +12.45]` weighted nDCG@10 (`60.85` vs
  `51.92`) and `+16.62` cross-lingual on `0%`-unjudged `sdc-v3` dev, confirmed
  on `sdc-smoke-v1` (`+11.56` pt, `+5.49` en, `+7.12` cross-lingual). The frozen
  v1 path (`baseline_config`) stays equal-weight `Rrf`. Needs a WP-1.8
  `smoke-rebaseline: ADR-0054` label on the next PR.
- The plan's status table is true again (v2.3): §15.2 has one row per phase in
  order instead of six phases reading "Not started" while §15.3 carried their
  work, WP-2.6, 2.11, 2.12, 3.9, 4.1 and 4.9 close as Done with their
  measurement leftovers named and pointed at the work package that owns them,
  and WP-4.2 (the app never supplies `now`, the extensions, or the roots) and
  WP-5.10 (SPEC-0012 R39–R45 still Open) go back to In progress (D-0162).
- **WebGPU replaces CUDA as the 1.0 GPU acceleration path (ADR-0053).** The
  opt-in pack now runs the same deployed models through ONNX Runtime's native
  WebGPU execution provider on Windows x64 (D3D12), Linux x64 (Vulkan), and
  macOS arm64 (Metal). The MIT plugin and ONNX Runtime 1.32.x are normal Seeky
  assets; there is no NVIDIA origin, vendor terms acceptance, or CUDA download.
  The provider selector offers `WebGPU`, `Auto` still requires parity and a
  measured win, and CPU remains the default and fallback. The CUDA provider,
  `cuda-poc` feature, freeze refusal, pack, offer, and Settings strings are
  removed. First validation: parity mean cosine 0.999867 on the deployed Bekko
  graph and identical `sdc-smoke dev` ranking quality; the 2× indexing gate is
  not yet measured ([report](../../benchmarks/results/2026-11-30-webgpu-bekko/summary.md)).
  New work packages WP-5.10, WP-5.11, WP-6.8, WP-7.12; WP-5.8/5.9/6.7/7.11
  cancelled.

### Added
- Plan §15.1 now defines the two statuses the work-package table already used,
  **Cancelled** (superseded before delivery) and **Deferred (post-1.0)** (moved
  past 1.0), so a phase can be Done with them and `tools/plan-status` stops
  listing cancelled or deferred work packages under "Ready now".
- The source-code setting now holds on the lane, not only at accept time: a
  `Code` job that an enabled session queued and a lane claims after the setting
  was turned off settles as skipped without extraction, and a job that commits
  while the setting is being turned off removes what it wrote. No source file
  gains a row while the setting is off (SPEC-0008-R6,
  `code_job_claimed_after_disabling_creates_no_row`).
- Agent housekeeping is now a documented part of the definition of done: each
  lane builds into `G:\seeky-targets\<branch>` and keeps scratch files under
  `G:\seeky-scratch\<branch>`, never on C:, and removes its worktree, branch
  (local and remote), target, and scratch directories once its PR is merged.
  The orchestrator checks this after every merge. See
  [`agent-briefs.md`](../plans/agent-briefs.md) §1 and §3.
- `npm run theme:check` is listed with the other checks in `AGENTS.md` §5 and
  `CONTRIBUTING.md`; CI already runs it.
- Windows desktop manual validation for Phase 0 and WP-7.4, WP-7.5, and
  WP-7.7. The Phase 0 smoke passed. The report records Phase 7 findings,
  reproduction steps, and acceptance checks for each correction.
  [Validation report](../../validation/2026-12-01-desktop-manual-validation.md)
- **WebGPU pack provisioning and Settings install/remove (WP-6.8, WP-7.12).**
  Three platform `execution-provider` assets are staged from the pinned
  `onnxruntime-ep-webgpu` 0.6.0 wheels with their MIT licence, upstream
  third-party notices, and a Seeky component notice naming ONNX Runtime,
  Dawn, DXC, and the Agility SDK; published as 17 content-addressed files to
  the draft `assets-stable-2026.12.01` release and pinned in the committed
  manifest. `Provisioner::plan_pack`/`remove_pack`, the engine pack control,
  the shell commands, and the Settings buttons now install, remove, and report
  the restart requirement. The ONNX Runtime 1.32 runtime asset and the
  first-run default-set wiring remain open.
- Settings commands for notices, optional-pack size and licence, source-code
  indexing, the provider policy, the CUDA offer dismissal, and whether the
  GPU may be used for background indexing. Settings now shows notices, pack
  size and licence, the provider list, the offer dismissal, and the
  source-code control ([PR #144](https://github.com/bgeneto/seeky/pull/144)).
  The GPU install confirmation is not in 1.0.
- Local search history is specified and accepted (SPEC-0002 R50–R60,
  SPEC-0014 R72–R79, ADR-0045, D-0152–D-0155). The store and engine API are
  in [PR #146](https://github.com/bgeneto/seeky/pull/146). The History screen
  is not in the app yet.
- **Pool-completeness diagnostics in `seeky-eval` / `seeky-bench` (SPEC-0003-R34, D-0105):**
  added `condensed_ndcg_<k>` (judged-only condensed-list nDCG@k) and
  `unjudged_rate_<k>` as disclosed secondary metrics in `MetricSelection::default()`
  and `seeky-bench`'s `DEFAULT_METRICS`. Primary `ndcg_10` and all gate rules
  are unchanged.
- **CUDA wave specs accepted (ADR-0050, PR #134):** `SPEC-0012` v0.5 (R31–R38;
  R23–R24 superseded; R9, R10, R30 amended; D-0144 asset-cache-only NVIDIA
  library preloading), `SPEC-0013` v0.7 (R33–R38, §4.9 ORT 1.22.0 / CUDA 12.x /
  cuDNN 9.x pins), and `SPEC-0014` v0.5 (R65–R71, §4.16 Settings CUDA pack row
  and PoC string retirement) accepted under ADR-0029 (D-0145).
- **Opt-in NVIDIA CUDA acceleration pack planned for 1.0 (ADR-0050):** on
  Windows x64 and Linux x64, users may install a CUDA pack that runs the same
  default models on an NVIDIA GPU (no reindex, no change in results); the
  NVIDIA libraries download from NVIDIA after the user accepts its terms.
  A GPU stays optional and never the default; budgets stay CPU-only. Amends
  ADR-0038 (1.0 is no longer CPU-only inference; NPU stays deferred) and
  replaces the WP-5.7 CUDA freeze. New work packages WP-5.8, WP-5.9, WP-6.7,
  WP-7.11.
- **Chunking target and Stage C artifacts (WP-2.6/WP-2.10):** a pinned
  256/32/24 target plan (no default change), the dev-only Stage C driver with
  its predeclared candidates, and the 384/48 vs 256/32 chunking pair.
- **Crash, soak and security hardening (WP-8.2/WP-8.4):** crash injection at
  three commit boundaries with integrity-checked recovery, idle maintenance,
  a deterministic watcher-churn soak harness, and a security-review record;
  the fuzz budget is 0.25 CPU-hours, so SPEC-0008-R12 stays open.
- **OCR default decided (ADR-0049):** PP-OCRv6 tiny (6.2 MB, ONNX Runtime,
  Apache-2.0) is the provisional CPU OCR model and OCR will be on by default;
  no GPU OCR pack for 1.0. The det+rec engine is in `seeky-infer`
  ([PR #133](https://github.com/bgeneto/seeky/pull/133)); it is not wired into
  indexing yet, so scanned PDF pages stay `ImageOnly` and are findable by
  file name only. Candidate-page rasterization and PNG, JPEG, and WebP
  decoding are in `seeky-extract` ([PR #143](https://github.com/bgeneto/seeky/pull/143));
  they are not called from indexing yet.
- **59 more plain-text formats are indexed (SPEC-0008 v0.6):** TeX/LaTeX,
  BibTeX, Typst, AsciiDoc, Org, Textile, wiki markup, Texinfo, POD/RDoc,
  Fountain, NFO, subtitles (srt, vtt, sbv, ass, ssa), calendar and contact
  files (ics, vcf), TSV, and the Markdown, reStructuredText, HTML, XML,
  JSON, and JSONL variants (mkd, mdown, mdx, rmd, qmd, xhtml, rss, fb2,
  json5, ndjson, ...). Binaries, archives, and media stay excluded.
- **1.0 default stack confirmed on `dev` (ADR-0048):** FTS5 `uniform` +
  filename + dense `bekko-a8m` + RRF k=60 + dedupe + MMR 0.25 weigh 45.66
  weighted nDCG@10 on `sdc-v2` dev, with no held-out confirmation by ADR-0047.
- **BM25 k1/b travel with the query (WP-4.6):** the lexical query can carry
  explicit parameters, read from `RankingConfig.length`, while the shipped
  1.2/0.75 path is byte-identical and needs no rebuild.
- **Analyzer routing (WP-3.9):** `SEEKY_ANALYZER_POLICY` selects a routed
  analyzer from the indexed document languages (default `uniform`; a mixed
  pt/en corpus stays uniform).
- **Release 1.0 decides on `dev` (ADR-0047):** Stage C confirmations run on
  the full `sdc-v2` `dev` split with predeclared candidates and no tuning; the
  SDC `test` split stays sealed, and the test pool (`sdc-v2.1`) is no longer
  on the 1.0 path. Reports state that they have no held-out confirmation.
- **Identifier searches rank the exact match first (WP-4.2):** an
  identifier-bearing query now requires its identifier tokens in the lexical
  query while the context stays optional; on `sdc-v2` dev this lifts weighted
  nDCG@10 by 11.48 points, with no config default changed.
- **Reranker construction and cache (WP-4.8):** the engine builds an
  optional cross-encoder pack at open, caches the instance, and falls back
  to the fusion order on any failure; no pack is named by default and the
  pack stays outside the 350 MB default download.
- **Generation lease (WP-4.3):** a reader pins the published generation set
  under the promotion lock and each snapshot opens against the leased
  generation, so a concurrent promotion cannot invalidate a read; dropping
  the lease releases the pin deterministically.
- **Provision capability/coverage snapshot (WP-6.2):** the engine exposes a
  path-free `ProvisionSnapshot` with its capabilities and per-class coverage,
  and CI builds `seeky-provision --features http` on Linux.
- **Failed searches recover (SPEC-0014-R27):** a session that terminates
  `Failed` keeps the last result list, shows one localized error keyed by
  the typed cause, and offers a retry of the same query; completed,
  cancelled, and superseded sessions show no error, and raw engine text is
  never rendered.
- **Search history is now a required feature (ADR-0045):** the Search view
  will list previous searches with their date and time and run them again;
  history is local, never logged or sent, keeps at most 180 days and 1,000
  entries, is on by default, and can be cleared entry by entry or in full, or
  turned off. Vision §4/§5 updated; implementation is planned as WP-7.10.
- **B0 re-baseline on `sdc-v2` (dev):** PoC hybrid 34.19 vs BM25-only 28.98
  weighted nDCG@10 (+5.20 points [+2.18, +8.39]) and dense-only 33.34
  (+4.36 vs BM25, a tie with the hybrid), on 226 evaluated queries with
  0.00-0.33 % unjudged top-20; the report discloses the 38 code-enabled and
  18 filtered queries it cannot score.
- **CSP and accessibility closure (WP-7.9):** a strict content security policy
  (no `unsafe-eval`, no inline script, dev server isolated), the WCAG 2.2 AA
  baseline (heading outline, polite live region, visible focus, 24 px targets,
  reduced motion), keyboard/error recovery, and the en/pt + two-theme closure;
  the manual webview/screen-reader/contrast matrix remains.
- **`sdc-v2` published (dev pool):** 264 dev / 360 test queries, 38,118
  document and 49,710 passage judgments, `pool_unjudged: 0`, strict validation
  passes; 96 dev queries that no pool evidence could represent are excluded
  with per-query reasons (D-0133) and 2,313 pairs were completed by the
  reviewer's own verdict (D-0134).
- **Settings and diagnostics (WP-7.6):** the Settings view shows the schema-2
  snapshot, provider state and measurements, optional packs, the privacy
  statement and the code-indexing default (Off, no control) under an
  `Advanced diagnostics` disclosure, with provider events on a deduped
  channel; notices, pack size/licence, the code-indexing toggle, a persisted
  GPU-tier dismissal, the provider list and `set_provider_policy` remain
  blocked on shell/engine surfaces.
- **WP-3.1 named suites:** full-speed batch bounds with a fake embedder (R3),
  replay idempotency and the backoff/exhaustion paths (R10), the disk-full
  pause/search-continues integration through a one-shot store fail point (R33),
  and shutdown requeue within budget (R38); no product behavior change.
- **Session terminal failure:** a search session that fails after admission
  reports exactly one typed, category-only `Failed` message on the existing
  `start_search` channel (SPEC-0002 v2.1, D-0132); success, cancel and
  supersede send none, and the desktop UI half (localized error, retry) is
  still pending.
- **Ranked evaluation path (WP-4.1):** `Engine::search_ranked` returns the
  frozen search outcome plus ranking diagnostics for the evaluation harness;
  it is additive, is not a shell command, and leaves the v1 snapshot
  byte-identical. The post-R58 B1 run on `sdc-v1` dev scores weighted nDCG@10
  34.51 (+5.04 points [2.32, 7.87]) with a `cross_language` Q2 miss.
- **Language-aware analyzer routing (WP-3.9):** the lexical analyzer is part
  of the generation recipe and build key, so changing it creates a new text
  generation while every embedding vector is reused; the default stays the
  uniform analyzer because the English-stemming screen loses on both slices.
- **Typed desktop API (WP-7.8):** every command and event goes through one
  typed client with an injectable transport; component tests with a fake
  transport cover search, filters and preview, and a dormant WebDriver smoke
  suite exists behind `SEEKY_E2E=1`.
- **Default pack pinned:** `crates/seeky-provision/manifests/stable.json` names
  the `bekko-a8m` pack (`embed/bekko-a8m/c721113d`, 164,668,758 B, MIT) as the
  default text embedder, with its deployed ONNX graph, tokenizer, parity
  vectors and model manifest; the D2 gate now reads 350 MB consistently
  (ADR-0037).
- **Provisioning (WP-6.1/6.2, ADR-0042):** the asset manifest is compiled
  into the app and downloads are content-addressed on the GitHub release
  `assets-<manifest_id>`; offline bundles use hash-named entries, and
  `tools/seeky-publish` uploads to a draft release with the job token. No key
  ceremony and no bucket are required.
- **Preview:** the result preview highlights the hit's snippet from the
  engine's match ranges (text plus `<mark>`, no HTML injection), aligns it by
  hit identity across emissions, shows a localized locator, and offers open and
  show-in-folder as distinct actions.
- **Indexing:** the structured extractor is the engine's default;
  `SEEKY_CHUNK_PROFILE` selects only the benchmark chunking plan, the as-built
  text facade is removed, ODT/RTF/EPUB/EML and the data formats are indexed,
  empty and image-only files keep a file row with a typed `Empty`/`ImageOnly`
  job reason, and source files are classified from SPEC-0008 Appendix A. The
  SPEC-0002 lexical golden is baseline 2 (D-0015).
- **Default text embedder (provisional):** ADR-0043 names
  `bekko-embedding-v1-a8m@c721113d` (official `published_mixed` ONNX, CPU) as
  the default; the offline pack recipe, the emitted `model.json`, its
  16-record parity-on-load check, and the MIT licence bundle live in
  `tools/model-export/recipes/bekko-a8m/`. No default is wired into the app on
  this change (the provisioning manifest is W5's; the engine descriptor is
  W1's).
- **B1-HEAD report:** on `sdc-v1` dev the current pipeline plus the default
  pack scores weighted nDCG@10 0.2947 vs B0's 0.2432 (+5.15 points, 95 % CI
  [+2.43, +8.04]); the embedder bytes are identical to B0's, so the gain is
  pipeline drift. The plan's B1 is blocked on WP-3.4's engine wiring and
  SPEC-0010-R58; S5 (1.524), I3 (≈37.7 min/100k), R1, and R4 miss at this
  scale.
- `pool_drafter adjudicate --no-json-mode` drops `response_format` from the
  request, for vLLM endpoints whose xgrammar constrained decoding fails on
  Qwen replies (`Failed to advance FSM`); replies are still parsed, validated
  and re-asked when malformed, and the cache key is unchanged.
- `pool_drafter adjudicate --reasoning-effort low|medium|high` forwards a
  gateway reasoning budget; the adjudication launcher uses `medium` because
  the provider rate-limits tokens and the default effort made a 5,127-pair
  pass take days (D-0124).
- WP-7.5 filters (SPEC-0014 R37-R41): extension, modified-date, folder and size
  predicates are entered as removable chips, validated locally, and sent only
  on `start_search`; the view shows the engine's `FilterReport` counts and the
  `possibly_incomplete` hint, and a predicate the index cannot serve can be
  removed in place. Filters are in memory only and reset when leaving Search.
- `pool_drafter adjudicate --rejects` (SPEC-0004 5.5/5.6, D-0118): a rejected
  query's positive pooled pairs become grade-0 disputes for the third family,
  so the query keeps its carried judgments and every pooled pair still gets an
  explicit grade before publication. `sdc_v2 filter-review --rejects` writes
  the dropped rows for this path; apply-review never sees them.
- ADR-0041 (Proposed): checkout-independent deterministic order and document
  identity. Same-tree/same-commit comparisons stay mandatory until it lands; a
  root-relative tie-break, a declared root key for `doc_id` with a schema bump,
  and an additive index sidecar (manifest hash, generator profile/seed,
  chunking recipe, mtime policy) are the proposed steps. No code implements it
  before acceptance (D-0117).
- `tools/sdc-v2 filter-review` (D-0116): drops review verdicts the pooled
  evidence cannot justify (default `reject`), keeps the rest byte for byte, and
  reports the per-verdict counts; the sdc-v2 post-review flow applies the
  filtered log.
- SPEC-0004-R24 validators and named tests (WP-1.7): the depth-20 pool union,
  known/manual candidates, frozen-pool coverage and test-panel precedence are
  checked by `sdc-generator`, with `pool_unjudged` in `judgments validate`;
  `test_published_sdc_v2_pool_is_fully_judged` activates when `sdc-v2` is
  published. R24 moves to Implemented only then.
- `tools/sdc-v2` (SPEC-0004 4.7/5.6, D-0112): `assemble` builds the sdc-v2
  successor set from sdc-v1 plus a review-applied pool, `check` runs the
  generator validator and names the R24 tests, and `prepare-review` writes the
  state-`draft` set that `qrels-drafter apply-review` requires. 66 hermetic
  tests, including the real prepare-review → apply-review → validate → assemble
  chain; verified/adjudicated rows only, unjudged pairs disclosed.
- Per-platform unsigned release bundles measured (WP-9.4, SPEC-0015):
  Windows x64 MSI 11.6 MB / NSIS 8.4 MB, macOS arm64/x64 10.1/10.8 MB, Linux
  deb 12.0 MB all pass D1; the AppImage is 89.9 MB and misses because
  linuxdeploy bundles the webkit/GTK closure. Recorded, no budget, matrix, or
  signing change; the AppImage and glibc-floor decisions are maintainer queue
  items.
- `tools/pool-drafter adjudicate` and `apply-adjudication` (SPEC-0004 R24,
  D-0110): third-family decisions for reviewer-changed and
  `needs_adjudication` records, with `unjudgeable` never becoming grade 0,
  resumable caches, family refusal, and a provenance-safe apply into a new
  directory. 106 hermetic tests.
- `tools/pool-drafter review` (SPEC-0004 R24, D-0109): a per-query,
  self-contained prompt-v1 review over the pooled drafts, a resumable reply
  cache, strict verdict/grade validation, a 1..16 worker cap and a
  family/self-review refusal. It writes only the review log; `qrels-drafter
  apply-review` applies it. 45 hermetic tests.
- Shell projections for the Folders/Settings/Preview lanes (WP-7.4/7.6/7.7
  prerequisites): `get_index_status`, `set_index_mode`, `reindex`,
  `config_snapshot`, `get_provider_diagnostics` with a `provider-diagnostics`
  channel, and `reveal_document`; the engine re-exports the pure index types so
  the shell keeps a single engine edge (no `deny.toml` exception). `index-event`
  remains Open.
- `tools/pool-drafter` and the versioned
  [pool judgment brief](../../benchmarks/pool-judgment-brief.md) v1
  (SPEC-0004 R24 §5.6, ADR-0028): builds the depth-20 pool of TREC runs
  against a published SDC judgment set and drafts a candidate judgment for
  every unjudged pooled pair through an OpenAI-compatible endpoint (at most 16
  concurrent requests), with validated replies, a resumable cache, and
  `state: draft` records for a second-model review; `qrels-drafter` stays
  offline. The `sdc-v2` dev pool (BM25-only, PoC hybrid, dense-only on the
  post-mtime index; D-0104) has 9,288 unjudged pairs, drafted by
  Inkling-2-Mini into `bench/qrels/sdc/pool-drafts/sdc-v2/dev/`.
- Progressive search UI (WP-7.3, SPEC-0014 v2 R18-R30): a typed session client,
  identity-preserving incremental results over `Instant`/`Hybrid`/`Refined`/
  `Reranked`, stale/duplicate/terminal discard, cancel/supersede, a
  keyboard-first list with a stage narrative, and en/pt strings; 105 unit tests
  plus the i18n/theme/build/format checks. `search_documents` is retired from
  the search view. R27's mid-session failure stays blocked on a terminal
  transport (D-0103).
- Search session shell commands (WP-4.3 R46, SPEC-0002): `start_search` with
  the declared per-session forwarding loop, the `cancel_search` active-session
  registry, and `get_capabilities`; typed `UnknownSession`/`SearchBusy` errors,
  a snake_case filter DTO, and 16 hardware-free shell tests. `search_documents`
  is unchanged until WP-7.3 migrates the view.
- B0 quality variants (WP-1.7, SPEC-0010): dense-only 0.2195 and filename-only
  0.0147 weighted nDCG@10 on the same schema-2 rebuilt index (BM25 0.2380, PoC
  0.2445). Dense-only is a tie with BM25 and inconclusive against the PoC on the
  weighted primary, with significant macro/MRR/Recall losses and +19.69
  cross-lingual points; filename-only is not viable; the Gety 0.2/0.8 raw-score
  reference is not expressible in the closed fusion set and was not faked.
- B0 quality baseline (WP-1.7, SPEC-0003) on `sdc-v1` dev: PoC hybrid 0.2432 vs
  BM25-only 0.2264 weighted nDCG@10 — a tie (+1.67 points, 95% CI
  [-2.11, +5.31]); 81.9-89.4% of top-20 results are unjudged, the date-filtered
  category is unanswerable until `tools/sdc-generator` materializes the declared
  `modified_at`, and dense-only/filename-only/Gety are blocked on
  `Engine::search_ranked` (D-0094/0095/0096).
- B0 T1-emulated performance baseline (WP-1.7, SPEC-0003): verified quiet-window
  runs for the lexical and dense configs on `sdc-s` at `2cd9f68`, with the
  results, environment, config snapshots, and index sidecars under
  [`docs/benchmarks/results/2026-11-30-baseline-b0/`](../../benchmarks/results/2026-11-30-baseline-b0/report.md).
  The as-built extractor covers 5,589 of 9,000 documents, so the series is a
  supported-subset baseline, not `sdc-m`; it records R1 (750 MB idle), R4
  (7.77 GB/1M, index-only) and R6 (26.6 s cold semantic start) as misses and
  S5/I3 at the budget line.
- PDFium ships with the installer (WP-6.4, SPEC-0013/SPEC-0015): a stdlib
  `tools/seeky-pdfium` fetches the pinned `chromium/8179` archive per platform,
  verifies both archive and extracted-library SHA-256, stages atomically into
  the existing bundle resources, and refuses stale/corrupt caches; Windows x64
  adds 3.93 MB MSI / 3.05 MB NSIS and other platforms are estimated 3-4 MB
  pending the pinned runners. No binary is committed.
- Progressive search API v2 accepted (SPEC-0002 §10, delegated): pull-based
  `Instant`/`Hybrid`/`Refined`/`Reranked` sessions with start/next/cancel,
  S1-S6 budgets, supersession, typed terminal outcomes, interactive filters,
  structured snippets, and capability gating. v1 search, commands, and goldens
  stay frozen; telemetry/snapshot schema 2 and `EngineError::SearchBusy` are the
  three declared versioned changes. WP-4.3 implements it.
- Engine provider surface (WP-5.1, SPEC-0012): `providers.*` settings,
  hardware/availability/measurement and diagnostics accessors, provider-event
  forwarding to the shell sink, policy persistence, and per-workload selection
  wired into the engine. `Auto` stays CPU-only until a provider is measured;
  `Backend::Cpu` is an explicit CPU choice; numeric settings are exposed but not
  yet applied to inference (WP-5.2+).
- MMR diversity and per-document limits (WP-4.9, SPEC-0010 R51-R54): real MMR
  over hydrated vectors with a Jaccard/none fallback, lambda and relevance floor
  in config, deterministic tie-break, at most three passages per document with
  new-aspect exceptions, quoted phrases never removed, and disabled = identity.
  The default stays off: the initial floor 0.25 misses Q7 by 1.56 points, floor
  0 misses by 0.87 and is the WP-4.12 candidate; full dev shows +0.0142 nDCG and
  0.2825 to 0.1956 duplicate rate.
- Index generations (WP-3.7, SPEC-0006 R31-R40): a new generation builds in the
  background while the active one serves, promotion is atomic only after
  completeness/verification, readers never see a half-built generation, GC
  removes only unreferenced or crash-leftover generations with disk accounting,
  cache keys are generation-scoped, and a failed build leaves the active
  generation intact. The deployed-model S5/R3/R4 run is still owed.
- Release checklist (WP-9.2, SPEC-0015 R22-R32/R34): `seeky-release checklist`
  evaluates committed evidence in §5.4 order — CI, artifacts/digests,
  provenance, reproducibility, S/I/R/D budgets (D2 350 MB), Q1-Q7,
  licences/notices, advisories, manifest via the Rust trust helper,
  secrets/privacy, en/pt notes, optional packs — and fails closed with
  deterministic, path-free output. R33 publish remains `[human]`.
- CUDA path frozen (WP-5.7, SPEC-0012 R23/R24, ADR-0038): `ProviderKind` can
  refuse frozen kinds, CUDA is never selected/registered/provisioned/loaded by
  default (stale libraries and dev overrides are refused before a session), an
  NVIDIA discrete GPU is not offered a CUDA tier, and the remaining PoC code is
  behind the non-default `cuda-poc` feature with a release guard.
- Capability and coverage wiring (WP-6.3, SPEC-0013 R17-R21): the engine reports
  lexical/filename ready before any asset and semantic/rerank only after
  verified assets plus parity, survives restart from the installed set, forwards
  each `ProvisionEvent` once through the provisioner sink, reports exact
  per-root coverage, and never serves a dense model whose space differs from the
  recipe. R19's poll gate awaits T1.
- Embedding cache verified (WP-3.3, SPEC-0007 R22-R26): rename/move/copy reuse
  vectors with zero inference, text/generation/recipe changes miss, the cache
  survives reopen and crashes, and a corrupt cache row is now a counted miss
  instead of an empty vector. I5 = 0 with 1,829 passages reused on `sdc-s`.
- Length-bias corrections (WP-4.6, SPEC-0010 R35-R39): dense scores are
  calibrated per length bucket before ranking, rerank scores per bucket before
  re-aggregation (raw model scores stay cached), the shared document length
  prior is available through config, a `Length` stage event and profile are
  emitted, non-finite corrections are typed errors, and everything stays off by
  default with the v1 hash and goldens unchanged. R34 (BM25 k1/b) is blocked by
  FTS5's compiled-in `bm25()` scorer and is recorded, not skipped.
- Snippet engine (WP-4.10, SPEC-0011 R1-R24, R26, R30-R33): exact document
  slices with one char conversion, grapheme-safe 200-320 character windows,
  pt/en/CJK sentence segmentation, folded highlights, structured truncation
  flags (the shell renders markers), a model-free heuristic scorer with
  fail-open, and `SearchHit.snippet` kept as a plain string. Ranking config
  shape is v2; the snippet engine stays `heuristic` and the real smoke gate
  passes unchanged.
- Near-duplicate collapsing (WP-4.5, SPEC-0010 R28-R33): exact-hash and 64-bit
  SimHash collapse with extension/size/version-group guards, a canonical choice
  that never removes the top result, idempotent passage dedupe, boilerplate
  down-weighting that never deletes, and counted missing digests. The all-kinds
  top-10 duplicate rate falls from 27.08 % to 15.42 % with family-aware quality
  unchanged; Q4 was redefined by ADR-0036 to count only R29-collapsible
  duplicates; that metric (SPEC-0003-R33) now passes Q4 at 0.00 % with family
  Recall rising 0.4774 to 0.5216. The default keeps dedupe off.
- Q4 metrics in the default report (SPEC-0003-R33): `collapsible_duplicate_rate_k` and `family_recall_k` are computed beside nDCG/MRR/Recall, reported unavailable without cluster labels, and the simhash control is deterministic.
- Embedding Stage B (WP-2.6): the three compact finalists are exported and
  measured with parity-on-load (cos 0.9999–1.0000, R@100 0.9885–0.9988);
  `gte-multilingual-base` fp16 fails parity-on-load and is refused, so the mid
  tier is a timeboxed tie. `bekko-a8m` is the compact recommendation (best
  deployed nDCG, lowest RSS/size); no default is selected, and S2 must be
  re-measured after the vector-scan fix.
- Reranker integration (WP-4.8, SPEC-0010 R44–R49): deterministic pair
  selection with the 10-pair floor and S6 headroom skip, micro-batched
  `score_pairs`, a bounded SHA-256 keyed cache, navigational/identifier skip,
  and fail-open on absent/error/overrun/cancel with Reaggregate rather than a
  second Document stage. With no cross-encoder the path reports
  `Skipped { NoModel }`; Q6/S6 wait on WP-2.3.
- Fusion bake-off (WP-4.7, SPEC-0010 R40-R43): RRF k variants, weighted RRF by
  retriever/query class, and normalized convex combination are measured on
  `sdc-smoke` dev with paired CIs. Two challengers beat the baseline on nDCG but
  fail Q2 on cross-lingual and filename categories, and none beats the best
  single retriever, so the default stays equal-weight RRF k=60; ADR-0035 is
  accepted and the config hash is unchanged.
- Installers and release record (WP-9.1, SPEC-0015 R1, R2, R5-R12, R14, R16):
  per-platform Tauri targets, PDFium staging, and `tools/seeky-release`, which
  emits canonical `release.json`/`SHA256SUMS` with per-build reproducibility and
  signature **states only** (unsigned with reason, or signed with identity,
  timestamp, notarization, and certificate expiry). Real Windows bundles are
  MSI 11.19 MB and NSIS 8.12 MB, both inside D1; macOS/Linux artifacts remain
  unmeasured. No key, certificate, or publish action is included.
- Release trust helper: `seeky-provision` adds a dev-only `release_trust`
  example and two additive items that emit `trusted-keys.json` and verify a
  manifest (SPEC-0015 §4.9), with no second Ed25519 and no key generation.
- Two-speed indexing (WP-3.2, SPEC-0007 R6, R15-R21, R37): the fast lane
  commits metadata/signature/hashes/language/passages and lexical/filename
  entries per file with no inference, and the semantic lane embeds cache-missing
  passages in token-bounded windows, re-materializing cached vectors for new
  passage ids and completing only when every passage is committed. Per-lane
  status, query yielding, and crash boundaries are tested; I1 14 ms / I2 15 ms /
  S5 0.89-1.08 on the fixture model.
- Document layer (WP-4.4, SPEC-0010 R23-R27): passage-cap grouping with drop
  counters, the weighted p_max/p_topk/coverage/title/consensus/length-prior
  aggregation with §5.4 normalization, independently disableable signals, and a
  leave-one-out ablation report; the default and config hash are unchanged.
- Execution-provider abstraction (WP-5.1, SPEC-0012 R1-R14): pure, total
  provider selection with per-workload measurements; asset-cache-only ORT/EP
  loading that never mutates `PATH`; bounded hardware detection; parity reuse
  and scoped refusal; all-or-nothing CPU fallback with one event per tuple;
  provider diagnostics; and the ADR-0022 EP gate. `Auto` stays CPU-only
  because no provider is measured or registered; CUDA is refused before a
  session.
- Query analysis and routing (WP-4.2, SPEC-0010 R13-R22): quoted phrases,
  identifier/filename-like detection, inline `ext:`/`in:`/ISO and pt/en relative
  date filters against a supplied clock, four query classes with per-class
  budgets and retriever emphasis, and phrase-survival ordering. Identifier
  queries stop before the Refined stage; the v1 config hash and goldens are
  unchanged.
- User documentation (WP-9.3): English and European Portuguese guides for
  getting started, privacy, and troubleshooting under `docs/user/`. They state
  the shipped behavior (lexical-first, local-only, no telemetry) and mark the
  installer, provisioning UI, OCR, reranking, and visual pack as planned.
- Asset licence gate and third-party notices (WP-6.5, SPEC-0013 R25-R27): an
  asset with a missing, forbidden, or `review_required` licence is refused
  before any request unless the explicit review flag is set; the deterministic
  notices document covers every installed asset and crate dependency with stable
  ordering and no paths or timestamps, served by the provisioner and generated
  by `tools/seeky-notices`.
- Distribution cleanup (WP-6.4, SPEC-0013 R23/R24): the Gety install discovery
  is gone, PDFium resolves from the application resources (typed error when
  absent), path overrides are debug-only, and the bundled OpenVINO IR
  (119.3 MB) plus the model LFS rule are removed. ADR-0007 is deprecated; a
  repository-hygiene test rejects Gety paths and committed weights. Real
  Windows bundles measure MSI 7.25 MB / NSIS 5.07 MB without PDFium, which the
  installer will ship.
- Provisioning download and install (WP-6.2, SPEC-0013 R8-R16, R29, R30):
  resumable range downloads with bounded retries, SHA-256 before use, atomic
  versioned installs with repair and signed offline bundles, free-space
  prechecks, path-free requests/errors, capability and coverage values, and the
  provisioning record. The real transport uses the OS trust store behind the
  off-by-default `http` feature (no bundled roots, no CDLA licence); the fake
  transport drives every test.
- Exact f32 vector scan fixed (WP-2.9 follow-up): the per-row page-read pattern is
  replaced by a bounded streaming scan plus a memory-mapped read window, making
  the same dot products 13.0–15.5× faster (256→16.5 ms p95 on `mldr-pt`,
  207→16.1 ms on `beir-scifact`) with bit-identical scores and a memory bound
  far below 1.5 GB at 1M vectors.
- Ranking stage refactor (WP-4.1, SPEC-0010 R1-R10, R12): `RankingConfig` and
  the diagnostics/event types live in `seeky-core::ranking` with canonical JSON
  and an in-crate hash, and `seeky-search` now composes retrieval, fusion,
  document grouping, reranking, and diversity from explicit stage modules while
  keeping the v1 hits, scores, order, filters, and goldens byte-identical. The
  engine wiring and the remaining ranking WPs follow.
- Structure chunker kept inside its token budget (WP-3.4 fix, ADR-0033): an
  oversized sentence splits at the last whitespace before the budget (character
  boundary when none), the heading header is charged to the budget, and anchor
  reach is bounded. Overshoot over 512 real tokens drops from 3.12 % to 0.00 %
  at 256/32 and from 27.18 % to 0.01-0.05 % at 384/48; the deployed default is
  untouched.
- Provisioning client and publisher (WP-6.1, SPEC-0013 R1-R3, R5-R7): manifest
  v2 with hash-pinned `model_json`, Ed25519 `verify_strict` over exact bytes
  with compile-time keys, deterministic per-role/per-class selection with
  D1/D2/O3 verdicts, and a fake-store `tools/seeky-publish` that never ships.
  `ed25519-dalek` is the only new shipped dependency; no key, bucket, or
  credential exists in the repo.
- Dense-vector Stage A (WP-2.9, ADR-0034 accepted): exact f32, flat f32,
  int8, int8+rescore, binary, binary+rescore, and USearch f32/i8 are measured
  on the two fixed dev slices. The default stays exact f32; `int8-rescore` is
  the only compression exact on every space (Recall@100 1.0000) and fits the
  R4 budget at 384 dims, while nothing clears Q5 and R4 at 768 dims. The
  screen also found the as-built scan is 454–628 ms p95 at 5–6.6k passages
  versus under 4 ms over one buffer; that access-path defect is being fixed.
- Chunking Stage A (WP-2.10, ADR-0033 accepted): the deployed 1,200/200
  character window is compared with seven token plans, four structure-aware
  plans, and the heading header on `mldr-pt` and `sdc-smoke` dev. Quality is a
  tie (every paired 95 % CI contains zero), so the default is unchanged. The
  screen found a real defect: the structure chunker exceeds its own budget
  (27.2 % of chunks over 512 real tokens at 384/48), so the recipe is gated on
  a budget fix and a re-measure; no index is promoted.
- OCR cross-spec amendments landed (SPEC-0005 v1.1, SPEC-0006 v0.4,
  SPEC-0007 v0.5, SPEC-0008 v0.4, SPEC-0013 v0.4): `OcrEngine::identity()` and
  an optional descriptor plus `recognize_page_detailed`, the `ocr_files`/
  `ocr_pages` tables at schema step 4 (`user_version` 4, after WP-3.1's step 3),
  `OcrJobSummary`/`JobTrigger::CapabilityReady`, the 1.0 OCR language rule, and
  the OS capability identity. WP-3.8's spec gate is satisfied; the OCR default
  still waits on the OCR selection decision.
- Lexical and filename defaults accepted (ADR-0030 and ADR-0031, delegated
  under ADR-0029): the FTS5 `unicode61 remove_diacritics 2` lexical default and
  the SQL filename default stay, with Tantivy and the scored filename indexes
  off by default behind their challenger features. The Stage A reports are the
  evidence; Stage B, the paired tests, a SPEC-0006 `modified` amendment, the
  smoke-gate re-baseline, per-language wiring, and external-component wiring are
  the named adoption gates. A 5–6× filename quality gap remains a known
  Instant-stage limitation until then.
- Release builds now unwind (ADR-0032, SPEC-0001 v0.3): the release profile
  uses `panic = "unwind"` instead of `abort`, so a malformed file cannot abort
  the app and extraction's `PanicContained` guard is real in shipped builds.
  The other profile values are unchanged; the proving gate is defined as a
  non-test release binary and lands with WP-3.5, and the size/latency cost is a
  WP-9.4 GA-gate deliverable.
  The same-binary worker transport remains the fallback.
- Extraction hardening (WP-3.5, SPEC-0008 R10/R11): every extraction runs under
  a deadline, a memory cap, and panic isolation returning typed
  `Timeout`/`MemoryLimit`/`PanicContained` while keeping the previous document
  version; the conformance suite covers the in-process extractor and a fake
  worker transport; nine `cargo-fuzz` targets with a 36-seed malformed corpus
  and a provisional 12 CPU-hour-per-family-per-month budget; the reachable RTF
  char-boundary panic is fixed with its regression seed and test; CI gains a
  60 s-per-family smoke and nightly/weekly soak jobs. R12 stays open until the
  first budgeted run.
- Startup reconcile (WP-3.6, SPEC-0007 R27-R30): a parallel, cancellable stat
  walk with whole-second size/mtime skip, identity renames, crash resume, and
  progress/cancellation through the existing status and events; search answers
  while it walks (no lock held). The clean `sdc-s` walk is 31 ms
  (205,774 files/s, ~161× inside the I4 5 s budget) and the USN/FSEvents screen
  keeps the walk because neither journal is usable unprivileged here.
- OCR asset-pack spec accepted (SPEC-0009 v0.3, delegated under ADR-0029): the
  CPU default tier and optional GPU pack as two asset classes, per-page
  provenance with selective re-OCR, the `ImageOnly`/`Unavailable` outcomes, the
  O1-O4/S2/S5 evidence rules, and the five cross-spec amendments (SPEC-0005
  v1.1, SPEC-0006 v0.4, SPEC-0007 v0.5, SPEC-0008 v0.4, SPEC-0013 v0.4) that
  gate WP-3.8's first commit.
- Durable indexing scheduler and governor (WP-3.1, SPEC-0007 R1, R2, R4, R5,
  R7-R9, R11-R14, R31, R32, R35, R36, R39-R42): the job model and two-speed
  lanes, the store's migration v3 and atomic `CommitFile`/`CommitEmbeddings`,
  the instance lock taken before the store opens, the governor modes with
  search and indexing lanes, live removal, typed sentinel-free events, and the
  frozen v1 façade. A directory already in use now fails with a typed busy
  error, and source-code files are not indexed while that setting is off.
- Structured extraction and model-independent chunking (WP-3.4, SPEC-0008
  R1-R5, R7, R9, R13-R15, R17-R24): every Appendix A format returns ordered
  blocks with locators and a span-preserving normalizer (NFC from generated
  UCD data, de-hyphenation with an offset map, boilerplate marking), document
  and per-block language identification without a neural runtime, OCR
  candidate metadata, and deterministic chunking with `ChunkStats`. The engine
  still runs the v1 extraction path until its wiring and golden re-capture, and
  the fidelity report and WP-3.5 limits/fuzz remain.
- Release, packaging, and signing spec accepted (SPEC-0015 v0.4, delegated
  under ADR-0029): the installer matrix, artifact digests and provenance,
  reproducible-build rules, the OS-vs-asset signature trust boundary, a
  fail-closed release checklist (budgets including D2, licences, CVEs, notes),
  and the maintainer-only signing/publish steps now bind WP-9.1 and WP-9.2.
  There is no in-app updater and no telemetry.
- Ranking pipeline and snippet engine specs accepted (SPEC-0010 v0.2 and
  SPEC-0011 v0.2, delegated under ADR-0029): the stage modules and
  `RankingConfig` in `seeky-core`, routing and fusion on ADR-0003's RRF
  baseline, the document layer and near-duplicate handling, ADR-0027's
  reranker mechanics, MMR diversity, and exact-slice snippets with one
  char→byte conversion and report-owned scorer metrics now bind WP-4.1, 4.2,
  4.4–4.10.
- Execution-provider and provisioning specs accepted (SPEC-0012 v0.4 and
  SPEC-0013 v0.3, delegated under ADR-0029): the provider abstraction and
  measured, reversible NPU policy with CPU parity and fallback; NPU buckets and
  compiled caches; the manifest v2 with Ed25519 asset trust, cloud-free
  verifiable downloads, atomic install/repair/offline bundles, capability
  states, and maintainer-only publishing. D2 is recorded as missed (305.6 MB
  vs 250 MB) and escalated, not hidden.
- Embedding-model bake-off, Stage 0 and Stage A (WP-2.6): ten candidates are
  screened and the pinned `dev` slices (`mldr-pt`, `beir-scifact`) rank them at
  512 tokens, with cached, repeat-verified artifacts and a documented
  timebox/licence screen. Finalists are compact `bekko-a8m`, `bekko-a25m`,
  `granite-97m-r2` and mid `gte-multilingual-base`, `arctic-m-v2`,
  `granite-311m-r2`; the top five span 1.3 nDCG points, so no model is selected
  and no ADR is proposed before Stage C. Report:
  `docs/benchmarks/results/2026-11-28-embedding-bakeoff/summary.md`.
- Document extraction and chunking spec accepted (SPEC-0008 v0.3, delegated
  under ADR-0029): blocks with locators, the added formats, NFC/de-hyphenation
  accounting, document and block language, model-independent chunking, the
  partial-result and permanent-skip rules, and the golden-baseline amendment
  now bind WP-3.4, WP-3.5, and WP-3.9.
- Real `sdc-smoke` dev smoke evaluation (WP-1.2): the hardware-free lexical
  CI config (`semantic = false`, CPU, no model) is run on the published
  `sdc-smoke-v1` judgments at commit `b1a61b4`, with unmodified raw artifacts
  and a byte-identical repeat run. Macro nDCG@10 is 0.267780 over 40 dev
  queries. The lexical mode disables PDFium and four formats are outside the
  extractor allowlist, so only 93 of 180 documents and 71 of 164 relevant
  judgments are retrievable; the figures are a lower bound. Report:
  `docs/benchmarks/results/2026-11-29-smoke-eval/report.md`.
- Indexing pipeline spec accepted (SPEC-0007 v0.4, delegated under
  ADR-0029): durable jobs keyed by root, path, lane, and generation; the
  migration v3 mapping; two-speed lanes; the governor modes and battery
  policy; live removal; and the frozen v1 façade are now the binding contract
  for WP-3.1, WP-3.2, WP-3.3, and WP-3.6.
- Filename/path index bake-off, Stage A (WP-2.8, ADR-0031 Proposed): the
  as-built SQL matcher is compared with an FTS5 field, an `fst` term
  dictionary, and an in-memory trigram table behind the off-by-default
  filename challenger feature. The SQL default loses 0.46–0.50 nDCG@10 on the
  fixed dev screen and ranks `filename_partial` at 17–29 where every
  challenger ranks it 1–2; the three challengers tie within noise, so the
  default stays `sql-filename`. Report:
  `docs/benchmarks/results/2026-11-29-filename-bakeoff/report.md`.
- Lexical engine and analyzer bake-off, Stage A (WP-2.7, ADR-0030
  Proposed): the lexical analyzer is now part of the component
  configuration (`{"tokenizer": ...}` selects FTS5 `unicode61` with or
  without diacritic folding, `porter`, or `trigram`), so a variant is a
  distinct build key and table and an unreadable configuration is a typed
  error instead of a silent fallback; a Tantivy 0.27 challenger with
  per-language Snowball stemming and stopwords sits behind the
  off-by-default `lexical-challenger` feature and no default path selects
  it; `seeky-bench bakeoff` gains a `lexical` area. The as-built FTS5
  `unicode61 remove_diacritics 2` index remains the default: no challenger
  beats it on the fixed `dev` screen, diacritic folding never changes the
  top-10, `porter` costs 3.1 nDCG points, and trigram is a quality tie at
  3.5x the index size. Report:
  `docs/benchmarks/results/2026-11-29-lexical-bakeoff/report.md`.
- `tools/model-export ocr-screen` (WP-2.11): the Stage 0 licence/name screen
  and Stage A CER/WER, hallucination, and retrieval-impact screening for the
  OCR candidates, with a deterministic cache, a committed Windows.Media.Ocr
  adapter (`winsdk==1.0.0b10`), and the 2026-11-29 report. CPU finalists:
  PP-OCRv6 tiny, PP-OCRv6 medium, and Windows.Media.Ocr; GPU finalists:
  PaddleOCR-VL 1.5, DeepSeek-OCR, MiniCPM-OCR 1.0 (not yet measured). No
  default OCR model is selected.
- Modality-aware engine contracts (WP-2.13, SPEC-0005 R20–R23, SPEC-0006
  R25–R30): a manifest-validated `VisionEmbedder` with lazy, unloadable vision
  sessions; manifest-driven Rust image preprocessing with raw-byte parity and
  typed invalid/oversized-image errors; channels, `visual_units`, per-modality
  vector instances, and lazy instance opening; rank-only fusion over a
  variable list of tagged rankings; and the positive text-channel invariant.
  `seeky-infer` gains `image` 0.25 (MIT/Apache-2.0, png/jpeg/webp); the text
  path never opens or stats a vision component, and text results are unchanged.
- Model Manifest v1 and the inference runtime v2 (WP-2.1, SPEC-0005
  R1–R19): a fail-closed `model.json` loader with SHA-256 asset checks,
  manifest-driven tokenizer, prompts, pooling, Matryoshka truncation and
  normalization; `TextEmbedder`, `CrossEncoderReranker`, `SparseEncoder`, and
  the gated deterministic `OcrTranscriber`; separate batch-1 query and
  throughput indexing ORT sessions; bounded length-sorted batching,
  cancellation and governor hints; parity-on-load with CPU fallback; and
  privacy-safe `tracing` spans. `seeky-core` owns the manifest and trait
  types; `seeky-infer` owns the runtime and has no `unsafe` or `PATH`
  mutation.
- Store v2 (WP-2.4, SPEC-0006 R1–R19): schema v2 with `PRAGMA user_version`
  and forward transactional migrations; the PoC database migrates without
  losing roots, files, passages, or settings while dropping the
  unknown-space PoC vectors; one store-writer actor with unit/time batching;
  a WAL reader pool with pinned read snapshots; storage accounting, disk-full
  pause/resume, corrupt-database quarantine, external-instance outbox replay,
  invalid-instance detection, and the generation/channel/embedding-cache
  skeletons. `seeky-engine` and `seeky-search` read and write only through
  the store; lexical and filename ranking is unchanged.
- `tools/model-export` v2 (WP-2.2): `export`, `quantize`, `parity`,
  `emit-manifest`, and `screen` subcommands for the SPEC-0005 bake-off
  protocol, with static-bucket exports, a quantization matrix, dev-only
  calibration, parity groups with isolated NPU probes, deterministic
  `model.json`/`parity.jsonl` emission, and a hash-keyed Stage A cache that
  writes canonical SPEC-0003 TREC runs.
- `seeky-bench bakeoff` (WP-2.2): Stages A–C. Stage A screens cached runs with
  a Pareto frontier; Stage B measures deployed variants through the engine on
  a declared tier and writes the methodology §8.5 deployment-cost table; Stage
  C confirms on the `test` split only with a predeclared confirmation, writes
  the exposure ledger, and enforces the SPEC-0003-R21 guard. Every stage
  carries the budget checks.
- A cross-language contract test (WP-2.2 R28): a manifest and `parity.jsonl`
  emitted by `tools/model-export` load unmodified in `seeky-infer`, pass
  parity-on-load, and embed; the committed 5 KB synthetic fixture is
  regenerated by the documented tool command and is never a model asset.
- Autonomous agent operation (ADR-0029): a reviewer agent in a separate
  session accepts specs and ADRs; agents decide ambiguities, document
  conflicts, missed budgets, scope, and bake-off outcomes themselves and
  record each one in `docs/plans/decision-log.md`; the orchestrator writes
  each wave's briefs and merges green, reviewed PRs. Only the hard stops
  (unclear licenses, vision and principle changes, money, accounts,
  releases, secrets, physical hardware) wait for the maintainer, in the
  plan §16 Maintainer queue.
- `sdc-v1` is H6-reviewed and split-frozen (WP-1.4): a second model,
  `llm:deepseek-flash@2026-11-28`, reviewed the 155 Opus-drafted queries
  and google-neon's own judgment changes (326 accepted, 6 regraded for the
  xlsx tables that list installation steps and invoice costs), Opus
  verified those 1,021 regraded records, and `judgments freeze-split`
  froze 720 queries (360 dev / 360 test).
- `sdc-v1` is published at `bench/qrels/sdc/sdc-v1/` (WP-1.4 Done,
  SPEC-0004 0.8): 42,052 document and 56,927 passage judgments, test panel
  `b0-poc-cpu` and `b0-poc-lexical`, so `seeky-bench eval --corpus sdc-s`
  finds frozen qrels. Run pooling is deferred: reports disclose their
  unjudged top-20 share, and the depth-20 top-up ships as `sdc-v2`.
- `sdc-v1` semantic replacements (WP-1.4 C4, ADR-0028): 155 conceptual,
  cross_language, and exploratory queries drafted by
  `llm:claude-opus-5-5@claude-opus-5-5` under `query-drafting-brief.md` v1,
  with every target-language holder, duplicate, and version judged; they
  await review by a model other than Opus. The same model reviewed the 168
  new tool drafts (160 accepted, 8 rejected). `qrels-drafter resplit`
  re-pairs dev/test over the non-rejected queries the way
  `judgments freeze-split` checks them (720 queries, 360 dev / 360 test).
  `qrels-drafter apply-review` applies a reviewer's prompt-v1 log to the
  draft records, refusing any self-verification.
- `qrels-drafter` 0.2.0 (WP-1.4, first `sdc-v1` H6 review): `known_item`
  queries name one document (a shared title gets the anchor's unique reference
  code); `mixed_semantic_metadata` grades honor every filter, include every
  filter-passing title-head match, grade filter-violating duplicates 0 and
  superseded versions 2; and a `redraft` command appends fresh tool drafts
  for a rejected category without touching reviewed records. `sdc-v1` gains
  88 single-target `known_item` drafts awaiting review.
- SDC profiles may set `needle_mode` (SPEC-0004 0.7): `sdc-s` and `sdc-m`
  now give every long report its own needle code, so `needle_in_haystack`
  queries name one report. `sdc-s` changes hash to `3dbc2e22…` (same IDs; 85
  long reports changed); `sdc-smoke` is unchanged. `qrels-drafter retarget`
  moves a draft set to a regenerated corpus, and `sdc-v1` gains 80
  single-target needle drafts awaiting review.
- `sdc-smoke-v1` is verified, frozen, and published at
  `bench/qrels/sdc/sdc-smoke-v1/` (45 dev queries, 5 per category; 246
  document and 269 passage judgments; second review by
  `llm:google-neon@google-neon-2026-11-28`), which activates the WP-1.8 smoke
  gate on pull requests.
- WP-1.7 performance prep and Gate H3 approval (`T1-emulated`: CPUs `0-7`,
  `12 GiB` Windows Job Object cap, High Performance): `seeky-bench index` now
  validates SDC corpora directly when frozen qrels are not yet published,
  `seeky-bench perf --queries-file <path>` accepts dev-only query files without
  requiring frozen qrels (rejecting `test`-named or `test`-only files before
  opening the engine), and `tools/seeky-bench/scripts/run-t1-emulated.ps1` plus
  `b0-poc-{cpu,lexical}.json` and `docs/benchmarks/wp17-perf-runbook.md` prepare
  the budget-eligible B0 performance runs.
- WP-1.8 CI smoke gate activation prep (`Smoke gate (WP-1.8)`): pinned and
  SHA-256-verified Linux x64 PDFium (`chromium/8179`, Apache-2.0) cached on
  the runner via `SEEKY_PDFIUM_DLL`, documented OCR absence until WP-3.8,
  and added `--allow-config-change <ADR-NNNN>` (plus maintainer-labeled
  `smoke-rebaseline` PR/dispatch support and runbook
  `docs/benchmarks/smoke-gate-activation.md`) for intentional default changes
  while keeping repeat config equality, R30/R31 invariants, and the `<= 1.0`
  nDCG@10 drop ceiling enforced.
- WP-1.5 public evaluation datasets complete (SPEC-0003 R23–R24): pinned
  `beir-trec-covid`, `mldr-en`, `mmarco-pt`, `mmarco-pt-en`, `mmarco-en-pt`,
  `miracl-es`, and `quati-pt` (CC-BY-4.0) with real upstream/local SHA-256
  digests in `files_root: null` Stage A mode (~2–4 KB manifests) and
  deterministic 50/50 SHA-256 carve-outs for single-split sources, bringing
  `bench/datasets/` to 11 offline-verified public datasets alongside new
  `miracl` and `quati` recipes and streaming `corpus.jsonl` hashing in
  `tools/dataset-fetch/`.
- `seeky-bench compare --gate wp1.8` enforces the WP-1.8 smoke gate
  (SPEC-0003 R29–R31): verified, frozen `sdc-smoke-v1` only; same corpus,
  judgments, config, and environment; no code results; ranking invariants and
  repeat determinism; the candidate's macro nDCG@10 over the eight non-code
  categories may drop at most 1.0 point from `main`. Every outcome is a typed
  gate reason in a `smoke_gate` report. A new `Smoke gate (WP-1.8)` workflow
  runs it on pull requests and stays dormant (a passing notice) until
  `sdc-smoke-v1` is published (H6).
- Desktop light and dark themes (SPEC-0014 R10–R15, WP-7.2). Seeky follows
  the OS theme by default and live; Settings → Theme overrides it (System
  default / Light / Dark), saved locally. The native window and titlebar
  match, and the window stays hidden until the theme is applied, so there is
  no startup flash. All colors come from two semantic token sets checked for
  WCAG 2.2 AA contrast by the new `npm run theme:check`, which CI runs.
- `tools/qrels-drafter` drafts the `sdc-v1` query set offline from templates for
  the six template-faithful categories and the pinned Qwen3-0.6B model for
  `conceptual`, `exploratory`, and `cross_language`. The committed
  `bench/qrels/sdc/drafts/sdc-v1/` holds 732 queries (366 dev / 366 test) and
  2,572 document plus 2,572 passage judgments; every record is an unverified
  draft (`verified_by: []`, `test_exposure: unexposed`), and human verification
  (gate H6) is required before any benchmark-eligible split (WP-1.4,
  SPEC-0004 R15–R22, R25).
- `qrels_drafter draft --smoke` drafts the dev-only `sdc-smoke-v1` set over the
  committed smoke corpus: 45 queries, five per category, 144 document and 144
  passage judgments, no `test` split, and a smoke-specific tool config hash.
  It is the H6 subset that unblocks WP-1.8 and WP-1.2 (SPEC-0004 R26 remains
  open).
- First H6 review of `sdc-smoke-v1` by a model reviewer (ADR-0026, review
  prompt v1, `llm:claude-opus-5-5@claude-opus-5-5`), after the drafter learned
  to grade duplicate siblings alike, keep literal holders out of grade 0, and
  grade every holder of a shared needle: 30 tool-drafted and 5 LLM-drafted
  queries verified, 10 LLM-drafted queries rejected (entity lookups or copied
  identifiers filed as conceptual, garbled or duplicate queries), and 49
  reviewer-changed judgments left as drafts for a second reviewer. The
  verdicts are in `bench/qrels/sdc/reviews/`; the set cannot publish until
  `conceptual`, `cross_language`, and `exploratory` reach five verified
  queries each.
- Ten replacement `sdc-smoke-v1` queries (3 conceptual in Portuguese, 2
  Portuguese-to-English and 1 English-to-Portuguese cross_language, 4 English
  exploratory with subtopic labels), hand-drafted with full judgments by
  `llm:claude-opus-5-5@claude-opus-5-5` under the new
  `docs/benchmarks/query-drafting-brief.md` v1. They stay drafts until a
  different reviewer verifies them (ADR-0026).
- `seeky-bench perf` measures warm-idle and warm-indexing search latency
  (p50/p95/p99 with fixed-seed bootstrap CIs), batch-1 query-embedding
  latency, bulk indexing throughput, lexical/semantic time-to-searchable, the
  S5 interference ratio, RSS, index size and disk per 1k passages, and cold
  start. It validates `--tier`/`--cpus`/`--memory-limit` against the host,
  records the quiet window, and sets `qualifies_for_budget = false` with an
  explicit reason for every undersampled, non-T1, noisy, or synthetic run
  (WP-1.6, SPEC-0003 R25–R28).
- The desktop UI is localized in English and Portuguese (WP-7.1): it follows
  the OS language, offers a Language preference, falls back to English per
  message, and CI checks catalog parity and runs the frontend unit tests.
- The preview panel can be resized by dragging or with the keyboard, and its
  close button stays visible for long file names.
- The maintainer accepted SPEC-0014 v0.2, an addendum that adds R17: a
  resizable preview panel (drag or keyboard, 300 px to 60% of the content
  area, width kept in `seeky.ui.previewWidth.v1`) to WP-7.1.
- The maintainer accepted SPEC-0006 v0.2 (storage, index backends,
  generations, embedding channels) at gate H7. PoC vectors are dropped on
  migration and re-embedded. A generation is promoted once its coverage
  matches the active one, so the first model turns semantic search on
  progressively. Index components with equal build keys are shared
  between generations under `index/components/<build-key>/`. The Q4–Q14
  defaults stand, and the architecture docs and glossary now match the
  spec.

- `tools/model-export` implements the WP-0.6 ORT validation gate with
  per-gate bounded timeouts (default 1800 s), timeout artifacts that cannot
  produce K1-K4 verdicts, parity/quantization/NPU/OCR/VLM probes, and
  preregistered kill criteria. The final K1–K4 report
  (`docs/benchmarks/results/2026-11-27-ort-gate/summary.md`) finds: K1 fires
  for the embedder and reranker proxies (the supplementary Bekko and gety
  embedders meet the embedder targets on ORT; no measured cross-encoder comes
  within 20× of the depth-50 / 250 ms reranker budget); PP-OCRv6 tiny replaces
  PP-OCRv5 mobile as the OCR proxy and passes O1 and O3, with O2 passing only
  on the new isolated `ocr-memory` probe; Florence-2-large is out of the CPU
  tier; K3 fires (the NPU runs the fp32 embedder but misses parity); K4 does
  not fire because the models alone exceed D2. The NPU gate now needs the
  pinned `openvino` wheel (telemetry opted out). At gate H5 the maintainer
  chose the isolated O2 reading, so OCR passes on ORT; ADR-0019 stands for the
  embedder role; and ADR-0027 (Accepted) revisits the reranker budget:
  progressive reranking after the Hybrid results, with its own budget S6
  (≤ 1.5 s p95) and a depth set by the WP-4.8 bake-off, instead of a
  challenger-engine bake-off. Methodology now has S6, S3 excludes reranking,
  Q6 is measured within S6, and the reranker's K1 target is S6 at ≥ 10
  pairs.
- `seeky-bench` implements WP-1.2: `index`, `eval`, `perf` (skeleton),
  `compare`, and `report`; environment capture and semantic config hashing;
  atomic, reproducible artifacts; fail-closed depth; test confirmation and an
  exposure ledger; exact metadata filters with pushdown/post reporting. The
  engine gains the accepted SPEC-0002 v1.1 evaluation API: depth to 1,000,
  deterministic order, stage telemetry, an uncached query-embedding probe,
  structured filters, and a config snapshot, plus an additive lexical-only
  constructor and `Embedder` identity seam for the harness.
- The maintainer accepted the SPEC-0002 v1.1 evaluation extension (R17-R25:
  evaluation depth to 1,000, stage and query-embedding telemetry, exact
  metadata filters, configuration snapshot) with its §9.7 proposals as
  written. WP-1.2 (`seeky-bench`) and WP-1.6 may start.
- The maintainer accepted SPEC-0014 v1 at gate H2: English/Portuguese
  localization through an in-house module with no production i18n library,
  one `pt` catalog with `pt-BR` formatting, and light/dark themes. WP-7.1
  and then WP-7.2 may start.
- The maintainer approved the `deny.toml` license exceptions (bzip2-1.0.6,
  Apache-2.0 WITH LLVM-exception, BSL-1.0) and the seven temporary advisory
  ignores at gate H4; WP-0.4 is Done.
- Full-scale `sdc-s` was generated and verified: 10,000 rendered files,
  109,689 passages, 112.5 MB, corpus hash `1d65b8ff…`. The tree is generated
  on demand and remains uncommitted.
- `tools/dataset-fetch` and `bench/datasets/` pin four download-only public
  datasets (SciFact, NFCorpus, FiQA, and MLDR-pt) with versioned manifests,
  upstream and local hashes, license/terms notices, offline verification, and
  deterministic BEIR transforms. No bulk data is committed; cross-lingual and
  large-corpus pins remain blocked.
- `sdc-generator judgments validate|freeze-split|publish` implement the
  SPEC-0004 judgment-set lifecycle: draft quarantine, offline schema and
  target-hash validation, stratified split freezing with immutable query
  digests, provenance/minima/pool checks, and atomic publication.
- SPEC-0002 has a Draft v1.1 evaluation extension for `seeky-bench`:
  evaluation depth to 1,000 with a deterministic order, in-process stage and
  query-embedding timings, exact metadata filters with push-down/post reporting,
  and a canonical engine configuration snapshot. It is not accepted and changes
  no v1 behavior.
- `seeky-eval` implements the SPEC-0003 evaluation harness for WP-1.1: BEIR and
  SDC loaders, graded document and passage judgments, document and passage
  nDCG/MRR/Recall/Success, duplicate and diversity metrics, seeded paired
  randomization and bootstrap statistics with Holm adjustment, and versioned
  JSON and Markdown reports. It depends on no engine, UI, Tauri, or hardware
  code.

### Added
- `adjudicate --retry-unjudgeable` re-asks only the pairs the third family
  found unjudgeable, adding the document's relative path to the evidence (the
  missing input for a filename_partial query), and replaces their log rows
  without touching any other cached decision (D-0122).

### Changed
- The `publish-assets` workflow rebuilds the pack files on the runner from
  committed `pack.json` recipes at pinned upstream revisions and refuses any
  byte the manifest does not pin; its `source_dir` input is gone (D-0156).
- **CI PR turnaround:** temporarily gated `Hardware-free tests` (Windows and
  Ubuntu) and `Fuzz smoke (per parser family)` off `pull_request` runs in
  `.github/workflows/ci.yml`; both still run on `push` to `main` and
  `workflow_dispatch` (and fuzzing continues nightly/weekly in
  `.github/workflows/fuzz-soak.yml`).
- The 1.0 progressive ranking default turns **MMR off** (ADR-0051): **53.43**
  weighted nDCG@10 on `sdc-v2` dev against 51.69 for the old default
  (+1.74 [0.82, 2.83]), removing a 12.63-point `mixed_semantic_metadata`
  loss; the duplicate rate does not improve and floor 0 ties off. The frozen
  v1 path is unchanged.
- The identifier-emphasis fusion candidate (**58.30**, `exact_identifier`
  +21.2) is recorded but **not adopted**: ADR-0035 decision 3's
  single-retriever/second-set/S2 conditions and the cross-lingual blocker
  remain open. `rrf` stays the default.
- The new structured-extractor index (8,110 documents) regresses the
  cross-lingual slice (45.07 → 24.63, −20.44 [−31.37, −11.09] on the same v1
  path); the 1,200/200 character window is not the cause, so the added document
  set is. Q2 is not met on that index until a cross-lingual retrieval route or
  language prior is measured (Q1 report). The 256/32 chunking target loses to
  384/48, so the chunking default stays.
- `seeky-bench eval` writes `ranking_config_version` and
  `ranking_config_hash` into `results.json` as separate run-record fields
  (D-0030; the frozen v1 snapshot is untouched).

### Fixed
- **Network folders are refused (ADR-0052, D-0147, H1 finding F-1):** adding
  or indexing a UNC path (`\\server\share`, `\\?\UNC\...`) or a device path
  (`\\.\...`) now fails with `EngineError::NetworkRoot` before any file-system
  or network access, so document content is never read over SMB; the Folders
  screen shows a localized message (en/pt). A share mapped to a drive letter
  is not detected yet (known limit).
- A well-formed file of 20-39 characters is reported as empty, not corrupt.
  It is still not indexed. Malformed input stays corrupt
  (`short_well_formed_document_is_empty_not_corrupt`).
- A removed document can no longer come back: `RemovePath` finishes the path's
  jobs and deletes its rows in one store transaction, and a lane that commits
  afterwards is refused as a stale job (`removal_cannot_be_undone_by_a_late_commit`;
  the full 4,320-minute accelerated soak passes).
- Watcher paths that are empty, contain `.`/`..`, are absolute, or use a
  backslash/drive/UNC form are refused before joining a root (H1 finding F-2).
- `Store::open` runs `PRAGMA quick_check(1)` on an existing database and reports
  corruption before serving it (H1 finding F-3).
- `seeky-bench eval` and `bakeoff` no longer abort when a query returns fewer
  hits than the metric cutoff without a post-filter; SPEC-0003 §5.3 scores the
  returned list, so a legitimate short list (for example after MMR) yields
  candidate evidence instead of `INSUFFICIENT_DEPTH` (D-0138).
- Pool-drafter requests never set a reasoning or effort parameter; the option
  added for the adjudication is removed and the endpoint's default governs
  (D-0130, supersedes D-0124).
- `seeky-bench compare` refuses to pair reports whose `system.config_hash`
  values differ and names both; `--allow-config-change ADR-NNNN` records an
  intentional re-baseline.
- `seeky-infer` verifies only the selected component variant, so an
  undeployed GPU variant listed first no longer blocks a CPU load.
- `seeky-extract` counts control characters on decoded text, so valid Greek,
  Cyrillic, Arabic and Hebrew txt/md/html is no longer classified `Binary`;
  the NUL-ratio guard still runs on the raw bytes and a control or
  invalid-UTF-8 blob is still rejected.
- A `fix_query` review reply may carry the rewrite's judgments, as prompt v1
  asks; the validator no longer rejects them, apply still changes nothing,
  and the query's still-draft pooled pairs go to the third family with the
  rewrite as context (D-0121).
- The review launcher passes a reasoning-sized budget (32,768 tokens, 600 s);
  at the old 8,192 default the endpoint spent the whole budget on reasoning
  and returned empty content, failing 25 of the first 30 retried queries
  (D-0120). The reviewer prompt and cache key are unchanged.
- `apply-adjudication` replaces a grade-2/3 document's zero-graded evidence
  passages with positive ones (and decides them) instead of writing a
  document the assembler must refuse; 12 of 9,288 simulated decisions failed
  before this, and the fully adjudicated simulation now publishes and
  strict-validates with zero unjudged pairs (D-0119).
- A failed review reply now keeps a content-free shape in the resumable cache
  (`finish_reason`, completion/prompt tokens, content length), so a truncation,
  an empty answer, or a prose reply is diagnosable without storing any text;
  successful rows record `finish_reason` too.
- A 401, 402, or 403 from the model endpoint now raises `FatalClientError` and
  aborts the review or adjudication run, cancelling queued requests; previously
  an exhausted account wrote one failure row for every remaining query
  (D-0115). 429 and 5xx still retry.
- The `pool-drafter` reply parsers read the answer inside a `think` block as
  well as outside it, and scan balanced objects instead of one greedy match
  (D-0114). The prompt-v1 review had failed about 40 % of queries with "reply
  with one JSON object only" because the strip deleted the only object; prompt
  v1, brief v1, cache keys, and accepted replies are unchanged.
- `SearchSession::cancel()` returns the first-wins terminal result: true only
  when the session actually transitioned to `Cancelled`, false if the worker
  completed first, closing the slow-runner race (D-0113). No update is
  delivered after it returns.
- Deployed manifests now carry a deterministic per-kind parity load check (8
  query + 8 passage records by default) instead of the full 1,100-record
  evidence slice (D-0102): R6 cold start falls from 26.4 s to 2.01 s median on
  the B0 index, inside the 3 s budget, while the full report stays as bake-off
  evidence. `emit-manifest --load-check-records` refuses a count that cannot
  cover every workload kind.
- Benchmark R4 now measures the index after the store checkpoints its WAL and
  excludes the regenerable `<data-dir>/cache/` ORT graph cache (D-0101); the
  dense B0 figure was 103.3 GB/1M instead of the index's 7.77 GB/1M. No budget
  value changed.
- SDC generated files now carry their declared `metadata.modified_at` instead of
  the generation clock (D-0095): the 42 date-filtered `mixed_semantic_metadata`
  queries go from 0.0000 to 0.4243 (BM25-only) / 0.4177 (PoC) nDCG@10, and 18 of
  42 remain empty only because their documents are odt/rtf/eml/epub/pdf (WP-3.4).
  The corpus hash and qrels are unchanged; existing SDC indexes must be rebuilt.
  The re-run also exposed that equal-score order depends on the checkout path
  through `doc_id` (D-0099), so tie-heavy category deltas are not yet stable.
- The store's filename channel orders by whole-second modified time, then
  title and id, as the PoC did; nanosecond ordering reordered files written in
  the same second and moved RRF ranks, dropping the WP-1.8 smoke gate by 1.95
  nDCG points. A regression test pins same-second files to title order. A lone
  writer command now commits immediately instead of waiting the full 500 ms
  batch window (`sdc-smoke` indexing: 50 s -> 143 ms); bursts still batch.
- `seeky-bench eval` on SDC: the loader reads the frozen query digest by
  split name, and the passage run is skipped (document metrics only) when
  retrieved files are rendered and their chunk offsets cannot address the
  canonical text, instead of failing with `character offset out of bounds`.

- `seeky-eval` now loads published judgments drafted by a tool: it accepted no
  `tool_config_sha256` provenance field and would have rejected every
  tool-drafted record of `sdc-smoke-v1` and `sdc-v1`. A tool draft without that
  hash is still refused.
- HTML and HTM files are extracted again; extraction previously failed for every
  HTML file because of an unsupported regular-expression backreference.

### Changed
- The WP-1.8 smoke gate is re-baselined once for the SPEC-0002 v2
  config-snapshot schema under [ADR-0039](../../adr/0039-config-snapshot-v2-rebaseline.md):
  only the baseline-to-candidate config-hash equality is waived; the 1.0-point
  nDCG@10 ceiling, clean/repeat-equal hashes, current-`main` baseline, frozen
  `sdc-smoke-v1`, and test-exposure rules are unchanged, and schema-1 B0 hashes
  are never compared across the bump (D-0093).
- First-stage retrieval now goes exclusively through the `LexicalIndex`,
  `FilenameIndex`, and `VectorIndex` traits in `seeky-core` (WP-2.5,
  SPEC-0006 R20–R24); the as-built FTS5, SQL-filename, and exact-f32 adapters
  sit behind them, and `seeky-search` no longer depends on `seeky-store` or
  contains SQL. Ranking, fusion, and payloads are unchanged.

- The PoC's hardcoded model (`DIM = 384`, tensor names, prompts, pad id),
  Gety installation discovery, native OpenVINO, and CUDA paths are removed
  (WP-2.1, audit A5/A7/A9, SPEC-0005 R6). Semantic search now loads a
  manifest directory and ONNX Runtime library from the explicit
  `SEEKY_MODEL_DIR` and `SEEKY_ORT_LIB` development overrides; without them
  the engine serves lexical and filename search only.
- `compare --gate wp1.8` now writes a `smoke_gate` report (candidate quality,
  gate row, run, and config snapshot) instead of a `comparison` report, and
  always records a gate row, including for incompatible inputs; paired
  statistics come from `compare` without `--gate`.
- The report's `performance` object follows SPEC-0003 §4.10:
  `query_embedding` is `{batch, samples, latency_ms}`, RSS values may be null,
  and `warnings` lists every unavailable or not-budget-eligible value (schema
  version unchanged; no committed report had a performance payload).
  SPEC-0003 0.2 corrects the §5.8 D disk-per-1k reference to 2,500,000 and
  names the interference-ratio bootstrap keys.

- SPEC-0004 0.2 accepts `tool:<id>@<version>` draft provenance with
  `tool_config_sha256`. Tool drafts are candidate data only: they have no
  authority over a relevance grade, and every item still requires human
  verification (H6). LLM drafting remains offline with local, permissively
  licensed open-weight models.
- SPEC-0004 0.3 limits tool drafts to the template-faithful categories
  (`known_item`, `exact_identifier`, `needle_in_haystack`,
  `mixed_semantic_metadata`, `filename_partial`, `code_search`) and never a
  `cross_lingual` slice; `judgments validate` rejects a tool draft for a
  semantic paraphrase or a pt↔en pair.
- Added the deterministic SPDX-clean SDC generator and committed a 200-file,
  3.7 MB synthetic `sdc-smoke` corpus with all fourteen renderer formats,
  canonical passages, extraction truth, duplicates, versions, boilerplate, and
  a disjoint opt-in code root. `sdc-s` is generated on demand and not committed.
- Search results open through the engine by document ID instead of sending a
  file path from the webview. Source code and other non-document formats are
  revealed in the system file manager, and stale index entries return an error
  (SPEC-0002, ADR-0024).
- ADR-0025 (Accepted): the execution provider is chosen automatically per
  workload (measured, power-aware, never a fixed order); the model is never
  chosen automatically. Adds a temporary, user-started "Full speed" indexing
  mode and an opt-in GPU quality tier (reranker first, embedder only with
  CPU query fallback). Recorded in a partial SPEC-0007 draft (governor
  modes) and in SPEC-0014 §7.3 as forward decisions for UI v2.
- Candidate registry: the third-party ONNX exports of Qwen3-Embedding-0.6B
  and Qwen3-Reranker-0.6B (n24q02m) are recorded as as-deployed variants of
  the existing ceiling entries; jina-embeddings-v5-text-nano is recorded as
  excluded (CC-BY-NC-4.0, ADR-0022).
- The PoC engine is extracted into `seeky-core`, `seeky-extract`,
  `seeky-infer`, `seeky-store`, `seeky-search`, and `seeky-engine` behind the
  `Engine` API (SPEC-0002). The Tauri crate now only resolves paths, forwards
  events, and maps commands. Ranking is unchanged (golden lexical and CPU
  hybrid runs); library error messages shown in the UI may differ because
  libraries now use `thiserror`.
- CI now enforces clippy `-D warnings` (including `hw-tests` code),
  hardware-free tests on Windows and Linux, cargo-deny bans, licenses,
  advisories, and sources, the TypeScript build, and compilation on Windows,
  Linux, and macOS. `deny.toml` implements ADR-0022; its scoped license
  exceptions and temporary advisory ignores await maintainer gate H4 (WP-0.4).
- The repository is a Cargo workspace (SPEC-0001): engine crate stubs under
  `crates/`, the app moved from `apps/seeky` to `apps/desktop`, the Rust
  toolchain is pinned to 1.99.1, and Rust checks run from the root
  (`cargo test --workspace`). The executable is still `seeky.exe`, now built
  into `<repo>/target/`; the app identity and data folder are unchanged.
- Crate boundaries are checked with `cargo deny check bans` (`deny.toml`).
- Agent briefs for the parallel waves after WP-0.1 (orchestrator prompt,
  worker preamble, one brief per lane, maintainer gates) are in
  `docs/plans/agent-briefs.md`.
- Auto backend selection uses the CPU only: ADR-0016 allows automatic
  NPU use only once the NPU path is validated (WP-5.1/WP-5.2). NPU and CUDA
  remain available when chosen explicitly.
- Search budgets renamed P1–P5 → S1–S5 so they no longer collide with the
  product principles P1–P8.
- Extraction regular expressions are compiled once instead of per file and per
  text run.
- Tests that need local model files, PDFium, CUDA, or an NPU run only with the
  `hw-tests` cargo feature; `cargo test` is hardware-free.
- Code formatted with `rustfmt`; `cargo clippy -- -D warnings` passes.
- Formatting is enforced: `rustfmt.toml` and Prettier (pinned dev
  dependency, `npm run format` / `format:check`) with a check-only
  pre-commit hook enabled by `npm install`, and a CI `format` job.
  Frontend sources reformatted with Prettier (no behavior change).

### Product decisions

- Asset distribution is simplified (ADR-0042, maintainer decision; supersedes
  ADR-0011's source and trust). The asset manifest is a committed file compiled
  into the app, and every file is pinned by SHA-256 and fetched
  content-addressed from a GitHub release `assets-<manifest_id>` of this
  repository. There is no asset-signing key, no Cloudflare R2 bucket, and no
  CI secret beyond the job's GitHub token. Changing an asset now ships with an
  app update. vision.md, SPEC-0013 v0.5, SPEC-0015 v0.5, and the distribution
  architecture are revised; SPEC-0013 R1–R5, R13, R15, R16 and SPEC-0015 R29,
  R31 are Open until the WP-6.1/6.2 and WP-9.1/9.2 rework.
- The S/I/R/D budgets are locked v1 (ADR-0040): S1–S6, I1–I5, R1–R6, and
  D1/D2 stay at their methodology §5 values; O1–O4 and V1–V5 stay provisional
  until their Stage B, and Q1–Q8 are not locked. Locked means fixed, not met:
  the B0 misses (R1, R4 in both configs, R6, projected I3) are recorded debt,
  and a locked value changes only through a superseding ADR.
- The default first-run download budget D2 is 350 MB, up from 250 MB
  (ADR-0037): no parity-passing embedder and reranker set fits 250 MB, and the
  smallest measured one is about 305.6 MB.
- Release 1.0 ships CPU-only inference (ADR-0038): NPU acceleration and the
  NPU work packages WP-5.2 to WP-5.6 are deferred post-1.0; the engine stays
  NPU-ready through its execution-provider layer.
- Gate Q4 is redefined (ADR-0036): it counts only duplicates the engine may
  collapse under SPEC-0010-R29 (same extension, not a scan, not a labeled
  version) and checks family Recall@10 instead of literal Recall@10. The 5 %
  threshold is unchanged; the new metrics are SPEC-0003-R33, still to be
  implemented in `seeky-eval`.
- SPEC-0005 v1.0 is Accepted (gate H7, 2026-11-28): the model manifest is
  canonical JSON `model.json`; WP-2.1 removes the PoC CUDA path and
  `prepend_path`, moves native OpenVINO behind the off-by-default
  `legacy-openvino` feature, ships a CPU-only ORT adapter with no `PATH`
  mutation, and replaces `seeky_infer::Embedder` with
  `seeky_core::TextEmbedder`; WP-2.13 adds the `image` crate for raw-byte
  vision parity.
- A hosted model whose provider publishes no snapshot or version ID is
  identified by the UTC date of use: `llm:<model-id>@<model-id>-YYYY-MM-DD`
  (SPEC-0004 0.6, for example the `google-neon` reviews of 2026-11-28).
- A hosted model may draft evaluation queries and candidate judgments for
  synthetic, redistributable corpora such as SDC (ADR-0028, accepted
  2026-11-28; SPEC-0004 0.5), with a pinned snapshot ID, a committed hashed
  drafting instruction
  ([`docs/benchmarks/query-drafting-brief.md`](../../benchmarks/query-drafting-brief.md)),
  and review by a different model (ADR-0026). Non-synthetic corpora and
  `qrels-drafter` stay offline. The ten hosted `sdc-smoke-v1` drafts
  (q46–q55) are now eligible for review and promotion.
- Evaluation judgments may be verified by a model instead of a human
  (ADR-0026, SPEC-0004 0.4): `verified_by` and `adjudicated_by` accept
  `llm:<model-id>@<pinned-snapshot>` reviewers in `judgments validate`,
  `freeze-split`, `publish`, the `seeky-eval` loader, and the WP-1.8 gate, with
  no mandatory human sample. A model never verifies its own draft, and a hosted
  model may review only synthetic, redistributable corpora such as SDC. The
  versioned reviewer instruction is
  [`docs/benchmarks/judgment-review-prompt.md`](../../benchmarks/judgment-review-prompt.md);
  reports on a model-verified set name the reviewer and the prompt version.
- Source code is indexed only when the user turns on "Index source code"
  (off by default), and source files are never opened with the OS default
  handler; Seeky reveals them in the file manager instead (ADR-0024).
- Seeky source is now MIT-licensed; no account or commercial license key is
  required.
- Target distribution is a slim installer with first-run downloads of runtimes,
  model weights, tokenizers, and native libraries from the public seeky
  Cloudflare R2 bucket.
- UI target is limited to light and dark themes (OS default), with English and
  Portuguese locales from the start.
- UI direction is minimal search-first, with backend/model internals behind an
  advanced diagnostics surface.
- Retrieval target is SOTA multilingual hierarchical neural IR: passage ranking,
  document aggregation, per-document limits, diversity, near-duplicate handling,
  and length-bias correction.
- Added architecture, model strategy, and provisioning documents.
- Principles formalized: CPU-first, NPU-ready, local-first, performance-first,
  multilingual-first, search-only, benchmark-driven, model-agnostic core.
- GPU acceleration is optional and no longer on the default path; NPUs are the
  designed-for accelerator (ADR-0016).
- Filename and lexical search work before model provisioning (ADR-0018).
- The optional answer layer is removed from the roadmap; no generative features
  ship (ADR-0021). OCR may use a transcription model of any architecture,
  including small VLMs, only with deterministic decoding, a fixed prompt, and a
  hallucination gate.
- ADR-0023: image search is planned as an optional, separately
  downloaded visual pack that ships only if its own bake-off passes, and never
  slows text search. The engine's data model, model manifest, and index
  generations become modality-aware from Phase 2. The default text embedding
  model is still chosen on text quality; image support only breaks ties.
- ONNX Runtime is the single inference engine for embeddings, reranking,
  snippet scoring, and OCR (ADR-0019), validated by a priority-zero gate with
  predeclared kill criteria (plan WP-0.6). Challenger engines (llama.cpp/GGUF,
  native OpenVINO) are measured only for a role where a criterion fires; a
  second engine needs a predeclared margin and full deployment-cost
  accounting.
- GPU support may come only as opt-in asset packs (for example a GPU OCR pack)
  when a bake-off justifies them; never required, never the default (ADR-0016).

### Documentation and process

- Added SPEC-0003 defining the evaluation and benchmark harness: loaders,
  metrics and fixed-seed statistics, report writers, test-split protection,
  performance measurement, and the WP-1.8 smoke gate. Accepted with maintainer
  pre-approval in /goal; depth/telemetry/filter API needs are a prerequisite
  for WP-1.2, WP-1.6, and B0 only.
- Added SPEC-0004 defining deterministic Seeky Desktop Corpus generation,
  query splits, and human-verified graded relevance judgments. Accepted with
  maintainer pre-approval in /goal: default benchmarks exclude source code,
  code-enabled results are separate, and WP-1.8 requires verified smoke qrels.
- Drafted SPEC-0014 v1 for WP-7.1 English/Portuguese localization and WP-7.2
  light/dark themes, including requirement-linked acceptance tests and the
  current UI string inventory. It remains Draft pending maintainer gate H2.
- `AGENTS.md` §4 "Parallel agents": one worktree, branch, and work package
  per worker; owned paths per assignment; shared records (plan status,
  CHANGELOG, indexes, audit) written only by the orchestrator before merge;
  a fixed brief for every worker.
- Accepted SPEC-0001 (workspace and crate boundaries) and SPEC-0002 v1
  (headless engine API, golden test, opening files by document ID) for
  Phase 0.
- Added `AGENTS.md` (agent operating manual) and `CLAUDE.md`.
- Adopted Spec-Driven + Benchmark-Driven Development (ADR-0017): spec process
  and template (`docs/specs/`), benchmark methodology, budgets, candidate
  registry, and report template (`docs/benchmarks/`).
- Rewrote the implementation plan (v2.0): engine-first phases 0–9 with work
  packages, bake-offs, gates, and a rejected-options log.
- Added the model bake-off protocol (methodology §8): a Stage 0/A/B/C funnel,
  comparison of deployment variants (ONNX variant + quantization + provider),
  ONNX export with alternatives priced only on demand, quantization matrix
  with tolerances, deployment-cost accounting, new-engine margin, the ORT
  validation gate with kill criteria K1–K4, and OCR specifics; added OCR
  budgets O1–O4.
- Candidate registry: OCR tiers (CPU default, GPU opt-in) with OCRia,
  MiniCPM-OCR 1.0, OXR-1.0, PaddleOCR-VL, and Florence-2 candidates; new
  inference-engine section.
- New architecture documents: `overview.md` (engine-first workspace) and
  `indexing.md` (two-speed indexing); revised retrieval engine, inference and
  models (formerly model strategy), and provisioning contracts.
- Split ADRs into one file per decision under `docs/adr/` (ADR-0015 to
  ADR-0022 added; 0002, 0004, 0014 superseded).
- Consolidated product decisions and scope into `docs/product/vision.md`;
  archived the original Portuguese scope brief.
- Moved Gety reverse-engineering research, audits, and SQL references under
  `docs/research/gety/`; removed duplicated READMEs; normalized personal paths.
- Added a pull request template.
- Progress tracking made explicit (plan v2.2): one status row per work
  package with fixed status values and evidence (plan §15), per-requirement
  status in specs and a status column in the specs index, a "record it"
  checklist in `AGENTS.md` §4 step 8 applied in the same commit as the work,
  a `Refs: WP-x.y, SPEC-NNNN` commit trailer, a maintenance rule for the PoC
  conformance audit, and the scope and release cut of this changelog.
- Test and commit rules in `AGENTS.md`: required tests per kind of change
  (regression test for every fix, characterization before refactors,
  malformed-input tests for parsers), hermetic and hardware-free tests,
  fixtures, and no weakening of failing tests (§6 Tests); commit every green
  logical step and push, never leave work uncommitted, stage only your own
  changes, and semantic subjects with an explanatory body (§9).

## 0.1.0 — 2026-11-26

### Added

- Tauri 2.12.7 desktop application with Rust backend and React 19/TypeScript UI.
- Local folder indexing with SQLite + FTS5 persistence.
- PDF, DOCX, XLSX, PPTX, HTML, text, Markdown, and source-code extraction.
- `gety-embed-v0` embeddings on CPU (ONNX Runtime uint8), CUDA (FP16), and Intel
  NPU (OpenVINO IR).
- Hybrid retrieval: BM25 + filename/path + dense cosine + RRF.
- Search results with snippets, match tags, preview, and native file opening.
- Live filesystem watcher with 600 ms debounce, create/modify/rename/delete
  handling, per-folder pause/resume, and subtree scans.
- Incremental reindexing using size + nanosecond-mtime signatures.
- Index health, progress events, cancellation, and stale-document pruning.
- Backend selection persisted across launches.
- Portable release layout with bundled OpenVINO IR.
- Rust test suite covering inference, extraction, incremental indexing, and
  watcher event mapping.

### Documentation

- Active Rust/Tauri implementation plan.
- As-built architecture decisions.
- PoC validation evidence.
- Archived pre-implementation research plans.
