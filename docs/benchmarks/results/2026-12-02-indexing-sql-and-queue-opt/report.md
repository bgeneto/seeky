# Indexing SQL, O(1) Unit Counts, and Job-Queue Prefetch Optimization (`sdc-s`)

- **Date:** 2026-12-02
- **Original baseline:** `b827c23` | **Round 1 commit:** `784e8bb`
- **Corpus:** `sdc-s` (8,110 indexed documents / 8,344 passages)
- **Host:** Windows 11 x64, Intel Core Ultra 7 265KF (20 threads), NVIDIA GeForce RTX 3090 (24 GiB, driver 610.88)
- **Model:** `bekko-a8m/c721113d` (`text-published_mixed`), ORT WebGPU provider `0.6.0` (D3D12)
- **Raw data:** [`results.json`](results.json)

## 1. Root Causes Identified by Stage Profiling & Fixes Implemented

1. **Eliminated O(N²) `files` table scan & N+1 companion probes (`collect_companions`: 12,064 ms → 1,852 ms, -84.6%):**
   - `file_ids_under_path` (`WHERE root_id = ?1 AND (path = ?2 OR substr(path, 1, length(?3)) = ?3)`) forced a full table scan of `files` on every semantic head and companion file. Added `ReadSnapshot::file_id_by_rel_path` (`UNIQUE(root_id, rel_path)`), `ready_semantic_jobs` (filters pending fast siblings inside SQL via `NOT EXISTS`), and `ready_semantic_companions` (single indexed `JOIN` of `jobs` + `files` with fast-settlement and priority filtering).
2. **Batched `walk_root` `EnqueueJobs` (`writer tx`: 18,733 → 10,483, -44.0%; `other`: 10,637 → 1,756, -83.5%):**
   - `walk_root` in `crates/seeky-engine/src/indexing/scheduler.rs` previously submitted `EnqueueJobs.wait()` per file (8,110 transactions). It now batches up to 256 jobs per transaction and skips `PruneMissing` on empty roots.
3. **O(1) incremental `apply_units` counts (`commit_batch`: 9,749 ms → 5,986 ms, -38.6%):**
   - `db::apply_units` previously ran `SELECT COUNT(*) FROM files` and `SELECT COUNT(*) FROM passages` on every `CommitFile` (O(N²) across N files). `WriterState` now maintains exact `file_count` and `passage_count` deltas across `CommitFile`, `DeleteFile`, `RemovePath`, and `PruneMissing` (recounting only on `CommitOcr` / `RemoveRoot`).
4. **Queue-epoch fast-lane prefetch & hot-path cleanup (`claim(Fast)`: 4,167 ms → 598 ms, -85.7%):**
   - Added `Store::job_queue_seq()` bumped on non-completion queue mutations so `claim_fast` safely prefetches up to 64 sorted jobs per snapshot; merged `get_root` + `document_signature` into one `ReadSnapshot` per file in `fast()`; switched `job_from_row` to zero-allocation `ValueRef::as_str()`; enabled `prepare_cached` on hot queries.

## 2. End-to-End Results on `sdc-s` (2 interleaved fresh runs per config)

| Provider | Baseline (`b827c23`) | Round 1 (`784e8bb`) | **Round 2 (after)** | Delta vs Round 1 | **Total vs Baseline** |
|---|---:|---:|---:|---:|---:|
| **CPU** (`b0-poc-cpu.json`) | 83.33 s (100.1 ch/s) | 73.77 s (113.1 ch/s) | **61.70 s (135.2 ch/s)** | **-16.4%** (-12.07 s) | **-26.0% (1.35×)** |
| **WebGPU** (`webgpu-bekko.json`) | 52.47 s (159.0 ch/s) | 29.45 s (283.3 ch/s) | **22.58 s (369.5 ch/s)** | **-23.3%** (-6.87 s) | **-57.0% (2.32×)** |

- **WebGPU vs CPU speedup:** **2.73×** (61.70 s vs 22.58 s).
- **GPU utilization (`nvidia-smi`, 1 Hz):** **29.8%–31.0% mean** (peaks 51%–77%), peak VRAM **6,450–6,714 MiB**.
- **Parity:** every run indexed **8,110 documents / 8,344 chunks**.

## 3. Stage Profiler Comparison (WebGPU `sdc-s`)

| Stage | Round 1 (`784e8bb`) | Round 2 (after) | Change |
|---|---:|---:|---:|
| Total engine time | 32,872 ms | **22,238 ms** | **-32.4%** |
| `collect_companions` | 12,063.6 ms | **1,852.2 ms** | **-84.6% (6.5×)** |
| `claim(Fast)` | 4,167.1 ms | **597.7 ms** | **-85.7% (7.0×)** |
| `writer tx` count | 18,733 | **10,483** | **-44.0%** |
| `writer other` cmds | 10,637 | **1,756** | **-83.5%** |
| `writer commit_batch` | 9,748.7 ms | **5,986.4 ms** | **-38.6%** |
| `writer publish` | 1,485.6 ms | **823.8 ms** | **-44.5%** |
| `sem flush_wait` | 1,040.9 ms | **352.7 ms** | **-66.1%** |
| `sem embed_passages` (GPU) | 10,492.5 ms | **10,357.8 ms** | floor (~10.4 s) |
