# Summarize the raw I5 JSONL without editing any number.
#
#   pwsh docs/benchmarks/results/2026-11-29-embedding-cache/summarize.ps1

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path

$rows = @(
    Get-Content (Join-Path $root "raw/i5.jsonl") |
        Where-Object { $_ -match '^\{' } |
        ForEach-Object { $_ | ConvertFrom-Json }
)

Write-Output "## index"
$index = $rows | Where-Object { $_.phase -eq "index" } | Select-Object -First 1
Write-Output ("documents={0} chunks={1} embeddings={2} passages_embedded={3} inference_calls={4} cache_hits={5} cache_misses={6} ms={7}" -f `
    $index.documents, $index.chunks, $index.embeddings, $index.passages_embedded, `
    $index.inference_calls, $index.cache_hits, $index.cache_misses, $index.ms)

Write-Output ""
Write-Output "## workloads"
foreach ($phase in @("rename", "move", "copy", "edit")) {
    $row = $rows | Where-Object { $_.phase -eq $phase } | Select-Object -First 1
    Write-Output ("{0} files={1} passages_embedded={2} inference_calls={3} cache_hits={4} cache_misses={5} hit_rate={6} passages_reused={7} documents_delta={8} chunks_delta={9} embeddings_delta={10} ms={11}" -f `
        $phase, $row.files, $row.passages_embedded, $row.inference_calls, $row.cache_hits, `
        $row.cache_misses, $row.hit_rate, $row.passages_reused, $row.documents_delta, `
        $row.chunks_delta, $row.embeddings_delta, $row.ms)
}

Write-Output ""
$renames = @($rows | Where-Object { $_.phase -in @("rename", "move") })
$gate = ($renames | Measure-Object -Property passages_embedded -Sum).Sum
Write-Output ("I5 passages_embedded on rename+move = {0} (threshold 0)" -f $gate)
