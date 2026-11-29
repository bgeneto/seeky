# Journal screen for WP-3.6 (SPEC-0007-R29, §5.6 step 5).
#
# Windows exposes the USN change journal; FSEvents is macOS-only. This script
# records what the platform actually allows on this workstation so the report
# can decide whether a journal accelerator is worth an ADR.
#
# Run from the repository root:
#   pwsh docs/benchmarks/results/2026-11-29-reconcile/screen-journal.ps1

$ErrorActionPreference = "Continue"
$volume = "C:"

Write-Output "# Journal screen"
Write-Output "date=$((Get-Date).ToUniversalTime().ToString('o'))"
Write-Output "os=$([System.Runtime.InteropServices.RuntimeInformation]::OSDescription)"
Write-Output "arch=$([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture)"

Write-Output ""
Write-Output "## USN queryjournal $volume"
& fsutil usn queryjournal $volume 2>&1 | ForEach-Object { Write-Output $_ }

Write-Output ""
Write-Output "## USN readjournal $volume (unprivileged)"
$read = & fsutil usn readjournal $volume 2>&1
Write-Output ($read | Select-Object -First 5)
Write-Output "read_exit=$LASTEXITCODE"

Write-Output ""
Write-Output "## Volumes"
Get-Volume | Where-Object { $_.DriveLetter -in @("C", "T") } |
    Select-Object DriveLetter, FileSystemType, HealthStatus, SizeRemaining, Size |
    Format-Table -AutoSize | Out-String -Width 200 | Write-Output

Write-Output ""
Write-Output "## FSEvents"
Write-Output "platform=windows; FSEvents is not available on this host (macOS-only)."
