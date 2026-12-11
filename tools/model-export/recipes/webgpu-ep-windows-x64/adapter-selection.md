# Build the adapter-aware Windows WebGPU pack

The original 0.6.0 Windows wheel remains available for Automatic mode.
The Windows pack `0.6.0-seeky.2` targets ONNX Runtime commit
`2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff`. Use a clean source checkout and
build the patched plugin with Dawn's Windows D3D12 backend. Physical
selection is independent of accelerated weight loading.

`pack.json` in this directory stages the original stock 0.6.0 wheel asset;
the patched `0.6.0-seeky.2` asset is built from the patched source below
and staged at its manifest path. Do not use `pack.json` for the patched
pack.

From the Seeky checkout with the exact ORT source available:

```powershell
$env:SEEKY_ORT_WEBGPU_SOURCE = '<clean ORT checkout>'
python tools/model-export/tests/test_webgpu_adapter_patch.py
$recipe = Resolve-Path tools/model-export/recipes/webgpu-ep-windows-x64
git -C $env:SEEKY_ORT_WEBGPU_SOURCE apply (Join-Path $recipe 'select-physical-adapter.patch') (Join-Path $recipe 'use-pinned-dxc.patch')
```

Configure the pinned ORT WebGPU build in Release mode with Visual Studio
2022 x64 and the Dawn D3D12 backend enabled.

```powershell
$build = '<build directory>'
python (Join-Path $env:SEEKY_ORT_WEBGPU_SOURCE 'tools/ci_build/build.py') `
  --build_dir $build --config Release --update --skip_tests `
  --cmake_generator 'Visual Studio 17 2022' --use_webgpu shared_lib `
  --use_dawn_agility_sdk --no_telemetry `
  --cmake_extra_defines onnxruntime_ENABLE_DAWN_BACKEND_D3D12=ON
cmake --build (Join-Path $build 'Release') --config Release `
  --target onnxruntime_providers_webgpu --parallel
```

The DXC patch preserves Dawn's runtime loading of the packaged DLL.
Stage the built plugin and the two `D3D12/` DLLs copied into the build
output by Dawn. Use the DXC DLL, MIT license and third-party notices pinned
by the stock wheel recipe in `pack.json`, and use
`ADAPTER-SELECTION-NOTICE.txt` as `SEEKY-NOTICE.txt`. Keep all seven files
together. `SEEKY_WEBGPU_LIB` points development tests at the staged plugin.

Validate both choices and the CPU-only and Automatic paths on the same
dual-GPU host. The native plugin rejects a requested adapter if its actual
D3D12 LUID differs. Independently confirm the benchmark device with OS GPU
activity. Stage the files at their manifest paths and use `seeky-publish`
to upload and verify them before releasing the app with the new embedded
manifest (ADR-0042).
