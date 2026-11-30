# Extractor fuzz targets (SPEC-0008-R12)

One `cargo-fuzz` target per parser family, a committed seed corpus, and the
CPU-hour budget the WP-3.5 report fixes. This directory is its **own Cargo
workspace**: libFuzzer needs the nightly toolchain and the sanitizer flags, and
`cargo test --workspace` must never build it (AGENTS.md §5, plan §9).

## Targets

| Target | Formats it drives | Extractor family |
|---|---|---|
| `text` | `PlainText`, `Log`, `CodeText`, `Csv`, `Json`, `Jsonl`, `Xml`, `Yaml`, `Toml`, `Rst` | `formats::text` |
| `markdown` | `Markdown` | `formats::markdown` |
| `html` | `Html` | `formats::html` |
| `office` | `Docx`, `Odt`, `Pptx` | `formats::office` |
| `sheets` | `Xlsx`, `Xls` | `formats::sheets` |
| `rtf` | `Rtf` | `formats::rtf` |
| `epub` | `Epub` | `formats::epub` |
| `mail` | `Eml`, `Mbox` | `formats::mail` |
| `pdf` | `Pdf` | `formats::pdf` |
| `ocr_image_decode_never_panics` | (none — not a format family) | OCR PNG/JPEG/WebP decode (SPEC-0009-R17) |

Each format-family target declares its family on one `// formats:` line, which
`crates/seeky-extract/tests/fuzz_targets.rs` reads and compares with Appendix A
of SPEC-0008. Adding a format means adding it to a target's line and list; the
test fails until the two agree. The image-decoder target declares an empty
`// formats:` line on purpose: it is expected by name and is not an Appendix A
family. Its seeds are raw image bytes, without the selector byte below.

## How one input is read

The first byte is the index into the target's `FORMATS` table
(`byte % formats.len()`); the rest is the payload. The payload is written to a
temporary file with that format's canonical extension, so the extractor detects
the format the way production does. A typed `ExtractError` is a pass — a panic,
an abort, or a hang is the finding.

## Seed corpus

`corpus/<target>/<variant>-<what>.bin` uses the same layout, so a seed is a
selector byte plus a document. The seeds are synthetic and tiny (the whole
corpus stays under 64 KiB, which a test asserts), and they are chosen to reach a
parser's failure modes rather than to be valid documents:

- `valid-*` — a well-formed document; for the text-like families the test suite
  asserts it really extracts.
- `malformed-*` — a container or a syntax that must be refused with a typed
  error.
- `truncated-*` — a valid header with the body cut off.
- `mislabeled-*` — a payload whose content contradicts its extension or select
  format, so detection has to refuse or re-route it (SPEC-0008-R3).

The container families (`office`, `sheets`, `epub`) have no `valid-*` blob on
purpose: the repository carries no binary container fixture
(`tests/format_goldens.rs` builds those in a temporary directory), so a valid
container seed would be an unreviewable binary blob.

## Running

```powershell
cd crates/seeky-extract/fuzz
cargo +nightly fuzz list
cargo +nightly fuzz build
cargo +nightly fuzz run text -- -max_total_time=60      # one family, one minute
cargo +nightly fuzz run pdf  -- -max_total_time=60      # needs SEEKY_PDFIUM_DLL
```

`SEEKY_PDFIUM_DLL` names the PDFium shared library; without it the `pdf` target
still runs detection, the encryption marker, and the typed refusals.

A crash is reproduced from the artifact libFuzzer writes under `artifacts/`,
which is never committed. The budget and the time-boxed CI job are in
`docs/benchmarks/results/2026-11-29-extraction-hardening/report.md`.
