# Changelog

Notable changes to Seeky. Everything up to 2026-12-04 (0.1.0 through the
0.6.x releases and the 0.7.0 development) is in the
[archived changelog](docs/archive/changelog/2026-12-04-changelog.md).

**Writing entries** ([`AGENTS.md`](AGENTS.md) §8): add one under
**Unreleased** in the same commit as the change, for anything a user,
contributor, or agent would notice. Keep each entry to **one to three
lines** that say what changed for the reader; the why, the evidence, and
the details belong in the plan, the commit, or the benchmark report, which
the entry may link. Pure internal refactors need no entry.

**Releasing and size:** at a release, the maintainer moves the Unreleased
entries under the version and its date. When this file passes about 300
lines, the oldest released versions move to
[`docs/archive/changelog/`](docs/archive/changelog/).

## Unreleased

### Changed

- Dates in a search follow your own clock: `hoje` and `today` begin at your midnight, not at midnight UTC. A date filters only with a word such as `after:`, `before:`, or `date:`; `ata 2024-03-15` now searches for this text. A range (`2024-01..2024-03`) includes its last day ([ADR-0106](docs/adr/0106-every-file-can-be-found.md)).
- RTF documents are read completely: text after a picture, or after a group that Word marks as its own, was lost. Seeky reads the RTF files again once after the update.
- PDFs with a few bytes before their header are read, and scans with only marks on their pages go to text recognition. Seeky reads the PDFs without text again once.
- Scanned documents no longer hide each other: a list of results showed only one of all scans. An existing index is repaired in the background after the update, without reading or recognizing a file again.
- Searches with common words take less time on large indexes: very common Portuguese and English function words (`de`, `do`, `the`, `of`...) leave a plain query, and two or three letters that very many words start with match whole words only. Quoted phrases still use every word ([ADR-0104](docs/adr/0104-function-words-leave-the-full-text-query.md), [report](docs/benchmarks/results/2026-12-25-common-words-in-search/report.md)).
- A filter that you type (`ext:pdf`, `after:2024-03`) searches all files that match. Until now it only sorted out the first few hundred results, so files that match could be missing.
- Large scans, drawings, and pictures are recognized at a smaller size. Until now they were refused, and an A3 page at 300 dots per inch was already too large. Seeky tries the pages that failed once more after the update. A picture above 16.8 million pixels stays refused when decoding it would take too much memory (progressive JPEG and 16-bit colour).
- When one of the indexes is not available, for example while it is rebuilt after damage, a search answers with the others. Until now it failed.
- A renamed or moved file keeps the record of its reading: why it has no text, and that its scanned pages still wait for recognition. A folder rename that Windows reports twice no longer makes Seeky read the whole folder again.
- A file without text (a scan that is not recognized yet, a picture, a protected or damaged file) is found by its name. Until now the search dropped it in silence.
- Every page of a TIFF is recognized and shown, not only the first, and faxes (Group 3), TIFFs with a palette, and coarse gray ones are readable.
- A result without text says why it has none (a scan, a password, a damaged or empty file, and others), and the preview opens the file itself.
- `in:` takes the name of a folder, wherever it is, without regard to case and accents: `in:reports`, `in:reports/2024`. Until now it worked only with one registered folder, and wanted the exact spelling of the path.
- Exact searches (quotes, `+`, `-`, `AND`, `OR`) also read the name of a file and of its folders: `+invoice` finds `invoice 2024.pdf`, and `-draft` leaves out `draft 3.docx`. Until now they read the text only.
- Files with the same text are one result: the one whose name you searched for, else the newest. The result says how many copies there are, and the preview lists them with their folders. Two different documents that share a page now both stay in the list; until now one of them was hidden.
- A search while Seeky is indexing no longer fails when the vector files are replaced at the same moment.
- Ordinary words no longer turn a search into a search for a code or for a file
  name: `aula10`, `covid-19`, `e/ou`, or `GitHub`. A code such as
  `XT-6578` is now recognized in lower case too.
- Previews (PDF, HTML, Markdown, Office) mark the words of the search as whole words and in singular and plural: `contratos` also marks `contrato`, and `ata` no longer marks a part of `data`.
- The text of files is searched for whole words, in singular and plural, in Portuguese and English: `contratos` also finds `contrato`, and `ata` no longer finds `atacado`. A word that you are still typing, or that no file has, is found by its start as before.
- The text shown for a result marks what the search found: singular and plural, codes in every spelling, and never a part of a longer word. It is also chosen by these words.
- Names of files and folders are searched by the same words as the text: `contratos` finds `contrato.pdf`, `nota fiscal` finds `NotaFiscal123.xml`, `xt 6578` finds `XT-6578.pdf`, and `de` or `the` count for nothing. After Enter, `ata` no longer finds `atacado` when another name has the word itself.
- A better passage of a document no longer moves the selection or closes the preview, and no other row is selected when a document leaves the list.
- Filters apply as soon as you choose them, dates are days of your own clock, and an invalid value is explained. A filter that you type (`ext:pdf`, `hoje`) also shows as a chip that you can remove.
- While new results are on their way, the old rows are dimmed and nothing counts them any more. The results say when the search by meaning did not cover everything.
- "Show more" below a full list asks for up to 50 results. Enter keeps a finished list the first time and searches again the second time.
- The search history keeps only searches that you used: with Enter, or by opening, previewing, or copying a result. Half-typed text no longer enters it.
- Previews open at the passage that matched and stay where you scroll them; they no longer jump while the index works.
- Letters and signs that web pages, e-books, and mail write by name (`&ccedil;`, `&mdash;`) are read, so those words are found. Seeky reads these files again once.
- Every list of results shows its line of text, also the first one and for codes and version numbers; a row without a passage says so.
- Each result says which words of your search it has in its name, folder, or text, or that meaning found it. The relevance percentage is gone.
- Search has a new order. Each word of the search counts where it stands (text, file name, folders), a file with more of the words comes before a file that repeats one, and meaning decides when words are missing. A file with a code such as `FR-2024-1242` comes first.
- The first search after a change to the index no longer reloads all file names or opens all vector files again.
- Results appear without waiting for the model. A search that you replace by typing on stops at once and no longer makes the search busy, and Enter does not start again a search that is running.
- Equal passages share one place among the candidates, and one document takes at most 8, so more different files are compared. A search for common words only reads the newest 20,000 passages that have one of them.
- The time limit of the reranker counts from the start of the search and no longer from the start of its own step.
- Two ranking options that were off and gained nothing are gone, and the telemetry of a search has two stages less ([ADR-0118](docs/adr/0118-two-options-that-gain-nothing-leave.md)).
- Data files (`json`, `xml`, `yaml`, `csv`, `log`, and others) are found by their text and name, and no longer by meaning. Indexing them takes much less time, and the index gets smaller. After the update the old vectors leave in the background; nothing is read again ([ADR-0116](docs/adr/0116-data-files-are-found-by-their-words.md)).
- Search has a new order. Each word of the search counts where it stands (text, file name, folders), a file with more of the words comes before a file that repeats one, and meaning decides when words are missing. A file with a code such as `FR-2024-1242` comes first. On questions that no choice was made with, the right file is first in 79 % instead of 46 % ([ADR-0110](docs/adr/0110-one-relevance-score.md), [report](docs/benchmarks/results/2026-12-26-search-wave-4/report.md)).
- `seeky-bench`: a confirmation on the `test` split can now be finished when it declares a baseline and a candidate (SPEC-0003-R21).
- For contributors: `seeky-bench desk-check` says how long the searches took, whole and by stage (SPEC-0003-R46).
- For contributors: `seeky-bench`, a new confirmation on the `test` split waits until the one before is complete, and a system whose run failed can run again (SPEC-0003-R21).
- For contributors: `seeky-bench score-inputs`, `usual-range`, and `score-fit` fit the new score on the `dev` half of a judged set. The fit first shows that it gives the same order as the engine.
- Release builds no longer use link-time optimization. The effect on program size and speed is not measured yet ([ADR-0108](docs/adr/0108-release-builds-without-lto.md)).
- For contributors: the engine has one search, the one of the application, from every entry point. The ranking of the prototype, which `seeky-bench` measured by default, is gone, and the golden files hold the order of the application (`PIPELINE_VERSION` 3). Numbers of older reports about the order of results have expired ([decisions](docs/benchmarks/decisions.md), [ADR-0105](docs/adr/0105-a-measurement-names-what-it-measured-and-expires.md)).
- For contributors: every command of `seeky-bench` runs the search of the application. A `ranking` section names only the knobs that it changes, records name what they measured, and `compare` names the knobs and the commits that differ, or refuses two different searches. An index that `seeky-bench` made before has to be made again ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) R41 to R43).
- For contributors: `compare --pair` joins several judgment sets and counts each question once, with its newest judgments. Gate Q2 is read on groups with at least 50 distinct questions, and a smaller group with a larger one. A set can say how each question was asked, and that an exact copy counts as the file it copies ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) R44, R45, R49).
- For contributors: `seeky-bench` reads PDF files in a run without a model too, as the application does; the smoke gate of the CI measured without the text of 17 PDF files. `index` stops when a corpus has PDF files and there is no reader (`--without-pdf` goes on), and each record says what its index has read. The configurations `b0-poc-*` are now `app-*`.
- For contributors: `seeky-bench index` says how many pictures it leaves out, as the application does by default, and `--with-images` indexes them. Each record names the model that recognized the text of scans and pictures, and `compare` refuses two different ones. `perf` times the indexing of the files that the searched index has, also source code and pictures ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) R17, R43).
- For contributors: a record of `seeky-bench eval` says in how many questions a typed filter (`ext:pdf`) acted after the candidates were cut. A question that declares its filters fails the run in that case; it passed for a complete list.
- For contributors: the check of the tests that specs promise knows fuzz targets, and the promised tests of the reranker exist.
- For contributors: CI runs the tests of the tools that make corpora, datasets, and judgments. The 22 tests that SPEC-0004 promised for them exist now.
- For contributors: the new evaluation corpus `sdc-desk` has the proportions of a real desk: 6,000 files (documents, source code, data, and pictures), a third of them with an exact copy, a quarter without text. It is built on demand from pinned sources ([how](bench/corpora/sdc/README.md#the-desk-corpus), [SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) R28, R29).
- For contributors: a judgment set can be split by family of files, with the same number of questions of each kind, and can have questions that no file answers. Records of `seeky-bench eval` say how many files are shown for those, outside every average ([SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.4, R32).
- For contributors: `seeky-bench desk-check` asks a copy of a person's index questions made from its own files, and says how often the right file is first and in the first ten. It writes numbers only, and compares two builds question by question, also when the newer one cuts the texts in another way (`--questions-from`) ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) §4.8, R46, R48).
- For contributors: the questions of a set that is split by family have their tools: `seeky-bench desk-questions` makes them from the files of a corpus, `judgments draft` makes the set, and `pool_drafter review-questions` lets a second model check them, with synthetic files only unless the caller allows the others. A model writes those that no rule can make (`pool_drafter draft-questions`), and `judgments add-pool` adds their judged pool ([SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) §4.1, §5.4 to §5.6).
- For contributors: the tools that send files to a model (`pool_drafter draft`, `review`, `adjudicate`) refuse files that are not synthetic unless `--all-sources` is given, a set cannot be frozen or published while two reviewers disagree on a question, and a run with missing replies no longer writes over judgments that are there ([SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5).
- For contributors: a rule judges the public files in the pool of a question about an invented file, a model on this computer checks the rule (`pool_drafter check-others`), and a question that such a file satisfies leaves the set. No hosted model reads these files ([SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.6).
- For contributors: the summary of `seeky-bench eval` starts with the number of questions and the plain mean of nDCG@10, before the weighted one.
- For contributors: `seeky-bench blind` makes one HTML page with two lists for each search, from two builds or two configurations. A person says which list is better without knowing which one is new, and only totals come out ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) §4.8, R47).
- For contributors: a report says how the application finds and orders before the plan of the ranking changes it, on the judged sets, on `sdc-desk`, and on a copy of a real index ([report](docs/benchmarks/results/2026-12-26-search-reference/report.md)). The new judged set `sdc-desk-v1` (1,976 questions of 19 kinds) lives in a private repository; the report has its hashes.

### Fixed

- A file that was indexed while a folder was scanned, for example right after turning on text recognition or source code, was taken out again by that scan until the next one.
- A pause of the indexing also holds a file that a queue was just about to start. In rare cases that one file was still read.
- The technical configuration in Settings names the reranking model when reranking is on, with its version and provider. It showed only the text model.
- A search with quotation marks, `+`, `-`, `AND`, or `OR` also finds words written with `ß`, `ø`, `đ`, or `ł`.
- Rebuilding a folder keeps a file that is made and indexed while the rebuild runs. Until now it could leave the index until the next scan.
- The text of large TIFF pages is read up to the same size as in other pictures.
- Rebuilding a folder on a disk that is not connected, or with a subfolder that cannot be read, no longer removes its files from the index.
- For contributors: `seeky-bench index --with-images` fails with `PICTURES_NOT_READ` when the pictures of the run were not read.
- For contributors: in a run of `seeky-bench` with source code, a question that declares a folder found nothing, because the folder was looked up in the root of the source code.

## 0.7.9 - 2026-12-24

### Added

- You can leave files out of the index: **Ignored subfolders** for each folder in Local Files, and **Ignore by name** in Settings, with patterns such as `backup/` or `*draft*`. Seeky does not react to changes there, and asks before it stops ignoring a subfolder.
- The status bar says when Seeky uses the CPU in place of the GPU, why, and how to go back.

### Changed

- When another program fills the GPU or keeps it busy, Seeky no longer stays on it: with less than 1.5 GB free it loads its model on the CPU, and when the CPU indexes clearly faster it takes over until the next start or speed test ([ADR-0103](docs/adr/0103-the-cpu-takes-over-from-a-busy-card.md)).
- With the backend set to WebGPU, searches run their text model on the CPU when the speed test measured it to be at least as fast there. Indexing stays on the GPU, and the message after you choose WebGPU says where each of them runs.
- The status bar says **Semantic indexing** in place of **Embedding**: copied files pass through it too, and they reuse the embeddings that exist.
- When a whole drive is added, the `Temp` or `tmp` folder directly on it is no longer indexed. This also holds for existing installs: its files leave the index at the next start. To keep them, add that folder on its own.
- An idle Seeky wakes the processor far less often, which saves battery: the indexing
  queues sleep until there is work or until a timed task is due, instead of looking 20
  times a second (ADR-0102).
- New `seeky-bench idle` measures what an idle engine costs.
- Settings is no longer one long page: **Preferences** is now **General**, **Search**, **Indexing**, **Performance**, and **Optional packs**, next to Diagnostics and About. Every setting keeps its value.

### Fixed

- Everything in Settings now lines up: each list, slider, switch, button, and status label ends on the same right edge, the list of GPUs is as wide as the WebGPU card above it, and the three provider cards start their text on the same line.
- Settings says so when the choice to use the GPU for background indexing could not be saved, and text typed in **Ignore by name** is no longer lost when you open another page.

## 0.7.8 - 2026-12-23

### Fixed

- Seeky gives the memory of the text model back two minutes after indexing ends. Until now an idle Seeky could keep several gigabytes, most of it GPU memory. The first search after that waits a little longer for its semantic results.
- When the graphics card fails while Seeky uses it, the memory held on it is released, and Seeky uses the CPU until the next start or speed test.
- Folders with source code reach 100 %. The parts of code that Seeky leaves out of semantic search on purpose no longer count as missing. Seeky counts the files once more after the update.
- When a group of file changes cannot be applied, Seeky checks the folder again right away, not only at the next start.

## 0.7.7 - 2026-12-23

Published twice on December 23, 2026. This is the second build, with more fixes. If
you installed 0.7.7 earlier that day, download and install it again. A Linux package
manager may skip the same version: use `sudo apt install --reinstall ./<file>.deb` or
`sudo dnf reinstall ./<file>.rpm`.

### Changed

- Opening Seeky, loading the model, and reading the engine status no longer scan the whole index, so their cost stops growing with the number of passages.
- After a crash or a forced stop, Seeky opens and searches at once and checks the index in the background; indexing waits for the check, and the status bar says so. A damaged index is reported in **Local Files**.
- Opening the index no longer reads every cached embedding to look for stale ones.
- For contributors: a caller of the store can defer its integrity checks and run them after the open (`StoreConfig::defer_checks`, ADR-0096); a damaged full-text or vector index found that way is rebuilt by itself.
- **Index source code** and **Index text in images (OCR)** answer as soon as the choice is saved; the files are queued or removed in the background, and the last choice wins.
- **Local Files** lists your folders at once and says when they are still loading, instead of looking empty; a Settings switch shows that its change is being saved.
- Reading the indexing status no longer reads the whole index, also while Seeky indexes, so a large index answers as a small one does.
- The index is upgraded to schema v15 at the first start: nothing is indexed again, and an older version, the first build of 0.7.7 included, cannot open it afterwards. On a large index **Local Files** says "counting" until the files are counted once in the background.
- For contributors: `ChannelCoverage` and `RootCoverage` have a `counting` field, `Store::root_coverage_at_commit` is gone, and a test that writes files or vectors without the writer must have its status rows counted again (ADR-0097).
- For contributors: `Store::shutdown_within` ends the writer within a limit, and every new `WriteCommand` must say whether an exit finishes, records, or abandons it (ADR-0099).
- Turning **Index text in images (OCR)** off now asks for confirmation, as
  **Index source code** does, because it removes those entries (`SPEC-0014-R99`).

### Fixed

- **Pause** and **Resume** answer at once while another setting is loading a model, and reading the hardware details no longer freezes the window.
- A file waiting in the queue is no longer processed after its kind (source code, images) is turned off, also when it would have shared a batch with another file.
- **Exit** in the tray takes the window and the icon away at once, and Seeky
  closes in the background. The tray icon used to freeze until it had closed.
- Removing a large deleted file no longer blocks the index for many seconds:
  the cost per passage grew with the file, and Exit had to wait for it.
- **Exit** no longer waits for a long piece of indexing work: it is stopped and done again at the next start. A setting or a folder change made just before is kept, and a folder removal that was stopped is finished at the next start (ADR-0099).
- Removing large files or a whole folder no longer rewrites the search index in one long step; the index is tidied up in small steps while Seeky has nothing else to do (ADR-0098).
- Semantic indexing no longer reads every vector of the index for each batch, which took over a second on a very large index.
- Closing or losing Seeky in the middle of a very large update no longer leaves a part of it out of the semantic index.

## 0.7.6 - 2026-12-11

### Changed

- Startup paints the app shell immediately and opens the search engine behind it; the high-DF cache loads from a small validated memo instead of scanning every FTS term on each launch.
- After an idle checkpoint, a normal OS shutdown no longer forces a full database `quick_check` on the next launch; a crash or external change still does.

## 0.7.5 - 2026-12-11

### Added

- Windows: choose a named physical GPU in **Settings -> Preferences -> Performance** when the adapter-aware WebGPU pack offers at least two selectable adapters. Quit and reopen Seeky to apply the choice; Automatic remains the default.
- Linux: the WebGPU pack now lists the machine's Vulkan GPUs in the same place, using verified Vulkan device UUIDs; the Settings active-device line confirms the choice after restart.
- Exact document counts in the indexing status and per-generator progress while indexing.

### Fixed

- WebGPU starts correctly on multi-GPU systems: speed tests and diagnostics name a GPU only after Seeky verifies the device, and an explicit choice never silently falls through to another adapter.
- A saved GPU that is no longer present falls back to the CPU and stays visible for reset; a driver update keeps the saved Linux GPU and resets its calibration.
- Folder cards report live-update problems separately from index errors, and a failed watcher setup is retried.

### Removed

- Removed **Cancel indexing** from Folders. **Pause** and **Resume** remain available.

## 0.7.4 — 2026-12-09

### Added

- **Structured Office and OpenDocument preview** ([ADR-0089](docs/adr/0089-structured-office-and-odf-preview.md), `SPEC-0002-R68`, `SPEC-0014-R123`, [plan](docs/plans/2026-12-08-structured-office-and-odf-preview/plan.md)): the Preview pane renders `.docx`/`.odt` documents (headings, bold/italic/code, lists, tables, embedded raster images), `.xlsx`/`.xls`/`.ods` workbooks (sheet tabs and a scrollable grid that opens on the matched sheet and row), and `.pptx`/`.odp` decks (cover thumbnail, slide cards, collapsible speaker notes), with highlighted matches, a Rendered/Text switch, and fallback to Text — offline, with no new dependency, capability, or CSP change.
- **OpenDocument Spreadsheet (`.ods`) and Presentation (`.odp`) indexing** (`SPEC-0008` v0.21, [plan](docs/plans/2026-12-08-ods-and-odp-extraction/plan.md)): LibreOffice/OpenOffice spreadsheets (sheet headings and rows, located by sheet and row) and presentations (slide titles, body text, lists, tables, and speaker notes, located by slide) are now indexed and searchable, with content-based ODF detection so a renamed file never reaches the wrong parser, and no new dependencies.
- **Layered text encoding detection & automatic lossy-file backfill** ([ADR-0087](docs/adr/0087-text-encoding-detection-and-backfill.md), `SPEC-0008-R7`/`R34`, `SPEC-0006-R58`, [plan](docs/plans/2026-12-08-text-encoding-detection-and-backfill/plan.md)): decodes legacy single-byte and multibyte text files (Windows-1252/ISO-8859-1 Portuguese `.tex`/`.txt`/`.html`, Windows-1251, Shift-JIS, GB18030, UTF-16 without BOM) via format-aware header hints + `chardetng`/`encoding_rs` with zero detector overhead on valid UTF-8, persists `files.lossy_replacements` (schema v12 → v13), and runs a one-time async startup backfill to repair previously `U+FFFD`-corrupted text files without touching PDFs, Office docs, images, or clean UTF-8 files.
- **Markdown and HTML visual preview with highlights** ([ADR-0088](docs/adr/0088-markdown-and-html-preview.md), `SPEC-0002-R64`/`R67`, `SPEC-0014-R114`/`R117`/`R119`–`R122`, [plan](docs/plans/2026-12-08-markdown-and-html-preview/plan.md)): Preview pane now renders `.md`/`.markdown` files via `marked` (MIT) into pure React elements (GFM tables, task lists, code blocks, GitHub Alerts, Obsidian Callouts, escaped raw HTML, alt-only images, and auto-scrolled folded highlights) and `.html`/`.htm` files through a zero-dependency backend sanitizer + folded text-node highlighter inside a locked-down `<iframe sandbox="">` Blob URL (`frame-src blob:` only, zero external requests), with a `Rendered / Text` toggle and localized truncation fallback.
- **Rich document & image previews with PDF highlights** ([ADR-0084](docs/adr/0084-preview-rendering-boundary.md), `SPEC-0002-R63`–`R66`, `SPEC-0014-R114`–`R119`, [plan](docs/plans/2026-12-06-preview-rendering-and-highlights/plan.md)): Preview pane now shows backend-projected surrounding text context (`get_preview_context`), a collapsible file-details header, and visual page previews with pagination and Fit/100%/150% zoom for PDFs and oriented standalone images (PNG, JPEG, WebP, TIFF, BMP), plus theme-aware SVG highlight overlays for literal and accent-folded PDF matches.
- Default defense-in-depth indexing exclusions ([ADR-0079](docs/adr/0079-default-indexing-exclusions-and-hidden-files.md), `SPEC-0007-R61`): excludes dot-prefixed files/folders, OS hidden/system attributes (Windows `FILE_ATTRIBUTE_HIDDEN`/`FILE_ATTRIBUTE_SYSTEM`, macOS `UF_HIDDEN`), `.env`/secret/encrypted/vault/key files (including compound extensions like `*.env.*`, `*.sops.*`, `*.vault.*`, `*.enc.*`, `*.age.*`), disk images (retiring `.vhd` from Appendix A while keeping `.vhdl`), Office/editor temp files, lockfiles, minified bundles, and build/dependency/output folders uniformly across scan, reconcile, and watcher, automatically pruning previously indexed entries on next reconcile.
- Opt-in standalone image OCR ([ADR-0078](docs/adr/0078-opt-in-standalone-image-ocr.md)): new Settings toggle (`index.image_ocr`, off by default) indexes text in PNG, JPEG, WebP, TIFF, and BMP files locally without requiring PDFium, skipping small icons/thumbnails before OCR and filtering short/noisy photo detections (`< 12` alphanumeric chars or `≤ 2` words) to `NoText` while keeping filename entries.
- Custom right-click context menu for search result rows (**Open**, **Show in folder**, **Copy file**, **Copy path**, **Copy file name**, and **Copy snippet**) backed by a native OS file-clipboard command (`copy_document_file`), with default WebView context menu suppression on non-editable surfaces, keyboard navigation, toast confirmations, and `en`/`pt` light/dark support ([plan](docs/plans/2026-12-07-search-result-context-menu/plan.md)).
- Zero-model deterministic document context enrichment (`T1a`, [ADR-0077](docs/adr/0077-document-context-enrichment.md)): bilingual (`pt`/`en`) date normalization with due-date suppression, CSV/pipe table header-cell linearization, and barcode/boilerplate de-noising on passage 0 (`files.doc_context`, schema v12 in-place upgrade from v11), improving administrative/bill/table retrieval without extra models, downloads, or snippet leakage.

### Changed

- **Redesigned Settings About page**: added Seeky branding, tagline, app description, copy-version button, project metadata (author Bernhard Enders / `@bgeneto`, MIT license, repository, website), and allowlisted resource links (GitHub, Website, Releases, Documentation, Issues) opened via a narrow `open_external_link` shell command, with full `en`/`pt` localization and light/dark theme support.
- **HTML preview offline fidelity & privacy notice** (`SPEC-0002-R67` v0.17, `SPEC-0014-R121` v0.28, [plan](docs/plans/2026-12-08-html-preview-local-assets-and-notice/plan.md)): HTML visual preview now safely inlines bounded sibling local `.css` stylesheets and local raster images strictly within the HTML file's directory (zero network, no `..`/symlink escape, never SVG), adds a low-specificity system typographic fallback, and displays a subtle localized notice with a one-click **Open** button when external CDN scripts or stylesheets were omitted for privacy.
- Query-term highlights now use a marker-yellow `mark`/`onMark` pair in both
  themes (11–14.6:1 text contrast) instead of a blue tint, so a match reads
  like a highlighter in result snippets, text previews, and the PDF page overlay.
- Improved search relevance for filenames and identifier queries in the progressive default ([ADR-0083](docs/adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md), `SPEC-0006-R57`, `SPEC-0010-R70`): token-boundary IDF-scored filename retrieval over root-relative paths with a snapshot-pinned folded table cache, non-filtering BM25-scored identifier context clauses with short-identifier FTS5 phrases (`E-3123` → `"e 3123"`), and Identifier RRF `lexical = 2.0`. Lifts `sdc-v3` dev progressive nDCG@10 from `62.77` to `70.48` (`+7.71 [+4.62, +11.26]`, `exact_identifier` `100.00`), while keeping the frozen v1 API and goldens unchanged.
- Developer `cargo` builds keep line tables for workspace crates but no debug info for dependencies, so the Windows PDBs no longer duplicate the whole dependency graph into every test binary (`target/debug` PDBs dropped from ~40 GB to a few GB). Release and profiling profiles are unchanged.
- Search history now deduplicates entries by exact query and canonical filters ([ADR-0080](docs/adr/0080-search-history-deduplication.md), `SPEC-0002-R53`, `SPEC-0014-R74`): repeating or replaying a search refreshes its timestamp and promotes it to the top instead of adding duplicate rows, and existing duplicate rows are cleaned up automatically on startup with secure deletion.
- Settings groups controls in Preferences and adds Diagnostics and About pages.
  Local Files links directly to index details, and speed tests link to their report.
- Local Files groups PDF and EPUB and lists supported image formats with their
  OCR requirement. Settings lists PDF OCR and image OCR before source code indexing.
- Upgraded non-breaking Rust workspace dependencies (Tauri `2.13.0` stack, `tauri-plugin-dialog 2.9.0`, `pdfium-render 0.9.7`, `ureq 3.6.0`, `zip 9.9.0`, `blake3 1.8.9`), matching desktop npm packages (`@tauri-apps/* 2.13.0`/`2.9.0`, `vite 8.4.1`, `prettier 3.10.2`), and the pinned PDFium native library (`chromium/8179` → `chromium/8193` / `PDFium 160.0.8193.0`) across all 5 targets ([plan](docs/plans/2026-12-07-non-breaking-dependency-and-pdfium-upgrades/plan.md)).

### Fixed

- Folder removal shows a compact circular spinner beside the progress label.
- WebGPU sessions attach one ONNX Runtime device on multi-GPU systems. Quick
  speed tests name a GPU only when they measured WebGPU and the adapter is unambiguous.
- **Semantic model download after a skipped first run**: a folder that says "semantic not ready" no longer promises that semantic search starts by itself when the model was never downloaded; it says so and offers a **Download model** button, and the "Set up semantic search" card now carries an icon tile so it is easy to spot.
- A document with only a few words, such as a one-slide deck or a one-line note, is now indexed and found by its words instead of being skipped as empty ([ADR-0090](docs/adr/0090-short-document-passage-floor.md), `SPEC-0008-R35`). Files skipped that way before are re-indexed once at startup.
- Files indexed before an extractor fix are now re-extracted once after the upgrade, in the background, instead of keeping the old text until they change ([ADR-0091](docs/adr/0091-extractor-recipe-versions.md), `SPEC-0007-R62`, [plan](docs/plans/2026-12-08-extractor-recipe-versions/plan.md)). Existing `.docx`, `.pptx` and `.odt` files pick up the word-spacing and placeholder fixes this way; other formats see no work.
- Searching by file or folder name now ignores case and accents beyond ASCII (`SPEC-0006-R45`): `prestação` finds `PRESTAÇÃO DE CONTAS.pdf`, and `relatorio` finds `Relatório Técnico.docx`. Before, SQLite's `lower()` lowercased only ASCII letters, so accented upper-case names never matched.
- Opt-in reranking no longer switches itself off for the rest of a session after one slow pass (`SPEC-0010-R67`): a pass skipped by the latency budget measured nothing, so a stale cost estimate could skip every later pass; after eight passes without a fresh measurement, one pass now re-measures the reranker.
- Removing a folder in Local Files now immediately marks its card as removing with a live spinner and hides its Watch/Reindex/Remove controls until deletion finishes, preventing duplicate remove clicks on large folders.
- The Markdown/HTML preview shows its raised panels, strong borders, and accent links again in both themes: it named three colors with kebab-case variables the themes do not define, and `npm run theme:check` now rejects any undefined `--color-*` reference.
- A file whose XML holds a long run of bare `&` characters no longer keeps a CPU core busy for minutes or hours: entity decoding in the Office, OpenDocument, EPUB, and HTML extractors and previews is now linear (a 4-million-character run went from 279 s to under a second).
- Words in `.ods` and `.odp` files no longer run together where LibreOffice separates two differently formatted words with a bare space (`Quarterly Revenue` was indexed as `QuarterlyRevenue`, so a search for `revenue` missed it); runs of white space in their text collapse to one space.
- An `.odp` paragraph or `.ods` cell that holds a nested paragraph (a footnote) no longer loses its own text: only the footnote was indexed before.
- A re-zipped `.odt`, `.ods`, or `.odp` that lacks its `mimetype` entry is now indexed instead of being reported as corrupt: detection already recognised it from `content.xml` (`SPEC-0008` §5.1), but the extractors still demanded the entry.
- A password-protected `.odt`, `.ods`, or `.odp` is now skipped as encrypted, as for PDF: before, its encrypted content was parsed, so the file was reported as corrupt or, for `.odt`, could be indexed as garbage text.
- Previewing an `.ods` with many repeated rows no longer takes tens of seconds: each repeat of a non-empty row used to be copied into the preview (a 63 KB sheet took 28 s); repeated rows are now kept as one run.
- Words in `.docx`, `.pptx`, and `.odt` files no longer run together where Word, PowerPoint, or LibreOffice keep the space between two differently formatted words in a run of its own (`Quarterly Revenue` was indexed as `QuarterlyRevenue`), and a line break inside a PowerPoint paragraph now separates the words around it. Files indexed before this fix are re-extracted once after the upgrade.
- A file whose extraction runs past its 20 s limit no longer keeps a background thread parsing it after the job is skipped as timed out: the abandoned parse is now cancelled and stops at its next check, so a slow file no longer keeps using CPU next to the following jobs.
- A text, code, or PDF file whose pass ran out of time before reading any text is now skipped as timed out and keeps its previously indexed text; before, it was recorded as empty, a permanent verdict on a file that was never read.
- A very large `.docx`, `.pptx`, `.odt`, `.ods`, `.odp`, or `.xlsx` file whose pass runs out of time is now indexed up to where the pass got and marked partial, as text and PDF files already were, instead of being skipped as timed out with nothing indexed.
- `.pptx` slides and speaker notes no longer index the slide number and date placeholders as text (a notes page was indexed with a stray "1").
- The `.odp` preview no longer shows handout and speaker-notes pages as extra slides: notes pages now appear as the notes of their slide, and a paragraph holding a footnote keeps all its text.

## 0.7.3 — 2026-12-06

### Added

- Global shortcut activation (`Alt+Space` by default, customizable or disableable
  in Settings) brings Seeky to the front and focuses Search from any app, and an
  opt-in **Start at login** switch launches Seeky minimized in the system tray
  (`--autostart`) on Windows and Linux (ADR-0076).
- Onboarding has a hardware-calibration step between the download and the folder
  step. On a machine with a supported GPU the first run fetches the MIT WebGPU
  pack and measures CPU against GPU before the first folder is added, so `Auto`
  starts from real per-role measurements (ADR-0073).

### Changed

- Opt-in code indexing now extracts comments, docstrings, and declarations as
  structured blocks and embeds only distilled code passages; bodies stay in
  lexical search, uncommented files fall back to passage 0, and code files
  report complete semantic coverage (ADR-0075, SPEC-0008-R31).
- Advanced diagnostics refreshes **Model & device routing** whenever reranking,
  OCR, the provider policy, the background-GPU switch, or a pack changes, and
  reports a live WebGPU→CPU fallback for each role.
- A stored speed-test record now counts only for the ONNX Runtime, device, and
  driver it was taken on, so a driver update triggers one recalibration instead
  of reusing a stale verdict.
- Removing a root or collecting a generation reclaims `seeky.db` free pages
  within minutes of idle time; a pre-v11 store is recreated without keeping a
  `quarantine/` copy.

### Fixed

- Fixed Windows WebGPU `0xc0000005` crash in `onnxruntime_providers_webgpu.dll` (Dawn `BindGroup` null `WGPUBuffer` dereference): validate the text embedder before reloading OCR on non-CPU policy switches, probe both `det` and `rec` sessions on non-CPU OCR load, and refuse a non-CPU provider process-wide once any model hits a load-time runtime failure — keeping full `batch = 16` OCR throughput on working NVIDIA/AMD Windows GPUs.
- WebGPU sessions that fail lazily on first-run shader compilation (for example Dawn `CompileShaderDXC: E_FAIL` on integrated GPUs) now fall back cleanly to CPU with a process-lifetime refusal, redacted runtime error logging, serialized WebGPU session creation, CPU-only `PrepackedWeights`, and single-pass OCR/backend policy switching — preventing `"Couldn’t load that backend."`, `index.stall`, and `onnxruntime_providers_webgpu.dll` crashes.
- `npm run tauri build` now fails closed via `apps/desktop/scripts/check-pdfium.mjs` if the pinned PDFium shared library is missing or fails SHA-256 verification against `tools/seeky-pdfium/pins.json`, preventing local installers from shipping without `pdfium.dll` / `libpdfium.*`.
- The first-run download bar now counts the GPU acceleration (WebGPU) pack
  with the search model, shows each part's progress, and the finished step says
  whether GPU acceleration was installed (with a retry when it was not).
- Hardened search and storage reliability after PR #186: bounded snippet reuse to `max_results`, preserved top-ranked reranker candidates and unbiased mean latency under S6 budgets, kept Tier-2 live-search upgrades armed across trailing spaces without status flicker, added TTL/clearing and semantic/telemetry keys to the `Refined` handoff cache, guarded `ensure_engine` and `flat_vector::snapshot_cache` against TOCTOU races, separated `Promote` and `CollectGarbage` writer batches, and pruned stale `quarantine/` and `index/` files cleanly.
- Fixed onboarding calibration and Advanced Diagnostics regressions (ADR-0073): completing calibration now advances to the folder step instead of jumping back to search, **Skip (use CPU)** discards calibration measurements via `discard_calibration`, the download step itemizes the WebGPU pack and its byte size, the calibration summary stays capability-level, and policy/mode switches keep **Model & device routing** in sync.
- Fixed post-PR-#186 runtime regressions: WebGPU indexing batches no longer ratchet down irreversibly under memory pressure, `PdfiumRasterizer` releases its cached PDF file handle on drop, `OcrLane` drops its installed engine on idle/pressure even when the slot is already unloaded, idle vacuum no longer busy-loops at 20 Hz, and `flat-int8-mmap` honors configured `probe_multiplier`/`probe_floor` end-to-end.
- Release `seeky-bench` now registers `SEEKY_RERANK_DIR` and `SEEKY_OCR_DIR` for `measured_auto` and `config_snapshot`, evicts `rerank_cache` under `--query-cache cold`, and resolves `ocr --backend auto` from hardware measurements.
- Typing in the search field no longer drops spaces: a live search that fired
  right after a space wrote the trimmed query back into the field, so
  "contrato imóvel" came out as "contratoimóvel".
- Two-tier live search no longer re-runs retrieval or flickers back to lexical
  results when the reranked tier arrives: the second tier reuses the refined
  handoff and runs only the rerank stage (SPEC-0002-R61, R62).
- A progressive pass hydrates each passage once, `Instant` runs the lexical and
  filename retrievers concurrently, and rerank pairs are length-sorted across
  the whole uncached set before micro-batching.
- OCR recognition batches lines by width bucket, parses a PDF once per file
  instead of once per page, and a refused per-run arena shrink no longer demotes
  the provider to CPU.
- `seeky-bench` can measure `--stage reranked`, `--config ranking`,
  `--query-cache cold`, per-stage p50/p95, `ocr --backend`, and per-role `Auto`
  routing, instead of reporting cached query embeddings and CPU-only routing.
- A reranker that was just loaded is no longer evicted as idle before its first
  search, and the reranked emission reports its own `Rerank`, `Reaggregate`, and
  `Diversify` timings, so the benchmark's `reranked` arm measures the real stage
  instead of reporting no results.

## 0.7.2 — 2026-12-05

### Added

- Linux x86_64 packages are published alongside the Windows installers:
  AppImage, Debian `.deb`, and a new RPM package. The RPM declares
  `webkit2gtk4.1` and `gtk3`; the Linux minimum is Ubuntu 24.04 (glibc 2.39),
  declared unverified ([ADR-0072](docs/adr/0072-linux-packages-and-tag-releases.md)).
- The landing page now updates itself from a release: a workflow validates the
  assets and commits the version, download links, sizes, JSON-LD, and sitemap
  date, then deploys Pages
  ([plan](docs/plans/2026-12-05-release-triggered-site-update/plan.md)).

### Changed

- Pushing a `v<major>.<minor>.<patch>` tag now builds and publishes the Windows
  and Linux release, re-verifies every digest, and updates the site. macOS
  leaves the public release matrix ([ADR-0072](docs/adr/0072-linux-packages-and-tag-releases.md)).

## 0.7.1 — 2026-12-05

### Added

- Adaptive intent-aware live search automatically submits queries as you type
  using EWMA cadence scaling, immediate paste/drop submission, IME and
  incomplete-syntax guards, two-tier `stop_after: "refined"` rerank gating
  before settling into `Reranked`, and dwell-only history recording
  ([plan](docs/plans/2026-12-05-adaptive-live-search/plan.md)).
- A **Rerank** switch on the right side of the main Search toolbar toggles
  progressive reranking in sync with Settings and immediately re-runs the
  active search so reordered results update in place.
- The main search field now rotates through short search tips with a ghost
  typewriter effect, and the welcome tour's examples combine parentheses,
  `AND`/`OR`, `+`, and `-` in one query (plus `ext:`, `in:`, and dates).
- Settings speed-test results and **Advanced diagnostics** now report all four
  neural roles (query embedding, indexing embedding, reranking, OCR) with their
  model IDs, status (active/ready/disabled/not installed), assigned CPU or GPU,
  and all detected GPUs with adapter names ([plan](docs/plans/2026-12-05-provider-routing-and-gpu-diagnostics/plan.md)).
- `tools/plan-status` lists plans, shows one plan's steps with the commits
  that completed them (`plan_status.py <slug>`), flags stale plans, and
  validates every plan in CI (`--check`).

### Changed

- Natural-language lexical queries on corpora of 1,000+ passages now skip
  high-document-frequency function words at query time from a cached
  `fts5vocab` set, leaving the FTS5 index, exact phrases, and Boolean queries
  unchanged ([ADR-0070](docs/adr/0070-query-time-high-df-lexical-pruning.md)).
- Memory pressure now scales its runtime process ceiling dynamically with host
  RAM (`25%` of physical RAM, `1.75 GB` floor, `16 GB` cap) plus a host
  available-RAM guard, reduces resident footprint via shared ORT prepacked
  weights, per-run arena shrinkage, lazy/pressure-releasable reranking, and
  `Store::relieve_memory_pressure()` (keeping the `1 GiB` SQLite reader mmap
  intact), and guarantees automatic indexing resumption via 3-stage escalating
  relief and bounded-cooldown crawl mode ([ADR-0071](docs/adr/0071-memory-footprint-and-pressure-liveness.md),
  [plan](docs/plans/2026-12-05-memory-footprint-and-pressure-liveness/plan.md)).
- The store now uses the compact v11 format: 8 KiB pages, incremental vacuum,
  an `f16le` embedding cache, zstd-compressed passages, contentless-delete FTS5,
  and no duplicate `file_contents`; pre-release stores below v11 are quarantined
  and recreated ([ADR-0066](docs/adr/0066-compact-sqlite-v11-storage.md)).
- Dense search runs on the external memory-mapped `flat-int8-mmap` backend with
  per-vector int8 codes and exact `f16le` rescoring, replacing the SQLite exact
  scan as the default ([ADR-0067](docs/adr/0067-mmap-int8-flat-vector-backend.md)).
- The structure-aware `384/48` chunker and heading-path embedding input are
  implemented and selectable through `SEEKY_CHUNK_PROFILE`; the deployed default
  stays the PoC `1200/200` window until the bake-off and smoke gate pass
  ([ADR-0068](docs/adr/0068-structure-aware-chunking-default.md),
  [ADR-0069](docs/adr/0069-defer-structure-chunking-default.md)).
- Development is now plan-driven: substantial changes start from an
  approved plan in `docs/plans/`, recorded step by step so any agent can
  resume it ([ADR-0059](docs/adr/0059-plan-driven-change-process.md)).
- The changelog was archived and restarted with a size rule; older entries
  are in `docs/archive/changelog/`.

### Fixed

- OCR startup activation no longer re-enqueues image-only files in formats
  the active rasterizer cannot render (such as image-only HTML), zero-page or
  unrasterizable PDFs, or `partial_ocred` files with no unattempted pages left.
- Focusing the search field (via click, `Ctrl+K`/`Cmd+K`, or initial focus) now
  stops the ghost-writer hint and keeps the native text cursor and static
  placeholder visible; the rotating hint resumes when the empty field loses
  focus.
- NFD-decomposed file names, parent folders, OCR passages, and custom-BM25
  passage tokens now normalize to NFC at the store and OCR boundaries, so they
  match their NFC query forms without changing the exact OS path used to open
  the file ([ADR-0070](docs/adr/0070-query-time-high-df-lexical-pruning.md)).
- The external vector index now compacts at 16 segments, reuses one mmap
  snapshot per manifest, publishes the manifest before removing old payloads,
  and streams compaction/rebuild instead of buffering the corpus. Outbox
  lookups are batched, `busy_timeout` is set, and `DiskFull` stays typed.
- History deletion rewrites only the small `search_history` table under
  `secure_delete` instead of vacuuming the whole corpus database at shutdown.
- Indexing recovers from memory pressure without a restart: the text indexing
  session and any loaded OCR session are released at the pause boundary and
  rebuilt lazily, while the indexing batch caps halve in a latched 80/70 band.
  The default memory ceiling and R3 budget are now 1.75 GB
  ([ADR-0064](docs/adr/0064-memory-pressure-relief.md),
  [plan](docs/plans/2026-12-05-memory-pressure-relief/plan.md)).
- ADR-0060 (wall-clock OCR pass budget) and ADR-0061 (stable speed-test
  median; a tie keeps CPU) accepted, with SPEC-0007 v0.13, SPEC-0009 v0.7,
  SPEC-0012 v0.11, and SPEC-0014 v0.18; implementation follows in Waves 2-5.
- OCR passes commit about every 10 s and resume without re-rendering committed
  pages; OCR backfill runs behind text embedding. The footer reports the real
  indexing state, the Folders lane shows the OCR page or embedding window, and
  the speed test reports a per-component winner with a tie reading "about the
  same" ([plan](docs/plans/2026-12-04-indexing-ocr-and-provider-speed/plan.md)).
- **Advanced diagnostics** lists each index-health reason on its own row with
  its file count, in the same two-column table as the surrounding fields.
- **Third-party notices** in Settings is a disclosure, collapsed by default, so
  the long licence document no longer dominates the page.
- First-run model download, asset repair, and desktop startup now activate the
  installed text embedding model immediately, backfill files indexed lexically
  while the download ran, and refresh semantic coverage in Folders instead of
  leaving folders stuck on "semantic not ready".
- The Folders lane's OCR/embedding activity line now uses the same small
  secondary type as the lane's rate and time-remaining lines instead of the
  default body size.
