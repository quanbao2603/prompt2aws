<#
.SYNOPSIS
Contract & behavioral tests for scripts/import-aws-csv-profile.ps1 (synthetic fake keys only).
#>
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$scriptPath = Join-Path $repoRoot "scripts\import-aws-csv-profile.ps1"

$dummyAk1 = "AKIAIOSFODNN7EXAMPLE"
$dummySk1 = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"
$dummyAk2 = "AKIAI44QH8DHBEXAMPLE"
$dummySk2 = "je7MtGbClwBF/2Zp9Utk/h3yCo8nvbEXAMPLEKEY"

function Assert-True {
    param([bool]$Cond, [string]$Msg)
    if (-not $Cond) { throw "ASSERTION FAILED: $Msg" }
}

function Invoke-Importer {
    param([hashtable]$NamedArgs)
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $global:LASTEXITCODE = 0
    try {
        $out = & $scriptPath @NamedArgs 2>&1 | Out-String
        $code = $LASTEXITCODE
        return [PSCustomObject]@{ ExitCode = $code; Output = $out }
    } catch {
        return [PSCustomObject]@{ ExitCode = 1; Output = $_.Exception.Message }
    } finally {
        $global:LASTEXITCODE = 0
        $ErrorActionPreference = $prevEap
    }
}

function Assert-NoSecretEcho {
    param([string]$Text)
    Assert-True (-not $Text.Contains($dummyAk1)) "Output leaked dummyAk1"
    Assert-True (-not $Text.Contains($dummySk1)) "Output leaked dummySk1"
    Assert-True (-not $Text.Contains($dummyAk2)) "Output leaked dummyAk2"
    Assert-True (-not $Text.Contains($dummySk2)) "Output leaked dummySk2"
}

$tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("p2a_csv_test_" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpRoot | Out-Null

try {
    # 1. Valid import + ACL + 0-echo + source CSV preserved
    $csvValid = Join-Path $tmpRoot "valid.csv"
    Set-Content -Path $csvValid -Value "`"Access key ID`",`"Secret access key`"`r`n$dummyAk1,$dummySk1" -Encoding UTF8
    $ini1 = Join-Path $tmpRoot "aws1\credentials"
    $res = Invoke-Importer @{ CsvPath = $csvValid; ProfileName = "p2a-readonly"; TargetIniPath = $ini1 }
    Assert-True ($res.ExitCode -eq 0) "Valid import failed: $($res.Output)"
    Assert-NoSecretEcho $res.Output
    Assert-True (Test-Path -LiteralPath $csvValid -PathType Leaf) "Source CSV must NOT be deleted"
    $raw1 = Get-Content -Raw -Path $ini1
    Assert-True ($raw1 -match '\[p2a-readonly\]') "Missing [p2a-readonly] section"
    Assert-True ($raw1.Contains("aws_access_key_id = $dummyAk1")) "Missing access key"
    Assert-True ($raw1.Contains("aws_secret_access_key = $dummySk1")) "Missing secret key"

    $acl = Get-Acl -LiteralPath $ini1
    Assert-True ($acl.AreAccessRulesProtected) "ACL inheritance must be disabled"
    $badAccess = @($acl.Access | Where-Object { $_.IdentityReference.Value -match 'Everyone|BUILTIN\\Users|Authenticated Users' })
    Assert-True ($badAccess.Count -eq 0) "Unexpected non-owner ACL entries found"

    # 2. Preserve other profiles & upsert without duplicate section
    $ini2 = Join-Path $tmpRoot "credentials_multi"
    Set-Content -Path $ini2 -Value "# keep comment`r`n[default]`r`naws_access_key_id = AKIA1111111111111111`r`naws_secret_access_key = old_default`r`n`r`n[p2a-readonly]`r`naws_access_key_id = AKIAOLD0000000000000`r`naws_secret_access_key = old_ro`r`n" -Encoding UTF8
    $csv2 = Join-Path $tmpRoot "valid2.csv"
    Set-Content -Path $csv2 -Value "Access key ID,Secret access key`r`n$dummyAk2,$dummySk2" -Encoding ASCII
    $res2 = Invoke-Importer @{ CsvPath = $csv2; ProfileName = "p2a-readonly"; TargetIniPath = $ini2; SkipAcl = $true }
    Assert-True ($res2.ExitCode -eq 0) "Multi-profile upsert failed: $($res2.Output)"
    Assert-NoSecretEcho $res2.Output
    $raw2 = Get-Content -Raw -Path $ini2
    Assert-True ($raw2.Contains("[default]") -and $raw2.Contains("AKIA1111111111111111")) "Existing [default] profile was not preserved"
    Assert-True (([regex]::Matches($raw2, '\[p2a-readonly\]')).Count -eq 1) "Duplicate [p2a-readonly] section created"
    Assert-True ($raw2.Contains($dummyAk2) -and -not $raw2.Contains("AKIAOLD0000000000000")) "Upsert did not replace old key"

    # 3. -WhatIf writes nothing and creates no parent directory
    $iniWhatIf = Join-Path $tmpRoot "whatif_dir\credentials"
    $resWi = Invoke-Importer @{ CsvPath = $csvValid; ProfileName = "p2a-readonly"; TargetIniPath = $iniWhatIf; WhatIf = $true }
    Assert-True ($resWi.ExitCode -eq 0) "-WhatIf failed: $($resWi.Output)"
    Assert-NoSecretEcho $resWi.Output
    Assert-True ($resWi.Output -match 'action=would_upsert') "-WhatIf missing summary"
    Assert-True (-not (Test-Path -LiteralPath (Split-Path -Parent $iniWhatIf))) "-WhatIf created target dir"

    # 4. Reject directory paths
    $rDir1 = Invoke-Importer @{ CsvPath = $tmpRoot; ProfileName = "p2a-readonly"; TargetIniPath = $ini1; SkipAcl = $true }
    Assert-True ($rDir1.ExitCode -ne 0) "Should reject directory CsvPath"
    $rDir2 = Invoke-Importer @{ CsvPath = $csvValid; ProfileName = "p2a-readonly"; TargetIniPath = $tmpRoot; SkipAcl = $true }
    Assert-True ($rDir2.ExitCode -ne 0) "Should reject directory TargetIniPath"

    # 5. Reject invalid profile names
    foreach ($badProf in @("", "..", "a..b", "foo/bar", "foo\bar", "bad profile", ("a" * 65))) {
        $rProf = Invoke-Importer @{ CsvPath = $csvValid; ProfileName = $badProf; TargetIniPath = $ini1; SkipAcl = $true }
        Assert-True ($rProf.ExitCode -ne 0) "Should reject invalid profile '$badProf'"
    }

    # 6. Reject malformed CSVs (empty, header-only, >1 row, bad headers, extra col, oversized)
    $badCsvCases = @{
        "empty.csv"   = ""
        "header.csv"  = "Access key ID,Secret access key"
        "two_rows.csv" = "Access key ID,Secret access key`r`n$dummyAk1,$dummySk1`r`n$dummyAk2,$dummySk2"
        "bad_cols.csv" = "Wrong1,Wrong2`r`n$dummyAk1,$dummySk1"
        "extra_col.csv" = "Access key ID,Secret access key`r`n$dummyAk1,$dummySk1,extra"
        "blank_sk.csv" = "Access key ID,Secret access key`r`n$dummyAk1,"
        "oversized.csv" = ("Access key ID,Secret access key`r`n" + ("x" * 70000))
    }
    foreach ($k in $badCsvCases.Keys) {
        $p = Join-Path $tmpRoot $k
        [System.IO.File]::WriteAllText($p, $badCsvCases[$k])
        $rBad = Invoke-Importer @{ CsvPath = $p; ProfileName = "p2a-readonly"; TargetIniPath = $ini1; SkipAcl = $true }
        Assert-True ($rBad.ExitCode -ne 0) "Should reject malformed CSV '$k'"
        Assert-NoSecretEcho $rBad.Output
    }

    # 7. Atomic rollback when icacls fails
    $shimDir = Join-Path $tmpRoot "shim"
    New-Item -ItemType Directory -Force -Path $shimDir | Out-Null
    Set-Content -Path (Join-Path $shimDir "icacls.cmd") -Value "@exit /b 5" -Encoding ASCII
    $iniRb = Join-Path $tmpRoot "rollback_ini"
    $origContent = "[default]`r`naws_access_key_id = AKIAKEEP000000000000`r`naws_secret_access_key = keep_secret`r`n"
    [System.IO.File]::WriteAllText($iniRb, $origContent)
    $prevPath = $env:PATH
    $env:PATH = "$shimDir;$prevPath"
    try {
        $rRb = Invoke-Importer @{ CsvPath = $csvValid; ProfileName = "p2a-readonly"; TargetIniPath = $iniRb }
        Assert-True ($rRb.ExitCode -ne 0) "Expected failure when icacls exits 5"
        Assert-NoSecretEcho $rRb.Output
    } finally {
        $env:PATH = $prevPath
    }
    $afterRb = [System.IO.File]::ReadAllText($iniRb)
    Assert-True ($afterRb -ceq $origContent) "Atomic rollback failed to restore original INI"
    $leftovers = @(Get-ChildItem -Path $tmpRoot -Filter "rollback_ini.*" | Where-Object { $_.Extension -in @('.tmp', '.bak') })
    Assert-True ($leftovers.Count -eq 0) "Leftover temp/backup files after rollback"

    $global:LASTEXITCODE = 0
    Write-Output "PASS: import-aws-csv-profile.tests.ps1 (all 7 test groups passed, 0 secrets echoed)"
} finally {
    Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue
}
