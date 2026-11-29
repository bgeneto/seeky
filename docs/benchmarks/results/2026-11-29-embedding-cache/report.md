# 2026-11-29 — indexing: content-addressed embedding cache (I5) and the hit-rate report

| Field | Value |
|---|---|
| Work package / spec | WP-3.3 / [SPEC-0007](../../../specs/SPEC-0007-indexing-pipeline.md) |
| Hypothesis | A pure rename or move re-embeds no passage (I5 = 0), a copy reuses the original's vectors, the cache survives a reopen, and the run's hit rate is reported per workload without content |
| Gate(s) | I5 (re-embedding on pure rename/move, 0 passages) and the cache-hit-rate report (not a pass/fail gate) from [`methodology`](../../methodology.md) §5.2 and SPEC-0007 §6.2 |
| Decision | Keep the content-addressed cache as implemented; no default, budget, or model change. One cache-read hardening: an unreadable cache row is a miss, never a hit |
| Commit | This report's commit (harness, tests, and the read-path hardening) |
| Config hash | Ranking and scheduler defaults unchanged; governor `default`, `cpu_share_percent` 50; one file per semantic window (`indexing.semantic.max_batch_files` 1), governor batch 32 passages / 8 192 tokens |
| Hardware tier | Not a declared T1 run: this workstation, Intel Core Ultra 7 265KF (20 logical CPUs, 64 GB RAM), Windows 10.0.26200, dev (unoptimised) build |

## 1. Setup

- **Corpus.** `sdc-s` (`bench/corpora/sdc/profiles/sdc-s.json`, seed `sdc-s-v1`),
  generated locally with `tools/sdc-generator` (offline, byte-identical for the
  seed) into a scratch directory. The committed copy used here has 10 006 files
  (118 MB): 1 478 `.txt`, 1 328 `.md`, 803 `.html`, 840 `.pdf`, and the office
  formats. The harness copies the corpus into its own scratch root, so the
  generated source is never modified.
- **Engine.** `seeky-engine` with a deterministic counting `TextEmbedder`
  (8 dimensions, vectors derived from the input bytes). The gate is a **count**
  of passages handed to inference, which is independent of the embedding model;
  the fake proves it exactly — a passage the pipeline never embeds is absent,
  not merely fast. Extraction, chunking, the two-speed lanes, the store cache,
  and the commits are the production paths.
- **Workload.** Drawn from the indexed text documents (`documents/**/*.txt` and
  `*.md`, sorted, so the selection is identical on every run):
  - **rename** — 800 files renamed in place (`renamed-<i>.<ext>`) and reported
    as a removal plus a create through the scheduler (no OS identity on
    Windows, exactly the WP-3.6 delete+create path);
  - **move** — 800 files moved into `documents/archive/`, the same path;
  - **copy** — 400 files copied into `documents/copies/` under new names;
  - **edit** — 5 files rewritten with sentinel text, the non-trivial
    denominator of the hit rate.

  Every phase ends at an explicit barrier: the path's `ReindexScope` handle
  resolves when both of its lane jobs are done, and the run waits until the row
  count returns to the phase's expected value. No phase depends on a sleep or
  on the asynchronous intake channel having caught up.
- **Commands** (from the workspace root):

  ```powershell
  pwsh docs/benchmarks/results/2026-11-29-embedding-cache/run.ps1 `
    -Corpus <sdc-s>/files -Sample 800 -Copies 400 -Edits 5
  pwsh docs/benchmarks/results/2026-11-29-embedding-cache/summarize.ps1
  ```

  Raw JSONL is in [`raw/`](raw/); `summarize.ps1` derives every number below
  from it, and no number is edited by hand. The harness is
  `crates/seeky-engine/tests/embedding_cache_i5.rs` (`#[ignore]`d).

## 2. Results

### Initial index (diagnostic, not a gate here)

| Documents | Passages | Passages embedded | Inference calls | Cache hits | Cache misses | Hit rate | Wall time |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 5 589 | 5 829 | 5 513 | 5 286 | 403 | 5 513 | 6.81 % | 377 s |

Of the 10 006 files in the corpus, 5 589 are committed by this build (formats
this extractor supports and the code class that stays off by default). The 403
initial hits are exact-preimage duplicates the corpus injects on purpose
(`exact_text_copies`, boilerplate), served without inference during the first
index. I3 (initial semantic index of `sdc-s`) is WP-3.7's gate and is not
claimed here.

### I5 — re-embedding on pure rename and move

| Workload | Files | Passages reused | Passages embedded | Inference calls | Cache misses | Hit rate | Gate |
|---|---:|---:|---:|---:|---:|---:|---|
| rename in place | 800 | 800 | **0** | 0 | 0 | 100 % | 0 passages |
| move to a subdirectory | 800 | 1 029 | **0** | 0 | 0 | 100 % | 0 passages |

**I5 holds with the whole budget to spare: 0 passages re-embedded across both
workloads and 1 829 passages served from the content-addressed cache, with no
inference call.** The row count is unchanged in both phases
(`documents_delta = 0`, `chunks_delta = 0`, `embeddings_delta = 0`).

### Cache hit rate — copy and edit workloads (report, not a gate)

| Workload | Files | Passages reused | Passages embedded | Inference calls | Cache misses | Hit rate |
|---|---:|---:|---:|---:|---:|---:|
| copy to a new path | 400 | 400 | **0** | 0 | 0 | 100 % |
| edit (changed text) | 5 | 0 | 10 | 5 | 10 | 0 % |

A copy is a new file row whose preimages another committed file already holds,
so every passage hits (`copy` adds 400 documents and 400 chunks, and reuses 400
vectors). A changed text has no cached preimage, so it misses and is embedded
once — the hit rate's denominator is real, not a proxy.

Wall times (rename 49 s, move 50 s, copy 27 s for the stated file counts) are
diagnostics of this dev-build workstation, not tier-comparable budgets; the
gate is the count.

## 3. What the tests prove

The numbers above are a report; the contract is in the committed tests:

- **R22** — `cache_hit_skips_inference` / `no_inference_on_hit`,
  `cache_miss_embeds_once_and_writes_cache_atomically`,
  `kill_after_embedding_commit_replays_without_a_second_embedding`,
  `kill_between_embed_and_commit_embeds_again_on_replay`
  (`crates/seeky-engine/tests/embedding_cache.rs`,
  `crates/seeky-store/tests/embedding_cache.rs`; the crash tests abort a child
  process at a real fail point and replay in the parent).
- **R23** — `rename_keeps_vectors`, `move_keeps_vectors` (counting embedder
  asserts zero passages and no inference call).
- **R24** — `copy_reuses_vectors`, `identical_passage_in_two_files_shares_one_cache_entry`.
- **R25** — `generation_change_misses`, `input_recipe_version_change_changes_the_embed_key`,
  `cache_never_returns_a_vector_from_another_recipe`.
- **R26** — `cache_counters_match_lookup_outcomes`.

The cache key is `(space_key, blake3(preimage))`, where the preimage is the
heading path plus passage text and never a file name, path, or title
(SPEC-0007 §5.5). `space_key` hashes the generation's `SpaceRecipe`, which
carries `input_recipe_version`, so a recipe or model-space change is a different
key rather than a wrong vector. A row that cannot be decoded as a finite,
non-empty `f32` vector is treated as a miss, so damage re-embeds instead of
poisoning the index.

## 4. Limitations (why this is evidence, not a Verified gate)

1. **Embedder.** The harness uses a deterministic counting embedder, not the
   deployed model (WP-2.12 has not selected one). The I5 gate is a count of
   passages handed to inference, so the substitution cannot change the verdict;
   it does mean the run says nothing about model speed or energy.
2. **Hardware tier.** This is the development workstation, not T1/T1-emulated;
   wall times are diagnostics, not tier-comparable budgets.
3. **Rename path.** On Windows the engine has no OS file identity, so a rename
   is a delete plus a create: the fast lane re-extracts and re-chunks the file
   (SPEC-0007-R28, D-0050). I5 counts *embeddings*, and the re-chunked passages
   are served from the cache. The identity-backed path (one `RenameFile`, no
   re-extraction) is Unix-tested by WP-3.6's
   `rename_detected_by_file_identity_keeps_file_id`.
4. **Debug build.** No release-profile claim is made.
5. **`hw-tests` space-change row.** R25's `space_change_embeds_every_passage_again`
   is proved hardware-free by `generation_change_misses` (a new space embeds
   every passage again); it will be repeated with the deployed model when one is
   selected, together with the rest of the model-dependent gates.

No budget changed; no default changed; nothing here unlocks a locked budget.

## 5. Reproducing

```powershell
# sdc-s must be generated locally (bench/corpora/sdc/README.md), then:
pwsh docs/benchmarks/results/2026-11-29-embedding-cache/run.ps1 `
  -Corpus <sdc-s>/files -Sample 800 -Copies 400 -Edits 5
pwsh docs/benchmarks/results/2026-11-29-embedding-cache/summarize.ps1
```
