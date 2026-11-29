# 2026-11-29 — indexing: two-speed lanes (I1, I2) and search interference (S5)

| Field | Value |
|---|---|
| Work package / spec | WP-3.2 / [SPEC-0007](../../../specs/SPEC-0007-indexing-pipeline.md) |
| Hypothesis | A file becomes name- and word-searchable from the fast lane in milliseconds without a model, its passages become semantically searchable from the semantic lane in tens of milliseconds, and search latency while indexing stays inside the S5 ratio in both a lexical-only and a real-embedder engine |
| Gate(s) | I1 ≤ 2 s p95 (changed file lexically searchable, ≤ 1 MB), I2 ≤ 10 s (changed file semantically searchable, idle queue), S5 ≤ 1.5 (interference, `default`), from [`methodology`](../../methodology.md) §5.2 and SPEC-0007 §6.2 |
| Decision | Keep the two-speed lane mechanics as implemented; no default, budget, or model change. The gates are measured on `sdc-smoke`, not `sdc-s`, and on this workstation rather than a declared T1 — see §4 |
| Commit | `8e566d5` (the lanes, tests, and the spec status) and this report's commit |
| Config hash | Ranking defaults unchanged; scheduler defaults (`max_attempts` 5, backoff 500/60 000 ms, aging 60 000 ms, ready window 64, `shutdown_budget_ms` 2000); governor `cpu_share_percent` 50, `default` mode |
| Hardware tier | Not a declared T1/T1-emulated run: this workstation, Intel Core Ultra 7 265KF (20 logical CPUs, 64 GB RAM), Windows 10.0.26200, dev (unoptimised) build |

## 1. Setup

- **Corpus.** `sdc-smoke` (`bench/corpora/sdc/sdc-smoke/files`; 180 files across
  Appendix A formats: PDF, DOCX, RTF, ODT, EPUB, EML, XLSX, PPTX, HTML, MD, TXT,
  and source). The harness copies it into a scratch data directory, so the
  repository corpus is never modified. `sdc-s` (10,000 documents) is the gate
  dataset; it was not generated for this run.
- **Engines.**
  - `lexical`: `Engine::open_lexical_for_test` — no model, no PDFium. 93
    documents commit (the other 87 are formats the lexical-only engine skips or
    code files that are off by default); 98 passages.
  - `model`: the same engine with a real text embedder — the local
    `gety-embed-v0` fixture materialized by `seeky_engine::test_model` (int8 CPU,
    384 dimensions, ONNX Runtime 1.2x CPU EP). 208 documents commit and 238
    passages are the semantic lane's workload; the model is a *fixture* for the
    lane mechanics, not a selected model (WP-2.12 is open).
- **Change path.** Each I1/I2 trial rewrites one small `.txt` document with a
  unique sentinel word and submits a `Modified` change through
  `Engine::submit_index_change_for_test` (the scheduler's ingress). The I1
  measurement therefore **excludes the watcher's 600 ms debounce** (ADR-0005,
  §7 Q10) and is a lower bound on the user-visible number.
- **Commands** (from the workspace root):

  ```powershell
  pwsh docs/benchmarks/results/2026-11-29-two-speed/run.ps1 -Mode lexical -Repetitions 10
  pwsh docs/benchmarks/results/2026-11-29-two-speed/run.ps1 -Mode model -Repetitions 5
  ```

  Raw JSONL is in [`raw/`](raw/). The harness is
  `crates/seeky-engine/tests/two_speed_gates.rs` (`#[ignore]`d; model mode uses
  `--features hw-tests`, or `SEEKY_GATE_MODEL_DIR`/`SEEKY_GATE_ORT_LIB`).

## 2. Results

### I1 — a changed file is lexically searchable

Ten trials each; the search runs against the live index while the semantic lane
may still be busy.

| Mode | p50 | p95 | max | Gate |
|---|---:|---:|---:|---|
| `lexical` | 1 ms | 1 ms | 2 ms | ≤ 2 000 ms |
| `model` | 9 ms | 14 ms | 14 ms | ≤ 2 000 ms |

The fast commit is the only work between the change and the hit: `CommitFile`
writes the file row, its passages, the lexical postings, the filename entry, the
content hash, the SimHash, the language, and the token estimates in one
transaction (SPEC-0007-R15, R16). No model is consulted (R15).

### I2 — a changed file is semantically searchable

| Mode | p50 | p95 | max | Gate |
|---|---:|---:|---:|---|
| `model` | 15 ms | 15 ms | 15 ms | ≤ 10 000 ms |

I2 is measured per file: the trial waits until the changed document's own
passages are all committed (`coverage.files_complete ≥ 1`). The corpus-wide
semantic build of already-indexed files is a generation build (WP-3.7); the
first model load creates the semantic generation, and every change after that
enqueues the semantic job for that path only.

### S5 — search latency while indexing

Twenty rounds of six queries per phase (120 searches), p95 per phase, on the
same engine and corpus; the indexing phase runs a second copy of the corpus
through the pipeline in another thread.

| Mode | Idle p95 | Indexing p95 | Ratio | Gate |
|---|---:|---:|---:|---|
| `lexical` | 1.917 ms | 1.599 ms | 0.834 | ≤ 1.5 |
| `model` | 16.123 ms | 14.395 ms | 0.893 | ≤ 1.5 |

A second model run measured 16.278 ms idle / 17.627 ms indexing (ratio 1.083),
so the ratio sits at ≈ 1.0 across runs, inside the 1.5 gate with margin. The
reason is structural rather than incidental: search takes a read snapshot and
never waits for a lane; the semantic lane holds no store lock, snapshot, or
inference session across a window; the query gate makes a *queued* batch wait at
its next window boundary (SPEC-0007-R6, R18), and a search that arrives while a
window is already embedding returns immediately (R18).

### First-index throughput (diagnostic, not a gate here)

| Mode | Files committed | Passages | Wall time |
|---|---:|---:|---:|
| `lexical` | 93 | 98 | 3.3 s cold / 0.28 s warm |
| `model` | 208 | 238 | 9.9–10.8 s (fast commit only; the semantic lane fills in the background) |

I3 (initial semantic index of `sdc-s`) is WP-3.7's gate and is not claimed.

## 3. Lane behavior proved by the tests

The numbers above are a report; the contract is in
`crates/seeky-engine/tests/two_speed.rs` (16 hardware-free tests) and the unit
tests beside the code:

- R15: `lexical_only_engine_makes_files_findable`; the fast path constructs no
  `TextEmbedder` (inspection of `indexing::lanes`).
- R16: `fast_commit_makes_file_findable_by_name_and_words`,
  `fast_commit_writes_signature_hash_simhash_and_language` (store unit test of
  the same name proves the columns).
- R17: `semantic_coverage_requires_every_passage_committed`,
  `partial_batch_reports_partial_coverage`.
- R18: `search_completes_while_semantic_batch_is_embedding`.
- R19: `file_window_contains_one_file_in_passage_order`,
  `window_passes_each_passage_once_and_unmodified`,
  `window_writes_exactly_the_returned_vectors`, and the `batching` unit tests
  (`window_respects_the_token_budget`, deterministic composition).
- R20: `flood_of_changes_bounds_in_flight_units` (≤ 1 in-flight job per lane).
- R21: `active_generation_backlog_outranks_building_generation`,
  `building_generation_job_survives_active_job_completion`.
- R6: `queued_batch_yields_to_interactive_query`.
- R12/R22: `cancel_stops_semantic_between_windows_and_resumes_without_rework`.
- R37: `kill_during_fast_commit_replays_job`,
  `kill_during_semantic_batch_keeps_vectors_and_replays` (child-process aborts at
  the lane fail points; `kill_during_reconcile_finishes_on_next_open` is WP-3.6's).

## 4. Limitations (why this is evidence, not a Verified gate)

1. **Dataset.** The gate names `sdc-s` (10,000 documents); this run uses
   `sdc-smoke` (180 files) because the larger corpus was not generated for this
   window. The lane mechanics are corpus-size independent, but p95 numbers on
   `sdc-s` still need the declared run.
2. **Hardware tier.** This is the development workstation, not T1/T1-emulated;
   absolute latencies are not comparable to the budgets across tiers.
3. **Model.** The embedder is the local `gety-embed-v0` test fixture; WP-2.12 has
   not selected a model. I2/S5 must be re-run with the deployed model when it is
   chosen.
4. **I1 excludes the watcher debounce** (600 ms as built), so the user-visible I1
   is up to ~0.6 s higher on the watcher path.
5. **S5 in `full_speed` is not measured.** `default` holds; the full-speed batch
   bounds and provider selection are WP-3.1's R3 and SPEC-0012's, and the
   full-speed interferences run belongs with them.
6. **Debug build.** No release-profile claim is made.

No budget changed; no default changed; nothing here unlocks a locked budget.

## 5. Reproducing

```powershell
# lexical (hardware-free)
pwsh docs/benchmarks/results/2026-11-29-two-speed/run.ps1 -Mode lexical -Repetitions 10

# model (needs the local gety artifact + ONNX Runtime, or SEEKY_GATE_MODEL_DIR/
# SEEKY_GATE_ORT_LIB); the script enables --features hw-tests
pwsh docs/benchmarks/results/2026-11-29-two-speed/run.ps1 -Mode model -Repetitions 5
```

Note for shared target directories: a stale `seeky-core`/`seeky-store` artifact
from another worktree made `cargo test -p seeky-search` reuse an rlib without
the ranking types and `seeky-engine` reuse a `FileRecord` without `language`.
Removing `target/debug/deps/libseeky_core*` / `libseeky_store*` and their
`.fingerprint` directories rebuilt them; this is an environment artifact, not a
source issue.
