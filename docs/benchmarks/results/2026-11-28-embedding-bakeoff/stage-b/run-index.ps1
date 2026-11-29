# WP-2.6 Stage B: build the deployed index for each finalist and dev slice.
#
# The engine embeds through the emitted Model Manifest (SEEKY_MODEL_DIR) with
# the pinned ONNX Runtime (`SEEKY_ORT_LIB`); the manifest's parity decision picks
# the variant, so the deployed graph is the smallest one that passed Stage B
# parity. One index per (candidate, slice); `run-perf.ps1` measures cost on it
# and `run-deploy.ps1` scores it.

param(
    [string[]]$Candidates = @("bekko-a8m", "bekko-a25m", "granite-97m-r2", "gte-multilingual-base"),
    [string[]]$Slices = @("mldr-pt", "beir-scifact"),
    [string]$Workspace = "$env:LOCALAPPDATA\seeky-dev\wp26b",
    [string]$Repo = "",
    [string]$Bench = "",
    [string]$OrtLib = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll",
    [string]$Config = "tools/seeky-bench/configs/b0-poc-cpu.json",
    [switch]$Force
)

$ErrorActionPreference = "Stop"
if (-not $Repo) { $Repo = (Resolve-Path (Join-Path $PSScriptRoot "../../../../..")).Path }
if (-not $Bench) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Repo "target" }
    $Bench = Join-Path $target "release/seeky-bench.exe"
}
if (-not (Test-Path $Bench)) { throw "build seeky-bench first: cargo build --release -p seeky-bench" }
$env:SEEKY_ORT_LIB = $OrtLib

foreach ($candidate in $Candidates) {
    $manifest = Join-Path $Workspace "manifests/$candidate"
    if (-not (Test-Path (Join-Path $manifest "model.json"))) {
        Write-Warning "$candidate has no emitted manifest; skipping"
        continue
    }
    $env:SEEKY_MODEL_DIR = $manifest
    foreach ($slice in $Slices) {
        $dataDir = Join-Path $Workspace "index/$candidate/$slice"
        $output = Join-Path $Workspace "index-out/$candidate/$slice"
        if ((Test-Path (Join-Path $dataDir "index.metadata.json")) -and -not $Force) { continue }
        if ((Test-Path $dataDir) -and -not (Test-Path (Join-Path $dataDir "index.metadata.json"))) {
            # A failed run leaves a nonempty directory without index metadata.
            Remove-Item $dataDir -Recurse -Force
        }
        New-Item -ItemType Directory -Force -Path $output | Out-Null
        Write-Host "== index $candidate / $slice"
        & $Bench index --corpus $slice --data-dir $dataDir --config $Config --output $output --fresh
        if ($LASTEXITCODE -ne 0) { throw "index $candidate/$slice failed with $LASTEXITCODE" }
        $meta = Get-Content (Join-Path $output "index.json") -Raw | ConvertFrom-Json
        Write-Host ("   {0:N1}s, {1} documents, {2} chunks" -f
            ($meta.timings.elapsed_ms / 1000.0), $meta.counts.documents, $meta.counts.chunks)
    }
}
