# ADR-0058 large-document fixture generator.
#
# Creates a deterministic 1,305-page text-layer PDF near 259 MiB: 12 lines of
# 78 ASCII characters per page, plus one unreferenced stream that carries the
# remaining bytes. The stream is intentionally not an image: this fixture
# measures page/text volume and lazy PDF loading, not image decode. The file is
# scratch data and is never committed.
#
#   pwsh -File generate.ps1 -Out T:\Temp\seeky-large-documents\fixture.pdf
param(
    [Parameter(Mandatory = $true)][string]$Out,
    [int]$Pages = 1305,
    [long]$TargetBytes = 271677809
)

$ErrorActionPreference = 'Stop'
$offsets = @{}
$fs = [System.IO.File]::Create($Out)
$bw = [System.IO.BinaryWriter]::new($fs)

function Write-Ascii([string]$Text) {
    $bytes = [System.Text.Encoding]::ASCII.GetBytes($Text)
    $bw.Write($bytes)
}

function Start-Object([int]$Number) {
    $offsets[$Number] = $fs.Position
    Write-Ascii "$Number 0 obj`n"
}

Write-Ascii "%PDF-1.7`n"

Start-Object 1
Write-Ascii "<< /Type /Catalog /Pages 2 0 R >>`nendobj`n"

$kids = (4..(3 + $Pages) | ForEach-Object { "$_ 0 R" }) -join ' '
Start-Object 2
Write-Ascii "<< /Type /Pages /Kids [$kids] /Count $Pages >>`nendobj`n"

Start-Object 3
Write-Ascii "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>`nendobj`n"

$sentence = "The renewal term is twelve months and renews automatically unless either party gives written notice at least thirty days before the anniversary date. "
for ($page = 1; $page -le $Pages; $page++) {
    $pageObject = 3 + $page
    $contentObject = 3 + $Pages + $page
    $text = ("Page $page. " + ($sentence * 10))
    $lines = [System.Collections.Generic.List[string]]::new()
    for ($line = 0; $line -lt 12; $line++) {
        $start = $line * 78
        if ($start + 78 -le $text.Length) {
            $lines.Add($text.Substring($start, 78))
        } else {
            $lines.Add($text.Substring($start))
        }
    }
    $stream = ""
    for ($line = 0; $line -lt $lines.Count; $line++) {
        $escaped = $lines[$line].Replace('\', '\\').Replace('(', '\(').Replace(')', '\)')
        $y = 760 - ($line * 60)
        $stream += "BT /F1 8 Tf 20 $y Td ($escaped) Tj ET`n"
    }

    Start-Object $pageObject
    Write-Ascii "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents $contentObject 0 R /Resources << /Font << /F1 3 0 R >> >> >>`nendobj`n"

    Start-Object $contentObject
    Write-Ascii "<< /Length $($stream.Length) >>`nstream`n$stream`nendstream`nendobj`n"
}

$bigObject = 5000
$current = $fs.Position
$xrefEntries = 5001
$xrefBudget = ($xrefEntries * 20) + 4096
$bigLength = $TargetBytes - $current - $xrefBudget
if ($bigLength -lt 1024) { throw "target is smaller than the generated text" }

Start-Object $bigObject
Write-Ascii "<< /Length $bigLength >>`nstream`n"
$chunk = New-Object byte[] (1024 * 1024)
$remaining = $bigLength
while ($remaining -gt 0) {
    $count = [Math]::Min([long]$chunk.Length, $remaining)
    $bw.Write($chunk, 0, [int]$count)
    $remaining -= $count
}
Write-Ascii "`nendstream`nendobj`n"

$xref = $fs.Position
$xrefText = [System.Text.StringBuilder]::new()
[void]$xrefText.Append("xref`n0 $xrefEntries`n")
for ($number = 0; $number -le 5000; $number++) {
    if ($number -eq 0) {
        [void]$xrefText.Append("0000000000 65535 f `n")
    } elseif ($offsets.ContainsKey($number)) {
        [void]$xrefText.Append(("{0:D10} 00000 n `n" -f $offsets[$number]))
    } else {
        [void]$xrefText.Append("0000000000 65535 f `n")
    }
}
[void]$xrefText.Append("trailer`n<< /Size $xrefEntries /Root 1 0 R >>`nstartxref`n$xref`n%%EOF`n")
Write-Ascii $xrefText.ToString()

$bw.Flush()
$fs.Dispose()
Write-Output "wrote=$Out bytes=$((Get-Item $Out).Length) pages=$Pages"
