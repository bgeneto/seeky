# WP-3.2 two-speed gate harness (I1, I2, S5).
#
# Usage, from the workspace root:
#   pwsh docs/benchmarks/results/2026-11-29-two-speed/run.ps1 -Mode lexical
#   pwsh docs/benchmarks/results/2026-11-29-two-speed/run.ps1 -Mode model
#
# The corpus is copied into the scratch data directory, so the repository's
# benchmark files are never modified. Raw JSONL lands in raw/.
param(
    [ValidateSet("lexical", "model")]
    [string]$Mode = "lexical",
    [string]$Corpus = "bench/corpora/sdc/sdc-smoke/files",
    [string]$DataDir = "",
    [int]$Repetitions = 10
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path "$PSScriptRoot/../../../..").Path
Set-Location $root

if (-not $DataDir) {
    $DataDir = Join-Path ([System.IO.Path]::GetTempPath()) "seeky-wp32-gates-$Mode"
}
$raw = Join-Path $PSScriptRoot "raw/$Mode.jsonl"
New-Item -ItemType Directory -Force -Path (Split-Path $raw) | Out-Null

$env:CARGO_TARGET_DIR = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root "target" }
$env:SEEKY_GATE_CORPUS = (Resolve-Path $Corpus).Path
$env:SEEKY_GATE_DATA_DIR = $DataDir
$env:SEEKY_GATE_MODE = $Mode
$env:SEEKY_GATE_REPETITIONS = "$Repetitions"

$features = @()
if ($Mode -eq "model") {
    # Uses the local hw-tests manifest/ORT fixture unless SEEKY_GATE_MODEL_DIR and
    # SEEKY_GATE_ORT_LIB are set in the environment.
    $features = @("--features", "hw-tests")
}

& cargo test -p seeky-engine --test two_speed_gates @features -- --ignored --nocapture 2>&1 |
    Where-Object { $_ -match '^\{' } |
    Tee-Object -FilePath $raw

Write-Output "raw output: $raw"
