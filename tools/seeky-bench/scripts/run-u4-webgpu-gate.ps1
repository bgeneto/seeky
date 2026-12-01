# WP-5.11 (U4) WebGPU gate driver: interleaved fresh sdc-s indexing runs on
# CPU and WebGPU at T2 (full machine), then one `perf --suite all` per backend.
# Internal tooling; launched from PowerShell so the quiet-window rule holds.
# Paths come from parameters; nothing user-specific is written to the output.
param(
    [Parameter(Mandatory)] [string] $BenchExe,
    [Parameter(Mandatory)] [string] $WorkDir,     # scratch data dirs (not committed)
    [Parameter(Mandatory)] [string] $Output,      # committed result folder
    [Parameter(Mandatory)] [string] $CpuConfig,
    [Parameter(Mandatory)] [string] $GpuConfig,
    [int] $IndexRuns = 5,
    [int] $Repetitions = 30,
    [string] $Corpus = 'sdc-s'
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $WorkDir, $Output | Out-Null

function Start-VramSampler([string] $csv) {
    Start-Process -FilePath 'nvidia-smi' -ArgumentList @(
        '--query-gpu=timestamp,memory.used,utilization.gpu',
        '--format=csv,noheader,nounits', '-lms', '250', '-f', $csv
    ) -WindowStyle Hidden -PassThru
}

function Get-PeakVram([string] $csv) {
    if (-not (Test-Path $csv)) { return $null }
    $vals = Get-Content $csv | Where-Object { ($_ -split ',').Count -ge 3 } |
        ForEach-Object { [int](($_ -split ',')[1].Trim()) }
    if (-not $vals) { return $null }
    [pscustomobject]@{
        peak_mib = ($vals | Measure-Object -Maximum).Maximum
        baseline_mib = $vals[0]
        samples = $vals.Count
    }
}

$rows = @()
for ($i = 1; $i -le $IndexRuns; $i++) {
    foreach ($b in @(@{ n = 'cpu'; c = $CpuConfig }, @{ n = 'webgpu'; c = $GpuConfig })) {
        $data = Join-Path $WorkDir "index-$($b.n)-$i"
        $out = Join-Path $WorkDir "index-out-$($b.n)-$i"
        if (Test-Path $data) { Remove-Item $data -Recurse -Force -Confirm:$false }
        $csv = Join-Path $WorkDir "vram-index-$($b.n)-$i.csv"
        $sampler = Start-VramSampler $csv
        & $BenchExe index --corpus $Corpus --config $b.c --data-dir $data --output $out --fresh | Out-Null
        $code = $LASTEXITCODE
        Stop-Process -Id $sampler.Id -Force -Confirm:$false -ErrorAction SilentlyContinue
        if ($code -ne 0) { throw "index $($b.n) run $i failed ($code)" }
        $meta = Get-Content (Join-Path $data 'index.metadata.json') -Raw | ConvertFrom-Json
        $vram = Get-PeakVram $csv
        $rows += [pscustomobject]@{
            backend = $b.n; run = $i
            provider = ($meta.models | Where-Object task -eq 'embedder').provider
            documents = $meta.counts.documents; chunks = $meta.counts.chunks
            elapsed_ms = $meta.timings.elapsed_ms
            passages_per_s = [math]::Round($meta.counts.chunks / ($meta.timings.elapsed_ms / 1000.0), 4)
            peak_vram_mib = $vram.peak_mib; baseline_vram_mib = $vram.baseline_mib
        }
        Write-Host ("{0} run {1}: {2} passages/s (provider {3})" -f $b.n, $i, $rows[-1].passages_per_s, $rows[-1].provider)
    }
}
$rows | ConvertTo-Json | Set-Content (Join-Path $Output 'indexing-runs.json') -Encoding utf8NoBOM

foreach ($b in @(@{ n = 'cpu'; c = $CpuConfig }, @{ n = 'webgpu'; c = $GpuConfig })) {
    $data = Join-Path $WorkDir "index-$($b.n)-1"
    $csv = Join-Path $WorkDir "vram-perf-$($b.n).csv"
    $sampler = Start-VramSampler $csv
    & $BenchExe perf --corpus $Corpus --config $b.c --data-dir $data `
        --output (Join-Path $Output "perf-$($b.n)") --suite all --tier T2 `
        --repetitions $Repetitions
    $code = $LASTEXITCODE
    Stop-Process -Id $sampler.Id -Force -Confirm:$false -ErrorAction SilentlyContinue
    if ($code -ne 0) { throw "perf $($b.n) failed ($code)" }
    Get-PeakVram $csv | ConvertTo-Json | Set-Content (Join-Path $Output "perf-$($b.n)\vram.json") -Encoding utf8NoBOM
}
Write-Host 'U4 runs complete'
