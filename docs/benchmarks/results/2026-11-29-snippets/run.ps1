# Rebuild and run the WP-4.10 snippet bake-off harness.
#
# The harness is committed as `bakeoff.rs` but is not part of the workspace
# build: it is compiled as a scratch crate in the temp directory so no extra
# dev-dependency enters `seeky-search` (SPEC-0001 crate boundaries).
#
# Run from anywhere:
#   pwsh -File docs/benchmarks/results/2026-11-29-snippets/run.ps1
#
# It writes the raw runs and tables beside this script. No `test` split is
# touched: the harness loads `Split::Dev` only, and no snippet model exists in
# this tree, so the challenger rows are not evaluable (see report.md).
param(
    [string]$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "../../../..")).Path,
    [string]$Output = $PSScriptRoot,
    [string]$Scratch = (Join-Path $env:TEMP "seeky-snippet-bakeoff")
)

$ErrorActionPreference = "Stop"
$repo = $RepoRoot.Replace("\", "/")

New-Item -ItemType Directory -Force -Path (Join-Path $Scratch "src") | Out-Null
Copy-Item (Join-Path $PSScriptRoot "bakeoff.rs") (Join-Path $Scratch "src/main.rs") -Force

@"
[package]
name = "seeky-snippet-bakeoff"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
seeky-core = { path = "$repo/crates/seeky-core" }
seeky-eval = { path = "$repo/crates/seeky-eval" }
seeky-search = { path = "$repo/crates/seeky-search" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
"@ | Set-Content (Join-Path $Scratch "Cargo.toml") -Encoding utf8

Push-Location $Scratch
try {
    cargo run --release -- --repo-root $RepoRoot --output $Output
}
finally {
    Pop-Location
}

# Record the exact inputs the run consumed, so the table can be re-derived from
# the same bytes. Paths are repository-relative.
$inputs = @(
    "bench/corpora/sdc/sdc-smoke/manifest.json",
    "bench/corpora/sdc/sdc-smoke/corpus.jsonl",
    "bench/corpora/sdc/sdc-smoke/passages.jsonl",
    "bench/qrels/sdc/sdc-smoke-v1/judgment-set.json",
    "bench/qrels/sdc/sdc-smoke-v1/queries.dev.jsonl",
    "bench/qrels/sdc/sdc-smoke-v1/qrels.dev.documents.jsonl",
    "bench/qrels/sdc/sdc-smoke-v1/qrels.dev.passages.jsonl",
    "docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/fts5.trec"
)
$inputs | ForEach-Object {
    $file = Join-Path $RepoRoot $_
    $hash = (Get-FileHash -Algorithm SHA256 $file).Hash.ToLower()
    "$hash  $_"
} | Set-Content (Join-Path $Output "raw/inputs.sha256") -Encoding ascii
