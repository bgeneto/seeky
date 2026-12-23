# 2026-12-23 — startup and status: a 4.59M-passage index, before the fixes

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-22-large-index-responsiveness`](../../../plans/2026-12-22-large-index-responsiveness/plan.md), step S1.1 / SPEC-0006, SPEC-0007 |
| Hypothesis | None: this is the baseline that Waves 1 and 2 are measured against |
| Gate(s) | R5 (cold start ≤ 1.5 s) |
| Decision | Baseline recorded. R5 is **missed** at this size |
| Commit | Product code of `277cfef1` (0.7.6) plus the two example programs |
| Config hash | n/a: no ranking or model configuration takes part |
| Hardware tier | Windows 11 desktop, 24 logical processors, NVMe volume; no GPU, model, or runtime is used |

## 1. Setup

- **Store:** synthetic, written by
  [`large_store.rs`](../../../../crates/seeky-store/examples/large_store.rs)
  from a fixed seed: 5 roots, 133,170 files, 4,588,446 passages, 4,169,174
  embedded, 266,340 job rows; a 10,961 MB database and one `flat-int8-mmap`
  component. The shape follows the reported index; the text is random words.
- **Store reads:** `large_store measure`, three samples each.
- **Engine:**
  [`large_open.rs`](../../../../crates/seeky-engine/examples/large_open.rs),
  a lexical-only engine, one run each.
- **Clean** opens a store with a valid clean-shutdown stamp. **Unclean** deletes
  the stamp first, which is what a kill or a power loss leaves behind. Both
  start with the file system cache warm.

## 2. Results

### Opening

| Step | Clean, ms | Unclean, ms |
|---|---:|---:|
| `store.quick_check` | skipped | 45,627 |
| `store.verify_instances` (vector component hash) | 535 | 799 |
| `store.collect_garbage` (embedding-cache scan) | 1,687 | 2,094 |
| `store.prune_dead_index_rows` | skipped | 488 |
| **Store open, total** | **2,227** | **49,014** |
| First health value and the rest of `Engine::open` | 3,727 | 4,592 |
| **`Engine::open`, total** | **5,954** | **53,606** |

### Reads behind the first window

| Read | Clean store, ms (three samples) |
|---|---|
| `list_roots` | 15.2, 3.4, 3.3 |
| `counts` | 167, 153, 155 |
| `job_counts` | 29.9, 20.2, 20.2 |
| `coverage` | 4,623, 4,561, 4,551 |
| `root_coverage` | 2,063, 2,056, 2,047 |

In 0.7.6 the folder list waits for all of these, and the coverage read repeats
whenever an indexing commit has landed since the last one.

## 3. Analysis

- After an unclean stop, 85% of the open is the page check, which reads the
  whole database and runs the FTS5 integrity method over the lexical index.
- After a clean stop, the coverage scan behind the first health value is the
  largest single cost, and the embedding-cache scan the second.
- The folder list itself is cheap. It appears late because it is published
  together with the coverage reads.

Threats to validity: one machine, and a fast one; a warm file system cache; no
indexing running at the same time; a synthetic vocabulary; and roots that do not
exist on disk, so no walk competes for I/O. Each of these makes the numbers
better than a user would see, so they are a floor, not an estimate for a slower
computer.

## 4. Decision and follow-ups

Waves 1 and 2 of the plan remove each of these from the path to a usable
window. The same two programs measure the result.

## 5. Reproduction

```powershell
cargo run --release -p seeky-store --example large_store -- build <dir>
cargo run --release -p seeky-store --example large_store -- measure <dir>
cargo run --release -p seeky-store --example large_store -- measure <dir> --unclean
cargo run --release -p seeky-engine --example large_open -- <dir>
cargo run --release -p seeky-engine --example large_open -- <dir> --unclean
```

The build takes about ten minutes and 11 GB. `--passages 300000` gives a store
for quick iterations in about 30 seconds.
