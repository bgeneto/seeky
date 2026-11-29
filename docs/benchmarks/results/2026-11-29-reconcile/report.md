# 2026-11-29 — indexing: startup reconcile (I4) and the OS-journal screen

| Field | Value |
|---|---|
| Work package / spec | WP-3.6 / [SPEC-0007](../../../specs/SPEC-0007-indexing-pipeline.md) |
| Hypothesis | A bounded parallel stat walk reconciles `sdc-s` in well under the I4 budget (≤ 5 s), enqueues nothing when the corpus is unchanged, and never makes a search wait; USN/FSEvents do not earn an ADR on this host |
| Gate(s) | I4 (startup reconcile, no changes) from [`methodology`](../../methodology.md) §5.2; the no-lock rule of SPEC-0007-R18/R27 |
| Decision | Keep the stat walk; no journal accelerator and no ADR |
| Commit | `d94b355` (the harness and the walk; this report is the following commit) |
| Config hash | Ranking config unchanged; `ReconcileConfig` defaults: parallelism `max(2, min(8, cores / 2))` = 8 on this host, `journal = off`, full walk every 168 h, batch 256 |
| Hardware tier | Not a declared T1/T1-emulated run: this workstation, Intel Core Ultra 7 265KF (20 logical CPUs, 64 GB RAM), Windows 10.0.26200, dev (unoptimised) build, lexical-only engine |

## 1. Setup

- **Corpus.** `sdc-s` (`bench/corpora/sdc/profiles/sdc-s.json`; 10,000 synthetic
  documents in `documents/` and `code/`). The local generated copy has 10,000
  files, 38.3 MB, mtimes from the generator's fixed clock.
- **Clean I4 corpus.** 6,379 of those documents, hard-linked into a scratch
  tree with the same relative paths. These are the files this build commits
  after extraction: WP-3.8 formats (RTF/ODT/EPUB/EML), code files (indexing off
  by default), 50 PNGs (no image channel), and 50 PDFs the current extractor
  skips are not committed yet, so the full tree has 50 permanent "created"
  differences per run. The clean tree is the no-change
  case the I4 gate names; the full tree is reported as the as-built diagnostic.
- **Engine.** `seeky-engine` with a no-space test embedder (no semantic
  generation, no inference) and the default PDFium DLL. Discovery, extraction,
  and the lexical commit are the production paths.
- **Systems compared.** The as-built stat walk only. The journal candidates
  (USN on Windows, FSEvents on macOS) are screened in §3; neither runs here, so
  there is no paired latency comparison.
- **Commands** (from the workspace root; `cargo test` uses the shared target
  directory and is not part of the product):

  ```powershell
  $env:SEEKY_I4_CORPUS="<temp>\sdc-s-i4"          # clean no-change tree
  $env:SEEKY_I4_DATA_DIR="<temp>\wp36-i4-clean"
  $env:SEEKY_I4_PHASE="index"
  cargo test -p seeky-engine --test reconcile_i4 -- --ignored --nocapture

  $env:SEEKY_I4_PHASE="reconcile"
  $env:SEEKY_I4_REPETITIONS="10"
  $env:SEEKY_I4_SEARCHERS="8"
  cargo test -p seeky-engine --test reconcile_i4 -- --ignored --nocapture

  pwsh docs/benchmarks/results/2026-11-29-reconcile/screen-journal.ps1
  pwsh docs/benchmarks/results/2026-11-29-reconcile/summarize.ps1
  ```

  The full-tree run uses `SEEKY_I4_CORPUS=<temp>\sdc-s-corpus\files` and
  `SEEKY_I4_DATA_DIR=<temp>\wp36-i4` with the same reconcile phase. Raw JSONL
  is in [`raw/`](raw/); `summarize.ps1` derives the table below from it.

## 2. Results

### I4 and throughput

| Corpus | Startup reconcile | Walk entries | Files | No-change count | Created | Enqueued | Files/s |
|---|---:|---:|---:|---:|---:|---:|---:|
| `sdc-s` clean (6,379 files, no changes) | **31 ms** | 6,703 | 6,379 | 6,379 | 0 | 0 | 205,774 |
| `sdc-s` full tree (10,000 files, as built) | **59 ms** | 10,421 | 6,429 | 6,379 | 50 | 50 | 108,966 |

Both are far inside the I4 budget of 5,000 ms: the clean run uses 0.6 % of it
(≈161× headroom). The full-tree run's extra 50 files are the PDFs that the
current extractor skips; they are permanent differences until WP-3.8/OCR
wiring, not changes in the filesystem.

### Search while the walk runs

Ten repetitions, eight concurrent searchers on the clean tree, eight reconcile
workers; one query is `renewal budget` against the 6,379-document lexical
index.

| Run | Reconcile duration | p95 search | Idle p95 search | Searches/repetition |
|---|---:|---:|---:|---:|
| Clean tree, overlap median (range) | 147 ms (140–158) | 112.9 ms (110.2–116.4) | 14.8 ms | 8 |
| Full tree, overlap median (range) | 177 ms (170–181) | 127.8 ms (119.4–134.8) | 15.4 ms | 8 |

The overlap latency is ~7.6× idle on this **debug** build with 16 competing
threads. It is CPU contention, not a lock: the walk holds no store lock,
snapshot, or inference session across I/O, and the deterministic
`search_answers_while_reconcile_walks` test issues 20 searches while the walk
is paused inside a directory. S5 is not a gate of this WP and is measured on
T1 against the S2 path, not here.

## 3. Journal screen

[`raw/journal-screen.log`](raw/journal-screen.log) records the probe.

| Candidate | Host result | Verdict |
|---|---|---|
| Windows USN journal | `fsutil usn queryjournal C:` succeeds (journal present, 32 MB, version 2–4). `fsutil usn readjournal C:` fails with `Error 5: Access is denied` unprivileged, so reading the volume journal needs elevation (or `FSCTL_READ_USN_JOURNAL` with backup privilege). | No adoption. The journal is volume-wide, needs an unaudited FFI call or an unapproved crate, and the walk already meets I4 by 161×. |
| macOS FSEvents | Not available on this Windows host. | Not measurable here; no adoption. |

The screen keeps the stat walk, so `indexing.reconcile.journal` stays `off`
and no ADR is written. The periodic full walk (`full_walk_every_hours = 168`)
is retained for a future accelerator.

## 4. Decision and follow-ups

- **I4: pass.** 31 ms for the clean `sdc-s` no-change reconcile (≤ 5,000 ms).
- **Journal: reject for now.** No report shows a win beyond the confidence
  interval, and the USN read is unavailable unprivileged; the walk is the
  shipped path (SPEC-0007-R29). A future accelerator needs an accepted ADR and
  a new report.
- **Caveats.** (a) The clean tree excludes formats this build does not commit
  yet; the full-tree run shows the same walk with 50 permanent differences.
  (b) The overlap numbers are a dev build on a workstation, not T1; they
  establish "search answers", not an S5 claim. (c) On Windows there is no
  stable file identity through `std` without an audited FFI call, so identity
  renames are exercised on Unix and the cache-backed delete+create path is
  exercised on Windows.

## 5. Reproduction

Artifacts:

- `raw/i4-reconcile-clean.jsonl`, `raw/i4-reconcile-full.jsonl` — one JSON line
  per phase/repetition, exact harness output.
- `raw/i4-index-clean.jsonl`, `raw/i4-index.jsonl` — index passes that built
  the two data directories.
- `raw/journal-screen.log` — the USN/FSEvents probe.
- `raw/summary.txt` — derived by `summarize.ps1`; no number is hand-edited.
- `screen-journal.ps1`, `summarize.ps1` — the two committed drivers.

The data directories are scratch state and are not committed. Rebuilding them
is the first two commands in §1; the walk and the harness are
`crates/seeky-engine/src/indexing/reconcile.rs` and
`crates/seeky-engine/tests/reconcile_i4.rs`.
