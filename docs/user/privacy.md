# Privacy

Seeky is built so that your documents stay on your computer. Indexing, search,
inference, and preview are local. There is no account, no telemetry, and no
crash upload. This page explains exactly what stays local, what can use the
network, and how to remove what Seeky stores.

The product principles behind this page are P3 (local-first) in the
[product vision](../product/vision.md) and
[ADR-0010](../adr/0010-no-account-no-license-key.md); the provisioning contract
is [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md).

## What stays on your computer

- **File contents, extracted text, and passages.** Read only from the folders you
  add.
- **The index.** File metadata, passages, word statistics, and (when the
  semantic model is active) embedding vectors, in one SQLite database.
- **Search queries and results.** Used to answer the query; not sent anywhere.
- **Previews and highlighted snippets.** Generated locally from the extracted
  text.
- **Model and runtime files.** Used locally by ONNX Runtime.

On Windows the current build keeps its data under
`%APPDATA%\ai.seeky.desktop` — `seeky.db` for the index, plus local caches.
Choosing a different data directory is not exposed in the interface yet.

## What can use the network

Only **asset provisioning**: fetching the signed manifest and the public model,
runtime, and optional pack files that Seeky needs. It works as follows:

- The download is a read-only HTTPS request to the public `seeky` asset bucket.
  There are no client credentials, tokens, or accounts.
- Requests contain only asset keys from the manifest. They carry **no document
  content, file names, folder paths, queries, or identifying data**.
  [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md) verifies this
  with captured traffic; it is a release gate.
- Every file is checked against its SHA-256 hash, and the manifest against a
  signature compiled into the app, before it is used.
- After provisioning, Seeky runs fully offline. An offline bundle can be imported
  on a machine with no network.
- No application self-update is assumed: the architecture keeps updates
  manifest-driven and excludes a silent binary self-update unless a later
  decision adds a signed updater.

Two downloads start without a click, both after an update of Seeky and both from
Seeky's release page on GitHub. Their requests carry nothing about you or your
files.

**The update of the OCR pack.** When an update of Seeky comes with a newer text
recognition pack and OCR is on, Seeky downloads that pack, a few megabytes: after
it starts, or when you turn OCR on, and never with OCR off. The old pack keeps
working until the new one has proved that it reads a page.

**New values for the text model.** When an update of Seeky comes with the same
text model and only other values beside it, Seeky downloads these values, a few
kilobytes, after it starts. The model itself is not downloaded again, and nothing
is indexed again.

Seeky has no other network features: no cloud sync, no LAN access, no remote
search, no connector or API server, and no content upload of any kind.

## What Seeky does not do

- No telemetry, analytics, usage metrics, or crash reporting.
- No account, sign-up, activation, subscription, or license key.
- No chat, generated answer, summary, translation, or image caption.
- No MCP server, REST API, public CLI, or connector SDK.
- No review of your files by any remote service.

Generative models are out of scope by design. A vision-language model may only
appear as a gated OCR transcriber for scanned pages, with a fixed prompt and a
hallucination check, and only if that pack is enabled
([ADR-0021](../adr/0021-no-generative-models-in-product.md)).

## Local logs and diagnostics

Seeky's logs and diagnostics stay on the machine. The product rule is that logs
are local and rotating, contain no document text, and redact paths by default
(hashing or truncating them). The diagnostics surface shows technical state such
as the active backend, loaded model, and index counts — never document content.

If you ask for help, paste only the message and technical state. Do not attach
documents, full paths, or an unredacted log; Seeky does not upload any of them
for you.

## File access

- Seeky reads only the folders you add, without the files and subfolders that you
  [leave out](getting-started.md#leaving-files-out).
- The interface cannot touch the filesystem directly: opening a file and any
  other file action are narrow, explicit engine commands
  ([ADR-0006](../adr/0006-narrow-webview-capabilities.md)).
- Opening a document uses the operating system's default application. Source
  code and unknown types are revealed in their folder instead of being executed.
- Removing a folder also removes its indexed documents from Seeky.

## Removing your data

1. **Remove a folder** in **Local Files**. Seeky deletes that folder's indexed
   documents and stops watching it. The files on disk are untouched.
2. **Reset everything.** Close Seeky, then delete `%APPDATA%\ai.seeky.desktop`.
   This removes the index and local caches; the next start begins empty.
3. **Uninstall.** Uninstalling removes the application. The installer never
   removes `%APPDATA%` data; delete the folder above yourself if you want to.

Your operating system's backup or sync tools may copy the Seeky data directory
like any other application data. Seeky itself does not copy content elsewhere.

## Licenses and third-party components

Seeky's source code is MIT-licensed. Models, runtimes, and libraries keep their
own permissive licenses, and each provisioned asset carries its license and
notice files. The repository-wide record is in [`NOTICE.md`](../../NOTICE.md);
the permissive-license gate is [ADR-0022](../adr/0022-permissive-license-gate.md).
An in-app third-party notices view is planned (WP-6.5).

## Related

- [Getting started](getting-started.md) — install, index, search.
- [Troubleshooting](troubleshooting.md) — errors and where data lives.
- [Distribution and provisioning](../architecture/distribution-and-provisioning.md)
  — the asset and network contract.
