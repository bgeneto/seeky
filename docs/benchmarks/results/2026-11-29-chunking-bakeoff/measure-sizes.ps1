# WP-2.10 chunk-size and real-token measurement.
#
# `chunk_sizes` writes per-plan statistics and a chunk dump; measure-tokens.py
# counts real tokens with the WP-2.6 finalist tokenizers. Tokenizers and weights
# live outside every Git worktree (%LOCALAPPDATA%\seeky-dev\wp26\stage-a\models);
# the dump is scratch data and is deleted afterwards.
#
# Requires the release example and the development Python environment:
#   cargo build --release -p seeky-extract --example chunk_sizes

param(
    [string]$Repo = (Resolve-Path "$PSScriptRoot\..\..\..\..").Path,
    [string]$Example = "$env:CARGO_TARGET_DIR\release\examples\chunk_sizes.exe",
    [string]$Python = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Scripts\python.exe",
    [string]$Models = "$env:LOCALAPPDATA\seeky-dev\wp26\stage-a\models",
    [string]$Scratch = "$env:TEMP\seeky-wp210\dump",
    [string]$Out = "$PSScriptRoot\sizes"
)

$ErrorActionPreference = "Stop"
Set-Location $Repo
New-Item -ItemType Directory -Force -Path $Out, $Scratch | Out-Null

$tokenizers = @(
    "e5-small=$Models\e5-small\tokenizer.json",
    "granite-97m-r2=$Models\granite-97m-r2\tokenizer.json",
    "bekko-a8m=$Models\bekko-a8m\tokenizer.json"
)

$plans = @(
    "chars,chars=1200,overlap=200",
    "token,target=128,overlap=0",
    "token,target=128,overlap=32",
    "token,target=256,overlap=0",
    "token,target=256,overlap=32",
    "token,target=384,overlap=0",
    "token,target=384,overlap=0,header=1",
    "token,target=384,overlap=64",
    "structure,target=128,overlap=32,min=24",
    "structure,target=256,overlap=32,min=24",
    "structure,target=384,overlap=48,min=24",
    "structure,target=384,overlap=48,min=24,header=0",
    "structure,target=512,overlap=64,min=24"
)

function Invoke-Corpus {
    param([string]$Label, [string]$Corpus, [int]$Limit, [string[]]$PlanList)
    $dump = Join-Path $Scratch $Label
    Remove-Item -Recurse -Force $dump -ErrorAction SilentlyContinue
    $arguments = @("--label", $Label, "--corpus", $Corpus, "--limit", "$Limit",
        "--dump", $dump, "--out", "$Out/$Label.json")
    foreach ($plan in $PlanList) { $arguments += @("--plan", $plan) }
    & $Example @arguments
    if ($LASTEXITCODE -ne 0) { throw "chunk_sizes $Label failed with $LASTEXITCODE" }

    $tokenArguments = @("$PSScriptRoot\measure-tokens.py", "--dump", $dump, "--label", $Label,
        "--max", "512", "--out", "$Out/$Label-tokens.json")
    foreach ($tokenizer in $tokenizers) { $tokenArguments += @("--tokenizer", $tokenizer) }
    & $Python @tokenArguments
    if ($LASTEXITCODE -ne 0) { throw "measure-tokens $Label failed with $LASTEXITCODE" }
    Remove-Item -Recurse -Force $dump
}

# The deployed chunker is the baseline row for every corpus.
Invoke-Corpus -Label mldr-pt-legacy -Corpus "bench/datasets/mldr-pt/data/files" -Limit 600 -PlanList @("legacy")
Invoke-Corpus -Label mldr-pt -Corpus "bench/datasets/mldr-pt/data/files" -Limit 600 -PlanList $plans
Invoke-Corpus -Label sdc-smoke-legacy -Corpus "bench/corpora/sdc/sdc-smoke/files/documents" -Limit 400 -PlanList @("legacy")
Invoke-Corpus -Label sdc-smoke -Corpus "bench/corpora/sdc/sdc-smoke/files/documents" -Limit 400 -PlanList $plans

Write-Host "wrote $Out"
