# WP-2.10 chunking bake-off driver: index and evaluate every strategy on the
# same corpus and split, once per variant, with a fresh data directory.
#
# The chunking profile is the only difference between variants: the engine,
# extraction service, analyzer, query path, and ranking are shared, and the
# profile is read from SEEKY_CHUNK_PROFILE (unset = the deployed chunker).
#
# Requires: a clean tree (the eval records the commit), the release
# `seeky-bench`, and the prepared `mldr-pt` dataset under bench/datasets.
#
# Paths: data directories stay in <scratch> and are deleted after their size is
# recorded; only the harness artifacts land in this directory.

param(
    [string]$Repo = (Resolve-Path "$PSScriptRoot\..\..\..\..").Path,
    [string]$Bench = "$env:CARGO_TARGET_DIR\release\seeky-bench.exe",
    [string]$Scratch = "$env:TEMP\seeky-wp210",
    [string[]]$Corpora = @("mldr-pt", "sdc-smoke"),
    [string]$Only = ""
)

$ErrorActionPreference = "Stop"
Set-Location $Repo
$config = "tools/seeky-bench/configs/chunk-screen-lexical.json"
$results = "docs/benchmarks/results/2026-11-29-chunking-bakeoff"

$variants = @(
    @{ id = "legacy";                  profile = $null },
    @{ id = "chars-1200-200";          profile = "chars,chars=1200,overlap=200" },
    @{ id = "token-128-0";             profile = "token,target=128,overlap=0" },
    @{ id = "token-128-32";            profile = "token,target=128,overlap=32" },
    @{ id = "token-256-0";             profile = "token,target=256,overlap=0" },
    @{ id = "token-256-32";            profile = "token,target=256,overlap=32" },
    @{ id = "token-384-0";             profile = "token,target=384,overlap=0" },
    @{ id = "token-384-0-header";      profile = "token,target=384,overlap=0,header=1" },
    @{ id = "token-384-64";            profile = "token,target=384,overlap=64" },
    @{ id = "structure-128-32";        profile = "structure,target=128,overlap=32,min=24" },
    @{ id = "structure-256-32";        profile = "structure,target=256,overlap=32,min=24" },
    @{ id = "structure-384-48";        profile = "structure,target=384,overlap=48,min=24" },
    @{ id = "structure-384-48-nohead"; profile = "structure,target=384,overlap=48,min=24,header=0" },
    @{ id = "structure-512-64";        profile = "structure,target=512,overlap=64,min=24" }
)

New-Item -ItemType Directory -Force -Path $Scratch | Out-Null
if ($Only -ne "") {
    $wanted = $Only -split ","
    $variants = $variants | Where-Object { $wanted -contains $_.id }
    if ($variants.Count -eq 0) { throw "no variant matches $Only" }
}
$measurements = @()
$copies = @()
foreach ($corpus in $Corpora) {
    foreach ($variant in $variants) {
        $id = $variant.id
        Write-Host "== $corpus / $id"
        $data = Join-Path $Scratch "$corpus-$id"
        $indexOut = Join-Path $Scratch "$corpus-$id-index"
        $evalOut = Join-Path $Scratch "$corpus-$id-eval"
        Remove-Item -Recurse -Force $data, $indexOut, $evalOut -ErrorAction SilentlyContinue

        if ($null -eq $variant.profile) {
            Remove-Item Env:SEEKY_CHUNK_PROFILE -ErrorAction SilentlyContinue
        } else {
            $env:SEEKY_CHUNK_PROFILE = $variant.profile
        }

        $indexSeconds = (Measure-Command {
            & $Bench index --corpus $corpus --data-dir $data --config $config --output $indexOut --fresh
            if ($LASTEXITCODE -ne 0) { throw "index $corpus/$id failed with $LASTEXITCODE" }
        }).TotalSeconds
        $evalSeconds = (Measure-Command {
            & $Bench eval --corpus $corpus --split dev --config $config --data-dir $data --output $evalOut --require-clean
            if ($LASTEXITCODE -ne 0) { throw "eval $corpus/$id failed with $LASTEXITCODE" }
        }).TotalSeconds
        Remove-Item Env:SEEKY_CHUNK_PROFILE -ErrorAction SilentlyContinue

        $index = Get-Content (Join-Path $indexOut "index.json") -Raw | ConvertFrom-Json
        $bytes = (Get-ChildItem $data -Recurse -File | Measure-Object Length -Sum).Sum
        $measurements += [pscustomobject]@{
            corpus       = $corpus
            variant      = $id
            profile      = if ($null -eq $variant.profile) { "deployed" } else { $variant.profile }
            documents    = $index.counts.documents
            chunks       = $index.counts.chunks
            index_ms     = $index.timings.elapsed_ms
            chunks_s     = [math]::Round($index.counts.chunks / ($index.timings.elapsed_ms / 1000.0), 1)
            index_s      = [math]::Round($indexSeconds, 1)
            eval_s       = [math]::Round($evalSeconds, 1)
            data_bytes   = [int64]$bytes
            config_hash  = $index.config_hash
            corpus_hash  = $index.corpus_hash
        }

        # Artifacts are copied into the results tree only after every run, so
        # `--require-clean` sees an untouched working tree while measuring.
        $copies += [pscustomobject]@{
            Destination = "$results/raw/$corpus/$id"
            Source      = $indexOut
            Files       = @("index.json")
        }
        $copies += [pscustomobject]@{
            Destination = "$results/raw/$corpus/$id"
            Source      = $evalOut
            Files       = @("results.json", "run.trec", "summary.md", "config.snapshot.json", "environment.json")
        }
        Remove-Item -Recurse -Force $data
    }
}

foreach ($copy in $copies) {
    New-Item -ItemType Directory -Force -Path $copy.Destination | Out-Null
    foreach ($file in $copy.Files) {
        Copy-Item (Join-Path $copy.Source $file) $copy.Destination -Force
    }
}

Get-ChildItem $Scratch -Directory | Remove-Item -Recurse -Force

$csv = Join-Path $results "raw/measurements.csv"
$measurements | ConvertTo-Csv -NoTypeInformation | Set-Content -Encoding utf8 $csv
Write-Host "wrote $csv"
