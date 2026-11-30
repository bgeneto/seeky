# Rebuild and run the Q1 paired-comparison harness.
#
# The harness is committed as `harness.rs` and `slice.rs` but is not part of the
# workspace build: it is compiled as a scratch crate outside the repository, so
# no dependency enters the product (SPEC-0001 crate boundaries).
#
#   pwsh -File docs/benchmarks/results/2026-11-30-q1-candidates/run.ps1 `
#     -Runs "$env:LOCALAPPDATA\seeky-dev\wp17\q1-rerun\eval" `
#     -Output "$env:LOCALAPPDATA\seeky-dev\wp17\q1-rerun\harness"
param(
    [string]$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "../../../..")).Path,
    [string]$Runs = (Join-Path $env:LOCALAPPDATA "seeky-dev\wp17\q1-rerun\eval"),
    [string]$Output = (Join-Path $env:LOCALAPPDATA "seeky-dev\wp17\q1-rerun\harness"),
    [string]$Baseline = "q1-mmr-off",
    [string]$Scratch = (Join-Path $env:TEMP "seeky-q1-candidates")
)
$ErrorActionPreference = "Stop"
$repo = $RepoRoot.Replace("\", "/")
New-Item -ItemType Directory -Force -Path (Join-Path $Scratch "src/bin") | Out-Null
New-Item -ItemType Directory -Force -Path $Output | Out-Null
Copy-Item (Join-Path $PSScriptRoot "harness.rs") (Join-Path $Scratch "src/bin/harness.rs") -Force
Copy-Item (Join-Path $PSScriptRoot "slice.rs") (Join-Path $Scratch "src/bin/slice.rs") -Force
@"
[package]
name = "seeky-q1-candidates"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
seeky-eval = { path = "$repo/crates/seeky-eval" }
"@ | Set-Content (Join-Path $Scratch "Cargo.toml") -Encoding utf8

$env:CARGO_TARGET_DIR = Join-Path $Scratch "target"
Push-Location $Scratch
try {
    cargo run --release --bin harness -- $RepoRoot $Runs $Output $Baseline
}
finally {
    Pop-Location
}
