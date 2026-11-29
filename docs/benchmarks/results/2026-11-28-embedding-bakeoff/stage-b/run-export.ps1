# WP-2.6 Stage B (deployment bake-off): export, quantisation matrix, parity,
# and Model Manifest v1 emission for the Stage A finalists.
#
# Everything heavy lives outside every Git worktree under
# `%LOCALAPPDATA%\seeky-dev\wp26b`; the repository only receives sanitised
# reports and the driver scripts. Weights stay pinned by the Stage A lock.
#
#   pwsh -File run-export.ps1 -Candidates bekko-a8m,bekko-a25m,granite-97m-r2,gte-multilingual-base

param(
    [string[]]$Candidates = @("bekko-a8m", "bekko-a25m", "granite-97m-r2", "gte-multilingual-base"),
    [string]$Workspace = "$env:LOCALAPPDATA\seeky-dev\wp26b",
    [string]$Models = "$env:LOCALAPPDATA\seeky-dev\wp26\stage-a",
    [string]$Published = "",
    [string]$Python = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Scripts\python.exe",
    [string]$TimeoutSeconds = "7200"
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "../../../../..")).Path
$stageB = $PSScriptRoot

$env:PYTHONPATH = Join-Path $repo "tools/model-export/src"
$env:SEEKY_STAGE_B_MODELS = $Models
$env:HF_HUB_OFFLINE = "1"
$env:PYTHONIOENCODING = "utf-8"

if (-not $Published) { $Published = Join-Path $Workspace "published" }

$slices = @(
    @{ slug = "mldr-pt"; dataset = "mldr-pt" },
    @{ slug = "beir-scifact"; dataset = "beir-scifact" }
)

function Invoke-Python {
    param([string[]]$Arguments)
    & $Python @Arguments
    if ($LASTEXITCODE -ne 0) { throw "python failed with ${LASTEXITCODE}: $($Arguments -join ' ')" }
}

# Frozen dev inputs: parity dataset (shared) and per-candidate calibration.
foreach ($slice in $slices) {
    $parity = Join-Path $Workspace "parity/$($slice.slug).dev.json"
    if (-not (Test-Path $parity)) {
        Invoke-Python @("$stageB/make_parity_dataset.py", "--dataset",
            (Join-Path $repo "bench/datasets/$($slice.dataset)/data"), "--out", $parity)
    }
}

$publishedFor = @{
    "bekko-a8m" = @{ file = "bekko-a8m-published-default.onnx"; pooling = "mean" }
    "bekko-a25m" = @{ file = "bekko-a25m-published-default.onnx"; pooling = "mean" }
}

foreach ($candidate in $Candidates) {
    $modelDir = Join-Path $Workspace "models/$candidate"
    Write-Host "== $candidate"

    # The manifest declares tokenizer.json; the pinned weights carry it. It is
    # copied beside the exported graph (never committed) so later stages are
    # offline and the spec directory stays free of weight-derived files.
    $tokenizer = Join-Path $modelDir "tokenizer.json"
    if (-not (Test-Path $tokenizer)) {
        New-Item -ItemType Directory -Force -Path $modelDir | Out-Null
        Copy-Item (Join-Path $Models "models/$candidate/tokenizer.json") $tokenizer
    }

    if (-not (Test-Path (Join-Path $modelDir "export-provenance.json"))) {
        Invoke-Python @("-m", "seeky_model_export.cli", "--workspace", $Workspace, "export",
            "--spec", "$stageB/specs/$candidate.json", "--out", $modelDir,
            "--timeout-seconds", $TimeoutSeconds)
    }

    $calibration = Join-Path $Workspace "calibration/$candidate-mldr-pt.dev.jsonl"
    if (-not (Test-Path $calibration)) {
        Invoke-Python @("$stageB/make_calibration.py", "--candidate", $candidate,
            "--dataset", (Join-Path $repo "bench/datasets/mldr-pt/data"), "--out", $calibration)
    }

    # Quantisation matrix (methodology 8.4), one invocation per group so a
    # transient allocator failure in one variant cannot drop the whole matrix.
    if (-not (Test-Path (Join-Path $modelDir "text.fp16.onnx"))) {
        Invoke-Python @("-m", "seeky_model_export.cli", "--workspace", $Workspace, "quantize",
            "--model-dir", $modelDir, "--matrix", "fp16,int8_dynamic",
            "--timeout-seconds", $TimeoutSeconds)
    }
    if (-not (Test-Path (Join-Path $modelDir "text.int8_static_qdq.onnx"))) {
        Invoke-Python @("-m", "seeky_model_export.cli", "--workspace", $Workspace, "quantize",
            "--model-dir", $modelDir, "--matrix", "int8_static_qdq",
            "--calibration-data", $calibration, "--calibration-method", "minmax",
            "--timeout-seconds", $TimeoutSeconds)
    }
    if (-not (Test-Path (Join-Path $modelDir "text.int8_weight_only.onnx"))) {
        Invoke-Python @("-m", "seeky_model_export.cli", "--workspace", $Workspace, "quantize",
            "--model-dir", $modelDir, "--matrix", "int8_weight_only",
            "--timeout-seconds", $TimeoutSeconds)
    }

    # Vendor default graph, wrapped with the Stage A pooling for the manifest's
    # single ``sentence_embedding`` output (see wrap_published.py).
    if ($publishedFor.ContainsKey($candidate) -and
        -not (Test-Path (Join-Path $modelDir "text.published_mixed.onnx"))) {
        $source = Join-Path $Published $publishedFor[$candidate].file
        if (Test-Path $source) {
            Invoke-Python @("$stageB/wrap_published.py", "--source", $source, "--pooling",
                $publishedFor[$candidate].pooling, "--out", (Join-Path $modelDir "text.published_mixed.onnx"))
        }
    }

    $parityPath = Join-Path $modelDir "parity.json"
    if (-not (Test-Path $parityPath)) {
        Invoke-Python @("-m", "seeky_model_export.cli", "--workspace", $Workspace, "parity",
            "--model-dir", $modelDir, "--dataset", (Join-Path $Workspace "parity/mldr-pt.dev.json"),
            "--timeout-seconds", $TimeoutSeconds)
    }

    $licenseDir = Join-Path $Workspace "license/$candidate"
    if (-not (Test-Path (Join-Path $licenseDir "license.json"))) {
        Invoke-Python @("$stageB/make_license.py", "--candidate", $candidate, "--root", $Models,
            "--out", $licenseDir, "--lock", "$stageB/../model-lock.json")
    }

    $manifestDir = Join-Path $Workspace "manifests/$candidate"
    Invoke-Python @("-m", "seeky_model_export.cli", "--workspace", $Workspace, "emit-manifest",
        "--model-dir", $modelDir, "--parity-report", $parityPath, "--license-dir", $licenseDir,
        "--out", $manifestDir, "--timeout-seconds", $TimeoutSeconds)
    Write-Host "manifest: $manifestDir"
}
