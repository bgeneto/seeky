# WP-2.6 Stage A driver: dev quality screen for every Stage 0 survivor.
#
# Two language slices, each the full pinned dev split of a public dataset
# (BEIR layout), reference runtime, fp32. Every metric comes from seeky-eval via
# `seeky-bench bakeoff --stage screen`; this script only drives the runs.
#
# Paths: weights, cache, and outputs stay under %LOCALAPPDATA%\seeky-dev\wp26,
# never inside a Git worktree. Set $repo to this worktree.

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path "$PSScriptRoot\..\..\..\..").Path
$py = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Scripts\python.exe"
$ws = "$env:LOCALAPPDATA\seeky-dev\wp26\stage-a"
$bench = "$env:CARGO_TARGET_DIR\debug\seeky-bench.exe"
if (-not (Test-Path $bench)) { $bench = "$repo\target\debug\seeky-bench.exe" }

$env:PYTHONPATH = "$repo\tools\model-export\src"
$env:SEEKY_BENCH_ROOT = $repo
$env:SEEKY_STAGE_A_MODELS = $ws
$env:SEEKY_STAGE_A_THREADS = "8"
$env:HF_HUB_OFFLINE = "1"
$env:PYTHONIOENCODING = "utf-8"

$slices = @(
    @{ slug = "mldr-pt"; dataset = "mldr-pt" },
    @{ slug = "beir-scifact"; dataset = "beir-scifact" }
)

foreach ($slice in $slices) {
    Write-Host "== screen $($slice.slug)"
    & $py -m seeky_model_export.cli --workspace $ws screen `
        --candidates "$repo\docs\benchmarks\results\2026-11-28-embedding-bakeoff\candidates-$($slice.slug).json" `
        --dataset "$repo\bench\datasets\$($slice.dataset)\data" `
        --cache "$ws\cache" `
        --seeky-bench $bench `
        --out "$ws\out\$($slice.slug)" `
        --timeout-seconds 21600
    if ($LASTEXITCODE -ne 0) { throw "screen $($slice.slug) failed with $LASTEXITCODE" }
    Copy-Item "$ws\out\$($slice.slug)\results.json" "$PSScriptRoot\results-$($slice.slug).json" -Force
    Copy-Item "$ws\out\$($slice.slug)\pareto.json" "$PSScriptRoot\pareto-$($slice.slug).json" -Force
    Copy-Item "$ws\out\$($slice.slug)\deployment-costs.json" "$PSScriptRoot\deployment-costs-$($slice.slug).json" -Force
    Copy-Item "$ws\out\$($slice.slug)\screen.json" "$PSScriptRoot\screen-$($slice.slug).json" -Force
    Copy-Item "$ws\out\$($slice.slug)\summary.md" "$ws\out\$($slice.slug)-summary.md" -Force
}

# Reproducibility: an identical repeat must reuse every cached run.
foreach ($slice in $slices) {
    Write-Host "== reproduce $($slice.slug)"
    & $py -m seeky_model_export.cli --workspace $ws screen `
        --candidates "$repo\docs\benchmarks\results\2026-11-28-embedding-bakeoff\candidates-$($slice.slug).json" `
        --dataset "$repo\bench\datasets\$($slice.dataset)\data" `
        --cache "$ws\cache" `
        --seeky-bench $bench `
        --out "$ws\out\$($slice.slug)-repro" `
        --timeout-seconds 3600
    if ($LASTEXITCODE -ne 0) { throw "reproduce $($slice.slug) failed with $LASTEXITCODE" }
}
