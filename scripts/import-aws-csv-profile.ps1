<#
.SYNOPSIS
0-Echo converter from AWS Console access-key CSV into standard INI credentials profile.
Never echoes secrets, never deletes the source CSV, writes atomically with rollback, and applies owner-only NTFS ACLs.
#>
param(
    [string]$CsvPath = "D:\Cloud\.aws\credentials\p2a-readonly_accessKeys.csv",
    [string]$ProfileName = "p2a-readonly",
    [string]$TargetIniPath = (Join-Path $env:USERPROFILE ".aws\credentials"),
    [switch]$WhatIf,
    [switch]$SkipAcl
)

$ErrorActionPreference = "Stop"

function Parse-StrictCsvRow {
    param([string]$Line)
    $fields = New-Object System.Collections.Generic.List[string]
    $sb = New-Object System.Text.StringBuilder
    $inQuotes = $false
    $justClosedQuote = $false
    $len = $Line.Length
    for ($i = 0; $i -lt $len; $i++) {
        $ch = $Line[$i]
        if ($inQuotes) {
            if ($ch -eq '"') {
                if (($i + 1) -lt $len -and $Line[$i + 1] -eq '"') {
                    [void]$sb.Append('"')
                    $i++
                } else {
                    $inQuotes = $false
                    $justClosedQuote = $true
                }
            } else {
                [void]$sb.Append($ch)
            }
        } else {
            if ($ch -eq ',') {
                $fields.Add($sb.ToString().Trim())
                [void]$sb.Clear()
                $justClosedQuote = $false
            } elseif ($ch -eq '"' -and $sb.Length -eq 0 -and -not $justClosedQuote) {
                $inQuotes = $true
            } elseif ($justClosedQuote -and [char]::IsWhiteSpace($ch)) {
                continue
            } elseif ($justClosedQuote) {
                throw "Malformed CSV: unexpected character after closing quote."
            } else {
                [void]$sb.Append($ch)
            }
        }
    }
    if ($inQuotes) {
        throw "Malformed CSV: unclosed quoted field."
    }
    $fields.Add($sb.ToString().Trim())
    return ,$fields.ToArray()
}

$ak = $null
$sk = $null
$rawCsv = $null
$lines = $null
$existingLines = $null
$outLines = $null
$tmpPath = $null
$bakPath = $null

try {
    if ([string]::IsNullOrWhiteSpace($ProfileName) -or ($ProfileName -cnotmatch '^[A-Za-z0-9_.-]{1,64}$') -or ($ProfileName -match '\.\.')) {
        throw "Invalid ProfileName '$ProfileName'. Expected [A-Za-z0-9_.-]{1,64} without '..'."
    }
    if ([string]::IsNullOrWhiteSpace($CsvPath)) {
        throw "CsvPath must not be empty."
    }
    if ([string]::IsNullOrWhiteSpace($TargetIniPath)) {
        throw "TargetIniPath must not be empty."
    }
    if (Test-Path -LiteralPath $CsvPath -PathType Container) {
        throw "CsvPath '$CsvPath' points to a directory; expected an AWS accessKeys CSV file."
    }
    if (-not (Test-Path -LiteralPath $CsvPath -PathType Leaf)) {
        throw "CsvPath '$CsvPath' does not exist."
    }
    if (Test-Path -LiteralPath $TargetIniPath -PathType Container) {
        throw "TargetIniPath '$TargetIniPath' points to a directory; expected an INI credentials file."
    }

    $csvItem = Get-Item -LiteralPath $CsvPath
    if ($csvItem.Length -le 0) {
        throw "CsvPath '$CsvPath' is empty."
    }
    if ($csvItem.Length -gt 65536) {
        throw "CsvPath '$CsvPath' exceeds maximum expected AWS CSV size (64 KiB)."
    }

    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    $rawCsv = [System.IO.File]::ReadAllText($CsvPath, [System.Text.Encoding]::UTF8)
    if ($rawCsv.Length -gt 0 -and $rawCsv[0] -eq [char]0xFEFF) {
        $rawCsv = $rawCsv.Substring(1)
    }

    $lines = @($rawCsv -split "\r?\n" | Where-Object { $_.Trim().Length -gt 0 })
    $rawCsv = $null
    if ($lines.Count -ne 2) {
        throw "AWS credentials CSV must contain exactly 1 header row and 1 credential row (found $($lines.Count) non-empty lines)."
    }

    $headers = Parse-StrictCsvRow -Line $lines[0]
    if ($headers.Count -ne 2 -or $headers[0] -cne "Access key ID" -or $headers[1] -cne "Secret access key") {
        throw "Unexpected CSV columns. Expected exact headers: 'Access key ID,Secret access key'."
    }

    $row = Parse-StrictCsvRow -Line $lines[1]
    $lines = $null
    if ($row.Count -ne 2) {
        throw "Malformed CSV data row: expected 2 columns, found $($row.Count)."
    }

    $ak = $row[0].Trim()
    $sk = $row[1].Trim()
    $row = $null

    if ([string]::IsNullOrWhiteSpace($ak) -or [string]::IsNullOrWhiteSpace($sk)) {
        throw "CSV credential fields must not be empty."
    }
    if ($ak -match '[\r\n\x00-\x1F]' -or $sk -match '[\r\n\x00-\x1F]') {
        throw "CSV credential fields contain invalid control characters."
    }

    if ($WhatIf) {
        Write-Output "WhatIf: CsvPath=$CsvPath TargetIniPath=$TargetIniPath ProfileName=$ProfileName action=would_upsert"
        return
    }

    $outLines = New-Object System.Collections.Generic.List[string]
    if (Test-Path -LiteralPath $TargetIniPath -PathType Leaf) {
        $existingLines = [System.IO.File]::ReadAllLines($TargetIniPath, $utf8NoBom)
        $inTargetSection = $false
        foreach ($line in $existingLines) {
            $trimmed = $line.Trim()
            if ($trimmed -match '^\[([^\]]+)\]$') {
                $secName = $matches[1].Trim()
                $inTargetSection = ($secName -ceq $ProfileName)
                if ($inTargetSection) {
                    continue
                }
            }
            if ($inTargetSection) {
                continue
            }
            $outLines.Add($line)
        }
        $existingLines = $null
    }

    if ($outLines.Count -gt 0 -and $outLines[$outLines.Count - 1].Trim().Length -gt 0) {
        $outLines.Add("")
    }
    $outLines.Add("[$ProfileName]")
    $outLines.Add("aws_access_key_id = $ak")
    $outLines.Add("aws_secret_access_key = $sk")

    $parentDir = Split-Path -Parent $TargetIniPath
    if (-not [string]::IsNullOrWhiteSpace($parentDir) -and -not (Test-Path -LiteralPath $parentDir)) {
        New-Item -ItemType Directory -Force -Path $parentDir | Out-Null
    }

    $guid = [Guid]::NewGuid().ToString("N")
    $tmpPath = "$TargetIniPath.$PID.$guid.tmp"
    $bakPath = "$TargetIniPath.$PID.$guid.bak"

    $writer = New-Object System.IO.StreamWriter($tmpPath, $false, $utf8NoBom)
    try {
        foreach ($l in $outLines) {
            $writer.WriteLine($l)
        }
        $writer.Flush()
    } finally {
        $writer.Dispose()
    }
    $outLines = $null

    $hadOriginal = Test-Path -LiteralPath $TargetIniPath -PathType Leaf
    if ($hadOriginal) {
        [System.IO.File]::Replace($tmpPath, $TargetIniPath, $bakPath, $true)
    } else {
        [System.IO.File]::Move($tmpPath, $TargetIniPath)
    }

    if (-not $SkipAcl) {
        $owner = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
        if ([string]::IsNullOrWhiteSpace($owner)) {
            $owner = if ($env:USERDOMAIN) { "$($env:USERDOMAIN)\$($env:USERNAME)" } else { $env:USERNAME }
        }
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try {
            $null = & icacls $TargetIniPath /inheritance:r /grant:r "${owner}:(R,W)" 2>&1
            $aclCode = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $prevEap
        }
        if ($aclCode -ne 0) {
            if ($hadOriginal -and (Test-Path -LiteralPath $bakPath -PathType Leaf)) {
                [System.IO.File]::Copy($bakPath, $TargetIniPath, $true)
            } elseif (-not $hadOriginal -and (Test-Path -LiteralPath $TargetIniPath -PathType Leaf)) {
                Remove-Item -LiteralPath $TargetIniPath -Force -ErrorAction SilentlyContinue
            }
            throw "Failed to apply owner-only NTFS ACL on target credentials file (icacls exit $aclCode); rolled back target file."
        }
    }

    if ($bakPath -and (Test-Path -LiteralPath $bakPath -PathType Leaf)) {
        Remove-Item -LiteralPath $bakPath -Force -ErrorAction SilentlyContinue
    }
    Write-Output "Imported AWS profile '$ProfileName' into '$TargetIniPath' (acl_applied=$(-not $SkipAcl))."
} finally {
    $ak = $null
    $sk = $null
    $rawCsv = $null
    $lines = $null
    $existingLines = $null
    $outLines = $null
    if ($tmpPath -and (Test-Path -LiteralPath $tmpPath -PathType Leaf)) {
        Remove-Item -LiteralPath $tmpPath -Force -ErrorAction SilentlyContinue
    }
    if ($bakPath -and (Test-Path -LiteralPath $bakPath -PathType Leaf)) {
        Remove-Item -LiteralPath $bakPath -Force -ErrorAction SilentlyContinue
    }
}
