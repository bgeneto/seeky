# WP-2.9 Stage A: one TREC run and one statistics file per (model, slice,
# variant). Contains no metric: `seeky-bench bakeoff ... --stage screen`
# scores every run with `seeky-eval`.
#
#   pwsh -File run-stage-a.ps1 -Vectors <vectors root> -Scratch <outside repo>
#
# The driver's build/latency/disk numbers go to raw/<name>.json beside the run,
# so the report transcribes nothing by hand.

param(
    [Parameter(Mandatory = $true)][string]$Vectors,
    [Parameter(Mandatory = $true)][string]$Scratch,
    [string]$Out = "docs/benchmarks/results/2026-11-29-vector-bakeoff/raw",
    [string[]]$Models = @(
        "bekko-a8m", "bekko-a25m", "granite-97m-r2",
        "gte-multilingual-base", "arctic-m-v2", "granite-311m-r2"
    ),
    [string[]]$Slices = @("mldr-pt", "beir-scifact"),
    [string[]]$Variants = @(
        "exact-f32", "flat-f32", "int8", "int8-rescore",
        "binary", "binary-rescore", "usearch-f32", "usearch-i8"
    ),
    # Matryoshka dimensions, only for the models whose cards declare them
    # (WP-2.6 summary section 2.3: MRL 256/128/64 on the bekko pair).
    [hashtable]$Matryoshka = @{ "bekko-a8m" = @(256, 128); "bekko-a25m" = @(256, 128) },
    # The as-built scan costs ~270 ms per query at 5k passages, so its own
    # sample is bounded: the first 100 dev queries at 3 passes (300
    # executions). Every challenger is measured on the full set. The report
    # states the difference; the comparison is two orders of magnitude.
    [int]$ExactQueries = 100,
    [int]$ExactPasses = 3,
    # A private copy of the driver: the shared Cargo target is used by other
    # worktrees, and a concurrent build replaces `release/examples/*.exe` under
    # a running sweep.
    [string]$Exe = "",
    [switch]$Resume
)

$ErrorActionPreference = "Stop"
$repo = Resolve-Path (Join-Path $PSScriptRoot "../../../..")
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo "target" }
$exe = if ([string]::IsNullOrEmpty($Exe)) { Join-Path $target "release/examples/vector-screen.exe" } else { $Exe }
if (-not (Test-Path $exe)) {
    throw "build the driver first: cargo build -p seeky-store --release --features vector-challenger,vector-challenger-usearch --example vector-screen"
}
New-Item -ItemType Directory -Force -Path $Out | Out-Null
New-Item -ItemType Directory -Force -Path $Scratch | Out-Null

# Passes per query: methodology section 6 wants >= 1,000 executions, and the
# slices have 200 (pt) and 809 (en) queries.
function Passes([string]$slice) { if ($slice -eq "beir-scifact") { 3 } else { 5 } }

foreach ($model in $Models) {
    foreach ($slice in $Slices) {
        $dir = Join-Path $Vectors "vectors/$model/$slice"
        if (-not (Test-Path $dir)) { Write-Host "skip $model/$slice (no vectors)"; continue }
        $runs = @()
        foreach ($variant in $Variants) {
            $runs += @{ Name = "$model-$slice-$variant"; Variant = $variant; Truncate = 0 }
        }
        if ($Matryoshka.ContainsKey($model)) {
            foreach ($dimension in $Matryoshka[$model]) {
                foreach ($variant in @("int8", "binary", "usearch-i8")) {
                    $runs += @{ Name = "$model-$slice-$variant-mrl$dimension"; Variant = $variant; Truncate = $dimension }
                }
            }
        }
        foreach ($run in $runs) {
            $name = $run.Name
            $runPath = Join-Path $Out "$name.trec"
            $statsPath = Join-Path $Out "$name.json"
            if ($Resume -and (Test-Path $runPath) -and (Test-Path $statsPath)) {
                Write-Host "${name}: present, skipped"
                continue
            }
            $passes = Passes $slice
            $arguments = @(
                "--variant", $run.Variant,
                "--dir", $dir,
                "--model", $model,
                "--slice", $slice,
                "--run", $runPath,
                "--stats", $statsPath,
                "--component-dir", (Join-Path $Scratch "component/$name"),
                "--data-dir", (Join-Path $Scratch "store/$name"),
                "--depth", "100"
            )
            if ($run.Variant -eq "exact-f32") {
                $arguments += @("--repeat", $ExactPasses, "--queries", $ExactQueries)
            } else {
                $arguments += @("--repeat", $passes)
            }
            if ($run.Variant -like "usearch*") {
                # The expansion that meets Q5 (report section 2.2); a graph
                # measured at the default 64 would be priced at the wrong point
                # of its own curve.
                $arguments += @("--expansion-search", "256")
            }
            if ($run.Truncate -gt 0) { $arguments += @("--truncate", $run.Truncate) }
            Write-Host "== $name"
            & $exe @arguments
            if ($LASTEXITCODE -ne 0) { throw "$name failed with exit $LASTEXITCODE" }
        }
    }
}
Write-Host "stage A runs complete in $Out"

