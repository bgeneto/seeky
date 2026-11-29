# Composes the WP-2.8 Stage A candidates manifest from the driver's measured
# statistics. It never edits a number: every figure comes from
# `raw/<variant>.json`, which `filename-screen` writes next to its TREC run.
#
# Run from the repository root:
#   pwsh -File docs/benchmarks/results/2026-11-29-filename-bakeoff/build-candidates.ps1
#   pwsh -File docs/benchmarks/results/2026-11-29-filename-bakeoff/build-candidates.ps1 `
#       -Raw raw/slice-filename_partial -RunDir raw/slice-filename_partial `
#       -Output candidates-filename_partial.json -Slice filename_partial
param(
    [string]$Raw = "$PSScriptRoot/raw",
    [string]$RunDir = 'raw',
    [string]$Output = "$PSScriptRoot/candidates.json",
    [string]$Slice = 'all'
)

$variants = @(
    @{ id = 'sql';     revision = 'sqlite-3.54.1'; variant = 'instr-lower-title-path'; integration = 'as built; in-SQLite rows, no external files' },
    @{ id = 'fts5';    revision = 'sqlite-3.54.1'; variant = 'fts5-field-unicode61-remove_diacritics-2'; integration = 'external component: own SQLite file, rebuild per commit; query-translation shim (quoted prefix terms)' },
    @{ id = 'fst';     revision = 'fst-0.4.7';     variant = 'prefix-levenshtein-distance-1';    integration = 'external component: fst dictionary plus postings and a rows sidecar; rebuild per commit' },
    @{ id = 'trigram'; revision = 'seeky-0.1.0';   variant = 'trigram-and-subsequence';           integration = 'external component: in-memory trigram table, a sidecar per commit, resident in RSS' }
)

$candidates = foreach ($entry in $variants) {
    $statsPath = Join-Path $Raw "$($entry.id).json"
    if (-not (Test-Path $statsPath)) { throw "missing stats for $($entry.id): $statsPath" }
    $stats = Get-Content $statsPath -Raw | ConvertFrom-Json
    [ordered]@{
        id               = $entry.id
        revision         = $entry.revision
        variant          = $entry.variant
        new_engine       = $false
        run_trec         = "$RunDir/$($entry.id).trec"
        model_bytes      = 0
        runtime_bytes    = [int64]$stats.derived_index_bytes
        query_p95_ms     = [math]::Round($stats.query_p95_ms, 4)
        integration_cost = $entry.integration
        coverage         = 'Windows x64 (T2 development host); T1 CPU-only not available for Stage B'
    }
}

$document = [ordered]@{
    schema_version = 1
    area           = 'filename'
    corpus         = 'sdc-smoke'
    split          = 'dev'
    limit          = 100
    candidates     = @($candidates)
}
$document | ConvertTo-Json -Depth 6 | Set-Content -Path $Output -Encoding utf8
Write-Output "wrote $Output ($Slice)"
