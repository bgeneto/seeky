# Troubleshooting

Each entry names the symptom, the likely cause, and what to do. If an entry does
not help, collect the exact message and the state shown on **Local Files** and
**Settings**, then open an issue (see the end of this page). Seeky never uploads
documents or logs for you.

## "Indexing is already running for this data directory"

**Cause.** Seeky allows one writer per data directory. Another Seeky window, a
leftover process, or a second build is using the same `seeky.db`.

**What to do.**

1. Close every other Seeky window.
2. Check Task Manager for a remaining Seeky process and end it.
3. Start Seeky again and retry. The lock is released when the owning process
   exits, so a crash does not leave the directory permanently busy.

A related message appears when two provisioning runs overlap: only one
provisioner is allowed per data directory, and the second reports that it is busy
and must wait. Do not delete `seeky.db` while Seeky is running.

## Semantic search is unavailable or results say "BM25 only"

**Symptom.** Results show the `BM25 only` label, no result ever carries the
`semantic` tag, or **Settings › Diagnostics › Engine and paths** shows no
loaded engine.

**Cause.** The embedding model and ONNX Runtime are not configured or did not
load. In the current build they are read from the explicit paths documented in
[`apps/desktop/README.md`](../../apps/desktop/README.md), and there is no
provisioning screen yet. Possible reasons:

- the model directory or runtime library is missing or at the wrong version;
- the model failed its load or parity check;
- the selected backend is not available on this machine.

**What to do.**

1. Open **Settings › Diagnostics › Engine and paths** and read **Active engine**
   and **Model paths**. A `-` or "not found" entry identifies the missing piece.
2. Filename and word search keep working; the semantic stage is an addition, not
   a replacement.
3. In a development build, point Seeky at the assets with the paths and
   environment overrides in [`apps/desktop/README.md`](../../apps/desktop/README.md)
   (`SEEKY_MODEL_DIR`, `SEEKY_ORT_LIB` for the engine; the document lists the
   PoC variants).
4. When provisioning ships (WP-6.3), **Repair assets** re-hashes the active set
   and re-downloads anything missing or corrupt, and a failed update keeps the
   previous verified set usable.
5. Never point Seeky at an index built with a different embedding model or
   dimension. Vectors from different model spaces are never compared; if the
   model changes, Seeky must rebuild the semantic index rather than mix spaces.

## PDF files are not searchable

**Symptom.** PDFs appear by filename but their contents never match a query; the
health panel lists extraction issues or a skipped count.

**Cause.** PDF text extraction needs PDFium, a native library. Without it, a PDF
cannot be read by content.

**What to do.**

1. Confirm PDFium is found: **PDFium** in **Settings › Diagnostics › Engine and
   paths** should show a path, not `-`.
2. The target installer ships PDFium as a Tier-0 dependency, because lexical
   search on PDFs must work before any model download
   ([ADR-0018](../adr/0018-lexical-first-availability.md)). In the current build,
   fetch it with [`tools/seeky-pdfium`](../../tools/seeky-pdfium/README.md), which
   stages the library under the application's `resources/pdfium/` directory. A
   debug build may also name a copy with `SEEKY_PDFIUM_DLL`.
3. Restart Seeky, then **Reindex** the folder. Files that failed before are
   retried; unchanged non-PDF files are skipped.
4. Other formats are unaffected, and the PDFs stay findable by name and path
   while their text is unavailable.
5. A PDF that contains only scanned images still has no text layer after PDFium
   works. OCR is a planned optional pack
   ([SPEC-0009](../specs/SPEC-0009-ocr-asset-pack.md)); until it ships, those
   pages are not searchable by their contents.

## The first index is slow

**Cause.** Indexing has two speeds. Names and words are indexed first, so files
are findable within seconds. Meaning is computed in the background and costs far
more on a CPU, especially for a large folder.

**What to expect.**

- Filename and word results appear before semantic coverage is complete.
- Semantic coverage grows while Seeky runs; results gain `semantic` matches as
  passages are embedded.
- Interactive search always takes priority over background embedding, so
  searching during a first index is expected to be slower than searching an
  idle index, but it does not wait for the index to finish.
- Large folders take longer than small ones. There is no fixed time promise;
  budgets and measurements live in the
  [benchmark methodology](../benchmarks/methodology.md) and its reports.

**What helps.**

- Index a smaller subfolder first, then add the parent later.
- Leave Seeky running while it fills semantic coverage; closing it stops the
  background work.
- Use **Cancel** if you need the machine now; the current file finishes first.
- Use **Reindex** later rather than deleting and rebuilding: unchanged files are
  skipped by size and modification time, and a full reindex removes entries for
  files that no longer exist.

## Some files were skipped

The **Index health** panel reports skipped and error counts. The per-reason
breakdown is in **Settings › Diagnostics › Index**. Common reasons:

| Reason | What to do |
|---|---|
| Extension not supported | Check the supported list in [Getting started](getting-started.md#supported-formats); rename or convert if the content matters |
| Binary or non-text content | Nothing to do; the file is not a document Seeky can read |
| Corrupt or encrypted file | Repair or decrypt it outside Seeky, then **Reindex** |
| File too large for the configured limit | Split it, or [leave it out](getting-started.md#leaving-files-out) |
| Permission denied | Grant read access, then **Reindex** |
| File vanished during indexing | Expected for files moved or deleted mid-run; the entry is dropped |

A skipped file keeps its previous indexed version when one exists, so an error
does not silently delete a working entry.

## A file is missing from the index

Look at **Ignored subfolders** of its folder on **Local Files** and at **Ignore by
name** in **Settings › Indexing**. `Temp` or `tmp` directly on a drive is also left out when
the whole drive is the added folder.

If Seeky says that one of these lists can't be read, it keeps what is indexed and
adds nothing new where the list applies. Choose **Start a new list**, or save the
list in **Settings › Indexing** again.

## A folder is added but not watched

**Symptom.** The folder is listed but **Index health** says watching failed, or
changes are not picked up.

**Cause.** The folder may be unavailable (removed, disconnected, or a network
drive), or the operating system denied a watch handle.

**What to do.**

1. Confirm the folder still exists and you can read it.
2. Network drives and removable-drive indexes are deferred in the product design
   and are not supported yet. Index a local folder instead.
3. Use **Reindex** to update the folder manually; the notice after adding a
   folder also suggests this.
4. If the folder was removed and recreated, remove it from Seeky and add it
   again, then index it.

## A selected backend is unavailable

**Symptom.** Choosing WebGPU or NPU reports an error or "unavailable".

**Cause.** The machine lacks the hardware, driver, or runtime for that backend,
or the optional WebGPU pack is not installed.

**What to do.** Choose **Auto** or **CPU**. Auto uses the CPU by design; NPU and
GPU acceleration are optional and never required. On Linux, WebGPU also needs
the system Vulkan loader (`libvulkan.so.1`). Switching backends does not
re-embed the index, but vectors produced on different backends must come from the
same model space. If you change the model rather than the backend, expect a
semantic rebuild.

## The status bar says "Using the CPU"

**Symptom.** The status bar shows "Using the CPU · restart Seeky to go back to the
GPU".

**Cause.** Seeky works on, but on the CPU. Hold the pointer over the notice to see
why: the GPU stopped working, it was slower than the CPU while Seeky indexed, or
other programs, such as a game or an AI model, use almost all of its memory.

**What to do.** Nothing is required: search and indexing continue. To use the GPU
again, close the program that fills it and restart Seeky (closing the window leaves
Seeky in the tray, so choose **Exit** there), or run **Test speed (CPU vs GPU)** in
**Settings › Performance**, which the notice opens. If the GPU is always slower on your
computer, choose **Auto** or **CPU** as the backend there, and the notice goes away.

## The disk is full

Free space before retrying. Provisioning checks required versus available space
before installing and stops before a partial install
([SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md)). When a write
fails for lack of space, indexing pauses, **Local Files** says so, and search keeps
serving what is already indexed. Free some space and wait: within half a minute
Seeky goes on by itself, and it looks at your folders again for what changed
meanwhile.

## Where Seeky keeps its data, and how to reset

- Data directory: `%APPDATA%\ai.seeky.desktop` on Windows.
- Index: `seeky.db` in that directory.
- Asset cache (when provisioning ships): `assets\` in the same directory.

To reset, close Seeky first, then delete the directory. The next start has no
index and no folders; add and index them again. Removing a single folder in
**Local Files** deletes only that folder's indexed documents. See
[Privacy](privacy.md#removing-your-data) for the full list.

## Reporting a problem

Open an issue in the repository's tracker. Include:

- the Seeky version (from the installer or the application's file properties
  until an About screen exists);
- your Windows version and, if relevant, the selected backend;
- what you did, in order;
- the exact message from the app, and the counts shown in **Index health**.

Do not attach documents, folder listings, full local paths, or an unredacted log.
There is no telemetry to disable, and nothing is sent automatically.

## Related

- [Getting started](getting-started.md) — the normal flow.
- [Privacy](privacy.md) — what stays local.
- [Indexing architecture](../architecture/indexing.md) — two-speed indexing and
  failure semantics.
