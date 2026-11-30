# Reviews the sdc-v2 dev pool with prompt v1 (decision log D-0104, ADR-0026).
# Re-run to resume; an unchanged query is answered from review-responses.jsonl.
#
# Needs, in the environment (never committed):
#   SEEKY_DRAFT_API_KEY   key of the reviewer endpoint
#   SEEKY_DRAFT_BASE_URL  OpenAI-compatible base URL ending in /v1
# and the sdc-s tree (corpus hash 3dbc2e22...) at bench/corpora/sdc/sdc-s,
# plus completed drafts in bench/qrels/sdc/pool-drafts/sdc-v2/dev.
#
# Usage, from the repository root:
#   pwsh tools/pool-drafter/scripts/run-sdc-v2-dev-review.ps1 `
#     -Model <endpoint model name> `
#     -ReviewedBy llm:<model-id>@<YYYY-MM-DD> `
#     -Output bench/qrels/sdc/reviews/sdc-v2.<reviewer>.prompt-v1.jsonl `
#     [-Workers 4] [-Limit 10]
#
# -ReviewedBy must be a model of another family than the drafter
# (llm:thinkingmachines/Inkling-2-Mini@...); the tool refuses its own family.

param(
    [Parameter(Mandatory = $true)][string]$Model,
    [Parameter(Mandatory = $true)][string]$ReviewedBy,
    [Parameter(Mandatory = $true)][string]$Output,
    [ValidateRange(1, 16)][int]$Workers = 4,
    [int]$Limit = 0
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path "$PSScriptRoot\..\..\..").Path
Set-Location $repo
$env:PYTHONPATH = "tools/pool-drafter"

$arguments = @(
    "-m", "pool_drafter", "review",
    "--judgment-set", "bench/qrels/sdc/sdc-v1",
    "--split", "dev",
    "--pool", "bench/qrels/sdc/pool-drafts/sdc-v2/dev",
    "--corpus", "bench/corpora/sdc/sdc-s",
    "--output", $Output,
    "--model", $Model,
    "--reviewed-by", $ReviewedBy,
    "--workers", "$Workers"
)
if ($Limit -gt 0) { $arguments += @("--limit", "$Limit") }
& python @arguments
exit $LASTEXITCODE
