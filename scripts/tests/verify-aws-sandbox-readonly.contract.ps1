<#
.SYNOPSIS
Contract & behavioral tests for scripts/verify-aws-sandbox-readonly.ps1 (no live AWS or real creds).
#>
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$scriptPath = Join-Path $repoRoot "scripts\verify-aws-sandbox-readonly.ps1"

function Assert-True {
    param([bool]$Cond, [string]$Msg)
    if (-not $Cond) { throw "ASSERTION FAILED: $Msg" }
}

$rawScript = Get-Content -Raw -Path $scriptPath
$cliLines = ($rawScript -split "\r?\n" | Where-Object { $_ -match '\$discoverArgs|\bInvoke-CliCaptured\b' }) -join "`n"
Assert-True ($cliLines -notmatch '--output\b') "CLI invocation lines must not use legacy --output flag"
Assert-True ($rawScript -match '--out\b' -and $rawScript -match '--yes\b' -and $rawScript -match '--json-report\b') "Script must use --out, --yes, --json-report"
Assert-True ($rawScript -notmatch '\bsetx\b') "Script must never invoke setx"
Assert-True ($rawScript -match 'AWS_SHARED_CREDENTIALS_FILE' -and $rawScript -match 'finally') "Script must scope AWS_SHARED_CREDENTIALS_FILE in try/finally"
Assert-True ($rawScript -match 'discover.*--help') "Script must run discover --help preflight"
foreach ($pat in @('AKIA', 'ASIA', 'aws_secret_access_key', 'aws_session_token', 'PASS', 'PARTIAL', 'FAIL', 'BLOCKED')) {
    Assert-True ($rawScript.Contains($pat)) "Script missing contract token '$pat'"
}

$tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("p2a_verify_contract_" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpRoot | Out-Null

$savedCredEnv = $env:AWS_SHARED_CREDENTIALS_FILE
$hadCredEnv = Test-Path Env:AWS_SHARED_CREDENTIALS_FILE

function Invoke-Harness {
    param([hashtable]$ArgsMap)
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $out = & $scriptPath @ArgsMap 2>&1 | Out-String
        return [PSCustomObject]@{ ExitCode = $LASTEXITCODE; Output = $out }
    } catch {
        return [PSCustomObject]@{ ExitCode = 1; Output = $_.Exception.Message }
    } finally {
        $ErrorActionPreference = $prevEap
    }
}

function Write-MockCli {
    param([string]$Dir, [string]$Mode)
    $isUnix = [System.Runtime.InteropServices.RuntimeInformation]::IsOSPlatform([System.Runtime.InteropServices.OSPlatform]::Linux) -or
        [System.Runtime.InteropServices.RuntimeInformation]::IsOSPlatform([System.Runtime.InteropServices.OSPlatform]::OSX)
    if ($isUnix) {
        $shPath = Join-Path $Dir "mock-cli-$Mode.sh"
        $shBody = switch ($Mode) {
            "bad_help" {
@'
#!/bin/sh
if [ "$1" = "discover" ] && [ "$2" = "--help" ]; then
  printf '%s\n' 'Usage: discover --target'
  exit 0
fi
exit 9
'@
            }
            "pass" {
@'
#!/bin/sh
if [ "$1" = "discover" ] && [ "$2" = "--help" ]; then
  printf '%s\n' '--out --yes --json-report --json'
  exit 0
fi
if [ "$1" = "validate" ]; then
  if [ "$2" = "--help" ]; then
    printf '%s\n' '--json'
    exit 0
  fi
  printf '%s\n' '{"ok":true,"error_count":0,"warning_count":0}'
  exit 0
fi
out_file=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --out) out_file="$2"; shift 2 ;;
    *) shift ;;
  esac
done
if [ -n "$out_file" ]; then
  printf '%s\n' 'schema: 1.2' > "$out_file"
fi
printf '%s\n' '{"requires_approval":true,"partial_failures":[]}'
exit 0
'@
            }
            "partial" {
@'
#!/bin/sh
if [ "$1" = "discover" ] && [ "$2" = "--help" ]; then
  printf '%s\n' '--out --yes --json-report --json'
  exit 0
fi
if [ "$1" = "validate" ]; then
  if [ "$2" = "--help" ]; then
    printf '%s\n' '--json'
    exit 0
  fi
  printf '%s\n' '{"ok":true,"error_count":0,"warning_count":0}'
  exit 0
fi
out_file=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --out) out_file="$2"; shift 2 ;;
    *) shift ;;
  esac
done
if [ -n "$out_file" ]; then
  printf '%s\n' 'schema: 1.2' > "$out_file"
fi
printf '%s\n' '{"requires_approval":true,"partial_failures":["ec2:AccessDenied"]}'
exit 0
'@
            }
            "fail" {
@'
#!/bin/sh
if [ "$1" = "discover" ] && [ "$2" = "--help" ]; then
  printf '%s\n' '--out --yes --json-report --json'
  exit 0
fi
if [ "$1" = "validate" ] && [ "$2" = "--help" ]; then
  printf '%s\n' '--json'
  exit 0
fi
printf '%s\n' 'discovery failed' >&2
exit 3
'@
            }
            "leak" {
@'
#!/bin/sh
if [ "$1" = "discover" ] && [ "$2" = "--help" ]; then
  printf '%s\n' '--out --yes --json-report --json'
  exit 0
fi
if [ "$1" = "validate" ] && [ "$2" = "--help" ]; then
  printf '%s\n' '--json'
  exit 0
fi
printf '%s\n' 'leaked AKIAIOSFODNN7EXAMPLE' >&2
exit 0
'@
            }
        }
        [System.IO.File]::WriteAllText($shPath, $shBody.Replace("`r`n", "`n"), (New-Object System.Text.UTF8Encoding($false)))
        & chmod +x $shPath
        if ($LASTEXITCODE -ne 0) { throw "Failed to chmod +x $shPath" }
        return $shPath
    }

    $cmdPath = Join-Path $Dir "mock-cli-$Mode.cmd"
    $psBody = switch ($Mode) {
        "bad_help" { 'if ($args -contains "--help") { Write-Output "Usage: discover --target"; exit 0 }; exit 9' }
        "pass"     { 'if ($args[0] -eq "validate") { if ($args -contains "--help") { Write-Output "--json"; exit 0 }; Write-Output "{""ok"":true,""error_count"":0,""warning_count"":0}"; exit 0 }; if ($args -contains "--help") { Write-Output "--out --yes --json-report"; exit 0 }; $i=[array]::IndexOf($args,"--out"); Set-Content -Path $args[$i+1] -Value "schema: 1.2"; Write-Output "{""requires_approval"":true,""partial_failures"":[]}"; exit 0' }
        "partial"  { 'if ($args[0] -eq "validate") { if ($args -contains "--help") { Write-Output "--json"; exit 0 }; Write-Output "{""ok"":true,""error_count"":0,""warning_count"":0}"; exit 0 }; if ($args -contains "--help") { Write-Output "--out --yes --json-report"; exit 0 }; $i=[array]::IndexOf($args,"--out"); Set-Content -Path $args[$i+1] -Value "schema: 1.2"; Write-Output "{""requires_approval"":true,""partial_failures"":[""ec2:AccessDenied""]}"; exit 0' }
        "fail"     { 'if ($args[0] -eq "validate" -and ($args -contains "--help")) { Write-Output "--json"; exit 0 }; if ($args -contains "--help") { Write-Output "--out --yes --json-report"; exit 0 }; [Console]::Error.WriteLine("discovery failed"); exit 3' }
        "leak"     { 'if ($args[0] -eq "validate" -and ($args -contains "--help")) { Write-Output "--json"; exit 0 }; if ($args -contains "--help") { Write-Output "--out --yes --json-report"; exit 0 }; [Console]::Error.WriteLine("leaked AKIAIOSFODNN7EXAMPLE"); exit 0' }
    }
    $psFile = Join-Path $Dir "mock-$Mode.ps1"
    Set-Content -Path $psFile -Value $psBody -Encoding ASCII
    Set-Content -Path $cmdPath -Value "@powershell -NoProfile -ExecutionPolicy Bypass -File `"$psFile`" %*" -Encoding ASCII
    return $cmdPath
}

try {
    $dummyIni = Join-Path $tmpRoot "creds.ini"
    Set-Content -Path $dummyIni -Value "[p2a-readonly]`r`naws_access_key_id = dummy`r`naws_secret_access_key = dummy" -Encoding ASCII

    # 1. Directory CredentialsFile -> BLOCKED + env restored
    $out1 = Join-Path $tmpRoot "out1"
    $r1 = Invoke-Harness @{ Profile = "p2a-readonly"; CredentialsFile = $tmpRoot; OutputDir = $out1; CliBinary = (Write-MockCli $tmpRoot "pass") }
    Assert-True ($r1.ExitCode -ne 0) "Directory CredentialsFile should fail"
    $ev1 = Get-Content -Raw (Join-Path $out1 "aws-manual-acceptance.json") | ConvertFrom-Json
    Assert-True ($ev1.status -eq "BLOCKED" -and $ev1.secret_leak_check -eq "NOT_RUN") "Expected BLOCKED + NOT_RUN"

    # 2. Preflight --help mismatch -> BLOCKED
    $out2 = Join-Path $tmpRoot "out2"
    $r2 = Invoke-Harness @{ Profile = "p2a-readonly"; CredentialsFile = $dummyIni; OutputDir = $out2; CliBinary = (Write-MockCli $tmpRoot "bad_help") }
    Assert-True ($r2.ExitCode -ne 0) "Preflight mismatch should fail"
    $ev2 = Get-Content -Raw (Join-Path $out2 "aws-manual-acceptance.json") | ConvertFrom-Json
    Assert-True ($ev2.status -eq "BLOCKED") "Expected BLOCKED on preflight mismatch"

    # 3. PASS
    $out3 = Join-Path $tmpRoot "out3"
    $r3 = Invoke-Harness @{ Profile = "p2a-readonly"; CredentialsFile = $dummyIni; OutputDir = $out3; CliBinary = (Write-MockCli $tmpRoot "pass") }
    Assert-True ($r3.ExitCode -eq 0) "Expected PASS exit 0, got $($r3.ExitCode): $($r3.Output)"
    $ev3 = Get-Content -Raw (Join-Path $out3 "aws-manual-acceptance.json") | ConvertFrom-Json
    Assert-True ($ev3.status -eq "PASS" -and $ev3.secret_leak_check -eq "PASS" -and $ev3.partial_failure_count -eq 0) "Expected PASS evidence"

    # 4. PARTIAL
    $out4 = Join-Path $tmpRoot "out4"
    $r4 = Invoke-Harness @{ Profile = "p2a-readonly"; CredentialsFile = $dummyIni; OutputDir = $out4; CliBinary = (Write-MockCli $tmpRoot "partial") }
    Assert-True ($r4.ExitCode -eq 0) "Expected PARTIAL exit 0"
    $ev4 = Get-Content -Raw (Join-Path $out4 "aws-manual-acceptance.json") | ConvertFrom-Json
    Assert-True ($ev4.status -eq "PARTIAL" -and $ev4.partial_failure_count -eq 1) "Expected PARTIAL evidence"

    # 5. FAIL
    $out5 = Join-Path $tmpRoot "out5"
    $r5 = Invoke-Harness @{ Profile = "p2a-readonly"; CredentialsFile = $dummyIni; OutputDir = $out5; CliBinary = (Write-MockCli $tmpRoot "fail") }
    Assert-True ($r5.ExitCode -ne 0) "Expected FAIL non-zero exit"
    $ev5 = Get-Content -Raw (Join-Path $out5 "aws-manual-acceptance.json") | ConvertFrom-Json
    Assert-True ($ev5.status -eq "FAIL") "Expected FAIL evidence"

    # 6. Secret leak abort
    $out6 = Join-Path $tmpRoot "out6"
    $r6 = Invoke-Harness @{ Profile = "p2a-readonly"; CredentialsFile = $dummyIni; OutputDir = $out6; CliBinary = (Write-MockCli $tmpRoot "leak") }
    Assert-True ($r6.ExitCode -ne 0) "Expected secret leak abort"
    $ev6 = Get-Content -Raw (Join-Path $out6 "aws-manual-acceptance.json") | ConvertFrom-Json
    Assert-True ($ev6.status -eq "FAIL" -and $ev6.secret_leak_check -eq "FAIL") "Expected FAIL + secret_leak_check=FAIL"

    # Verify process env restoration
    if ($hadCredEnv) {
        Assert-True ($env:AWS_SHARED_CREDENTIALS_FILE -ceq $savedCredEnv) "AWS_SHARED_CREDENTIALS_FILE was mutated"
    } else {
        Assert-True (-not (Test-Path Env:AWS_SHARED_CREDENTIALS_FILE)) "AWS_SHARED_CREDENTIALS_FILE leaked into parent env"
    }

    Write-Output "PASS: verify-aws-sandbox-readonly.contract.ps1 (static + 6 behavioral contract checks passed)"
} finally {
    Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue
}
