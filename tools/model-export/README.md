# model-export (WP-0.6 gate and the WP-2.2 bake-off toolchain v2)

Offline Python tooling for the preregistered ONNX Runtime validation gate and
for the Phase 2 model bake-offs. It is **not shipped** and is not part of the
Seeky product runtime. Model weights, exports, datasets, reference outputs,
package environments, and caches stay under `%LOCALAPPDATA%\seeky-dev`
(or another caller-selected directory outside every repository worktree).

The gate definition is
[`docs/benchmarks/results/2026-11-27-ort-gate/PREREGISTRATION.md`](../../docs/benchmarks/results/2026-11-27-ort-gate/PREREGISTRATION.md).
Do not change models, samples, tolerances, or targets in code to make a result
pass. Amend and commit the preregistration before any affected measurement.

## Isolated setup

Use Python 3.11. The CPU environment pins ONNX Runtime 1.22.0, matching the
runtime targeted by the product's `ort = 2.0.0-rc.10` wrapper. The separate
OpenVINO environment avoids mixing the CPU and OpenVINO Python wheels.

```powershell
py -3.11 -m venv "$env:LOCALAPPDATA%\seeky-dev\wp06\venv"
& "$env:LOCALAPPDATA%\seeky-dev\wp06\venv\Scripts\python.exe" -m pip install -r tools/model-export/requirements-cpu.txt
& "$env:LOCALAPPDATA%\seeky-dev\wp06\venv\Scripts\python.exe" -m pip install -e tools/model-export

py -3.11 -m venv "$env:LOCALAPPDATA%\seeky-dev\wp06\venv-openvino"
& "$env:LOCALAPPDATA%\seeky-dev\wp06\venv-openvino\Scripts\python.exe" -m pip install -r tools/model-export/requirements-openvino.txt
& "$env:LOCALAPPDATA%\seeky-dev\wp06\venv-openvino\Scripts\python.exe" -m pip install -e tools/model-export
& "$env:LOCALAPPDATA%\seeky-dev\wp06\venv-openvino\Scripts\opt_in_out.exe" --opt_out
```

`onnxruntime-openvino` does not bundle the OpenVINO runtime, so the OpenVINO
environment also pins the `openvino` wheel (which caps NumPy below 2.3); the NPU
gate puts its DLLs on the Windows loader path itself. That wheel pulls in
`openvino-telemetry`, so opt out once per environment as shown (P3).

PyTorch is pinned to the CPU wheel (`2.11.0+cpu`); no CUDA package is used.
Direct dependency licenses were screened under ADR-0022: PyTorch BSD-3-Clause;
Transformers, Hugging Face Hub, RapidOCR, ONNX Runtime, ONNX, OpenVINO, and requests
Apache-2.0; NumPy, Pillow, psutil, and py-cpuinfo BSD/MIT-class permissive
licenses; pytest and setuptools MIT. Transitive versions and licenses are
captured in the environment report. This tooling and its downloads are not
shipped artifacts.

`Windows.Media.Ocr` (a WP-2.11 OCR candidate: an OS component with no engine to
ship) needs the Windows Runtime projection, which none of the environments above
carry. It gets its own environment, and the adapter script is committed:

```powershell
py -3.11 -m venv "$env:LOCALAPPDATA%\seeky-dev\wp211\venv-winocr"
& "$env:LOCALAPPDATA%\seeky-dev\wp211\venv-winocr\Scripts\python.exe" `
    -m pip install -r tools/model-export/requirements-winrt.txt
$env:SEEKY_OCR_WINRT_PYTHON = "$env:LOCALAPPDATA%\seeky-dev\wp211\venv-winocr\Scripts\python.exe"
# tools/model-export/tools/winrt_ocr_adapter.py is the default adapter path.
```

`winsdk` is MIT (PyWinRT) and stays out of the product and of the pinned
bake-off environments.

## Gate commands

All commands refuse a workspace inside a Git worktree. Acquisition and reference
work may run before a quiet window; timed variants wait for one.

```powershell
$python = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Scripts\python.exe"
$workspace = "$env:LOCALAPPDATA\seeky-dev\wp06"
& $python -m seeky_model_export.cli --workspace $workspace prepare-text
& $python -m seeky_model_export.cli --workspace $workspace prepare-ocr
& $python -m seeky_model_export.cli --workspace $workspace t0
& $python -m seeky_model_export.cli --workspace $workspace encoders --model e5-small
& $python -m seeky_model_export.cli --workspace $workspace encoders --model granite-modernbert
& $python -m seeky_model_export.cli --workspace $workspace reranker
& $python -m seeky_model_export.cli --workspace $workspace ocr
& $python -m seeky_model_export.cli --workspace $workspace florence
```

The NPU probe must use the OpenVINO environment's interpreter and ONNX Runtime
package, with its own `PYTHONPATH` or editable install. That environment has no
PyTorch or Transformers, so the CPU environment first exports the static graphs
and freezes the tokenized probe queries:

```powershell
& $python -c "from pathlib import Path; from seeky_model_export.npu_run import prepare_npu_embedder; prepare_npu_embedder(Path('$workspace'))"
$openvino = "$env:LOCALAPPDATA\seeky-dev\wp06\venv-openvino\Scripts\python.exe"
& $openvino -m seeky_model_export.cli --workspace $workspace npu
& $python -m seeky_model_export.cli --workspace $workspace export-results --destination docs/benchmarks/results/2026-11-27-ort-gate
```

Each run writes per-stage JSON under `<workspace>\results`; raw timing arrays stay
under `<workspace>\raw`. Only sanitized aggregates and hashes are copied into the
committed benchmark report.

### Bounded gate timeouts

Every gate subcommand (`t0`, `encoders`, `reranker`, `ocr`, `florence`, `npu`)
accepts `--timeout-seconds <float>`, the whole-gate wall-clock ceiling. The
default is **1800 s per gate**; override it for a slower host:

```powershell
& $python -m seeky_model_export.cli --workspace $workspace reranker --timeout-seconds 3600
```

The budget covers asset preparation, quiet-window waits, every variant, list,
batch, repetition, and decode step. `wait_for_quiet_window` and the `powercfg`
calls are clamped to the remaining budget, and `subprocess.run` calls pass it as
their timeout. An in-process ONNX Runtime `session.run` cannot be interrupted
mid-call, so the deadline is checked between calls; a single very long call can
overshoot by that one call. The Florence decode loop checks every 16 tokens.

On expiry the gate writes the completed work atomically to
`<workspace>\results\<gate>-timeout.json` (`reranker-timeout.json`,
`encoders-e5-small-timeout.json`, `ocr-timeout.json`, `florence-timeout.json`,
`npu-timeout.json`, `t0-functional-timeout.json`) with `status: "timed_out"`,
the stage that expired, the elapsed and limit seconds, and `completed_variants`;
the in-flight variant is not recorded. It never writes a K1-K4 verdict, prints the
stage and elapsed seconds, and exits **124**. `results/<gate>.json` keeps its
existing meaning and is written only for completed variants as before.
`export-results` ignores any stage whose timeout artifact is newer than its
result file (`incomplete_sources` in `summary-data.json`), so partial evidence
cannot leak into a verdict. A timeout artifact is evidence of an interrupted
run, never of a gate failure: rerun the gate after raising the ceiling or
removing the cause of the stall.

## Hardware-free checks

```powershell
$env:PYTHONPATH = "tools/model-export/src"
& "$env:LOCALAPPDATA%\seeky-dev\wp06\venv\Scripts\python.exe" -m pytest tools/model-export/tests -q
```

Tests use no network, model, file outside their temporary directory, or
hardware provider. Hardware and model commands are explicit and never part of
the default test suite.

## Data and artifact safety

Commands require `--workspace`, which must be outside the current Git worktree.
They refuse a workspace inside any Git worktree and refuse paths containing a
user profile in machine-readable committed output. Outputs contain revisions,
hashes, timings, and aggregate metrics only; source text and decoded OCR text
stay in the external workspace.

## Pack recipes and staging

`recipes/<pack>/pack.json` says where each file of a provisioned pack comes
from, and `python -m seeky_model_export.stage_pack` rebuilds the files of a
manifest from it, with `requirements-stage.txt` only (SPEC-0013-R32). One kind of
source, `dequantize_published` (`url`, `sha256`), takes a published INT8 (QDQ)
ONNX graph and stores it in FP32. `recipes/sumoocr-tiny` uses it for the OCR
pack of ADR-0130.

A new asset release needs all the files of its manifest. `--reuse <folder>`
takes each file that the folder has under its SHA-256, as in the release before,
and builds only the others. An asset without a recipe is staged that way too,
when the folder has all its files.

`ocr_reference` writes what RapidOCR reads on the OCR fixture pages of
`seeky-infer` with the settings of a pack (their README has the command).

## Bake-off toolchain (v2, WP-2.2)

The v2 subcommands implement the offline half of the SPEC-0005 bake-off
protocol: export, quantization, parity, manifest emission, and Stage A
screening. They keep the WP-0.6 safety rules: an external `--workspace`, the
pinned interpreter and lockfiles, no committed artifacts, and a bounded
`--timeout-seconds` per stage (expiry writes `results/<stage>-timeout.json`
atomically and exits **124**).

```powershell
$python = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Scripts\python.exe"
$workspace = "$env:LOCALAPPDATA\seeky-dev\wp06\wp22"

& $python -m seeky_model_export.cli --workspace $workspace export --spec .\candidate.json
& $python -m seeky_model_export.cli --workspace $workspace quantize --model-dir $workspace\models\example `
    --matrix fp16,int8_dynamic,int8_static_qdq,int8_weight_only,int4_matmul_nbits `
    --calibration-data .\calibration.dev.jsonl --calibration-method entropy
& $python -m seeky_model_export.cli --workspace $workspace parity --model-dir $workspace\models\example `
    --dataset .\parity.dev.json
& $python -m seeky_model_export.cli --workspace $workspace emit-manifest --model-dir $workspace\models\example `
    --parity-report $workspace\models\example\parity.json --license-dir .\license --out $workspace\models\example-manifest `
    --load-check-records 16
& $python -m seeky_model_export.cli --workspace $workspace screen --candidates .\candidates.json `
    --dataset .\sdc-dev --cache $workspace\cache --seeky-bench <repo>\target\debug\seeky-bench.exe --out $workspace\stage-a
```

`export` writes the graph files, `candidate.json`, and
`export-provenance.json` (exporter versions, opset, attention mode, static
buckets, file hashes, and the operators an exporter named on failure). `quantize`
derives the variants, verifies each with an ONNX Runtime session, and refuses
`test`-split calibration rows. `parity` assigns a deterministic `parity_group`
only when every methodology 8.4 tolerance passes, otherwise `null` with
structured reasons; an NPU probe runs in an isolated child, so a native crash is
recorded and CPU parity evidence survives. `emit-manifest` writes the canonical
`model.json` plus `parity_<component>.jsonl`, tokenizer files, variants, and
license files; two emissions over the same inputs are byte-identical.

### Load-check fixture size

`seeky-infer` encodes **every** record of the manifest's parity file before it
can answer a semantic query, so the deployed parity file is a fixed load-check
subset, not the full parity slice. `emit-manifest --load-check-records N`
(default 16) splits `N` evenly across every workload kind the fixture declares
(`query`/`passage` for an embedder, `pair` for a reranker, the row's own kind
for other roles) and copies each kind's first records in the file's stored
order into `parity_<variant>.jsonl`. The first kind of an odd remainder takes
the extra record, and a kind that runs short donates its surplus to the kinds
that still have rows, so the file always carries exactly `N` records. The
selection never depends on the clock, a random seed, or a content hash, so the
same inputs emit the same bytes.

`N` must be at least 1 and must not exceed the fixture's rows. A count too
small to give every kind at least one record is refused, never deployed with a
workload silently unchecked; a smaller fixture is likewise requested
explicitly instead of silently weakening the check. The full `parity.json`
report and the full `parity-<component>.jsonl` stay in the model directory
untouched as bake-off evidence (the report's `vectors.item_count` keeps the
full count). The manifest records the subset's real `bytes` and `sha256`; the
B0 measurement of the effect lives in
[`docs/benchmarks/results/2026-11-30-baseline-b0/r6-parity-fixture.md`](../../docs/benchmarks/results/2026-11-30-baseline-b0/r6-parity-fixture.md).

### Candidate specification

Every stage reads one JSON document; `module` is a self-contained Python file
next to the spec whose `factory` returns a bundle. A bundle exposes only the
methods its stages need: `export(context)`, `tokenize(texts)`,
`tokenize_pair(query, passages)`, `preprocess_image(bytes)`, `decode(outputs)`,
and `rank(queries, documents)`.

```json
{
  "schema_version": 1,
  "id": "embed/example/v1",
  "revision": "2026.11.r1",
  "role": "embedding",
  "modalities": ["text"],
  "space_id": "example/2026.11.r1",
  "languages": ["pt", "en"],
  "module": "example_model.py",
  "factory": "build",
  "opset": 17,
  "attention": "eager",
  "static_buckets": [64, 128],
  "components": [
    {
      "name": "text",
      "modality": "text",
      "graphs": ["text"],
      "inputs": [{"name": "input_ids", "dtype": "i64", "role": "input_ids"}],
      "outputs": [{"name": "sentence_embedding", "dtype": "f32", "role": "embeddings"}],
      "pooling": "in_graph", "normalize": true, "metric": "cosine",
      "dimension": 768, "truncatable_to": [512, 256],
      "output_activation": "none",
      "tokenizer": {"revision": "tok-v1", "files": ["tokenizer.json"],
                    "padding_side": "right", "pad_id": 1, "bos_id": 0, "eos_id": 2,
                    "max_tokens": 512, "add_special_tokens": true, "pair_format": null},
      "prompts": {"query": "query: ", "passage": "passage: ", "instruction": null,
                  "fixed_transcription_prompt": null},
      "image_preprocessing": null, "decode": null,
      "parity": {"reference_precision": "fp32", "metric": "cosine",
                 "load_check_tolerance": 0.99,
                 "thresholds": {"min_mean_cosine": 0.99, "min_neighbor_recall_at_100": 0.98,
                                "max_ndcg10_drop_points": 0.5, "min_kendall_tau_b": null,
                                "max_cer_delta_points": null, "min_cross_modal_recall_at_10": null}}
    }
  ]
}
```

One component carries one ONNX graph. A split OCR transcription is therefore a
`vision` component (`modality: "image"`, `image_preprocessing`) plus a `decoder`
component (`decode`, `fixed_transcription_prompt`). Calibration rows are JSONL
with `split: "dev"`, a `graph`, and `inputs`; parity datasets are JSON with
`schema_version: 1`, `split: "dev"`, `items`, and optional `qrels` (items either
carry fixed tensor `inputs` or text/image bytes for the bundle's tokenizer or
preprocessor).

### Stage A screening and metrics

`screen` loads a BEIR-layout dev set (`corpus.jsonl` and `queries.dev.jsonl`),
caches each candidate's ranked output under
`<cache>/stage-a/<id>/<revision>/<variant>/<input-sha256>/` (`run.trec` plus
`cache-meta.json`), and writes canonical SPEC-0003 six-column TREC runs. A
repeat run with the same inputs and cache reuses the run without loading the
candidate. It then invokes `seeky-bench bakeoff <area> --stage screen`, so every
retrieval metric comes from `seeky-eval` — this package implements no metric.

Stage B (`deploy`) and Stage C (`confirm`) run the deployed engine on T1 and land
with the WP-2.1 integration; `seeky-bench bakeoff` already enforces the
SPEC-0003-R21 test guard, so `screen`/`deploy` never open the `test` split. The
Rust cross-language test that loads an emitted manifest in `seeky-infer` also
lands after WP-2.1.

### OCR screening (WP-2.11)

`ocr-screen` is the Stage A screen for the OCR candidates in
[`docs/benchmarks/candidates.md`](../../docs/benchmarks/candidates.md) §5. It
runs each candidate in its reference runtime on the frozen public-domain pages
that `prepare-ocr` renders, caches the transcript by
`(candidate, revision, variant, input_sha256)`, and scores it.

```powershell
$python = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Scripts\python.exe"
$workspace = "$env:LOCALAPPDATA\seeky-dev\wp211\wp211"
$env:PYTHONPATH = "tools/model-export/src"

& $python -m seeky_model_export.cli --workspace $workspace ocr-screen `
    --candidates ppocrv6-tiny,florence2-base --threads 4 --allow-download `
    --tables $workspace\tables.md
```

Candidates that need their own environment say so: `Windows.Media.Ocr` needs
`SEEKY_OCR_WINRT_PYTHON` (above), and the transcription VLMs need the pinned
Transformers environment. The cache is read before any runtime is built, so a
repeat run loads no model, and the driver refuses the network unless
`--allow-download` is passed.

`--tables` writes sanitized markdown tables (no paths, no transcript text) for
the committed report. CER/WER, the O4 hallucination counters, and the
retrieval-impact proxy (document nDCG@10 / Recall@10 over deterministic
anchored phrase queries) are computed here; the proxy uses
`metrics.ndcg_at_k`, the same discount formula as `seeky-eval`. Stage B/C
recompute retrieval impact with `seeky-eval` on the judged scanned-document
slice.
