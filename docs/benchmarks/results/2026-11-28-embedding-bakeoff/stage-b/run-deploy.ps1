# WP-2.6 Stage B: score the deployed systems with `seeky-bench bakeoff deploy`.
#
# Quality comes from `seeky-eval` over the engine's own results on the fixed dev
# slice; latency is the engine's per-query p95 and load time. The process runs
# under the H3 T1-emulated profile (run-pinned.ps1: CPUs 0-7, 12 GiB, AC/High
# Performance) so the tier claim is verifiable and every number stays labelled
# emulated. The `test` split is never opened (SPEC-0003-R21).
#
# One invocation per candidate: the engine reads the active model from
# `SEEKY_MODEL_DIR` and `verify_index` binds the index to that model, so a single
# process cannot switch manifests between candidates. Each run writes its own
# `results.json`; `assemble.py` builds the cross-candidate table and frontier.

param(
    [string[]]$Slices = @("beir-scifact"),
    [string[]]$Candidates = @("bekko-a8m", "bekko-a25m", "granite-97m-r2", "gte-multilingual-base"),
    [string]$Workspace = "$env:LOCALAPPDATA\seeky-dev\wp26b",
    [string]$Bench = "",
    [string]$OrtLib = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll",
    [string]$Config = "tools/seeky-bench/configs/b0-poc-cpu.json",
    [switch]$SkipPowerPlan
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "../../../../..")).Path
if (-not $Bench) { $Bench = Join-Path $Workspace "bin/seeky-bench.exe" }
$env:SEEKY_ORT_LIB = $OrtLib

foreach ($slice in $Slices) {
    $candidatesFile = Join-Path $Workspace "deploy/$slice.json"
    if (-not (Test-Path $candidatesFile)) { Write-Warning "no deploy candidates for $slice"; continue }
    foreach ($candidate in $Candidates) {
        $manifest = Join-Path $Workspace "manifests/$candidate"
        $dataDir = Join-Path $Workspace "index/$candidate/$slice"
        if (-not (Test-Path (Join-Path $manifest "model.json"))) { continue }
        if (-not (Test-Path (Join-Path $dataDir "index.metadata.json"))) { continue }
        $output = Join-Path $Workspace "deploy-out/$slice/$candidate"
        if (Test-Path (Join-Path $output "results.json")) { continue }
        New-Item -ItemType Directory -Force -Path $output | Out-Null
        $single = Join-Path $Workspace "deploy/$slice-$candidate.json"
        $document = Get-Content $candidatesFile -Raw | ConvertFrom-Json
        $document.candidates = @($document.candidates | Where-Object { $_.id -eq $candidate })
        if (-not $document.candidates) { continue }
        $document | ConvertTo-Json -Depth 6 | Set-Content $single
        $env:SEEKY_MODEL_DIR = $manifest
        $log = Join-Path $Workspace "deploy-out/$slice-$candidate.log"
        Write-Host "== deploy $candidate / $slice"
        $commandLine = '"' + $Bench + '" bakeoff embedder --stage deploy --candidates "' + $single +
            '" --corpus ' + $slice + ' --output "' + $output + '" --split dev --tier T1-emulated ' +
            '--cpus 0-7 --memory-limit 12884901888'
        & pwsh -NoProfile -File (Join-Path $PSScriptRoot "run-pinned.ps1") `
            -CommandLine $commandLine `
            -Log $log `
            -WorkDirectory $repo `
            -SkipPowerPlan:$SkipPowerPlan
        if ($LASTEXITCODE -ne 0) { Write-Warning "deploy $candidate/$slice failed with $LASTEXITCODE (see $log)" }
    }
}
