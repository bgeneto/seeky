# Chunk-size and real-token measurement artifacts

Written by `../measure-sizes.ps1`, which runs
`crates/seeky-extract/examples/chunk_sizes` over one deterministic stride sample
per corpus. Nothing here is hand-edited: the report in
[`../report.md`](../report.md) quotes these files.

| File | Corpus | Sample |
|---|---|---|
| `mldr-pt-legacy.json` | `bench/datasets/mldr-pt/data/files` | 598 of 6,569 documents (stride 11) |
| `mldr-pt.json` | the same files, every plan | the same sample |
| `sdc-smoke-legacy.json` | `bench/corpora/sdc/sdc-smoke/files/documents` | 138 of 174 classifiable files |
| `sdc-smoke.json` | the same files, every plan | the same sample |

## Fields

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
  - `real_tokens` — the same statistics from a real tokenizer (`tokenizers`
    crate) on the **chunk text**, plus `over_max` and `share_over_max` against
    the `--tokenizer-max` value (512 here, the smallest maximum among the
    WP-2.6 finalists);
  - `real_tokens_input` — the same, on the **embedding input** (heading path
    plus text) when the plan carries the header; empty otherwise;
  - `uncovered_non_whitespace_chars` / `uncovered_share` — document characters
    that no chunk covers (the as-built chunker's 40-character floor can drop a
    short window, and a whole short document);
  - `documents_dropped_whole` — documents with text that produced no chunk;
  - `documents_with_heading_path` — documents where at least one chunk carries
    a heading path.

Token counts exclude special tokens; a model manifest adds two, so every
`max` is a floor by two tokens. The tokenizer files come from
`%LOCALAPPDATA%\seeky-dev\wp26\stage-a\models` (`e5-small`,
`granite-97m-r2`, `bekko-a8m`) and are never copied into this repository.
