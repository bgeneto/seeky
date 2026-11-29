# WP-2.6 Stage B: measure the deployed system on the H3 T1-emulated profile.
#
# This wraps `seeky-bench perf` with tools/seeky-bench/scripts/run-t1-emulated.ps1
# (Gate H3: logical CPUs 0-7, 12 GiB job-object cap, Windows High Performance
# power plan, restored on exit). Every number it produces is *emulated*: the
# clock, memory bandwidth, and NVMe of this workstation are not a T1 laptop's.
#
# Suites: search (S2), embedding (batch-1 query latency), resources (R3, R4),
# indexing (I3, passages/s). 30 repetitions of a fixed 50-query dev set meets
# the SPEC-0003 R25 sample criterion (>= 30 repetitions).

param(
    [string[]]$Candidates = @("bekko-a8m", "bekko-a25m", "granite-97m-r2", "gte-multilingual-base"),
    [string[]]$Slices = @("mldr-pt"),
    [string]$Workspace = "$env:LOCALAPPDATA\seeky-dev\wp26b",
    [string]$Bench = "",
    [string]$OrtLib = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll",
    [string]$Config = "tools/seeky-bench/configs/b0-poc-cpu.json",
    [int]$Repetitions = 30,
    [int]$Queries = 50,
    [switch]$SkipPowerPlan
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "../../../../..")).Path
if (-not $Bench) { $Bench = Join-Path $Workspace "bin/seeky-bench.exe" }
if (-not (Test-Path $Bench)) { throw "no seeky-bench binary at $Bench" }
$env:SEEKY_ORT_LIB = $OrtLib

$heavy = Get-Process -ErrorAction SilentlyContinue | Where-Object {
    $_.ProcessName -match '^(cargo|rustc|node|python|seeky-bench)$'
}
if ($heavy) {
    $names = ($heavy | Select-Object -ExpandProperty ProcessName -Unique) -join ", "
    Write-Warning "heavy process(es) running ($names): the quiet window will not verify"
}

foreach ($candidate in $Candidates) {
    $manifest = Join-Path $Workspace "manifests/$candidate"
    if (-not (Test-Path (Join-Path $manifest "model.json"))) { continue }
    $env:SEEKY_MODEL_DIR = $manifest
    foreach ($slice in $Slices) {
        $dataDir = Join-Path $Workspace "index/$candidate/$slice"
        if (-not (Test-Path (Join-Path $dataDir "index.metadata.json"))) {
            Write-Warning "no index for $candidate/$slice; run run-index.ps1 first"
            continue
        }
        $output = Join-Path $Workspace "perf/$candidate/$slice"
        if (Test-Path (Join-Path $output "results.json")) { continue }
        Write-Host "== perf $candidate / $slice"
        & pwsh -NoProfile -File (Join-Path $repo "tools/seeky-bench/scripts/run-t1-emulated.ps1") `
            -BenchExe $Bench `
            -Corpus $slice `
            -Config (Join-Path $repo $Config) `
            -DataDir $dataDir `
            -Output $output `
            -Suite "search,embedding,resources,indexing" `
            -Stage single `
            -Repetitions $Repetitions `
            -Queries $Queries `
            -Cpus "0-7" `
            -MemoryLimitBytes 12884901888 `
            -WorkPackage "WP-2.6" `
            -Spec "SPEC-0005" `
            -SkipPowerPlan:$SkipPowerPlan
        if ($LASTEXITCODE -ne 0) { throw "perf $candidate/$slice failed with $LASTEXITCODE" }
    }
}
