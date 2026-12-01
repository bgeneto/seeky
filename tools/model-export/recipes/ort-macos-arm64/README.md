# `ort-macos-arm64` — ONNX Runtime 1.32.0 runtime asset (macOS arm64)

The recipe for the `runtime/onnxruntime/1.32.0-macos-arm64` asset
(SPEC-0013-R43). `pack.json` names, for every file the manifest pins, the
pinned upstream source it is rebuilt from, so `python -m
seeky_model_export.stage_pack` can reproduce the asset byte for byte on the
publish runner.

## Pinned upstream

| | |
|---|---|
| Package | `onnxruntime` 1.32.0 (the ONNX Runtime CPU build) |
| Wheel | `onnxruntime-1.32.0-cp312-cp312-macosx_14_0_arm64.whl` |
| Wheel SHA-256 | `d52510bbbcc880c13b826f7d75cdf33ac5cf0bb864d960000fc29ce73f0cb83e` |
| Origin | `https://files.pythonhosted.org/packages/6f/a4/...` (pypi.org) |
| Members | `onnxruntime/capi/libonnxruntime.1.32.0.dylib`, `onnxruntime/LICENSE`, `onnxruntime/ThirdPartyNotices.txt` |
| Binding | `ort` 2.0.0-rc.15, API-31 (`Cargo.toml`) |

The wheel member `libonnxruntime.1.32.0.dylib` is installed as
`libonnxruntime.dylib`, the name SPEC-0013 §4.9 pins and the name the engine
resolves by asset ID. `ort`'s `load-dynamic` opens the library by absolute path
with `dlopen`, which does not consult the file name, so the rename changes no
behaviour.

macOS x64 is not offered: `ort` and the macOS installer target arm64 only
(SPEC-0013 §4.9).

## Licence

MIT (the wheel's `LICENSE`), with ONNX Runtime's third-party notice list
shipped inside the asset. ADR-0022 allows every component in that list;
`SEEKY-NOTICE.txt` records the summary. Those licence files are byte-identical
to the ones the reviewed WebGPU pack already ships as `allowed`.

## Rebuilding

```bash
python -m seeky_model_export.stage_pack \
  --manifest crates/seeky-provision/manifests/stable.json \
  --recipes tools/model-export/recipes --out <staging dir>
```
