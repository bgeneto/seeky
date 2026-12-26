# Drafts the sdc-v2 dev pool (decision log D-0104). Re-run to resume.
#
# The committed drafts were made with brief v1. The brief is part of the key of
# every cached reply, so this script takes v1 from the Git history (commit
# 48ee48d8). With another brief, emit refuses and draft asks for every pair again.
#
# Needs, in the environment (never committed):
#   SEEKY_DRAFT_API_KEY   key of the drafting endpoint
#   SEEKY_DRAFT_BASE_URL  OpenAI-compatible base URL ending in /v1
# and the sdc-s tree (corpus hash 3dbc2e22...) at bench/corpora/sdc/sdc-s,
# regenerated with materialized mtimes (see tools/qrels-drafter/README.md).
#
# Usage, from the repository root:
#   pwsh tools/pool-drafter/scripts/run-sdc-v2-dev.ps1 [-Mode draft|emit|plan] [-Limit N]

param(
    [ValidateSet("draft", "emit", "plan")][string]$Mode = "draft",
    [int]$Limit = 0,
    [ValidateRange(1, 16)][int]$Workers = 16,
    [int]$Timeout = 600
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path "$PSScriptRoot\..\..\..").Path
Set-Location $repo
$env:PYTHONPATH = "tools/pool-drafter"

$R = "docs/benchmarks/results/2026-11-30-baseline-b0"
$brief = Join-Path ([IO.Path]::GetTempPath()) "seeky-pool-judgment-brief-v1.md"
if ($Mode -ne "plan") {
    git show "48ee48d8:docs/benchmarks/pool-judgment-brief.md" > $brief
    if ($LASTEXITCODE -ne 0) { throw "brief v1 is not in the Git history of this clone" }
}
$arguments = @(
    "-m", "pool_drafter", $Mode,
    "--judgment-set", "bench/qrels/sdc/sdc-v1",
    "--split", "dev",
    "--corpus", "bench/corpora/sdc/sdc-s",
    "--output", "bench/qrels/sdc/pool-drafts/sdc-v2/dev",
    "--run", "b0-poc-lexical:b0-mtime-lexical=$R/quality-mtime-lexical-dev/run.trec",
    "--run", "b0-poc-cpu:b0-mtime-cpu=$R/quality-mtime-cpu-dev/run.trec",
    "--run", "b0-dense-only:b0-mtime-dense-only=$R/quality-mtime-dense-only-dev/run.trec"
)
if ($Mode -ne "plan") {
    $arguments += @(
        "--new-set-id", "sdc-v2",
        "--brief", $brief,
        "--model", "FUPiA",
        "--drafted-by", "llm:thinkingmachines/Inkling-2-Mini@c9d028302cd0f035fdf8e7e91f089a4ce94d2195"
    )
}
if ($Mode -eq "draft") {
    $arguments += @("--workers", "$Workers", "--timeout", "$Timeout")
    if ($Limit -gt 0) { $arguments += @("--limit", "$Limit") }
}
& python @arguments
exit $LASTEXITCODE
