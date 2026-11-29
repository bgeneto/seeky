# Composes a WP-2.9 Stage A candidates manifest from the driver's measured
# statistics. It never edits a number: every figure comes from
# `raw/<model>-<slice>-<variant>[-mrl<d>].json`, written beside the TREC run by
# `vector-screen`.
#
# The manifest declares `area: "embedder"` because `seeky-bench bakeoff` has no
# `vector` area and adding one is a `tools/seeky-bench/src` change outside this
# work package's owned paths (proposed in the PR). The area selects only the
# budget rows printed beside the metrics: S2 (the hybrid-stage p95 the dense
# component must leave room inside) and I3 (indexing throughput). `model_bytes`
# stays null on purpose, so the D2 download ceiling is reported as not measured
# instead of failing an index against a download budget.
#
#   pwsh -File build-candidates.ps1 -Slice mldr-pt
param(
    [Parameter(Mandatory = $true)][string]$Slice,
    [string]$Raw = "$PSScriptRoot/raw",
    [string]$Output = ""
)

$ErrorActionPreference = "Stop"
if ([string]::IsNullOrEmpty($Output)) { $Output = Join-Path $PSScriptRoot "candidates-$Slice.json" }

# id -> (revision, variant label, integration cost, coverage-ish note)
$variants = [ordered]@{
    'exact-f32'       = @{ revision = 'seeky-0.1.0'; variant = 'sqlite-exact-f32-scan'; integration = 'as built: vectors in the store file, every query materializes every vector through the embedding-cache join'; engine = 'sqlite-3.54.1' }
    'flat-f32'        = @{ revision = 'seeky-0.1.0'; variant = 'contiguous-exact-f32'; integration = 'control: same answers as the baseline over one buffer, so the difference is the store round trip'; engine = 'rust' }
    'int8'            = @{ revision = 'seeky-0.1.0'; variant = 'scalar-int8-first-pass'; integration = 'external component: 1 byte/dim, one symmetric step per instance, row tombstones'; engine = 'rust' }
    'int8-rescore'    = @{ revision = 'seeky-0.1.0'; variant = 'scalar-int8-plus-f32-rescore'; integration = 'external component: 5 bytes/dim (codes plus the f32 copy rescoring needs)'; engine = 'rust' }
    'binary'          = @{ revision = 'seeky-0.1.0'; variant = 'binary-sign-hamming-first-pass'; integration = 'external component: 0.125 byte/dim, needs a wider probe for the same recall'; engine = 'rust' }
    'binary-rescore'  = @{ revision = 'seeky-0.1.0'; variant = 'binary-sign-plus-f32-rescore'; integration = 'external component: 4.125 bytes/dim'; engine = 'rust' }
    'usearch-f32'     = @{ revision = 'usearch-2.26.6'; variant = 'hnsw-m16-f32'; integration = 'new crate: Apache-2.0, C++ core behind cxx; graph must be reserved before insertion; mmap view'; engine = 'usearch' }
    'usearch-i8'      = @{ revision = 'usearch-2.26.6'; variant = 'hnsw-m16-i8'; integration = 'new crate: Apache-2.0, C++ core behind cxx; i8 codes plus one scale'; engine = 'usearch' }
}
$matryoshka = @(256, 128)

$candidates = @()
foreach ($model in @('bekko-a8m', 'bekko-a25m', 'granite-97m-r2', 'gte-multilingual-base', 'arctic-m-v2', 'granite-311m-r2')) {
    foreach ($id in $variants.Keys) {
        $name = "$model-$Slice-$id"
        $statsPath = Join-Path $Raw "$name.json"
        if (-not (Test-Path $statsPath)) { continue }
        $stats = Get-Content $statsPath -Raw | ConvertFrom-Json
        $entry = $variants[$id]
        $seconds = [math]::Max([double]$stats.component_ms, 1.0) / 1000.0
        $candidates += [ordered]@{
            id                 = $name
            revision           = $entry.revision
            variant            = $entry.variant
            engine             = $entry.engine
            new_engine         = ($id -like 'usearch-*')
            run_trec           = "raw/$name.trec"
            model_bytes        = $null
            runtime_bytes      = [int64]$stats.derived_index_bytes
            load_ms            = [math]::Round($stats.component_ms, 3)
            query_p95_ms       = [math]::Round($stats.query_p95_ms, 4)
            passages_per_second = [math]::Round($stats.documents / $seconds, 2)
            integration_cost   = $entry.integration
            coverage           = "$($stats.dimension) dims; $($stats.documents) documents; Windows x64 T2 host"
        }
        if ($model -in @('bekko-a8m', 'bekko-a25m')) {
            foreach ($dimension in $matryoshka) {
                $mrlName = "$model-$Slice-$id-mrl$dimension"
                $mrlStatsPath = Join-Path $Raw "$mrlName.json"
                if (-not (Test-Path $mrlStatsPath)) { continue }
                $mrl = Get-Content $mrlStatsPath -Raw | ConvertFrom-Json
                $mrlSeconds = [math]::Max([double]$mrl.component_ms, 1.0) / 1000.0
                $candidates += [ordered]@{
                    id                 = $mrlName
                    revision           = $entry.revision
                    variant            = "$($entry.variant)-matryoshka-$dimension"
                    engine             = $entry.engine
                    new_engine         = ($id -like 'usearch-*')
                    run_trec           = "raw/$mrlName.trec"
                    model_bytes        = $null
                    runtime_bytes      = [int64]$mrl.derived_index_bytes
                    load_ms            = [math]::Round($mrl.component_ms, 3)
                    query_p95_ms       = [math]::Round($mrl.query_p95_ms, 4)
                    passages_per_second = [math]::Round($mrl.documents / $mrlSeconds, 2)
                    integration_cost   = $entry.integration
                    coverage           = "Matryoshka $dimension dims; $($mrl.documents) documents; Windows x64 T2 host"
                }
            }
        }
    }
}
if ($candidates.Count -eq 0) { throw "no statistics found for slice $Slice under $Raw" }

$document = [ordered]@{
    schema_version = 1
    area           = 'embedder'
    corpus         = $Slice
    split          = 'dev'
    limit          = 100
    candidates     = $candidates
}
$document | ConvertTo-Json -Depth 6 | Set-Content -Path $Output -Encoding utf8
Write-Output "wrote $Output ($($candidates.Count) candidates, slice $Slice)"
