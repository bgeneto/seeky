# Summarize run-u4-webgpu-gate.ps1 output: mean indexing throughput per backend
# and the WebGPU/CPU ratio with a fixed-seed 95 % percentile bootstrap CI
# (ADR-0053 decision 10: ratio >= 2.0). Runs named in -Exclude (for example
# "cpu-2" when a build overlapped it) are dropped and listed in the summary.
param(
    [Parameter(Mandatory)] [string] $Runs,        # indexing-runs.json
    [string[]] $Exclude = @(),
    [int] $Resamples = 10000,
    [int] $Seed = 20261201
)
$ErrorActionPreference = 'Stop'
$all = Get-Content $Runs -Raw | ConvertFrom-Json
$kept = $all | Where-Object { $Exclude -notcontains "$($_.backend)-$($_.run)" }
$cpu = @($kept | Where-Object backend -eq 'cpu' | ForEach-Object { [double]$_.passages_per_s })
$gpu = @($kept | Where-Object backend -eq 'webgpu' | ForEach-Object { [double]$_.passages_per_s })
if ($cpu.Count -lt 2 -or $gpu.Count -lt 2) { throw 'need at least two runs per backend' }
function Mean([double[]] $v) { ($v | Measure-Object -Average).Average }
$rng = [System.Random]::new($Seed)
$ratios = [System.Collections.Generic.List[double]]::new()
for ($r = 0; $r -lt $Resamples; $r++) {
    $c = 0.0; for ($i = 0; $i -lt $cpu.Count; $i++) { $c += $cpu[$rng.Next($cpu.Count)] }
    $g = 0.0; for ($i = 0; $i -lt $gpu.Count; $i++) { $g += $gpu[$rng.Next($gpu.Count)] }
    $ratios.Add(($g / $gpu.Count) / ($c / $cpu.Count))
}
$ratios.Sort()
$lo = $ratios[[int][math]::Floor(0.025 * ($Resamples - 1))]
$hi = $ratios[[int][math]::Ceiling(0.975 * ($Resamples - 1))]
$ratio = (Mean $gpu) / (Mean $cpu)
[pscustomobject]@{
    cpu_runs = $cpu.Count; webgpu_runs = $gpu.Count; excluded = $Exclude
    cpu_mean_passages_per_s = [math]::Round((Mean $cpu), 3)
    webgpu_mean_passages_per_s = [math]::Round((Mean $gpu), 3)
    ratio = [math]::Round($ratio, 4); ratio_ci95 = @([math]::Round($lo, 4), [math]::Round($hi, 4))
    gate = 2.0; pass = ($lo -ge 2.0)
    peak_vram_mib = ($kept | Where-Object backend -eq 'webgpu' | Measure-Object peak_vram_mib -Maximum).Maximum
    baseline_vram_mib = ($kept | Where-Object backend -eq 'webgpu' | Measure-Object baseline_vram_mib -Minimum).Minimum
    bootstrap = @{ resamples = $Resamples; seed = $Seed; method = 'percentile, ratio of means' }
} | ConvertTo-Json -Depth 4
