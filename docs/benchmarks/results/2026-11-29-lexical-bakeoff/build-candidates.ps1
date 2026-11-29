# Composes the Stage A candidates manifest from the driver's measured stats.
# Run from the repository root:
#   pwsh -File docs/benchmarks/results/2026-11-29-lexical-bakeoff/build-candidates.ps1
param(
    [string]$Raw = "$PSScriptRoot/raw",
    [string]$Output = "$PSScriptRoot/candidates.json"
)

$variants = @(
    @{ id = 'fts5';                 revision = 'sqlite-3.54.1';  variant = 'unicode61-remove_diacritics-2'; integration = 'as built; in-SQLite writer, no external files' },
    @{ id = 'fts5-nofold';          revision = 'sqlite-3.54.1';  variant = 'unicode61-remove_diacritics-0'; integration = 'tokenizer variant only; same table and writer' },
    @{ id = 'fts5-porter';          revision = 'sqlite-3.54.1';  variant = 'porter';                        integration = 'tokenizer variant only; English stemming, no diacritic folding, no Portuguese stemmer' },
    @{ id = 'fts5-trigram';         revision = 'sqlite-3.54.1';  variant = 'trigram';                       integration = 'query-translation shim (no prefix operator, terms >= 3 chars); index ~3.5x larger' },
    @{ id = 'tantivy-plain';        revision = 'tantivy-0.27.0'; variant = 'ascii-folding-no-stemming';     integration = 'external component: generation marker, manifest, outbox replay, writer lock, own directory' },
    @{ id = 'tantivy-pt-stem-stop'; revision = 'tantivy-0.27.0'; variant = 'pt-snowball-stopwords';         integration = 'external component plus per-language routing; correct only for Portuguese queries' },
    @{ id = 'tantivy-en-stem-stop'; revision = 'tantivy-0.27.0'; variant = 'en-snowball-stopwords';         integration = 'external component plus per-language routing; correct only for English queries' },
    @{ id = 'tantivy-pt-plain';     revision = 'tantivy-0.27.0'; variant = 'pt-stopwords-no-stemming';      integration = 'external component plus per-language routing; correct only for Portuguese queries' }
)

$candidates = foreach ($entry in $variants) {
    $statsPath = Join-Path $Raw "$($entry.id).json"
    if (-not (Test-Path $statsPath)) { throw "missing stats for $($entry.id)" }
    $stats = Get-Content $statsPath -Raw | ConvertFrom-Json
    [ordered]@{
        id                  = $entry.id
        revision            = $entry.revision
        variant             = $entry.variant
        new_engine          = $false
        run_trec            = "raw/$($entry.id).trec"
        model_bytes         = 0
        runtime_bytes       = 0
        query_p95_ms        = [math]::Round($stats.query_p95_ms, 3)
        passages_per_second = [math]::Round($stats.passages_per_second, 1)
        integration_cost    = $entry.integration
        coverage            = 'Windows x64 (T2 development host); T1 CPU-only not available for Stage B'
    }
}

$document = [ordered]@{
    schema_version = 1
    area           = 'lexical'
    corpus         = 'sdc-smoke'
    split          = 'dev'
    limit          = 100
    candidates     = @($candidates)
}
$document | ConvertTo-Json -Depth 6 | Set-Content -Path $Output -Encoding utf8
Write-Output "wrote $Output"
