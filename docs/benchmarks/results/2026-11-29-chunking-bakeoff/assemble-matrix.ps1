# WP-2.10 matrix assembly: joins the harness quality reports with the measured
# index cost, per corpus and variant. Every number is read from an artifact the
# harness wrote; nothing is typed in.
#
#   pwsh -File assemble-matrix.ps1

param(
    [string]$Results = $PSScriptRoot
)

$ErrorActionPreference = "Stop"
$measurements = Import-Csv (Join-Path $Results "raw/measurements.csv")
$rows = @()
foreach ($measurement in $measurements) {
    $report = Join-Path $Results "raw/$($measurement.corpus)/$($measurement.variant)/results.json"
    $quality = (Get-Content $report -Raw | ConvertFrom-Json).quality
    $chunks = [int64]$measurement.chunks
    $rows += [pscustomobject]@{
        corpus        = $measurement.corpus
        variant       = $measurement.variant
        profile       = $measurement.profile
        documents     = [int64]$measurement.documents
        chunks        = $chunks
        ndcg_10       = [math]::Round($quality.macro.ndcg_10, 5)
        mrr_10        = [math]::Round($quality.macro.mrr_10, 5)
        recall_100    = [math]::Round($quality.macro.recall_100, 5)
        success_1     = [math]::Round($quality.macro.success_1, 5)
        index_ms      = [int64]$measurement.index_ms
        chunks_per_s  = [math]::Round($chunks / ([double]$measurement.index_ms / 1000.0), 1)
        data_bytes    = [int64]$measurement.data_bytes
        bytes_per_million_passages = [math]::Round(([double]$measurement.data_bytes / $chunks) * 1000000.0, 0)
    }
}

$csv = Join-Path $Results "stage-a-matrix.csv"
$rows | Sort-Object corpus, variant | ConvertTo-Csv -NoTypeInformation | Set-Content -Encoding utf8 $csv

$md = Join-Path $Results "stage-a-matrix.md"
$lines = @(
    "| Corpus | Variant | nDCG@10 | MRR@10 | Recall@100 | Success@1 | Chunks | chunks/s | data bytes | bytes / 1M passages |",
    "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|"
)
foreach ($row in $rows | Sort-Object corpus, variant) {
    $lines += "| $($row.corpus) | ``$($row.variant)`` | $($row.ndcg_10) | $($row.mrr_10) | $($row.recall_100) | $($row.success_1) | $($row.chunks) | $($row.chunks_per_s) | $($row.data_bytes) | $($row.bytes_per_million_passages) |"
}
$lines | Set-Content -Encoding utf8 $md
Write-Host "wrote $csv and $md"
