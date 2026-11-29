# 2026-11-28 — embedder bake-off, Stage 0 paper screen, Stage A quality screen, Stage B deployment screen

WP-2.6, the text embedding model bake-off. This directory holds the
machine-written artifacts, the reproducible drivers, and the reports for the
**paper screen (Stage 0)** and the **quality screen (Stage A)**; the
**deployment screen (Stage B)** is in [`stage-b/`](stage-b/summary.md). Stage C
(confirmation on `test`) is not part of this run.

| File | What it is |
|---|---|
| [`summary.md`](summary.md) | the report (`docs/benchmarks/_report-template.md`) |
| `fetch_models.py` | pinned download of the reference-runtime weights (external workspace) |
| `model-lock.json` | resolved commit and SHA-256 of every local weight/tokenizer file |
| `stage0-hf-metadata.json` | raw Hugging Face API metadata captured on 2026-11-28 (license tags, revisions, ONNX file sizes) |
| `make_candidates.py` | emits both Stage A candidate documents and `stage-a-candidates.csv` |
| `candidates-mldr-pt.json` / `candidates-beir-scifact.json` | Stage A inputs, one per dev slice |
| `reference_embedder.py` | the reference-runtime bundles (pooling, prompts, truncation) |
| `smoke_bundle.py` | fails fast on a broken bundle before a multi-hour run |
| `speed_probe.py` | the docs/second probe behind the ceiling timebox decision (D-0022) |
| `screen.ps1` | the exact screen and repeat commands |
| `results-<slice>.json` | `seeky-bench bakeoff --stage screen` output (`seeky-eval` metrics) |
| `pareto-<slice>.json`, `deployment-costs-<slice>.json` | the same run's Pareto and cost tables |
| `screen-<slice>.json` | cache keys, input digests, reuse counters |
| `assemble_matrix.py`, `stage-a-matrix.{csv,md}` | the cross-slice matrix and the quality × bytes frontier |
| `stage-a-cache-keys.json` | sanitized Stage A cache keys (candidate, revision, variant, input digest), no local paths |
| `verify_artifacts.py` | manifest completeness, model digests, cache-digest cross-check |
| `repro_check.py` | repeat-reuse and fresh-recompute determinism checks |
| [`stage-b/`](stage-b/README.md) | Stage B drivers, candidate specs, artifact lock, reference parity, and the deployment report |

Raw TREC runs, weights, caches, the screen's own summaries (they carry absolute
cache paths), and the Python environment stay outside every Git worktree
(`%LOCALAPPDATA%\seeky-dev\wp26`). Stage B's exports, manifests, and indexes stay
under `%LOCALAPPDATA%\seeky-dev\wp26b`. They are regenerated with the commands in
`summary.md` §5 and `stage-b/summary.md` §5.
