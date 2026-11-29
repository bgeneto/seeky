# WP-2.10 chunk-size and real-token measurement: one pass per corpus over every
# plan and every WP-2.6 finalist tokenizer.
#
# Tokenizers and weights live outside every Git worktree
# (%LOCALAPPDATA%\seeky-dev\wp26\stage-a\models); nothing is copied in.
#
# Requires the release example:
#   cargo build --release -p seeky-extract --example chunk_sizes

param(
    [string]$Repo = (Resolve-Path "$PSScriptRoot\..\..\..\..").Path,
    [string]$Example = "$env:CARGO_TARGET_DIR\release\examples\chunk_sizes.exe",
    [string]$Models = "$env:LOCALAPPDATA\seeky-dev\wp26\stage-a\models",
    [string]$Out = "$PSScriptRoot\sizes"
)

$ErrorActionPreference = "Stop"
Set-Location $Repo
New-Item -ItemType Directory -Force -Path $Out | Out-Null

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

function Invoke-Sizes {
    param([string]$Label, [string]$Corpus, [int]$Limit, [string]$File)
    $arguments = @("--label", $Label, "--corpus", $Corpus, "--limit", "$Limit", "--out", $File)
    foreach ($plan in $plans) { $arguments += @("--plan", $plan) }
    foreach ($tokenizer in $tokenizers) { $arguments += @("--tokenizer", $tokenizer) }
    & $Example @arguments
    if ($LASTEXITCODE -ne 0) { throw "chunk_sizes $Label failed with $LASTEXITCODE" }
}

# `legacy` is not a profile here: the deployed chunker is reached through the
# empty plan marker the example understands, so keep it separate.
& $Example --label mldr-pt-legacy --corpus "bench/datasets/mldr-pt/data/files" --limit 600 `
    --plan legacy --out "$Out/mldr-pt-legacy.json" `
    --tokenizer $tokenizers[0] --tokenizer $tokenizers[1] --tokenizer $tokenizers[2]
Invoke-Sizes -Label mldr-pt -Corpus "bench/datasets/mldr-pt/data/files" -Limit 600 -File "$Out/mldr-pt.json"

& $Example --label sdc-smoke-legacy --corpus "bench/corpora/sdc/sdc-smoke/files/documents" --limit 400 `
    --plan legacy --out "$Out/sdc-smoke-legacy.json" `
    --tokenizer $tokenizers[0] --tokenizer $tokenizers[1] --tokenizer $tokenizers[2]
Invoke-Sizes -Label sdc-smoke -Corpus "bench/corpora/sdc/sdc-smoke/files/documents" -Limit 400 -File "$Out/sdc-smoke.json"

Write-Host "wrote $Out"
