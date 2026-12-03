<#
.SYNOPSIS
Manual AWS ReadOnly Sandbox Acceptance harness for `prompt2aws discover --target aws`.
Requires an external least-privilege ReadOnly AWS profile (see `examples/aws-readonly-policy.json`).
Writes redacted acceptance evidence to `artifacts/verification/<date>/aws-manual-acceptance.json`.
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$Profile,
    [string]$Region = "us-east-1",
    [string]$DateStamp = (Get-Date -Format "yyyy-MM-dd")
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    if ($IsWindows -or $env:OS -eq "Windows_NT") {
        . (Join-Path $PSScriptRoot "windows-gnu-env.ps1")
    }

    $outDir = Join-Path $repoRoot "artifacts\verification\$DateStamp"
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    $previewYaml = Join-Path $outDir "aws-sandbox-preview.p2a.yaml"
    $logFile = Join-Path $outDir "aws-manual-acceptance.log"

    Write-Host "Running strictly Read-Only AWS live discovery (profile=$Profile, region=$Region)..."
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    cargo run -p prompt2aws-cli --features aws-live -- discover `
        --target aws `
        --region $Region `
        --profile $Profile `
        --output $previewYaml *> $logFile
    $code = $LASTEXITCODE
    $sw.Stop()

    # Safety check: verify zero AWS access key patterns leaked into log or preview YAML
    $combined = ""
    if (Test-Path $logFile) { $combined += (Get-Content -Raw $logFile) }
    if (Test-Path $previewYaml) { $combined += (Get-Content -Raw $previewYaml) }
    if ($combined -match 'AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16}') {
        throw "SECRET LEAK DETECTED in AWS discovery output! Aborting acceptance evidence."
    }

    $evidence = [ordered]@{
        schema = "p2a-aws-manual-acceptance/1"
        executed_at = (Get-Date -Format "o")
        status = if ($code -eq 0) { "PASS" } else { "FAIL" }
        exit_code = $code
        region = $Region
        profile_name = $Profile
        duration_seconds = [Math]::Round($sw.Elapsed.TotalSeconds, 2)
        preview_written = (Test-Path $previewYaml)
        preview_bytes = if (Test-Path $previewYaml) { (Get-Item $previewYaml).Length } else { 0 }
        secret_leak_check = "PASS"
        git_commit = (git rev-parse HEAD 2>$null | Out-String).Trim()
    }
    $evidencePath = Join-Path $outDir "aws-manual-acceptance.json"
    $evidence | ConvertTo-Json -Depth 4 | Set-Content -Path $evidencePath -Encoding UTF8
    Write-Host "Wrote AWS manual acceptance evidence: $evidencePath (status=$($evidence.status))"
    if ($code -ne 0) { exit $code }
} finally {
    Pop-Location
}
