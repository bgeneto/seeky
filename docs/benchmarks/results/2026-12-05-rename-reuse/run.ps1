# Plan 2026-12-05-deleted-file-cache-and-rename-reuse harness: I5 through the
# watcher batch path (rename, move, folder rename), delete-then-paste inside
# the cache grace period, and a store-size churn across the orphan sweep.
#
# Usage, from the workspace root:
#   pwsh docs/benchmarks/results/2026-12-05-rename-reuse/run.ps1 `
#     -Corpus <sdc-s>/files -Sample 800
#
# The corpus is copied into the scratch data directory, so the source stays
# pristine. Raw JSONL lands in raw/r52.jsonl; no number in the report is
# edited by hand.
param(
    [string]$Corpus = "bench/corpora/sdc/sdc-s/files",
    [string]$DataDir = "",
    [int]$Sample = 800
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path "$PSScriptRoot/../../../..").Path
$corpusPath = (Resolve-Path $Corpus).Path
Set-Location $root

if (-not $DataDir) {
    $DataDir = Join-Path ([System.IO.Path]::GetTempPath()) "seeky-r52"
}
$raw = Join-Path $PSScriptRoot "raw/r52.jsonl"
New-Item -ItemType Directory -Force -Path (Split-Path $raw) | Out-Null

$env:SEEKY_R52_CORPUS = $corpusPath
$env:SEEKY_R52_DATA_DIR = $DataDir
$env:SEEKY_R52_SAMPLE = "$Sample"

$full = Join-Path ([System.IO.Path]::GetTempPath()) "seeky-r52.log"
& cargo test -p seeky-engine --test rename_reuse_r52 -- --ignored --nocapture 2>&1 |
    Tee-Object -FilePath $full |
    Where-Object { $_ -match '^\{' } |
    Tee-Object -FilePath $raw
$code = $LASTEXITCODE

if ($code -ne 0) {
    Get-Content $full | Select-Object -Last 40
    exit $code
}

Write-Output "raw output: $raw"
