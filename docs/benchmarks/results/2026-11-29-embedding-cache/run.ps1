# WP-3.3 embedding-cache harness (I5 and the cache-hit-rate report).
#
# Usage, from the workspace root:
#   pwsh docs/benchmarks/results/2026-11-29-embedding-cache/run.ps1 `
#     -Corpus <sdc-s>/files -Sample 800 -Copies 400
#
# The corpus is copied into the scratch data directory, so the repository's
# benchmark files are never modified and the source stays pristine across runs.
# Raw JSONL lands in raw/i5.jsonl. No number in the report is edited by hand:
# summarize.ps1 derives its table from this file.
param(
    [string]$Corpus = "bench/corpora/sdc/sdc-s/files",
    [string]$DataDir = "",
    [int]$Sample = 800,
    [int]$Copies = 400,
    [int]$Edits = 5
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path "$PSScriptRoot/../../../..").Path
Set-Location $root

if (-not $DataDir) {
    $DataDir = Join-Path ([System.IO.Path]::GetTempPath()) "seeky-wp33-i5"
}
$raw = Join-Path $PSScriptRoot "raw/i5.jsonl"
New-Item -ItemType Directory -Force -Path (Split-Path $raw) | Out-Null

$env:CARGO_TARGET_DIR = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root "target" }
$env:SEEKY_I5_CORPUS = (Resolve-Path $Corpus).Path
$env:SEEKY_I5_DATA_DIR = $DataDir
$env:SEEKY_I5_SAMPLE = "$Sample"
$env:SEEKY_I5_COPIES = "$Copies"
$env:SEEKY_I5_EDITS = "$Edits"

$full = Join-Path ([System.IO.Path]::GetTempPath()) "seeky-wp33-i5.log"
& cargo test -p seeky-engine --test embedding_cache_i5 -- --ignored --nocapture 2>&1 |
    Tee-Object -FilePath $full |
    Where-Object { $_ -match '^\{' } |
    Tee-Object -FilePath $raw
$code = $LASTEXITCODE

if ($code -ne 0) {
    Get-Content $full | Select-Object -Last 40
    exit $code
}

Write-Output "raw output: $raw"
