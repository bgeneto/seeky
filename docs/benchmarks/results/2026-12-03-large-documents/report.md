# 2026-12-03 — extraction: large-document work budgets (ADR-0058)

| Field | Value |
|---|---|
| Work package / spec | WP-3.10 / [SPEC-0008](../../../specs/SPEC-0008-document-extraction.md) R25 and R27; [ADR-0058](../../../adr/0058-large-document-work-budgets.md) |
| Hypothesis | A 259 MiB, 1,305-page text-layer PDF extracts fully under the provisional 512 MiB input, 1 GiB PDF memory, and 5,000,000-character limits; peak RSS stays inside R3 (≤ 1.5 GB); a memory overrun keeps a partial prefix instead of a permanent skip; page ranges resume. |
| Gate(s) | R3. O2 is not applicable: the fixture has a text layer on every page, so no OCR runs. No Q/S gate: this is an extraction budget probe, not a retrieval bake-off. |
| Decision | Keep the provisional 512 MiB PDF input cap, 1 GiB PDF memory budget, 5M character / 2,000 page pass budgets, and soft memory path. Values remain report-owned and are not locked. |
| Commit | `dcd1716e` (measurement example; the memory behavior under test landed in `a5c244ab`) |
| Config hash | Not applicable: direct `InProcessExtraction` probe with `ExtractLimits::for_format(Pdf)` |
| Hardware tier | Local workstation, not a declared T1/T2 lane: Intel Core Ultra 7 265KF (20 cores / 20 threads), 63.7 GB RAM, Windows 11 Pro 10.0.26300, PDFium 160.0.8179.0 |

## 1. Setup

The fixture is generated, never committed:

```powershell
pwsh -File docs/benchmarks/results/2026-12-03-large-documents/generate.ps1 `
  -Out T:\Temp\seeky-large-documents\fixture.pdf
```

`generate.ps1` writes 1,305 pages, each with 12 lines of 78 ASCII characters
(936 characters/page), plus one unreferenced stream that carries the remaining
bytes. The generated file is 271,673,848 bytes (259.1 MiB), 1,233,728 extracted
characters, and 15,660 blocks. Every page has text, so the OCR candidate set is
empty by construction.

The probe is the internal `large_pdf_probe` example:

```powershell
pwsh -File docs/benchmarks/results/2026-12-03-large-documents/run.ps1 `
  -Pdf T:\Temp\seeky-large-documents\fixture.pdf `
  -Pdfium <repo>\apps\desktop\src-tauri\resources\pdfium\pdfium.dll
```

`run.ps1` builds the example, runs it through `InProcessExtraction` with
`ExtractLimits::for_format(DocumentFormat::Pdf)`, samples the process working
set every 20 ms, and writes [`probe.json`](probe.json). It records counts only;
the fixture path is not written to the record.

## 2. Results

### Synthetic 259 MiB / 1,305-page text PDF

| Measurement | Value |
|---|---:|
| File bytes | 271,673,848 (259.1 MiB) |
| Pages | 1,305 |
| Extracted characters | 1,233,728 |
| Blocks | 15,660 |
| Coverage complete | yes |
| Extraction time | 336 ms |
| Peak working set | 36,651,008 bytes (35.0 MiB) |
| OCR candidates | 0 |
| R3 (≤ 1.5 GB) | pass |

The synthetic fixture's large payload is an unreferenced stream, so PDFium does
not decode an image per page. Its 35 MiB peak therefore measures page/text
volume and lazy loading, not image decode.

### Private 259 MiB text-layer PDF (local probe, not committed)

The real fixture used for the ADR's design evidence is a private 259.1 MiB,
1,305-page text-layer PDF. It is not committed and was only measured locally:

| Measurement | Value |
|---|---:|
| File bytes | 271,677,809 |
| Pages | 1,305 |
| Extracted characters | 1,163,375 |
| Blocks | 21,179 |
| Coverage complete | yes |
| Extraction time | 1.83 s |
| Peak working set | 581.3 MiB |
| OCR candidates | 0 |
| R3 (≤ 1.5 GB) | pass |

### Range and soft-memory behavior

| Test | Result |
|---|---|
| `over_budget_pdf_stops_on_a_page_boundary` on the committed 4-page `multi_page.pdf` fixture | one-page passes stop at pages 2, 3, and 4 and then complete |
| `over_budget_text_is_partial_with_a_counted_reason` | a 100-character pass is partial and records the next offset |
| `partial_extraction_resumes_without_gaps_or_duplicates` | the second pass starts at the committed offset |
| `memory_overrun_returns_partial_prefix` | a 32 KiB document under a 4 KiB cap keeps a prefix and records `MemoryBudget` plus the next range |
| `memory_spike_with_small_document_is_partial_not_skipped` | an 8 MiB resident spike with a small document is kept and marked `MemoryBudget` |
| `extractor_memory_cap_stops_extraction` | a cap of 8 bytes cannot keep one block and returns the typed `MemoryLimit` |
| `ocr_page_budget_is_per_pass_and_resumes` | 500-page OCR passes resume without re-processing a page |

## 3. Analysis

- **File bytes are not text volume.** The synthetic 259 MiB file has 1.23M
  extracted characters; the private 259 MiB file has 1.16M. Both are far below
  the 5M-character pass budget. A 259 MiB file can therefore be well inside the
  text budget while exceeding the old 25 MiB global guard.
- **Lazy PDF probing works.** Loading the path through PDFium, with a bounded
  header/tail probe, keeps the synthetic peak at 35 MiB and the image-heavy
  private peak at 581 MiB, both below the 1 GiB PDF memory budget and R3.
- **Range boundaries are page boundaries.** The four-page fixture proves the
  next-page cursor and the partial `Coverage` record; the text pass proves the
  next-character cursor.
- **Memory is now a partial budget, not a permanent skip.** A successful
  extraction that crosses the resident cap is kept and marked
  `Coverage::MemoryBudget`; a retained document over the cap keeps the largest
  prefix. `MemoryLimit` remains only for the no-block case. This is the
  document-boundary soft path recorded in D-0215. A native peak is still not
  preempted during the call; a same-binary worker process remains the post-1.0
  route for that stronger property.

### Threats to validity

- The synthetic large payload is an unreferenced stream, not a 259 MiB scan;
  it does not exercise image decode or OCR memory. The private image-heavy
  text-layer PDF does, and its 581 MiB peak is the more conservative reading.
- One Windows workstation, no paired runs, no CI distribution. Peak RSS is
  sampled every 20 ms and can miss a shorter spike.
- This report measures extraction only. It makes no retrieval-quality claim
  and does not replace the large-document quality slice that a later report
  should add.
- The private fixture is not redistributable and is not committed; the
  synthetic fixture and generator are committed for reproduction.

## 4. Decision and follow-ups

The provisional values stand:

- PDF input: **512 MiB**
- PDF memory: **1 GiB**
- Full extraction pass: **5,000,000 characters**
- PDF page pass: **2,000 pages**
- Semantic pass: **4,000 cache-missing passages**
- OCR pass: **500 candidate pages**

They remain report-owned and provisional. The synthetic report supports them
for text-layer PDFs and page/text volume; it does not yet justify a larger
image-only scan budget. Follow-ups: a 200 MiB image-only OCR scan for O2, a
same-binary worker for native-peak preemption, and the large-document quality
slice.

## 5. Reproduction

- Generator: [`generate.ps1`](generate.ps1)
- Probe runner: [`run.ps1`](run.ps1)
- Raw counts: [`probe.json`](probe.json)
- Probe source: `crates/seeky-extract/examples/large_pdf_probe.rs`
- Range fixture: `crates/seeky-extract/tests/fixtures/multi_page.pdf`
- Hardware-free checks: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`
- PDF range/check: `cargo test -p seeky-extract --test format_goldens --features hw-tests` with `SEEKY_PDFIUM_DLL` set

The generated 259 MiB PDF and the private fixture are not committed.
