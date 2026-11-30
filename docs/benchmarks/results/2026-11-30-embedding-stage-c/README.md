# WP-2.6 Stage C and WP-2.10 Stage B/C — runnable artifacts

This directory holds the **inputs and skeleton** for the confirming run, not a
measurement. Nothing here was executed against the `test` split, and no number
in [`report.md`](report.md) is a result yet. The orchestrator's PERF QUEUE runs
the commands; this directory supplies the candidates, the frozen config, the
confirmation template, the driver, and the evidence checklists.

| Work package | This directory owns | State |
|---|---|---|
| WP-2.6 Stage C | candidates, config, confirmation, deploy/confirm commands, report skeleton | **Ready for the PERF QUEUE** (the selector landed in `b0ac63b`; unreviewed measurement) |
| WP-2.10 Stage B/C | the ADR-0033 accept/reject evidence list and the 384/48 vs 256/32 pair | **Waiting on the measurement** |
| ADR-0043 | proposed supersession/amendment text | **Proposal only**; not an ADR edit |

## 1. What is being confirmed

- **WP-2.6 Stage C** asks whether the provisional default
  [`bekko-a8m`](../../../adr/0043-default-text-embedding-model.md) still leads
  the other compact finalists on unseen `sdc-v2` `test` data, or whether the
  ADR-0043 revert rule fires. The three compact finalists are `bekko-a8m`
  (baseline/provisional default), `bekko-a25m`, and `granite-97m-r2`. This
  confirmation decides the **embedder**, not Q1: Q1 compares the default
  pipeline against BM25-only and the PoC, needs the pipeline panel, and is not
  claimed here.
- **WP-2.10 Stage B/C** asks whether structure-aware chunking at
  `256/32/24` (SPEC-0008 §4.5 v0.5, ADR-0033 decision 2) beats, ties, or loses
  to the deployed 1,200/200 character window and to `384/48` in a dense space.
  See [`adr-0033-evidence.md`](adr-0033-evidence.md).
- `sdc-v2` **dev** is available now; `sdc-v2` **test** is sealed until a
  confirmation manifest is committed and the tree is clean. The test split is
  used once (SPEC-0003-R21).

## 2. Judgment-set selector (fixed in `b0ac63b`)

`seeky-bench bakeoff` now accepts `--judgment-set <id>` and passes it to screen,
deploy, and confirm (`tools/seeky-bench/src/bakeoff.rs`; test
`bakeoff_screen_accepts_an_explicit_judgment_set`). Every Stage C command below
therefore names `sdc-v2`; without it the corpus still resolves to `sdc-v1`
(`tools/seeky-bench/src/corpus.rs`), which is a different corpus hash, query
set, and judgment set and would not be the confirming run.

`run-stage-c.ps1` **guards** that the resolved set is `sdc-v2` and passes
`--judgment-set sdc-v2` to `eval`, `bakeoff deploy`, and `bakeoff confirm`. The
confirmation must declare the same set; `validate_confirmation_against` fails on
a dataset or judgment hash mismatch, so a wrong set cannot silently pass.

The optional Stage A `screen` on `sdc-v2` uses the same flag. Its cached TREC
run must be produced from the same `sdc-v2` query file (§5.4).

## 3. Candidate set and licence status

All three compact finalists are deployable Stage B artifacts. Bytes are the
deployed graph plus tokenizer (the same accounting as Stage B §2.5, before the
ONNX Runtime CPU runtime). Digests are from
[`stage-b/artifact-lock.json`](../2026-11-28-embedding-bakeoff/stage-b/artifact-lock.json).

| Candidate | Revision | Deployed variant | Graph bytes | Graph SHA-256 | Parity group | Licence | Status |
|---|---|---|---:|---|---|---|---|
| `bekko-a8m` | `c721113d59a1d91b447450324f51c4b3332c924a` | `text-published_mixed` | 130,099,924 | `5f9c543bc1ca125809c7f17e7b0a1a8e9cb7905390aeef0f533c04590982a4f8` | `pg-v1-ca5f41703f7a43aa` | MIT (model card) | provisional default; **baseline of the confirmation** |
| `bekko-a25m` | `44f0b8af0f487acd0ccf1a7cb7ae7a29a6dfc09c` | `text-published_mixed` | 199,301,096 | `a5045c73fad086717810fd8c8aebcb72468b786f2eb8e05781bf4374dd11e718` | `pg-v1-0ba0edf7b4c6ff51` | MIT (model card) | candidate; a named compact revert candidate |
| `granite-97m-r2` | `835ad14087e140460703cf0fae09f97d469d65c2` | `text-fp16` | 195,257,532 | `ae194b7cad7d3813a1ae0ba213c7f4d11ff471c701b55ed53fc56c2577dcebbc` | `pg-v1-12498b472b1f9fb7` | Apache-2.0 | candidate; fp16 is the smallest parity-passing graph and the Stage B deployed variant |
| Mid tier (conditional) | — | — | — | — | — | Apache-2.0 (all three) | **not resolved, not in the confirmation** |

Licence notes (ADR-0022, no download is authorised here):

- `bekko-a8m` and `bekko-a25m` declare **MIT** on the model card; the upstream
  repositories ship no separate `LICENSE` file at the pinned revisions. The
  `bekko-a8m` pack reproduces the MIT text with the card's author line and the
  §16 maintainer queue holds the confirmation. The same bundle must be built
  for `bekko-a25m` before it could ever ship — this directory does not name it
  as a pack.
- `granite-97m-r2` is **Apache-2.0** with an upstream licence file; Stage A
  recorded it as allowed.
- Mid tier: `gte-multilingual-base` (`6dde5e2e…`), `arctic-m-v2`
  (`95c27414…`), and `granite-311m-r2` (`44399559…`) are all Apache-2.0, so no
  candidate is licence-blocked. The tier is unresolved for reasons of
  deployability, not licence: `gte` failed parity-on-load (0.9215 < 0.99), and
  `arctic-m-v2`/`granite-311m-r2` were not exported in the Stage B window
  (plan §15.3 WP-2.6). A mid-tier winner needs its own confirmation (the
  manifest allows one baseline and at most two candidates) and is therefore
  **not** in this confirmation.

No candidate in this set was downloaded for this change. Weights stay in the
external Stage B workspace.

## 4. Inputs

The files in this directory are self-contained:

| File | Purpose |
|---|---|
| [`configs/stage-c-cpu.json`](configs/stage-c-cpu.json) | frozen search config; byte-equivalent to `tools/seeky-bench/configs/b0-poc-cpu.json` (the `name` stays `b0-poc-cpu` so the config hash matches B0/Stage B) |
| [`screen-candidates.json`](screen-candidates.json) | Stage A `model-export screen` spec for the three compact finalists (reference runtime; optional) |
| [`screen-candidates-mid-tier.json`](screen-candidates-mid-tier.json) | the same for the conditional mid tier |
| [`chunking-candidates.json`](chunking-candidates.json) | the WP-2.10 pair: the code default `structure-384-48` versus the ADR-0033 target `structure-256-32`, with the exact `SEEKY_CHUNK_PROFILE` strings |
| [`confirmation.template.json`](confirmation.template.json) | the **shape** of the immutable confirmation; hashes/ids are placeholders and the driver fills them from the dev runs |
| [`run-stage-c.ps1`](run-stage-c.ps1) | builds the per-candidate deploy documents, the confirmation, and the `bakeoff`/chunking invocations |
| [`report.md`](report.md) | the report skeleton (methodology template) |
| [`adr-0043-proposal.md`](adr-0043-proposal.md) | proposed amendment/supersession text, both outcomes |
| [`adr-0033-evidence.md`](adr-0033-evidence.md) | the accept/reject evidence the measurement must fill |

The **deploy candidate documents** (`<ws>\deploy\<candidate>.json`) are written
by `run-stage-c.ps1` from the external manifests, not committed: they must
carry absolute external paths, which AGENTS §7 forbids in the repository. This
is the same reason Stage B committed `make_deploy_candidates.py` rather than
its output. `-Stage plan` prints them; `-Stage deploy` writes and uses them.

External inputs (never committed; AGENTS §7):

- `%LOCALAPPDATA%\seeky-dev\wp26b\manifests\<candidate>` — the Stage B emitted
  manifests, or re-emit them from
  `docs/benchmarks/results/2026-11-28-embedding-bakeoff/stage-b/specs/`. Set
  `SEEKY_MODEL_DIR` per candidate; the engine binds one index to one manifest.
- `%LOCALAPPDATA%\seeky-dev\wp06\venv\...\onnxruntime.dll` — `SEEKY_ORT_LIB`.
- an `sdc-s` tree and the published `sdc-v2` judgments under a benchmark root
  whose layout is `<root>/bench/{corpora/sdc/sdc-s,qrels/sdc/sdc-v2,exposures}`;
  `SEEKY_BENCH_ROOT=<root>` selects it.
- a release `seeky-bench.exe` built from the commit under test.

## 5. Commands (the PERF QUEUE)

Every command is run from the repository root. `<ws>` is
`%LOCALAPPDATA%\seeky-dev\wp26c`; `<sdc>` is the benchmark root from §4. The
driver prints these with the real paths; `-Stage plan` prints without running.

### 5.1 Index each finalist on the `sdc-s` tree (one index per model)

```powershell
$env:SEEKY_BENCH_ROOT = "<sdc>"
$env:SEEKY_ORT_LIB    = "<ws>\onnxruntime.dll"
foreach ($c in "bekko-a8m","bekko-a25m","granite-97m-r2") {
  $env:SEEKY_MODEL_DIR = "<ws>\manifests\$c"
  .\target\release\seeky-bench.exe index --corpus sdc-s `
    --config "docs\benchmarks\results\2026-11-30-embedding-stage-c\configs\stage-c-cpu.json" `
    --data-dir "<ws>\index\$c\sdc-s" --output "<ws>\index-out\$c\sdc-s" --fresh
}
```

This is the ordering WP-2.10 Stage B also needs, but with its own data
directories and the pair from §5.5: index once with
`SEEKY_CHUNK_PROFILE=structure,target=384,overlap=48,min=24,header=1` (the code
default) and once with `...target=256,overlap=32...` (the ADR-0033 target),
everything else fixed. The deployed 1,200/200 window (no profile) is an
optional control.

### 5.2 Stage B / dev: deployed quality on `sdc-v2` dev

```powershell
.\target\release\seeky-bench.exe bakeoff embedder --stage deploy `
  --candidates "<ws>\deploy\bekko-a8m.json" --corpus sdc-s --split dev `
  --tier T1-emulated --cpus 0-7 --memory-limit 12884901888 `
  --judgment-set sdc-v2 `
  --output "<ws>\deploy-out\bekko-a8m"
# repeat for bekko-a25m and granite-97m-r2, one process each
```

`bakeoff deploy` needs per-candidate documents; `run-stage-c.ps1 -Stage deploy`
writes them from the external manifests and runs the same command per process.
Without `--judgment-set sdc-v2` the corpus resolves to `sdc-v1`; that is not the
Stage C dev half and must not seed the confirmation. `eval --corpus sdc-s
--split dev --judgment-set sdc-v2` is an equivalent quality-only fallback (no
Pareto/deployment-cost table).

### 5.3 Stage C: confirmation on `sdc-v2` test

```powershell
# 1. One comparison per candidate against the baseline, from the dev results.
.\target\release\seeky-bench.exe compare `
  --baseline "<ws>\deploy-out\bekko-a8m\results.json" `
  --candidate "<ws>\deploy-out\bekko-a25m\results.json" `
  --output "<ws>\compare\bekko-a8m-vs-bekko-a25m" --seed seeky-eval-v1
.\target\release\seeky-bench.exe compare `
  --baseline "<ws>\deploy-out\bekko-a8m\results.json" `
  --candidate "<ws>\deploy-out\granite-97m-r2\results.json" `
  --output "<ws>\compare\bekko-a8m-vs-granite-97m-r2" --seed seeky-eval-v1

# 2. Build the immutable confirmation from those runs (driver fills every hash).
pwsh -File docs\benchmarks\results\2026-11-30-embedding-stage-c\run-stage-c.ps1 `
  -Stage confirmation -Workspace "<ws>" -SdcBenchRoot "<sdc>" `
  -DevComparison "<ws>\compare\bekko-a8m-vs-bekko-a25m\results.json"

# 3. Commit the confirmation and START FROM A CLEAN TREE (SPEC-0003-R21).
#    The first test invocation appends the exposure row and sets
#    sdc-v2 judgment-set test_exposure to "exposed".

# 4. One invocation per system; the same --confirmation for all three.
foreach ($c in "bekko-a8m","bekko-a25m","granite-97m-r2") {
  $env:SEEKY_MODEL_DIR = "<ws>\manifests\$c"
  .\target\release\seeky-bench.exe bakeoff embedder --stage confirm `
    --candidates "<ws>\deploy\$c.json" --corpus sdc-s --split test `
    --confirmation "docs\benchmarks\results\2026-11-30-embedding-stage-c\confirmation.json" `
    --config "docs\benchmarks\results\2026-11-30-embedding-stage-c\configs\stage-c-cpu.json" `
    --data-dir "<ws>\index\$c\sdc-s" --judgment-set sdc-v2 `
    --output "<ws>\confirm\$c"
}
```

`bakeoff confirm` accepts one `--config`/`--data-dir` per process, so three
invocations are required; each appends its own system row under the same
confirmation id. A completed confirmation cannot be rerun.

### 5.4 Optional Stage A screen on `sdc-v2` dev

The model-export screen needs a BEIR-layout directory; the SDC interchange
(D-0003) is two files:

```powershell
$dir = "<ws>\screen-set\sdc-v2"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item "<sdc>\bench\corpora\sdc\sdc-s\corpus.jsonl" "$dir\corpus.jsonl"
Copy-Item "<sdc>\bench\qrels\sdc\sdc-v2\queries.dev.jsonl" "$dir\queries.dev.jsonl"

$env:PYTHONPATH = "tools/model-export/src"
$env:SEEKY_STAGE_A_MODELS = "<ws>\stage-a"
$env:HF_HUB_OFFLINE = "1"
py -3.11 -m seeky_model_export.cli --workspace "<ws>" screen `
  --candidates "docs\benchmarks\results\2026-11-30-embedding-stage-c\screen-candidates.json" `
  --dataset $dir --cache "<ws>\cache" --seeky-bench ".\target\release\seeky-bench.exe" `
  --judgment-set sdc-v2 --out "<ws>\screen-out" --timeout-seconds 21600
```

The harness forwards `--judgment-set` to `bakeoff --stage screen` and records it
in `screen.json`; without the flag the corpus default (`sdc-v1`) applies.

### 5.5 WP-2.10 chunking pair (dev only; no default change)

The pair is in [`chunking-candidates.json`](chunking-candidates.json): the code
default `structure-384-48` (baseline) against the ADR-0033 target
`structure-256-32`. The profile is a per-process benchmark override, so index
and evaluate each arm in a fresh process. Everything except
`SEEKY_CHUNK_PROFILE` is identical (embedder `bekko-a8m`, config, corpus).

```powershell
$env:SEEKY_BENCH_ROOT = "<sdc>"; $env:SEEKY_ORT_LIB = "<ws>\onnxruntime.dll"
$env:SEEKY_MODEL_DIR = "<ws>\manifests\bekko-a8m"
foreach ($arm in @(
  @{ id = "structure-384-48"; profile = "structure,target=384,overlap=48,min=24,header=1" },
  @{ id = "structure-256-32"; profile = "structure,target=256,overlap=32,min=24,header=1" }
)) {
  $env:SEEKY_CHUNK_PROFILE = $arm.profile
  .\target\release\seeky-bench.exe index --corpus sdc-s `
    --config "docs\benchmarks\results\2026-11-30-embedding-stage-c\configs\stage-c-cpu.json" `
    --data-dir "<ws>\index-chunk\$($arm.id)\sdc-s" `
    --output "<ws>\index-chunk-out\$($arm.id)\sdc-s" --fresh
  .\target\release\seeky-bench.exe eval --corpus sdc-s --split dev `
    --config "docs\benchmarks\results\2026-11-30-embedding-stage-c\configs\stage-c-cpu.json" `
    --data-dir "<ws>\index-chunk\$($arm.id)\sdc-s" `
    --judgment-set sdc-v2 --system-id $arm.id --limit 100 `
    --output "<ws>\chunk-dev\$($arm.id)"
}
Remove-Item Env:SEEKY_CHUNK_PROFILE
.\target\release\seeky-bench.exe compare `
  --baseline "<ws>\chunk-dev\structure-384-48\results.json" `
  --candidate "<ws>\chunk-dev\structure-256-32\results.json" `
  --output "<ws>\chunk-compare-structure-384-48-vs-structure-256-32" --seed seeky-eval-v1
```

`run-stage-c.ps1 -Stage chunking` runs the same loop and comparison. If
`compare` refuses the pair as differing config hashes, the chunking profile has
entered the engine snapshot (ADR-0033 decision 6); rerun it with
`--allow-config-change ADR-0033` and record that the snapshot key landed. Until
then the hash does **not** distinguish the arms, so identify them by `system_id`
and the index sidecar, and never mix their vectors (the chunking key differs).
The optional third row — the deployed 1,200/200 window, no profile — is the
control, not part of this pair.

## 6. Measurement hygiene

- One confirmation, three systems, no rerun; do not add a system after the
  first test invocation.
- Never tune on `test`. The dev comparison picks the candidates; the test run
  only accepts or rejects.
- Serialize on the reference device; label the tier `T1-emulated` unless it is
  a physical T1.
- The quiet window cannot be verified when the agent harness runs Node/Python;
  report `qualifies_for_budget = false` honestly if that is the case, exactly as
  B0/Stage B did.
- Copy `results.json`, `summary.md`, `exposure.json`, and `pareto.json` into
  this directory, then fill [`report.md`](report.md). Never hand-edit a number
  that a machine produced.

## 7. Filling the report

`report.md` is the methodology template with the fixed fields already written:
candidate digests, corpus/judgment fields, command block, Q2 table, and the
ADR-0043/ADR-0033 decision rows. The remaining blanks are the measurement. The
evidence lists in [`adr-0043-proposal.md`](adr-0043-proposal.md) and
[`adr-0033-evidence.md`](adr-0033-evidence.md) name exactly which cells decide
which outcome.
