# Render run-batch-sweep.ps1 output (sweep-runs.json) as a Markdown table, so
# report numbers are generated, never hand-edited. Optional -Lexical adds the
# lexical-only floor (index.metadata.json of a semantic=false run).
param(
    [Parameter(Mandatory)] [string] $Runs,
    [string] $Lexical
)
$ErrorActionPreference = 'Stop'
$rows = Get-Content $Runs -Raw | ConvertFrom-Json
$inv = [System.Globalization.CultureInfo]::InvariantCulture
'| Batch | Backend | Provider | Passages | Elapsed (s) | Passages/s | Peak VRAM (MiB) | Mean GPU util (%) |'
'|---:|---|---|---:|---:|---:|---:|---:|'
foreach ($r in $rows | Sort-Object batch_size, backend) {
    '| {0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} |' -f $r.batch_size, $r.backend, $r.provider, $r.chunks,
        ([math]::Round($r.elapsed_ms / 1000.0, 1)).ToString($inv), ([double]$r.passages_per_s).ToString('0.00', $inv),
        $r.peak_vram_mib, ([double]$r.mean_gpu_util_pct).ToString('0.0', $inv)
}
if ($Lexical) {
    $m = Get-Content $Lexical -Raw | ConvertFrom-Json
    ''
    'Lexical-only floor (no embedder): {0} documents, {1} passages in {2} s ({3} passages/s).' -f $m.counts.documents,
        $m.counts.chunks, ([math]::Round($m.timings.elapsed_ms / 1000.0, 1)).ToString($inv),
        ($m.counts.chunks / ($m.timings.elapsed_ms / 1000.0)).ToString('0.00', $inv)
}
