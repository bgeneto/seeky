# Retrieval diagnostics for the WP-2.8 runs: nothing here is a metric.
#
# Every quality figure in the report comes from `seeky-eval` through
# `seeky-bench bakeoff`. This script only explains those figures: where the
# first judged-relevant document sits, how many documents each backend returns
# at the evaluation depth, and how much the top-10 sets overlap with the
# as-built baseline. Run from the repository root:
#   pwsh -File docs/benchmarks/results/2026-11-29-filename-bakeoff/analyze-runs.ps1
param(
    [string]$Root = $PSScriptRoot,
    [string]$Corpus = 'bench/corpora/sdc/sdc-smoke',
    [string]$Judgments = 'bench/qrels/sdc/sdc-smoke-v1'
)

$variants = @('sql', 'fts5', 'fst', 'trigram')
$queries = Get-Content (Join-Path $Judgments 'queries.dev.jsonl') |
    ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.split -eq 'dev' }
$judged = Get-Content (Join-Path $Judgments 'qrels.dev.documents.jsonl') |
    ForEach-Object { $_ | ConvertFrom-Json }

function Read-Run([string]$path) {
    $byQuery = @{}
    foreach ($line in Get-Content $path) {
        if (-not $line.Trim()) { continue }
        $parts = $line -split '\s+'
        if (-not $byQuery.ContainsKey($parts[0])) { $byQuery[$parts[0]] = @() }
        $byQuery[$parts[0]] += [pscustomobject]@{ doc = $parts[2]; rank = [int]$parts[3] }
    }
    $byQuery
}

$runs = @{}
foreach ($variant in $variants) {
    $runs[$variant] = Read-Run (Join-Path $Root "raw/$variant.trec")
}

# 1. Where the first judged-relevant document sits, for the filename category.
$ranks = foreach ($query in $queries | Where-Object { $_.category -eq 'filename_partial' }) {
    $positive = ($judged | Where-Object { $_.query_id -eq $query._id -and $_.grade -ge 2 } |
        Sort-Object -Property grade -Descending | Select-Object -First 1).document_id
    $row = [ordered]@{ query = $query._id; text = $query.text; positive = $positive }
    foreach ($variant in $variants) {
        $hit = $runs[$variant][$query._id] | Where-Object { $_.doc -eq $positive } | Select-Object -First 1
        $row[$variant] = if ($hit) { $hit.rank } else { $null }
    }
    [pscustomobject]$row
}

# 2. Documents returned per query at depth 100, over the whole dev set.
$depth = foreach ($variant in $variants) {
    $counts = foreach ($query in $queries) {
        ($runs[$variant][$query._id] | Measure-Object).Count
    }
    [ordered]@{
        variant              = $variant
        mean_documents       = [math]::Round(($counts | Measure-Object -Average).Average, 2)
        empty_result_queries = ($counts | Where-Object { $_ -eq 0 }).Count
    }
}

# 3. Top-10 overlap with the as-built baseline, over the whole dev set.
$overlap = foreach ($variant in $variants | Where-Object { $_ -ne 'sql' }) {
    $same = 0
    $shared = 0
    foreach ($query in $queries) {
        $base = @($runs['sql'][$query._id] | Where-Object { $_.rank -le 10 } | ForEach-Object { $_.doc })
        $other = @($runs[$variant][$query._id] | Where-Object { $_.rank -le 10 } | ForEach-Object { $_.doc })
        if ($base.Count -gt 0 -and ($base | Sort-Object) -join ',' -eq (($other | Sort-Object) -join ',')) { $same++ }
        if ($base.Count -gt 0) { $shared += (@($base | Where-Object { $other -contains $_ }).Count / $base.Count) }
    }
    [ordered]@{
        variant                    = $variant
        identical_top10_queries    = $same
        mean_share_of_baseline_top10 = [math]::Round($shared / $queries.Count, 3)
    }
}

$document = [ordered]@{
    schema_version = 1
    note           = 'diagnostics only: no retrieval metric is computed here'
    corpus_hash    = (Get-Content (Join-Path $Corpus 'manifest.json') -Raw | ConvertFrom-Json).corpus_sha256
    filename_partial_ranks = @($ranks)
    depth          = @($depth)
    overlap        = @($overlap)
}
$document | ConvertTo-Json -Depth 6 | Set-Content -Path (Join-Path $Root 'raw/diagnostics.json') -Encoding utf8

$ranks | Format-Table -AutoSize
$depth | Format-Table -AutoSize
$overlap | Format-Table -AutoSize
