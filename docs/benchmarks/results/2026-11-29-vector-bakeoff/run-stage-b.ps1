# WP-2.9 Stage B: deployment cost at sdc-s scale (100,000 passages), on
# T1-emulated hardware (the process pinned to 8 cores of the T2 host). Every
# number is labelled provisional in the report: the clock, the memory
# bandwidth, and the NVMe of this workstation are not a T1 laptop's.
#
# Peak working set is sampled from outside the process by measure-rss.ps1,
# because the workspace forbids `unsafe_code` and the driver cannot call
# GetProcessMemoryInfo itself.
#
#   pwsh -File run-stage-b.ps1 -Vectors <vectors root> -Scratch <outside repo> -Cpus 8

param(
    [Parameter(Mandatory = $true)][string]$Vectors,
    [Parameter(Mandatory = $true)][string]$Scratch,
    [string]$Out = "docs/benchmarks/results/2026-11-29-vector-bakeoff/stage-b",
    [int]$Positions = 100000,
    [int]$Queries = 50,
    [int]$Passes = 1,
    [int]$Cpus = 8,
    [string[]]$Models = @("bekko-a25m", "granite-311m-r2"),
    [string]$Slice = "mldr-pt",
    [string[]]$Variants = @(
        "exact-f32", "flat-f32", "int8", "int8-rescore",
        "binary", "binary-rescore", "usearch-f32", "usearch-i8"
    ),
    # A private copy of the driver: the shared Cargo target serves several
    # worktrees, and a concurrent build replaces `release/examples/*.exe`.
    [string]$Exe = ""
)

$ErrorActionPreference = "Stop"
$repo = Resolve-Path (Join-Path $PSScriptRoot "../../../..")
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo "target" }
$exe = if ([string]::IsNullOrEmpty($Exe)) { Join-Path $target "release/examples/vector-screen.exe" } else { $Exe }
if (-not (Test-Path $exe)) { throw "build the driver first (release, both vector features)" }
New-Item -ItemType Directory -Force -Path $Out | Out-Null
New-Item -ItemType Directory -Force -Path $Scratch | Out-Null

# The first `$Cpus` logical processors, as an affinity mask.
$mask = [IntPtr]([math]::Pow(2, $Cpus) - 1)

foreach ($model in $Models) {
    $dir = Join-Path $Vectors "vectors/$model/$Slice"
    if (-not (Test-Path $dir)) { Write-Host "skip $model (no vectors)"; continue }
    foreach ($variant in $Variants) {
        $name = "$model-$Slice-$variant-sdcs"
        $statsPath = Join-Path $Out "$name.json"
        $runPath = Join-Path $Out "$name.trec"
        $rssPath = Join-Path $Out "$name.rss.json"
        $arguments = @(
            "--variant", $variant,
            "--dir", $dir,
            "--model", $model,
            "--slice", $Slice,
            "--run", $runPath,
            "--stats", $statsPath,
            "--component-dir", (Join-Path $Scratch "stage-b/component/$name"),
            "--data-dir", (Join-Path $Scratch "stage-b/store/$name"),
            "--depth", "100",
            # Stage B prices cost, not quality: the query set is a fixed sample
            # (the first $Queries dev queries, $Passes passes) because one pass
            # of the as-built scan costs seconds per query at this scale. The
            # TREC files are latency artefacts and are never scored — the report
            # says so; quality comes from Stage A, which answers every query.
            "--repeat", $Passes,
            "--queries", $Queries,
            "--scale-docs", $Positions
        )
        Write-Host "== $name (pinned to $Cpus cpus)"
        $process = Start-Process -FilePath $exe -ArgumentList $arguments -NoNewWindow -PassThru `
            -RedirectStandardOutput (Join-Path $Out "$name.log") `
            -RedirectStandardError (Join-Path $Out "$name.err.log")
        try {
            $process.ProcessorAffinity = $mask
        } catch {
            Write-Warning "$name`: affinity not applied ($($_.Exception.Message))"
        }
        $sampler = Start-Job -ScriptBlock {
            param($pidToWatch, $path)
            $peak = 0
            while ($true) {
                $watch = Get-Process -Id $pidToWatch -ErrorAction SilentlyContinue
                if (-not $watch) { break }
                if ($watch.WorkingSet64 -gt $peak) { $peak = $watch.WorkingSet64 }
                Start-Sleep -Milliseconds 10
            }
            @{ peak_working_set_bytes = $peak } | ConvertTo-Json | Set-Content -Path $path
        } -ArgumentList $process.Id, $rssPath
        $process.WaitForExit()
        Wait-Job $sampler | Out-Null
        Remove-Job $sampler
        if ($process.ExitCode -ne 0) { throw "$name failed with exit $($process.ExitCode)" }
    }
}
Write-Host "stage B runs complete in $Out"
