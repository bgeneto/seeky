# Screens one query slice and writes a candidates manifest for it.
# Run from the repository root after build-candidates.ps1:
#   pwsh -File docs/benchmarks/results/2026-11-29-lexical-bakeoff/build-slice-candidates.ps1 -Slice en
param(
    [Parameter(Mandatory = $true)][ValidateSet('en', 'pt', 'cross_lingual')][string]$Slice
)

$root = $PSScriptRoot
$source = Get-Content "$root/candidates.json" -Raw | ConvertFrom-Json
$candidates = foreach ($candidate in $source.candidates) {
    [ordered]@{
        id                  = $candidate.id
        revision            = $candidate.revision
        variant             = $candidate.variant
        new_engine          = $false
        run_trec            = "raw/slice-$Slice/$($candidate.id).trec"
        model_bytes         = 0
        runtime_bytes       = 0
        query_p95_ms        = $candidate.query_p95_ms
        passages_per_second = $candidate.passages_per_second
        integration_cost    = $candidate.integration_cost
        coverage            = $candidate.coverage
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
$document | ConvertTo-Json -Depth 6 | Set-Content -Path "$root/candidates-$Slice.json" -Encoding utf8
Write-Output "wrote $root/candidates-$Slice.json"
