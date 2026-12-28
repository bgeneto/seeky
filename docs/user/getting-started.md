# Getting started

Seeky searches your own files. It builds a local index of folders you choose,
then finds files and passages by filename, by words, and — when the local
semantic model is available — by meaning. Results open in Seeky's preview and the
file opens in its usual application. Everything runs on your computer.

This page covers: what Seeky does, the current first run, supported formats, how
to read results, and which parts of the flow are still planned.

## What Seeky does

- Indexes folders you add, including changes made while it is running.
- Finds files by name and path, by words and phrases, and by meaning.
- Shows the matching passage with your terms highlighted, plus the folder, file
  type, and page when known.
- Opens the file in the operating system's default application.
- Runs on the CPU. A GPU is never required, and an NPU is optional.

Seeky is not a chatbot, does not answer questions, and does not summarize or
generate text. It is a search engine.

## Current status (0.8.0 release candidate)

Seeky is built and run from the repository, and 1.0 ships unsigned installers.

- **Installers are unsigned.** 1.0 has no Windows certificate or Linux signing
  key, so the OS shows its unidentified-publisher prompt; the release notes
  state that the artifact is unsigned.
- **Supported systems:** Windows 10 1809 or newer (x64) and Ubuntu 24.04 or
  newer (x64). macOS is not part of the current release. Windows ARM64 and
  Ubuntu 22.04 are not supported in 1.0.
- **No provisioning screen yet.** The current build expects its inference model,
  ONNX Runtime, and PDFium to be provided locally: PDFium fetched and staged with
  [`tools/seeky-pdfium`](../../tools/seeky-pdfium/README.md), and the model and
  runtime from the explicit paths documented in
  [`apps/desktop/README.md`](../../apps/desktop/README.md). Seeky reads exactly
  those locations and never borrows them from another application's
  installation. This dependency is temporary; the provisioning work package
  (WP-6.8) removes it.

### Build and run from source

Prerequisites (Windows): Node.js 20+, Rust stable with the MSVC toolchain,
Visual Studio Build Tools, WebView2, and Git LFS. The exact model and runtime
paths are in [`apps/desktop/README.md`](../../apps/desktop/README.md).

```powershell
git lfs install
cd apps\desktop
npm install
npm run tauri dev
```

For a production-style binary, follow the same document's build commands.

## First run

1. **Start Seeky.** The window opens on **Search**.
2. **Add a folder.** Choose **Add folder** on the Search screen or on **Local
   Files**, and select a folder. Seeky starts watching it for changes. For a
   quick test, use `apps\desktop\demo` in the repository.
3. **Index the folder.** A new folder is watched but not searchable until it is
   indexed. Click **Index** next to the folder, or use **Reindex** to rebuild it.
4. **Search immediately.** Filename and word search work before any model is
   loaded. This is deliberate: Seeky is lexical-first, so a first search never
   waits for a model download or for embeddings
   ([ADR-0018](../adr/0018-lexical-first-availability.md)).
5. **Find by meaning once the model is active.** When the local embedding model
   is configured and loaded, results also include semantic matches. The results
   header says `hybrid BM25 + embeddings`; without a model it says `BM25 only`.

### What provisioning will add

The 1.0 first run keeps the lexical-first order and adds a background download:

1. The small installer provides the app and the extraction pieces lexical search
   needs, including PDFium.
2. Seeky fetches a signed asset manifest, then downloads the inference runtime,
   embedding model, and reranker. Each file is verified by signature and
   SHA-256 before use.
3. Assets are installed into a versioned cache and are reused offline.
4. Semantic search activates as assets verify and as background embedding
   coverage grows; the UI is never blocked by the download.
5. Repair re-checks and re-downloads missing or corrupt assets. An offline bundle
   can be imported on an air-gapped machine.

Targets: installer ≤ 200 MB and default first-run download ≤ 350 MB
([methodology](../benchmarks/methodology.md) gates D1 and D2; D1 was measured on
2026-11-30 — the AppImage is the largest artifact at 89,856,504 B — and no
measured asset set meets D2 yet). The full contract is
[SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md) and the
[distribution architecture](../architecture/distribution-and-provisioning.md).

## Supported formats

Seeky indexes documents whose extension it supports. A file with any other
extension is never queued, and binary content is not parsed as text.

| Format | Extensions | What Seeky indexes |
|---|---|---|
| PDF | `pdf` | Text layer and page numbers. Scanned pages are read with OCR. |
| Word | `docx` | Paragraphs |
| Excel / OpenDocument Calc | `xlsx`, `xls`, `ods` | Sheet cells |
| PowerPoint / OpenDocument Impress | `pptx`, `odp` | Slide text and speaker notes |
| HTML | `html`, `htm`, `xhtml`, `xhtm`, `xht`, `shtml`, `shtm` | Readable text |
| Plain text | `txt`, `text`, `log` | Text |
| Markdown | `md`, `markdown`, `mkd`, `mkdn`, `mdown`, `mdwn`, `mkdown`, `markdn`, `mdtxt`, `mdtext`, `mdx`, `rmd`, `qmd`, `livemd`, `rst`, `rest` | Text |
| Light markup | `adoc`, `asciidoc`, `typ`, `tex`, `latex`, `ltx`, `bib`, `texi`, `texinfo`, `org`, `textile`, `wiki`, `mediawiki`, `creole`, `pod`, `rdoc`, `t2t`, `fountain`, `nfo` | Text (markup kept as written) |
| Subtitles, calendar, contacts | `srt`, `vtt`, `sbv`, `ass`, `ssa`, `ics`, `vcf` | Text |
| Data and markup | `csv`, `tsv`, `json`, `json5`, `jsonc`, `jsonld`, `geojson`, `jsonl`, `ndjson`, `xml`, `rss`, `atom`, `opml`, `xlf`, `xliff`, `dita`, `ditamap`, `dbk`, `fb2`, `yaml`, `yml`, `toml` | Text |
| Source code | common code extensions (for example `rs`, `py`, `ts`, `go`, `java`) | Text |

Notes:

- **PDF extraction needs PDFium**, a native library. Without it, PDFs are not
  indexed by content; see [Troubleshooting](troubleshooting.md#pdf-files-are-not-searchable).
- **Scanned PDFs and images** are read with OCR on your computer
  ([SPEC-0009](../specs/SPEC-0009-ocr-asset-pack.md)). The OCR pack is part of
  the first-run download. In **Settings › Indexing**, **Scan text in scanned
  PDFs (OCR)** is on by default and **Index text in images (OCR)** is off.
  OCR reads Latin script, such as Portuguese, English, German, or French. It does
  not read Chinese, Japanese, or Greek: such a scan is found by its name only.
  The text layer of a PDF is not affected.
- **Seeky updates the OCR pack that you use by itself.** When an update of Seeky
  comes with a newer pack and OCR is on, Seeky downloads it after it starts, or
  when you turn OCR on. With OCR off it does not. It downloads only this pack, a
  few megabytes, from Seeky's release page on GitHub, and sends nothing about you
  or your files. The old pack keeps working until the new one has proved that it
  reads a page, and it stays if anything fails. **Settings › Optional packs**
  shows where the update stands and has an **Update now** button.
- **Source code** is opt-in in the product design, default off
  ([ADR-0024](../adr/0024-source-code-indexing-opt-in.md)); the Settings control
  is planned, and until it ships the current build indexes code files it finds
  in your folders.
- **Not supported:** legacy binary `.doc`, audio, video, and archives such as
  `.zip`. The authoritative extension list is
  [SPEC-0008 Appendix A](../specs/SPEC-0008-document-extraction.md#appendix-a---file-classes-normative).

## Searching and reading results

Type a word, a phrase, an identifier, or a plain-language description in the
search field. Results update as you type.

Each result row shows:

| Part | Meaning |
|---|---|
| Title | The file name, with matched characters highlighted |
| Score | A relevance score for this query only; higher is better |
| Path line | The containing folder, the extension, and the page when the extractor recorded one |
| Snippet | The matching passage, with your query terms highlighted |
| Tags | Which retrievers matched: `filename`, `BM25`, or `semantic` |

The header above the list shows the number of results and the search time, plus
the active mode (`hybrid BM25 + embeddings` or `BM25 only`) and backend.

Click a result to open the **preview**, which shows the extracted text around the
match with highlights. **Open file** starts the file in its default application;
source code and unknown types are revealed in their folder instead, because
Seeky only opens known document formats directly.

Reading the result list:

- **Scores rank results within one query.** They are not comparable across
  queries, across stages, or between text and image results; do not use them as
  a quality measure.
- **Tags describe evidence, not certainty.** A `semantic` match means the passage
  is close in meaning; it may contain none of your words. A `filename` match
  means the name or path matched and the passage may be shown for context.
- **A BM25-only result list** means the semantic stage is not active, not that no
  semantic match exists.

Progressive delivery — filename/lexical results first, then hybrid, then refined
reranking — is part of the target design (WP-7.3) and is not in the current
build, which returns one response per query.

## Keeping the index current

- **Live watching.** Seeky watches each enabled folder and applies changes after a
  short debounce. Create, edit, rename, and delete are handled.
- **Two speeds.** The default speed of indexing needs little energy and leaves
  the computer free for you; it runs on the efficient cores of the processor,
  when it has them. **Full speed** in **Local Files** uses all cores, and the
  graphics card when it is installed for Seeky and faster. Full speed ends by
  itself when the index has caught up.
- **Pause and resume.** Each folder has a watching toggle. Pausing stops live
  updates; the folder stays searchable with what is already indexed.
- **Reindex.** Use **Reindex** to pick up edits made while Seeky was closed, or to
  retry a folder after extraction errors. Unchanged files are skipped by size and
  modification time; a full reindex also removes entries for files that no
  longer exist.
- **Index health.** The panel on **Local Files** shows whether watching is
  active, pending changes, the last index time, skipped files and errors, and
  extraction issues. **Cancel indexing** stops after the current file; the
  per-reason breakdown of skipped files is in **Settings › Diagnostics ›
  Index**.

### Leaving files out

Seeky does not index what you leave out, and does not react to changes in it.
Your files on disk are never touched.

- **One subfolder.** On **Local Files**, open **Ignored subfolders** under a
  folder and choose **Ignore a subfolder…**. The **X** beside an entry takes it
  off the list, after a confirmation, and Seeky indexes that subfolder again.
- **Files and folders by name.** In **Settings › Indexing**, write one pattern
  per line under **Ignore by name** and choose **Save list**. The list applies to all
  your folders.

| Pattern | Leaves out |
|---|---|
| `backup/` or `*/backup/*` | Every folder named `backup`, with everything in it |
| `*draft*` | Every file and folder whose name contains `draft` |
| `*.log.txt` | Every file and folder whose name ends in `.log.txt` |
| `/Photos/2019/` | Only the `Photos/2019` directly inside a folder you added |

`*` stands for any characters inside one name, and `?` for exactly one. Upper and
lower case are the same. If indexed files would leave the index, Seeky first says
how many and shows some of them. When you take an entry out of a list, Seeky
indexes its files again.

If you add a whole drive, the `Temp` or `tmp` folder directly on it is left out
by itself. To index such a folder, add it as a folder of its own.

Renames and moves do not change the meaning of a passage, so a rename must not
cause the file to be re-embedded; the filename index is updated separately. This
is a design invariant of the indexing pipeline
([architecture](../architecture/indexing.md)).

## Settings

| Setting | Options | Notes |
|---|---|---|
| Language | System default, English, Português | Applies immediately; system default follows the OS |
| Theme | System default, Light, Dark | Exactly two themes; system default follows the OS |
| Backend | Auto, CPU, WebGPU, NPU | Auto uses the CPU until a provider is validated and measured faster. Neither WebGPU nor NPU is required |

In **Settings › Diagnostics**, **Index** and **Engine and paths** show what is loaded
and where the model, runtime, PDFium, and database files were found. This is the
first place to look when semantic search or PDF extraction is unavailable.

## Planned, not in the current build

| Flow | Status |
|---|---|
| Background provisioning, repair, offline bundle import | WP-6.3 (the downloader and verifier exist, WP-6.2) |
| Progressive results and keyboard-first result navigation | WP-7.3 |
| Folder coverage and semantic-indexing status | WP-7.4 |
| Retrieval-backed folder, type, date, and size filters | WP-7.5 |
| Code-indexing opt-in control, advanced diagnostics, third-party notices | WP-7.6 |
| Reranking | Phase 4 |
| Image search (optional visual pack) | Phase 10 |
| Windows ARM64 installer | Not shipped in 1.0 |

## Related

- [Privacy](privacy.md) — what stays local and what uses the network.
- [Troubleshooting](troubleshooting.md) — busy data directory, missing assets,
  PDF extraction, slow first index.
- [Product vision](../product/vision.md) — scope and principles.
- [Implementation plan](../archive/plans/seeky-implementation-plan.md) — work-package
  status.
