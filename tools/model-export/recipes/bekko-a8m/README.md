# bekko-a8m — default text embedder pack recipe

The committed recipe for the **provisional default text embedder** decided in
[ADR-0043](../../../../docs/adr/0043-default-text-embedding-model.md):
`hotchpotch/bekko-embedding-v1-a8m` at revision
`c721113d59a1d91b447450324f51c4b3332c924a` (MIT), deployed as the official
mixed-precision ONNX graph with in-graph mean pooling and L2 normalization on
the CPU provider.

This directory is the offline half only. The weights (424 MB fp32 reference,
130 MB deployed graph, 34 MB tokenizer, 18 MB parity dataset) stay outside every
Git worktree, per the WP-0.6 safety rules; what is committed here is the
candidate recipe, the emitted Model Manifest v1, the 16-record load-check parity
file, and the licence bundle.

| File | What it is |
|---|---|
| `candidate.json` | the `tools/model-export` candidate spec (manifest v1 fields, pooling, tokenizer, parity thresholds) |
| `candidate_models.py` | the stage bundle factory (`build_bekko_a8m`) the export reads |
| `model.json` | the emitted Model Manifest v1, byte-identical to `emit-manifest --load-check-records 16` over a model directory that holds only the deployed graph, plus the last field, `usual_cosine_range` |
| `parity_text.jsonl` | the 16-record parity-on-load check (8 query + 8 passage), a deterministic prefix of the full 1,100-record Stage B evidence |
| `license.json`, `LICENSE.txt`, `NOTICE.txt` | the ADR-0022 licence bundle the manifest declares |
| `pack.json` | where the publish runner gets each file of the provisioned pack: a committed file, or a pinned upstream download with its SHA-256 (D-0156) |

## Pinned digests

| Artifact | Bytes | SHA-256 |
|---|---:|---|
| `model.json` | 3,132 | `096d1af9b0244ed2c9ecba1a1ae93f5ae3163eba91c5121d69a2969afa04ae0d` |
| `parity_text.jsonl` | 200,464 | `4677bfcd5a37792c3a1d6cda78d3f4e723253b2e5581a701279bd5e67e4bc537` |
| `tokenizer.json` (`c721113d`) | 34,363,442 | `8bd47075711f75a143d1b78e01a41cc65c1c591b00d3cfeffc23db07adce1392` |
| `text_published_mixed.onnx` (deployed) | 130,099,924 | `5f9c543bc1ca125809c7f17e7b0a1a8e9cb7905390aeef0f533c04590982a4f8` |
| `text_fp32.onnx` (parity reference, not shipped) | 424,008,593 | `2c3318f734c56d4bc815429db4ef956493e4ec64097453f10309bf2964dffc4f` |
| `LICENSE.txt` | 1,096 | `94af252942125f04103b40da569d72443f3addf5f331f1fea9fa95dcbf5ddf67` |
| `NOTICE.txt` | 732 | `11ce12f951143114cef90e0c4674ce221c5831714abe6818549518fc340d5c83` |

`text_published_mixed.onnx` is the upstream repository's published ONNX export
at the pinned revision with the manifest's mean-pooling and L2-normalization
nodes appended by `wrap_published.py` (Stage B). No weight or encoder
arithmetic changes, so the graph is the official variant the Stage B parity
check measured (mean cosine 0.9999, Recall@100 0.9885 against its own fp32
reference).

The manifest declares **one** variant, the deployed graph. The fp32 reference
graph (`text_fp32.onnx`, 424,008,593 B, SHA-256
`2c3318f734c56d4bc815429db4ef956493e4ec64097453f10309bf2964dffc4f`) is the
bake-off reference the parity report measured against; it stays in the external
model directory and is not part of the pack. Two reasons: 424 MB of reference
weights would triple the pack and break D2, and `seeky-infer` preflights the
*first declared* variant before selecting one
(`crates/seeky-infer/src/runtime.rs`, `verify_component_files(… variants[0])`),
so a declared-but-absent fp32 variant would make the pack unloadable. Emitting
the manifest from a directory that holds only the deployed graph is what keeps
the declaration truthful — the engine loaded and served from this exact pack on
`sdc-smoke` dev (B1 report §2.3).

`usual_cosine_range` is measured on the search of the app and not exported: the
median of the highest minus the lowest cosine of a full list, over 946 questions
([ADR-0110](../../../../docs/adr/0110-one-relevance-score.md), decision 11). It
is the only difference between the packs `c721113d` and `c721113d-r2`. Another
value is another version of the pack and nothing else: `revision` and `space_id`
stay, because with others every vector would be made again
([ADR-0133](../../../../docs/adr/0133-a-text-pack-with-the-same-model-is-renewed-by-itself.md)).

## Reproducing the pack

Everything runs offline after the pinned download, in the pinned CPU
environment, with a `--workspace` outside every Git worktree:

```powershell
$python   = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Scripts\python.exe"
$models   = "$env:LOCALAPPDATA\seeky-dev\wp26\stage-a"   # Stage A pinned weights
$workspace= "$env:LOCALAPPDATA\seeky-dev\wp212"
$env:PYTHONPATH = "tools/model-export/src"
$env:SEEKY_STAGE_B_MODELS = $models
$env:HF_HUB_OFFLINE = "1"

# 1. Export the fp32 reference graph from the pinned weights.
python -m seeky_model_export.cli --workspace $workspace export `
    --spec tools/model-export/recipes/bekko-a8m/candidate.json `
    --out $workspace/models/bekko-a8m

# 2. Add the deployed official graph, wrapped with the manifest's pooling.
python docs/benchmarks/results/2026-11-28-embedding-bakeoff/stage-b/wrap_published.py `
    --source "$workspace/published/bekko-a8m-published-default.onnx" --pooling mean `
    --out $workspace/models/bekko-a8m/text.published_mixed.onnx

# 3. Tokenizer + fp32 reference vectors + parity (methodology 8.4).
python docs/benchmarks/results/2026-11-28-embedding-bakeoff/stage-b/make_parity_dataset.py `
    --dataset bench/datasets/mldr-pt/data --out $workspace/parity/mldr-pt.dev.json
python -m seeky_model_export.cli --workspace $workspace parity `
    --model-dir $workspace/models/bekko-a8m `
    --dataset $workspace/parity/mldr-pt.dev.json

# 4. The manifest this directory commits: emit from a directory that holds the
#    deployed graph only (see above for why the fp32 reference is not declared).
$emit = "$workspace/models/bekko-a8m-deployed"
New-Item -ItemType Directory -Force -Path $emit | Out-Null
Copy-Item "$workspace/models/bekko-a8m/candidate.json","$workspace/models/bekko-a8m/candidate_models.py",
          "$workspace/models/bekko-a8m/tokenizer.json",
          "$workspace/models/bekko-a8m/parity.json","$workspace/models/bekko-a8m/parity-text.jsonl",
          "$workspace/models/bekko-a8m/export-provenance.json",
          "$workspace/models/bekko-a8m/text.published_mixed.onnx" $emit
python -m seeky_model_export.cli --workspace $workspace emit-manifest `
    --model-dir $emit `
    --parity-report "$emit/parity.json" `
    --license-dir tools/model-export/recipes/bekko-a8m `
    --out $workspace/manifests/bekko-a8m --load-check-records 16
```

Step 4 is what produced the committed `model.json`: the same inputs emit the
same bytes (asserted by `tests/test_bekko_a8m_recipe.py`). The full
`parity.json` report and the full `parity-text.jsonl` stay in the external model
directory as bake-off evidence; only the 16-record load check is deployed,
because `seeky-infer` encodes every record parity-on-load before it answers a
semantic query (B0 §3 item 2, D-0102).

## What ships in the pack

The provisioned asset (`embed/bekko-a8m/c721113d-r2`, SPEC-0013) carries
`model.json`, `tokenizer.json`, `text_published_mixed.onnx`,
`parity_text.jsonl`, `LICENSE.txt` and `NOTICE.txt` — 164.67 MB decimal. The
fp32 reference graph is bake-off evidence and is not part of the pack. The ONNX
Runtime CPU runtime is a separate asset (14,877,304 B); the pair is 179.5 MB,
51 % of D2 (ADR-0037).

Publishing is a maintainer action and there is no key or bucket step
([ADR-0042](../../../../docs/adr/0042-pinned-asset-manifest-on-github-releases.md)):
the publish workflow first rebuilds the pack on the runner from `pack.json`
(`python -m seeky_model_export.stage_pack`, D-0156). It copies the committed
files, downloads `tokenizer.json` and the vendor `onnx/model.onnx` at the
pinned revision, checks their SHA-256, appends the pooling with
`seeky_model_export.wrap_published`, and refuses any file whose bytes differ
from the manifest. It then hashes and uploads each file to a *draft*
`assets-<manifest_id>` GitHub release with the repository's `GITHUB_TOKEN`,
re-downloads and re-hashes them, and writes the manifest for the PR that names
this pack; the maintainer publishes the draft release and merges that PR. Assets are
fetched as `<source>/<sha256>` and verified by hash. Nothing in this directory
creates, signs, or uploads an artifact.
