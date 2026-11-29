# Summarize the raw I4 JSONL runs without editing any number.
#
#   pwsh docs/benchmarks/results/2026-11-29-reconcile/summarize.ps1

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path

function Read-JsonLines([string]$name) {
    Get-Content (Join-Path $root "raw/$name") |
        Where-Object { $_ -match '^\{' } |
        ForEach-Object { $_ | ConvertFrom-Json }
}

function Stats($values) {
    $sorted = @($values | Sort-Object)
    if ($sorted.Count -eq 0) { return [pscustomobject]@{ min = 0; median = 0; max = 0 } }
    $mid = [math]::Floor($sorted.Count / 2)
    [pscustomobject]@{
        min = $sorted[0]
        median = $sorted[$mid]
        max = $sorted[-1]
    }
}

foreach ($name in @("i4-reconcile-clean.jsonl", "i4-reconcile-full.jsonl")) {
    $rows = @(Read-JsonLines $name)
    $startup = $rows | Where-Object { $_.phase -eq "startup-reconcile" } | Select-Object -First 1
    $idle = $rows | Where-Object { $_.phase -eq "idle-search" } | Select-Object -First 1
    $overlap = @($rows | Where-Object { $_.phase -eq "reconcile-overlap" })
    $duration = Stats ($overlap | ForEach-Object { $_.duration_ms })
    $files = Stats ($overlap | ForEach-Object { $_.files_per_s })
    $p95 = Stats ($overlap | ForEach-Object { $_.p95_us })

    Write-Output "## $name"
    Write-Output ""
    Write-Output ("startup duration_ms={0} scanned={1} files={2} unchanged={3} created={4} modified={5} removed={6} renamed={7} enqueued={8} files_per_s={9:N1}" -f `
        $startup.duration_ms, $startup.scanned, $startup.files, $startup.unchanged, $startup.created, `
        $startup.modified, $startup.removed, $startup.renamed, $startup.enqueued, $startup.files_per_s)
    Write-Output ("idle p50_us={0} p95_us={1}" -f $idle.p50_us, $idle.p95_us)
    Write-Output ("overlap duration_ms min={0} median={1} max={2}" -f $duration.min, $duration.median, $duration.max)
    Write-Output ("overlap files_per_s min={0:N1} median={1:N1} max={2:N1}" -f $files.min, $files.median, $files.max)
    Write-Output ("overlap p95_us min={0} median={1} max={2}" -f $p95.min, $p95.median, $p95.max)
    Write-Output ("overlap searches per repetition={0}" -f ($overlap[0].searches))
    Write-Output ""
}
