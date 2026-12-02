# Semantic Lane & SQLite Writer Pipeline Optimization (`sdc-s`)

- **Date:** 2026-12-02
- **Baseline commit:** `b827c23`
- **Corpus:** `sdc-s` (8,110 indexed documents / 8,344 passages)
- **Host:** Windows 11 x64, Intel Core Ultra 7 265KF (20 threads), NVIDIA GeForce RTX 3090 (24 GiB, driver 610.88)
- **Model:** `bekko-a8m/c721113d` (`text-published_mixed`), ORT WebGPU provider `0.6.0` (D3D12)
- **Raw data:** [`results.json`](results.json)

## 1. Changes Measured

1. **Multi-file `CommitEmbeddings` in one SQLite transaction** (`crates/seeky-engine/src/indexing/lanes.rs`): whole companion files bundled into a semantic window now commit alongside the head job in a single `WriteCommand::CommitEmbeddings` (`jobs_done = [head, companions...]`), replacing up to 127 separate `CacheEmbeddings` + `claim()` + `CommitEmbeddings` round-trips per window.
2. **1-deep async overlap between inference and SQLite commit** (`crates/seeky-engine/src/indexing/{mod.rs,lanes.rs,scheduler.rs}`): the semantic lane submits `CommitEmbeddings` without blocking and immediately starts embedding the next batch while the single SQLite writer commits the previous batch; `in_flight` tracks head and companion `JobId`s until `Pending::wait()` resolves, flushing on backpressure, pause, query preemption, drain, or shutdown.
3. **Eliminated N+1 store lookups in `collect_companions`** (`crates/seeky-engine/src/indexing/lanes.rs`): caches the `roots` map once per window and batches all companion cache lookups into a single `lookup_embeddings` call.
4. **SQLite writer PRAGMAs** (`crates/seeky-store/src/lib.rs`): added `PRAGMA temp_store=MEMORY` and `PRAGMA cache_size=-32000` (keeping SQLite's default `wal_autocheckpoint=1000` to preserve `idle_maintenance` compaction invariants).

## 2. Results (2 interleaved fresh runs per config)

| Provider | Before engine mean | After engine mean | Time delta | Before throughput | After throughput | Speedup |
|---|---:|---:|---:|---:|---:|---:|
| **CPU** (`b0-poc-cpu.json`) | 83.33 s (82.03 s, 84.64 s) | **73.77 s** (75.00 s, 72.53 s) | **-11.5%** (-9.56 s) | 100.1 chunks/s | **113.1 chunks/s** | **1.13×** |
| **WebGPU** (`webgpu-bekko.json`) | 52.47 s (52.35 s, 52.60 s) | **29.45 s** (30.13 s, 28.78 s) | **-43.9%** (-23.02 s) | 159.0 chunks/s | **283.3 chunks/s** | **1.78×** |

- **WebGPU vs CPU speedup** rose from **1.59×** to **2.50×** on full end-to-end indexing.
- **Document & passage parity:** every run indexed exactly **8,110 documents** and **8,344 chunks**.
- **GPU utilization (`nvidia-smi`, 1 Hz):** rose from ~8.6% (prior batch sweep) to **20.1%–27.8% mean** (peaks **47%–79%**), peak VRAM **6,056–6,533 MiB**.

## 3. Remaining Bottleneck Observation

Second-by-second `nvidia-smi` sampling on `webgpu-1` shows GPU utilization holding at **27%–36%** during seconds 7–23 while the single-threaded Fast Lane extracts files and commits one `CommitFast` transaction per file to the single SQLite writer, then immediately jumping to **56%–79%** (seconds 24–29) once Fast Lane finishes. This confirms that parallel Fast Lane extraction / batched `CommitFast` in Full Speed mode is the next meaningful bottleneck for GPU-equipped hosts.
