# WP-2.6 Stage C / WP-2.10 Stage B-C driver.
#
# This script is the committed, runnable form of the commands in README.md. It
# never invents a number: every output is written by `seeky-bench`,
# `seeky-eval`, or `model-export`. Run `-Stage plan` first; it prints every
# command with resolved paths and changes nothing.
#
# ADR-0047: release 1.0 decides on the full `sdc-v2` **dev** split. The `test`
# split stays sealed, `test_exposure` stays unexposed, and no 1.0 runbook here
# opens it. `bakeoff` names the judgment set explicitly (b0ac63b), and this
# driver guards that the resolved set is `sdc-v2`.

[CmdletBinding()]
param(
    [ValidateSet("plan", "index", "dev", "deploy", "chunking", "all")]
    [string]$Stage = "plan",

    [string]$Workspace = "$env:LOCALAPPDATA\seeky-dev\wp26c",
    [string]$SdcBenchRoot = "",
    [string]$Repo = "",
    [string]$Bench = "",
    [string]$OrtLib = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll",
    [string]$Config = "docs\benchmarks\results\2026-11-30-embedding-stage-c\configs\stage-c-cpu.json",
    [string]$ManifestRoot = "",
    [string[]]$Candidates = @("bekko-a8m", "bekko-a25m", "granite-97m-r2"),
    [string]$JudgmentSet = "sdc-v2",
    [string]$ChunkModel = "bekko-a8m",
    [string]$Tier = "T1-emulated",
    [string]$Cpus = "0-7",
    [string]$MemoryLimit = "12884901888",
    [int]$Limit = 100
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

if (-not $Repo) {
    $Repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..\..")).Path
}
if (-not $Bench) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Repo "target" }
    $Bench = Join-Path $target "release/seeky-bench.exe"
}
if (-not $ManifestRoot) { $ManifestRoot = Join-Path $Workspace "manifests" }
if (-not $SdcBenchRoot) { $SdcBenchRoot = Join-Path $Workspace "bench-root" }
$configPath = if ([System.IO.Path]::IsPathRooted($Config)) { $Config } else { Join-Path $Repo $Config }
$Config = (Resolve-Path $configPath).Path
$ConfigRel = $Config.Substring($Repo.Length + 1).Replace('\', '/')

function Get-IndexDir([string]$Candidate) {
    return (Join-Path $Workspace "index\$Candidate\sdc-s")
}

function Get-JudgmentArgs {
    if ($JudgmentSet -ne "sdc-v2") {
        throw "Stage C decides on the published sdc-v2 judgments; -JudgmentSet is '$JudgmentSet'. Use sdc-v2."
    }
    return @("--judgment-set", $JudgmentSet)
}

function New-DeployDocument([string]$Candidate) {
    $manifestDir = Join-Path $ManifestRoot $Candidate
    $modelPath = Join-Path $manifestDir "model.json"
    if (-not (Test-Path $modelPath)) { throw "No emitted manifest for $Candidate under $manifestDir" }
    $manifest = Get-Content $modelPath -Raw | ConvertFrom-Json
    $component = $manifest.components | Where-Object { $_.modality -eq "text" } | Select-Object -First 1
    if ($null -eq $component) { throw "$Candidate has no text component" }
    $variants = @($component.variants | Where-Object { $_.parity_group })
    if ($variants.Count -eq 0) { throw "$Candidate has no parity-passing variant" }
    $variant = $variants |
        Sort-Object { (($_.files | Measure-Object -Property bytes -Sum).Sum) } |
        Select-Object -First 1
    $modelBytes = (($variant.files | Measure-Object -Property bytes -Sum).Sum) +
        (($component.tokenizer.files | Measure-Object -Property bytes -Sum).Sum)
    $runtimeBytes = 0
    foreach ($name in "onnxruntime.dll", "onnxruntime_providers_shared.dll") {
        $path = Join-Path (Split-Path $OrtLib) $name
        if (Test-Path $path) { $runtimeBytes += (Get-Item $path).Length }
    }
    $document = [ordered]@{
        schema_version = 1
        area = "embedder"
        corpus = "sdc-s"
        split = "dev"
        limit = $Limit
        candidates = @([ordered]@{
            id = $Candidate
            revision = $manifest.revision
            variant = $variant.variant_id
            engine = "seeky-ort-cpu"
            new_engine = $false
            integration_cost = "none: ONNX Runtime CPU via seeky-infer"
            coverage = "Windows x64, Linux x64, macOS ARM64 (CPU); NPU unmeasured"
            model_bytes = $modelBytes
            runtime_bytes = $runtimeBytes
            config = $Config
            data_dir = (Get-IndexDir $Candidate)
        })
    }
    $path = Join-Path $Workspace "deploy\$Candidate.json"
    New-Item -ItemType Directory -Force -Path (Split-Path $path) | Out-Null
    $document | ConvertTo-Json -Depth 6 | Set-Content -Path $path -Encoding utf8
    return $path
}

function Get-ChunkingArms {
    $path = Join-Path $PSScriptRoot "chunking-candidates.json"
    if (-not (Test-Path $path)) { throw "No chunking candidate pair at $path" }
    $arms = @((Get-Content $path -Raw | ConvertFrom-Json).candidates)
    if ($arms.Count -ne 2) { throw "chunking-candidates.json must hold exactly two arms" }
    return $arms
}

function Write-Plan([string]$Candidate) {
    $manifest = Join-Path $ManifestRoot $Candidate
    $dataDir = Get-IndexDir $Candidate
    $deployDoc = Join-Path $Workspace "deploy\$Candidate.json"
    Write-Host "== $Candidate"
    Write-Host "  SEEKY_MODEL_DIR=$manifest"
    Write-Host "  index    -> $dataDir"
    Write-Host "  dev      -> eval --corpus sdc-s --split dev --judgment-set $JudgmentSet --config $ConfigRel --data-dir $dataDir --output <ws>\dev-out\$Candidate"
    Write-Host "  deploy   -> bakeoff embedder --stage deploy --candidates $deployDoc --corpus sdc-s --split dev --judgment-set $JudgmentSet --tier $Tier --cpus $Cpus --memory-limit $MemoryLimit --output <ws>\deploy-out\$Candidate"
}

switch ($Stage) {
    "plan" {
        Write-Warning "plan only: nothing is executed and no number is claimed."
        Write-Warning "ADR-0047: Stage C decides on sdc-v2 dev; the test split is sealed and no command here opens it."
        if ($JudgmentSet -ne "sdc-v2") {
            Write-Warning "Stage C runs sdc-v2; -JudgmentSet is '$JudgmentSet' and every measurement stage will refuse."
        }
        foreach ($candidate in $Candidates) { Write-Plan $candidate }
        foreach ($arm in Get-ChunkingArms) {
            Write-Host "== chunking $($arm.id) ($($arm.role))"
            Write-Host "  SEEKY_CHUNK_PROFILE=$($arm.profile)"
            Write-Host "  index    -> <ws>\index-chunk\$($arm.id)\sdc-s"
            Write-Host "  eval     -> <ws>\chunk-dev\$($arm.id)"
        }
        Write-Host "  compare  -> <ws>\chunk-compare-structure-384-48-vs-structure-256-32"
        break
    }

    "index" {
        if (-not (Test-Path $Bench)) { throw "build seeky-bench first: cargo build --release -p seeky-bench" }
        $env:SEEKY_BENCH_ROOT = $SdcBenchRoot
        $env:SEEKY_ORT_LIB = $OrtLib
        foreach ($candidate in $Candidates) {
            $manifest = Join-Path $ManifestRoot $candidate
            if (-not (Test-Path (Join-Path $manifest "model.json"))) {
                throw "No emitted manifest for $candidate under $manifest"
            }
            $dataDir = Get-IndexDir $candidate
            $out = Join-Path $Workspace "index-out\$candidate\sdc-s"
            New-Item -ItemType Directory -Force -Path $out | Out-Null
            $env:SEEKY_MODEL_DIR = $manifest
            Write-Host "== index $candidate"
            & $Bench index --corpus sdc-s --config $Config --data-dir $dataDir --output $out --fresh
            if ($LASTEXITCODE -ne 0) { throw "index $candidate failed with $LASTEXITCODE" }
        }
        break
    }

    "dev" {
        # Quality-only dev pass. `bakeoff deploy` in the next stage adds the
        # Pareto and deployment-cost tables.
        $judgmentArgs = Get-JudgmentArgs
        if (-not (Test-Path $Bench)) { throw "build seeky-bench first: cargo build --release -p seeky-bench" }
        $env:SEEKY_BENCH_ROOT = $SdcBenchRoot
        $env:SEEKY_ORT_LIB = $OrtLib
        foreach ($candidate in $Candidates) {
            $env:SEEKY_MODEL_DIR = Join-Path $ManifestRoot $candidate
            $out = Join-Path $Workspace "dev-out\$candidate"
            Write-Host "== dev $candidate"
            & $Bench eval --corpus sdc-s --split dev --config $Config `
                --data-dir (Get-IndexDir $candidate) --output $out `
                --system-id $candidate --limit $Limit @judgmentArgs
            if ($LASTEXITCODE -ne 0) { throw "eval $candidate failed with $LASTEXITCODE" }
        }
        if ($Candidates.Length -gt 1) {
            for ($index = 1; $index -lt $Candidates.Length; $index++) {
                $candidate = $Candidates[$index]
                $comparison = Join-Path $Workspace ("compare-{0}-vs-{1}" -f $Candidates[0], $candidate)
                Write-Host "== compare $($Candidates[0]) vs $candidate"
                & $Bench compare --baseline (Join-Path $Workspace "dev-out\$($Candidates[0])\results.json") `
                    --candidate (Join-Path $Workspace "dev-out\$candidate\results.json") `
                    --output $comparison --seed seeky-eval-v1
                if ($LASTEXITCODE -ne 0) { throw "compare $candidate failed with $LASTEXITCODE" }
            }
        }
        break
    }

    "deploy" {
        # The 1.0 Stage C run: deployed quality + cost on sdc-v2 dev.
        $judgmentArgs = Get-JudgmentArgs
        if (-not (Test-Path $Bench)) { throw "build seeky-bench first: cargo build --release -p seeky-bench" }
        $env:SEEKY_BENCH_ROOT = $SdcBenchRoot
        $env:SEEKY_ORT_LIB = $OrtLib
        foreach ($candidate in $Candidates) {
            $document = New-DeployDocument $candidate
            $env:SEEKY_MODEL_DIR = Join-Path $ManifestRoot $candidate
            $out = Join-Path $Workspace "deploy-out\$candidate"
            New-Item -ItemType Directory -Force -Path $out | Out-Null
            $arguments = @("bakeoff", "embedder", "--stage", "deploy", "--candidates", $document,
                "--corpus", "sdc-s", "--split", "dev", "--tier", $Tier, "--cpus", $Cpus,
                "--memory-limit", $MemoryLimit, "--output", $out) + $judgmentArgs
            Write-Host "== deploy $candidate"
            & $Bench @arguments
            if ($LASTEXITCODE -ne 0) { throw "deploy $candidate failed with $LASTEXITCODE" }
        }
        break
    }

    "chunking" {
        # WP-2.10 Stage B: price the code-default 384/48 against the ADR-0033
        # target 256/32 with the deployed embedder, on dev only. The profile is
        # a per-process benchmark override, so every index/eval is a fresh
        # process with SEEKY_CHUNK_PROFILE set. No default changes here.
        $judgmentArgs = Get-JudgmentArgs
        if (-not (Test-Path $Bench)) { throw "build seeky-bench first: cargo build --release -p seeky-bench" }
        $env:SEEKY_BENCH_ROOT = $SdcBenchRoot
        $env:SEEKY_ORT_LIB = $OrtLib
        $env:SEEKY_MODEL_DIR = Join-Path $ManifestRoot $ChunkModel
        $arms = Get-ChunkingArms
        try {
            foreach ($arm in $arms) {
                $env:SEEKY_CHUNK_PROFILE = $arm.profile
                $dataDir = Join-Path $Workspace "index-chunk\$($arm.id)\sdc-s"
                $indexOut = Join-Path $Workspace "index-chunk-out\$($arm.id)\sdc-s"
                New-Item -ItemType Directory -Force -Path $indexOut | Out-Null
                Write-Host "== index chunking $($arm.id): $($arm.profile)"
                & $Bench index --corpus sdc-s --config $Config --data-dir $dataDir --output $indexOut --fresh
                if ($LASTEXITCODE -ne 0) { throw "index chunking $($arm.id) failed with $LASTEXITCODE" }
                $out = Join-Path $Workspace "chunk-dev\$($arm.id)"
                Write-Host "== eval chunking $($arm.id)"
                & $Bench eval --corpus sdc-s --split dev --config $Config `
                    --data-dir $dataDir --output $out --system-id $arm.id --limit $Limit @judgmentArgs
                if ($LASTEXITCODE -ne 0) { throw "eval chunking $($arm.id) failed with $LASTEXITCODE" }
            }
        }
        finally {
            Remove-Item Env:SEEKY_CHUNK_PROFILE -ErrorAction SilentlyContinue
        }
        $baseline = $arms | Where-Object { $_.role -eq "current" } | Select-Object -First 1
        $candidate = $arms | Where-Object { $_.role -eq "target" } | Select-Object -First 1
        if ($null -eq $baseline -or $null -eq $candidate) {
            throw "chunking-candidates.json needs one 'current' and one 'target' arm"
        }
        $comparison = Join-Path $Workspace ("chunk-compare-{0}-vs-{1}" -f $baseline.id, $candidate.id)
        Write-Host "== compare $($baseline.id) vs $($candidate.id)"
        & $Bench compare --baseline (Join-Path $Workspace "chunk-dev\$($baseline.id)\results.json") `
            --candidate (Join-Path $Workspace "chunk-dev\$($candidate.id)\results.json") `
            --output $comparison --seed seeky-eval-v1
        if ($LASTEXITCODE -ne 0) {
            throw "compare chunking arms failed. If it names differing config hashes, the profile now enters the engine snapshot; rerun with --allow-config-change ADR-0033 and record that the snapshot key landed."
        }
        break
    }

    "all" {
        Write-Warning "all is plan plus the ordered stages; run each stage explicitly so a failure stops the chain."
        foreach ($candidate in $Candidates) { Write-Plan $candidate }
        foreach ($arm in Get-ChunkingArms) {
            Write-Host "== chunking $($arm.id) ($($arm.role)): $($arm.profile)"
        }
        break
    }
}
