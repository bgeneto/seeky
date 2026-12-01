# `ort-windows-x64` — ONNX Runtime 1.32.0 runtime asset (Windows x64)

The recipe for the `runtime/onnxruntime/1.32.0-windows-x64` asset
(SPEC-0013-R43). `pack.json` names, for every file the manifest pins, the
pinned upstream source it is rebuilt from, so `python -m
seeky_model_export.stage_pack` can reproduce the asset byte for byte on the
publish runner (the checkout holds no binaries, AGENTS.md §7).

## Pinned upstream

| | |
|---|---|
| Package | `onnxruntime` 1.32.0 (the ONNX Runtime CPU build) |
| Wheel | `onnxruntime-1.32.0-cp312-cp312-win_amd64.whl` |
| Wheel SHA-256 | `efe7456952c243a05a53d5b8732953625144642c2f3989094277f6217f0c0c40` |
| Origin | `https://files.pythonhosted.org/packages/a9/3e/...` (pypi.org) |
| Members | `onnxruntime/capi/onnxruntime.dll`, `onnxruntime/LICENSE`, `onnxruntime/ThirdPartyNotices.txt` |
| Binding | `ort` 2.0.0-rc.15, API-31 (`Cargo.toml`) |

One CPython tag (`cp312`) is pinned on purpose: the wheel is only a transport,
and the shared library it carries is the artifact we ship. The other tags are
different wheel bytes for the same library, so pinning one keeps the recipe
reproducible.

## Why a wheel and not the release archive

The WebGPU pack recipes already fetch their plugin files from a pinned wheel on
`files.pythonhosted.org` (WP-6.8). Using the same kind of origin for the core
runtime keeps one publish path, one pinning style, and one digest that the
recipe can verify before extraction. Only the named members are extracted:
nothing else from the wheel is installed, and no Python code ships.

## Licence

MIT (the wheel's `LICENSE`), with ONNX Runtime's third-party notice list
(`ThirdPartyNotices.txt`) shipped inside the asset. ADR-0022 allows every
component in that list (MIT, Apache-2.0, BSD, MPL-2.0 unmodified);
`SEEKY-NOTICE.txt` records the summary. Those two licence files are
byte-identical to the ones the reviewed WebGPU pack already ships as `allowed`.

## Rebuilding

```bash
python -m seeky_model_export.stage_pack \
  --manifest crates/seeky-provision/manifests/stable.json \
  --recipes tools/model-export/recipes --out <staging dir>
```

`stage()` refuses a rebuilt file whose size or SHA-256 differs from the
manifest pin, so a changed upstream release fails the publish instead of
shipping unpinned bytes.
