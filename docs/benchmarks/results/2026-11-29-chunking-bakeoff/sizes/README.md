# Chunk-size and real-token measurement artifacts

Written by `../measure-sizes.ps1`:

1. `crates/seeky-extract/examples/chunk_sizes` writes one JSON report per corpus
   and a scratch chunk dump (`--dump`, deleted afterwards, never committed);
2. `../measure-tokens.py` counts real tokens for the dumped chunk texts with the
   WP-2.6 finalist tokenizers and writes `<corpus>-tokens.json`.

Nothing here is hand-edited; the report in [`../report.md`](../report.md) quotes
these files.

| File | What it is |
|---|---|
| `mldr-pt-legacy.json` | chunk-size statistics for the deployed chunker over 598 of 6,569 `mldr-pt` documents |
| `mldr-pt-legacy-tokens.json` | real-token counts for the same chunks |
| `mldr-pt.json` / `mldr-pt-tokens.json` | the same for the thirteen plans |
| `sdc-smoke-legacy.json` / `-tokens.json` | the deployed chunker over 138 of 174 classifiable `sdc-smoke` files |
| `sdc-smoke.json` / `sdc-smoke-tokens.json` | the same for the plans |

## `chunk_sizes` fields (`schema_version: 2`)

- `documents_total` — files whose extension is in the Appendix A table.
- `documents_sampled` — files the extraction service returned text for **and**
  that clear the engine's 20-character floor; the plans are measured over these
  only, so rows are comparable even where coverage is not complete.
- `documents_too_short` — extracted but below 20 characters.
- `extraction_failures` / `extraction_failure_reasons` — failed files per
  extension and the first error per extension. `pdf` fails because the lexical
  engine deliberately disables PDFium; `md`/`txt`/`html` fail as
  `binary content` (non-UTF-8 files in the corpus).
- `plans[]` — one entry per plan, plus `legacy` (the deployed chunker, which has
  no recipe to parse):
  - `chunks`, `chunks_per_document`;
  - `chars` and `estimate_tokens` — mean, p50, p95, p99, max over chunk spans;
  - `uncovered_non_whitespace_chars` / `uncovered_share` — document
    characters that no chunk covers (the as-built chunker's 40-character floor
    can drop a short window, and a whole short document);
  - `documents_dropped_whole` — documents with text that produced no chunk;
  - `documents_with_heading_path` — documents where at least one chunk carries
    a heading path.

## Token fields (`measure-tokens.py`)

Per plan (one entry per dump file, named after the plan):

- `real_tokens.<tokenizer>` — tokens of the **chunk text**: `chunks`, `mean`,
  `p50`, `p95`, `p99`, `max`, `over_max`, `share_over_max` against
  `--max` (512, the smallest maximum among the WP-2.6 finalists);
- `real_tokens_input.<tokenizer>` — the same on the **embedding input** (heading
  path plus text) when the plan carries the header;
- `chunks_with_header` — chunks whose embedding input is non-empty (on corpora
  without headings this is the chunk text itself).

Token counts exclude special tokens; a model manifest adds two, so every `max`
is a floor by two tokens. The tokenizer files come from
`%LOCALAPPDATA%\seeky-dev\wp26\stage-a\models` (`e5-small`, `granite-97m-r2`,
`bekko-a8m`) and are never copied into this repository. The crate that loads
them in production (`tokenizers`) is allowed only behind `seeky-infer`
(`deny.toml`), which is why this measurement runs in Python rather than in the
Rust example.
