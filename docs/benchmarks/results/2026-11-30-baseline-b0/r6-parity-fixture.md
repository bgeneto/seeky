# 2026-11-30 — R6 parity-fixture subset: cold start with a 16-record load check

Companion to the [B0 report](report.md), closing its analysis item 2 and
follow-up 2. The numbers below come from `seeky-bench __startup-probe` output
copied verbatim; nothing is hand-tuned.

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0005 (R28, `emit-manifest`) |
| Trigger | [B0 report](report.md) §3 item 2, §4 follow-up 2; D-0092 |
| Hypothesis | A deployed parity file with a fixed 16-record load check instead of the full 1,100-record evidence slice removes most of the 23.8-26.6 s cold start, bringing R6 inside its 3 s budget on the B0 index |
| Gate | R6 ≤ 3 s (cold start to semantic-capable), read on the B0 index |
| Decision | Recorded; no engine, default, config, or budget change. The deployed manifest now carries 8 query and 8 passage records, and the full report stays as evidence |
| Measurement | Hidden `__startup-probe`, same index and config as B0 |

## 1. What changed

`emit-manifest` gained `--load-check-records N` (default 16). `N` is split
evenly across every workload kind the fixture declares (the first kind of an
odd remainder takes the extra record; a kind that runs short donates its
surplus to the kinds that still have rows), and each kind contributes its first
records in the fixture's stored order. The split goes into the manifest's
`parity_<variant>.jsonl`, and the manifest artifact's `bytes`/`sha256` describe
the subset it actually wrote. A count too small to give every kind a record is
refused, as are `N < 1` and `N` greater than the fixture's rows, so a workload
can never be deployed unchecked. The full `parity.json` report and the full
`parity-<component>.jsonl` are untouched in the model directory, so the
bake-off evidence keeps the full 1,100-record count.

`seeky-infer`'s parity-on-load encodes every record and never short-circuits
(`crates/seeky-infer/src/embedder.rs`, `parity`), which is why record count maps
almost linearly onto cold start.

The regenerated manifest is byte-identical to the B0 `bekko-a8m` manifest except
for the parity file's `bytes` and `sha256`:

| Manifest | parity rows | split | parity file bytes | parity file SHA-256 |
|---|---:|---|---:|---|
| `bekko-a8m` (B0, full evidence slice) | 1,100 | 100 query + 1,000 passage | 21,727,551 | `6bec262d37faa601547f748ba23b82ef5db3166071125aae208a260de9aaf0b7` |
| `bekko-a8m-smallcheck` (this change) | 16 | 8 query + 8 passage | 200,464 | `4677bfcd5a37792c3a1d6cda78d3f4e723253b2e5581a701279bd5e67e4bc537` |

The selected records are the first 8 records of each kind in the fixture's
stored order (passages `doc-pt-10` … `doc-pt-1037`, queries `q-pt-11` …
`q-pt-158`), and the emitted file keeps the fixture's overall order. The B0
fixture sorts by id, so a plain first-16 slice would have been 16 passages and
no query; the per-kind split is what keeps both prompt paths in the deployed
check.

`parity.json` (model directory) still reports `vectors.item_count = 1100` and
the full file's hash; only `model.json`'s
`components[0].parity.vectors_file` differs.

## 2. Startup

`instant-capable` is emitted after the first successful search (engine open,
model load, parity-on-load, and first search); `semantic-capable` follows one
batch-1 query embedding. R6 is the semantic timestamp.

| Deployed manifest | Records | `instant-capable` ms (median [min-max]) | `semantic-capable` ms (median [min-max]) | n |
|---|---:|---:|---:|---:|
| `bekko-a8m` (full 1,100) | 1,100 | 26,438.0 [25,065.9-51,930.3] | 26,439.5 [25,067.0-51,931.8] | 10 |
| `bekko-a8m-smallcheck` (8 + 8) | 16 | 2,009.0 [2,001.2-2,046.0] | 2,010.2 [2,002.3-2,046.9] | 5 |

The full-fixture series spans the whole session and includes co-tenant build
outliers; its quietest three-run batch (medians 25,203.3 ms) is the fairest
before figure.

- Median improvement: **24,429 ms (92.4%)** against the full series, and
  **23,193 ms (92.0%)** against the quiet three-run batch, from 25.20 s to
  2.01 s.
- R6 verdict: **inside the 3 s budget** in every run. Median 2.01 s is 67 % of
  3 s; the worst run (2.05 s) is 68 %. Before the change the same probe was
  8.8x over budget.
- The earlier passage-only 16-record build measured 2,280.1 ms (5 runs,
  2,199.6-2,820.5 ms); query records carry shorter text, so the per-kind split
  is also slightly faster.
- B0's own readings for the same full manifest were 26,582 ms (R5) and
  26,583 ms (R6), and §3 item 2 cites 23.8-26.6 s across direct probes.

### Split

The per-record parity cost is about 21.4 ms ((25,203.3 - 2,010.2) / (1,100 - 16)).
At 16 records that is roughly 0.34 s; the remaining ~1.67 s is process start,
ONNX Runtime session creation, the 130 MB published graph load, store open, and
the first search. So the fix removes the parity fixture cost almost entirely and
leaves the model-load floor; it does not make the dense model load instant.

## 3. The load check still runs, covers both workloads, and fails closed

A diagnostic copy of the manifest with the 16 `expected` vectors negated (not
committed; deleted after the run) produced, instead of `semantic-capable`:

```text
seeky-bench: inference error: parity check failed for provider Cpu: measured -0.9999, required 0.9900
```

exit code 4. The 16 records are therefore encoded and compared, not skipped, and
a fixture that disagrees with the deployed graph refuses to load. The split
itself is asserted by the model-export tests (both kinds present, per-kind
prefixes, leftover fill, insufficient N refused).

## 4. Caveats

1. **R6 is still measured on the B0 index** (the supported-format `sdc-s`
   subset: 5,589 documents / 5,829 chunks), with the B0 CPU config. It is not an
   `sdc-m` claim, and it does not close the coverage limitation of the B0
   report.
2. **OS page cache is not flushed** by the harness (`OS_CACHE` is
   `uncontrolled`), and the model files were already resident from earlier
   runs. A cold-cache run would add page-in time for the 130 MB graph.
3. **Host contention was present.** Co-tenant builds on the same machine
   produced 31-52 s full-fixture runs; the small-check runs stayed at or below
   2.05 s throughout. The before/after comparison is interleaved rather than
   quiet-window verified, so both the full-series and the quiet-batch deltas
   are reported.
4. **R5 is not claimed.** The probe's `instant-capable` timestamp still includes
   model load and parity (B0 report §3 item 8), so 2.01 s is not a staged Instant
   number; it is the semantic-capable figure R6 asked for.
5. **Sixteen records are a check, not a parity measurement.** The subset
   verifies that the deployed graph reproduces the fp32 reference on both
   workloads; the 1,100-record mean/worst cosine and neighbor recall remain in
   `parity.json`.

## 5. Reproduction

```powershell
$root = "$env:LOCALAPPDATA\seeky-dev\wp17"
$python = "$root\venv\Scripts\python.exe"
$env:PYTHONPATH = "<repo>\tools\model-export\src"

& $python -m seeky_model_export.cli --workspace $root emit-manifest `
  --model-dir "$root\models\bekko-a8m" `
  --parity-report "$root\models\bekko-a8m\parity.json" `
  --license-dir "$root\license\bekko-a8m" `
  --out "$root\manifests\bekko-a8m-smallcheck" `
  --load-check-records 16

$env:SEEKY_MODEL_DIR = "$root\manifests\bekko-a8m-smallcheck"
$env:SEEKY_ORT_LIB = "$root\venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll"
& $root\bin\seeky-bench.exe __startup-probe `
  --data-dir "$env:LOCALAPPDATA\seeky-dev\b0-perf\sdc-s-cpu" `
  --config "<repo>\tools\seeky-bench\configs\b0-poc-cpu.json"
```

Repeat with `SEEKY_MODEL_DIR=$root\manifests\bekko-a8m` for the full-fixture
numbers. The index, the model directory, the manifests, and the ONNX Runtime
DLL are all outside the repository; the small-check manifest is the deployable
artifact for the follow-up B0 re-run, and the full manifest stays as the
1,100-record evidence copy.
