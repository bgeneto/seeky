# Rebuild and run the WP-4.8 reranker bake-off harness.
#
# The harness is committed as `bakeoff.rs` but is not part of the workspace
# build: it is compiled as a scratch crate in the temp directory so no extra
# dev-dependency enters `seeky-search` (SPEC-0001 crate boundaries).
#
# Run from anywhere:
#   pwsh -File docs/benchmarks/results/2026-11-29-reranker/run.ps1
#
# It writes the raw runs and tables beside this script. No `test` split is
# touched: the harness loads `Split::Dev` only, and no reranker model exists in
# this tree, so the quality row is the fail-open identity of R48.
param(
    [string]$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "../../../..")).Path,
    [string]$Output = $PSScriptRoot,
    [string]$Scratch = (Join-Path $env:TEMP "seeky-rerank-bakeoff")
)

$ErrorActionPreference = "Stop"
$repo = $RepoRoot.Replace("\", "/")

New-Item -ItemType Directory -Force -Path (Join-Path $Scratch "src") | Out-Null
Copy-Item (Join-Path $PSScriptRoot "bakeoff.rs") (Join-Path $Scratch "src/main.rs") -Force

@"
[package]
name = "seeky-rerank-bakeoff"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
seeky-core = { path = "$repo/crates/seeky-core" }
seeky-eval = { path = "$repo/crates/seeky-eval" }
seeky-search = { path = "$repo/crates/seeky-search" }
"@ | Set-Content (Join-Path $Scratch "Cargo.toml") -Encoding utf8

Push-Location $Scratch
try {
    cargo run --release -- --repo-root $RepoRoot --output $Output
}
finally {
    Pop-Location
}

# Record the exact inputs the run consumed, so the table can be re-derived
# from the same bytes. Paths are repository-relative.
$inputs = @(
    "bench/corpora/sdc/sdc-smoke/manifest.json",
    "bench/qrels/sdc/sdc-smoke-v1/queries.dev.jsonl",
    "bench/qrels/sdc/sdc-smoke-v1/qrels.dev.documents.jsonl",
    "docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/fts5.trec",
    "docs/benchmarks/results/2026-11-29-filename-bakeoff/raw/sql.trec"
)
$inputs | ForEach-Object {
    $file = Join-Path $RepoRoot $_
    $hash = (Get-FileHash -Algorithm SHA256 $file).Hash.ToLower()
    "$hash  $_"
} | Set-Content (Join-Path $Output "raw/inputs.sha256") -Encoding ascii
