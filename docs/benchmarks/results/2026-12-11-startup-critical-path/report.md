# 2026-12-11 — startup: keep the critical path independent of database size

| Field | Value |
|---|---|
| Work package / spec | plan `2026-12-11-startup-critical-path`; SPEC-0006 R18/R44, SPEC-0014 §4.5/R13 |
| Hypothesis | The 0.7.5 first paint includes a per-open O(FTS vocabulary) high-DF scan and, after an unclean termination, an O(pages) `quick_check`; both can leave the startup path while preserving exact search and recovery. |
| Gate(s) | Startup KPI in `docs/benchmarks/methodology.md` §5 (cold start to Instant-capable), plus the S1 search gate for the first-query path |
| Decision | Pending Wave 5; ADR-0095 accepted for the design |
| Commit | `b61325c0` (baseline counters; the report itself is added on top) |
| Config hash | n/a — store open only; no ranking configuration |
| Hardware tier | Field workstation, Windows x64, 24 logical cores, 64 GB RAM |

## 1. Setup

### Field-store copy

The field store is the maintainer's own local index; it is not committed. The
copy used for the baseline had:

- 10,413 files, 251,754 passages, 3 roots, schema v14;
- 625,827,840 bytes (76,395 pages × 8 KiB), WAL, `auto_vacuum=incremental`;
- 851,811 FTS terms in 16 segments;
- 237,081 embedding-cache rows and 20,830 job rows.

The database was copied to a scratch data directory with its `index/`
directory. Only that copy was opened; the live store was only read.

### Commands

```powershell
# Field-store open profile (prints the seeky::startup phase lines)
cargo run --release -p seeky-store --example open_profile -- <scratch-data-dir>

# Deterministic two-size counter report
cargo test -p seeky-store --release --test startup_open_report -- --ignored --nocapture
```

The open profile runs the same `Store::open` / `Store::shutdown` path the
desktop uses. `SEEKY_HIGH_DF_RATIO=1.0` in the environment is the store's
documented test/benchmark seam that disables high-DF pruning; it isolates the
vocabulary scan without changing the rest of the open.

The scratch copy was also measured with `PRAGMA quick_check(1)` directly and,
separately, after
`INSERT INTO lexical_fts_1(lexical_fts_1) VALUES('optimize')`, to attribute
the FTS fragmentation component.

## 2. Results

### Baseline field-store open

| Open condition | Total | `quick_check` | `store.snapshots_and_total` (high-DF warm) | verify | GC |
|---|---:|---:|---:|---:|---:|
| Clean shutdown stamp | **1.649 s** | skipped | **1.474 s** | 63 ms | 107 ms |
| No stamp (unclean) | **4.564 s** | **2.892 s** | 1.464 s | 67 ms | 110 ms |
| Clean, `SEEKY_HIGH_DF_RATIO=1.0` | **0.177 s** | skipped | 2 ms | 63 ms | 107 ms |

The high-DF set at the 50 % threshold contained **one** term for the entire
851,811-term vocabulary. The FTS fragmentation experiment measured 2.84 s
before `optimize` and 0.84 s after (two `fts5vocab` passes, same term count).

### Desktop first paint (0.7.5 field log, clean launch)

| Phase | Time |
|---|---:|
| `app.run_enter` → `setup.enter` | 358–539 ms |
| `setup.enter` → `setup.engine_open` | 1.54–1.69 s |
| `engine.open_total` → `setup.done` | ~10 ms |
| `setup.done` → `window.became_visible` | ~100 ms |
| **First paint total** | **2.14–2.17 s** |
| Launch-at-login with `quick_check` | **9.36 s** |

### Deterministic synthetic counters

| Files | High-DF ratio | Open ms | High-DF scans | quick-checks |
|---|---:|---:|---:|---:|
| 200 | 0.50 | 2 | 1 | 0 |
| 200 | off | 2 | 0 | 0 |
| 2,000 | 0.50 | 3 | 1 | 0 |
| 2,000 | off | 2 | 0 | 0 |

The synthetic stores are too small to show the vocabulary cost; the counters
are the point: the current open scans exactly once with pruning enabled,
regardless of whether the set is already known. Wave 2 changes the `0.50`
rows to `0` scans at open and moves the one scan to the asynchronous writer
warm.

## 3. Analysis

- First paint on the field store is `setup.enter` + `Engine::open` + ~100 ms.
  `Engine::open` is `Store::open` plus ~150 ms of generation/watcher/scheduler
  work; `Store::open` is two database-proportional steps plus ~170 ms of
  bounded verification.
- The high-DF scan is the larger regular cost (1.47 s) and is independent of
  database bytes: it walks the FTS term dictionary. The set it produces on
  this corpus is one term, so the startup trade is clearly negative.
- `quick_check` is the larger recovery cost (2.9–6.7 s) and is proportional to
  pages. It is correctly skipped after an explicit shutdown; it is also
  correctly required after a crash or external edit. The gap is the normal OS
  shutdown path, which writes no stamp.
- FTS fragmentation after a full reindex amplified the high-DF scan ~3.4×,
  which explains the perceived 0.7.4 → 0.7.5 slowdown without a 0.7.5 code
  regression.
- Threats to validity: the field-store copy is one machine and one corpus;
  the synthetic test is a counter oracle, not a latency benchmark. Wave 5
  repeats the field procedure after the changes and reports the after table.

## 4. Decision and follow-ups

Pending Wave 5. The design decision is ADR-0095: first paint before the
engine, a validated persisted high-DF memo, and an idle clean-shutdown stamp.
The first-query S1 path is measured by the existing search benchmarks; this
report only covers startup.

## 5. Reproduction

- The field-store copy must be supplied by the maintainer; it is not
  committed and contains no document content in this report.
- `crates/seeky-store/examples/open_profile.rs` is the open harness.
- `crates/seeky-store/tests/startup_open_report.rs` is the deterministic
  two-size counter report.
- The after table is added in Wave 5 with the same commands and the same
  scratch copy.
