# `ort-linux-x64` — ONNX Runtime 1.32.0 runtime asset (Linux x64)

The recipe for the `runtime/onnxruntime/1.32.0-linux-x64` asset
(SPEC-0013-R43). `pack.json` names, for every file the manifest pins, the
pinned upstream source it is rebuilt from, so `python -m
seeky_model_export.stage_pack` can reproduce the asset byte for byte on the
publish runner.

## Pinned upstream

| | |
|---|---|
| Package | `onnxruntime` 1.32.0 (the ONNX Runtime CPU build) |
| Wheel | `onnxruntime-1.32.0-cp312-cp312-manylinux_2_28_x86_64.whl` |
| Wheel SHA-256 | `99e1074c4b2197accd5073052a465361be17b89c093b8ffb6e6bd8f986c52df8` |
| Origin | `https://files.pythonhosted.org/packages/a3/81/...` (pypi.org) |
| Members | `onnxruntime/capi/libonnxruntime.so.1.32.0`, `onnxruntime/LICENSE`, `onnxruntime/ThirdPartyNotices.txt` |
| Binding | `ort` 2.0.0-rc.15, API-31 (`Cargo.toml`) |

The wheel member `libonnxruntime.so.1.32.0` is installed as
`libonnxruntime.so`, the name SPEC-0013 §4.9 pins and the name the engine
resolves by asset ID. `ort`'s `load-dynamic` opens the library by absolute path
with `dlopen`, which does not consult the file name, so the rename changes no
behaviour.

The wheel also carries `onnxruntime_providers_shared.so`. This asset does not
ship it: the CPU runtime does not need it, and SPEC-0013 §4.9 names one core
library per platform. If the WP-5.11 WebGPU gate shows the plugin needs it on
Linux, it becomes a `runtime_auxiliary` file of the WebGPU pack in that WP, not
a second core runtime (SPEC-0013-R43).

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
