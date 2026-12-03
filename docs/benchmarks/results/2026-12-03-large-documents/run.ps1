# ADR-0058 large-document probe.
#
# Builds the internal large_pdf_probe example, runs it against the generated
# fixture, samples peak working set every 20 ms, and writes a counts-only JSON
# record. The fixture path is not written to the record.
#
#   pwsh -File run.ps1 -Pdf T:\Temp\seeky-large-documents\fixture.pdf `
#       -Pdfium <repo>\apps\desktop\src-tauri\resources\pdfium\pdfium.dll
param(
    [Parameter(Mandatory = $true)][string]$Pdf,
    [Parameter(Mandatory = $true)][string]$Pdfium,
    [string]$Out = (Join-Path $PSScriptRoot 'probe.json')
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..\..')).Path
Push-Location $root
try {
    cargo build -p seeky-extract --release --example large_pdf_probe | Out-Host
    $exe = Join-Path $root 'target\release\examples\large_pdf_probe.exe'
    $stdout = Join-Path $env:TEMP ("seeky-large-probe-" + [Guid]::NewGuid().ToString('N') + '.out')
    $process = Start-Process -FilePath $exe -ArgumentList @($Pdf, $Pdfium) `
        -PassThru -NoNewWindow -RedirectStandardOutput $stdout
    $peak = 0L
    while (-not $process.HasExited) {
        try {
            $working = (Get-Process -Id $process.Id -ErrorAction Stop).WorkingSet64
            if ($working -gt $peak) { $peak = $working }
        } catch {}
        Start-Sleep -Milliseconds 20
    }
    $line = Get-Content $stdout | Select-Object -Last 1
    Remove-Item -LiteralPath $stdout -ErrorAction SilentlyContinue
    $record = $line | ConvertFrom-Json
    $record | Add-Member -NotePropertyName peak_working_set_bytes -NotePropertyValue $peak
    $record | Add-Member -NotePropertyName peak_working_set_mib -NotePropertyValue ([math]::Round($peak / 1MB, 1))
    $record | Add-Member -NotePropertyName cpu -NotePropertyValue (Get-CimInstance Win32_Processor | Select-Object -First 1 -ExpandProperty Name)
    $record | Add-Member -NotePropertyName os -NotePropertyValue ((Get-CimInstance Win32_OperatingSystem).Caption + ' ' + (Get-CimInstance Win32_OperatingSystem).Version)
    $record | Add-Member -NotePropertyName pdfium_version -NotePropertyValue ((Get-Item $Pdfium).VersionInfo.FileVersion)
    $record | Add-Member -NotePropertyName measured_at -NotePropertyValue (Get-Date -Format o)
    $record | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $Out
    Get-Content -LiteralPath $Out
} finally {
    Pop-Location
}
