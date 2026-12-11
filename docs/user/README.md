# Seeky user documentation

Seeky is a local search engine for the files on your computer. It indexes the
folders you choose and finds files by name, by words, and — once the local
semantic model is available — by meaning. Results show the matching passages
with your terms highlighted, and open the file in its usual application.

Seeky is **search-only**: there is no chat, no generated answer or summary, no
account, no license key, and no telemetry. Nothing you index, search, or preview
is sent anywhere.

## Start here

| I want to… | Read |
|---|---|
| Launch Seeky, add a folder, and search | [Getting started](getting-started.md) |
| Build and install Seeky on Windows from source | [Build and install on Windows](build-and-install-windows.md) |
| Know what stays on my machine and what uses the network | [Privacy](privacy.md) |
| Fix an error or a slow index | [Troubleshooting](troubleshooting.md) |

Portuguese (European) versions of the user guides: [Português](pt/README.md).
The Windows build and install guide is English only.

## Current status

The repository is at the **0.7.5 release candidate**; **0.7.4** is the latest
published release, available for Windows 10/11 x64 and Linux x86_64. Some
flows described here are part of the accepted product design but are not in the
current build. Every page marks them as **planned** rather than describing them
as working features.

| Area | Current build (0.7.4 published; 0.7.5 candidate) | Target 1.0 |
|---|---|---|
| Install | Unsigned Windows x64 (MSI, NSIS) and Linux x86_64 (AppImage, `.deb`, `.rpm`) installers | Signed Windows and Linux installers; macOS is not in the current release |
| Search | Filename, words (BM25), and meaning when a local model is configured | Progressive Instant → Hybrid → Refined results |
| Models | Read from explicit local paths, never discovered from another installation | Verified background download on first run, repair, offline bundle |
| OCR for scanned PDFs and images | Not available | Optional CPU asset pack |
| Image search | Not available | Optional visual pack |

## Choosing a GPU

When the installed WebGPU pack offers at least two selectable named adapters,
**Settings > Preferences > Performance** shows **GPU device** on Windows and
Linux. **Automatic** is the default. Selecting a device stores the choice and
asks you to quit and reopen Seeky; the row shows the device currently in use.
On Windows Seeky verifies the adapter's LUID; on Linux it verifies the Vulkan
device and driver UUIDs. If the saved device is no longer available, reset
**GPU device** to **Automatic**; search continues on the CPU. A saved choice
that is no longer offered remains visible for reset. macOS arm64 has
one GPU and shows no picker, and a stock WebGPU pack without the selector
offers Automatic only.

The engineering status behind each row is tracked in the
[implementation plan](../archive/plans/seeky-implementation-plan.md).

## Scope

Seeky finds files and shows evidence. It does not summarize, rewrite, or
generate text; it does not connect to cloud services, MCP servers, or external
APIs; and it has no dashboards or usage metrics. The product definition and its
non-negotiable principles are in the [product vision](../product/vision.md).

## Product and technical documentation

- [Documentation map](../README.md) — the full document set and its precedence.
- [Architecture](../architecture/README.md) — indexing, retrieval, inference,
  provisioning.
- [Specifications](../specs/README.md) — the accepted behaviour contracts,
  including [SPEC-0013 provisioning](../specs/SPEC-0013-provisioning-and-distribution.md)
  and [SPEC-0014 desktop experience](../specs/SPEC-0014-desktop-experience.md).
- [Benchmarks](../benchmarks/README.md) — methodology and committed reports. Any
  performance or quality figure in these pages is cited from one of them.

## Conventions

- Screen and control names appear as they do in the English interface. The
  Portuguese pages use European Portuguese; the interface catalog is a separate
  translation and may use a different regional variant.
- Paths are written as `%APPDATA%`, `%LOCALAPPDATA%`, or `<repo>`; never as a
  personal path.
- "Today" means the current build; "planned" means designed and specified but
  not shipped. Planned behaviour links to its specification or work package.

## Reporting a problem

Use the repository's issue tracker. Include the exact message the app shows, the
Seeky version, and your Windows version. Do not attach documents, full folder
paths, or anything else you would not publish; Seeky never uploads them for you
(see [Privacy](privacy.md)).
