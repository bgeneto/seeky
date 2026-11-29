# Samples the driver's peak working set for WP-2.8's deployment table.
#
# The workspace forbids `unsafe_code`, so the driver cannot call
# `GetProcessMemoryInfo` itself; the peak is sampled from the outside instead,
# which is why the report labels it "sampled" and never a budget claim.
#
# Run from the repository root:
#   pwsh -File docs/benchmarks/results/2026-11-29-filename-bakeoff/measure-rss.ps1 `
#       -Exe <target>/release/examples/filename-screen.exe -Out <scratch>/rss
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Out,
    [int]$Repeat = 20
)

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$results = foreach ($variant in @('sql', 'fts5', 'fst', 'trigram')) {
    $data = Join-Path $Out $variant
    $arguments = @(
        '--variant', $variant,
        '--corpus-root', 'bench/corpora/sdc/sdc-smoke',
        '--judgments', 'bench/qrels/sdc/sdc-smoke-v1',
        '--data-dir', $data,
        '--run', (Join-Path $Out "$variant.trec"),
        '--stats', (Join-Path $Out "$variant.json"),
        '--repeat', "$Repeat"
    )
    $process = Start-Process -FilePath $Exe -ArgumentList $arguments -PassThru -NoNewWindow `
        -RedirectStandardOutput (Join-Path $Out "$variant.log")
    $peak = 0
    while (-not $process.HasExited) {
        try {
            $process.Refresh()
            if ($process.WorkingSet64 -gt $peak) { $peak = $process.WorkingSet64 }
        }
        catch { break }
        Start-Sleep -Milliseconds 10
    }
    [ordered]@{ variant = $variant; peak_working_set_bytes = $peak }
}

$document = [ordered]@{
    schema_version = 1
    note           = 'sampled every 10 ms from outside the process; includes the store build, so the deltas are the component cost'
    machine        = [ordered]@{
        cpu  = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name
        ram  = [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 1)
        os   = (Get-CimInstance Win32_OperatingSystem).Caption
    }
    measurements   = @($results)
}
$document | ConvertTo-Json -Depth 5 | Set-Content -Path (Join-Path $Out 'rss.json') -Encoding utf8
$document.measurements | ForEach-Object { "{0}: {1:N0} bytes" -f $_.variant, $_.peak_working_set_bytes }
