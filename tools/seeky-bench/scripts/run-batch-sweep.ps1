# SPEC-0007-R19 v0.6 (D-0182) batch-size sweep: one fresh sdc-s indexing run
# per (backend, SEEKY_INDEX_BATCH_SIZE), CPU and WebGPU interleaved per size,
# with nvidia-smi VRAM sampling. The sweep picks the shipped default; it never
# runs on the test split (indexing has no split). Internal tooling; paths come
# from parameters and nothing user-specific is written to the output.
param(
    [Parameter(Mandatory)] [string] $BenchExe,
    [Parameter(Mandatory)] [string] $WorkDir,     # scratch data dirs (not committed)
    [Parameter(Mandatory)] [string] $Output,      # committed result folder
    [Parameter(Mandatory)] [string] $CpuConfig,
    [Parameter(Mandatory)] [string] $GpuConfig,
    [int[]] $Sizes = @(8, 32, 64, 128, 256),
    [string] $Corpus = 'sdc-s'
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $WorkDir, $Output | Out-Null
$rowsPath = Join-Path $Output 'sweep-runs.json'
$rows = @()
foreach ($size in $Sizes) {
    foreach ($b in @(@{ n = 'cpu'; c = $CpuConfig }, @{ n = 'webgpu'; c = $GpuConfig })) {
        $data = Join-Path $WorkDir "sweep-$($b.n)-$size"
        $out = Join-Path $WorkDir "sweep-out-$($b.n)-$size"
        if (Test-Path $data) { Remove-Item $data -Recurse -Force -Confirm:$false }
        $csv = Join-Path $WorkDir "vram-sweep-$($b.n)-$size.csv"
        $sampler = Start-Process -FilePath 'nvidia-smi' -ArgumentList @(
            '--query-gpu=timestamp,memory.used,utilization.gpu',
            '--format=csv,noheader,nounits', '-lms', '250', '-f', $csv
        ) -WindowStyle Hidden -PassThru
        $env:SEEKY_INDEX_BATCH_SIZE = "$size"
        & $BenchExe index --corpus $Corpus --config $b.c --data-dir $data --output $out --fresh | Out-Null
        $code = $LASTEXITCODE
        Remove-Item Env:SEEKY_INDEX_BATCH_SIZE
        Stop-Process -Id $sampler.Id -Force -Confirm:$false -ErrorAction SilentlyContinue
        if ($code -ne 0) { Write-Host "FAIL $($b.n) batch $size exit $code"; throw "index failed" }
        $meta = Get-Content (Join-Path $data 'index.metadata.json') -Raw | ConvertFrom-Json
        $samples = @(Get-Content $csv -ErrorAction SilentlyContinue |
            Where-Object { ($_ -split ',').Count -ge 3 } |
            ForEach-Object { , @([int](($_ -split ',')[1].Trim()), [int](($_ -split ',')[2].Trim())) })
        $rows += [pscustomobject]@{
            backend = $b.n; batch_size = $size
            provider = ($meta.models | Where-Object task -eq 'embedder').provider
            documents = $meta.counts.documents; chunks = $meta.counts.chunks
            elapsed_ms = $meta.timings.elapsed_ms
            passages_per_s = [math]::Round($meta.counts.chunks / ($meta.timings.elapsed_ms / 1000.0), 4)
            peak_vram_mib = if ($samples) { ($samples | ForEach-Object { $_[0] } | Measure-Object -Maximum).Maximum } else { $null }
            baseline_vram_mib = if ($samples) { $samples[0][0] } else { $null }
            mean_gpu_util_pct = if ($samples) { [math]::Round(($samples | ForEach-Object { $_[1] } | Measure-Object -Average).Average, 1) } else { $null }
        }
        $rows | ConvertTo-Json | Set-Content $rowsPath -Encoding utf8NoBOM
        Write-Host ("RUN {0} batch {1}: {2} passages/s in {3} s (provider {4})" -f $b.n, $size,
            $rows[-1].passages_per_s, [math]::Round($rows[-1].elapsed_ms / 1000), $rows[-1].provider)
    }
}
Write-Host 'SWEEP complete'
