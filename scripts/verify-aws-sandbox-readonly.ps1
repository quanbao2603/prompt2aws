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
    [string]$DateStamp = (Get-Date -Format "yyyy-MM-dd"),
    [string]$CredentialsFile = "",
    [string]$OutputDir = "",
    [string]$CliBinary = ""
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot

function Write-AcceptanceEvidence {
    param(
        [string]$Path,
        [string]$Status,
        [int]$ExitCode,
        [string]$Region,
        [string]$ProfileName,
        [double]$DurationSeconds,
        [string]$PreviewYaml,
        [string]$ReportJson,
        [int]$PartialFailureCount,
        [string]$SecretLeakCheck,
        [string]$Reason
    )
    $evidence = [ordered]@{
        schema                = "p2a-aws-manual-acceptance/1"
        executed_at           = (Get-Date -Format "o")
        status                = $Status
        exit_code             = $ExitCode
        region                = $Region
        profile_name          = $ProfileName
        duration_seconds      = $DurationSeconds
        preview_written       = (Test-Path -LiteralPath $PreviewYaml -PathType Leaf)
        preview_bytes         = if (Test-Path -LiteralPath $PreviewYaml -PathType Leaf) { (Get-Item -LiteralPath $PreviewYaml).Length } else { 0 }
        report_written        = (Test-Path -LiteralPath $ReportJson -PathType Leaf)
        partial_failure_count = $PartialFailureCount
        secret_leak_check     = $SecretLeakCheck
        reason                = $Reason
        git_commit            = (git rev-parse HEAD 2>$null | Out-String).Trim()
    }
    $evidence | ConvertTo-Json -Depth 4 | Set-Content -Path $Path -Encoding UTF8
}

function Invoke-CliCaptured {
    param(
        [string]$CliBinary,
        [string[]]$CliArgs,
        [string]$StdoutPath,
        [string]$StderrPath
    )
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        if (-not [string]::IsNullOrWhiteSpace($CliBinary)) {
            & $CliBinary @CliArgs 1> $StdoutPath 2> $StderrPath
        } else {
            $cargoArgs = @("run", "--quiet", "-p", "prompt2aws-cli", "--features", "aws-live", "--") + $CliArgs
            & cargo @cargoArgs 1> $StdoutPath 2> $StderrPath
        }
        return $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prevEap
    }
}

$hadCredEnv = Test-Path Env:AWS_SHARED_CREDENTIALS_FILE
$prevCredEnv = $env:AWS_SHARED_CREDENTIALS_FILE

Push-Location $repoRoot
try {
    if ($IsWindows -or $env:OS -eq "Windows_NT") {
        if ([string]::IsNullOrWhiteSpace($CliBinary)) {
            . (Join-Path $PSScriptRoot "windows-gnu-env.ps1")
        }
    }

    $outDir = if (-not [string]::IsNullOrWhiteSpace($OutputDir)) { $OutputDir } else { Join-Path $repoRoot "artifacts\verification\$DateStamp" }
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    $previewYaml = Join-Path $outDir "aws-sandbox-preview.p2a.yaml"
    $reportJson = Join-Path $outDir "aws-sandbox-report.json"
    $logFile = Join-Path $outDir "aws-manual-acceptance.log"
    $helpOut = Join-Path $outDir "discover-help.tmp.txt"
    $helpErr = Join-Path $outDir "discover-help.err.tmp.txt"
    $evidencePath = Join-Path $outDir "aws-manual-acceptance.json"

    if ([string]::IsNullOrWhiteSpace($Profile) -or ($Profile -cnotmatch '^[A-Za-z0-9_.-]{1,64}$') -or ($Profile -match '\.\.')) {
        Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $Profile `
            -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
            -SecretLeakCheck "NOT_RUN" -Reason "Invalid AWS profile name"
        exit 2
    }

    if (-not [string]::IsNullOrWhiteSpace($CredentialsFile)) {
        if ((Test-Path -LiteralPath $CredentialsFile -PathType Container) -or -not (Test-Path -LiteralPath $CredentialsFile -PathType Leaf)) {
            Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $Profile `
                -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
                -SecretLeakCheck "NOT_RUN" -Reason "CredentialsFile missing or points to a directory"
            exit 2
        }
        $env:AWS_SHARED_CREDENTIALS_FILE = $CredentialsFile
    }

    # Preflight: verify CLI `discover --help` exposes `--out`, `--yes`, and `--json-report` before calling AWS.
    $helpCode = Invoke-CliCaptured -CliBinary $CliBinary -CliArgs @("discover", "--help") -StdoutPath $helpOut -StderrPath $helpErr
    $helpText = if (Test-Path -LiteralPath $helpOut -PathType Leaf) { Get-Content -Raw -Path $helpOut } else { "" }
    Remove-Item -LiteralPath $helpOut, $helpErr -Force -ErrorAction SilentlyContinue
    if ($helpCode -ne 0 -or ($helpText -notmatch '--out\b') -or ($helpText -notmatch '--yes\b') -or ($helpText -notmatch '--json-report\b')) {
        Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $Profile `
            -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
            -SecretLeakCheck "NOT_RUN" -Reason "CLI discover --help preflight mismatch (expected --out, --yes, --json-report)"
        exit 2
    }

    Write-Host "Running strictly Read-Only AWS live discovery (profile=$Profile, region=$Region)..."
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $code = Invoke-CliCaptured -CliBinary $CliBinary -CliArgs @(
        "discover", "--target", "aws", "--region", $Region, "--profile", $Profile,
        "--out", $previewYaml, "--json-report", "--yes"
    ) -StdoutPath $reportJson -StderrPath $logFile
    $sw.Stop()
    $duration = [Math]::Round($sw.Elapsed.TotalSeconds, 2)

    # Mandatory redaction scan across log, preview YAML, and JSON report.
    $secretPattern = '(?-i:AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16})|(?i:aws_secret_access_key|aws_session_token)'
    $scannedCount = 0
    foreach ($artifact in @($logFile, $previewYaml, $reportJson)) {
        if (Test-Path -LiteralPath $artifact -PathType Leaf) {
            $scannedCount++
            $content = Get-Content -Raw -Path $artifact
            if ($content -and ($content -match $secretPattern)) {
                Write-AcceptanceEvidence -Path $evidencePath -Status "FAIL" -ExitCode 1 -Region $Region -ProfileName $Profile `
                    -DurationSeconds $duration -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
                    -SecretLeakCheck "FAIL" -Reason "SECRET LEAK DETECTED in output artifact"
                throw "SECRET LEAK DETECTED in AWS discovery output! Aborting acceptance evidence."
            }
        }
    }
    $secretCheck = if ($scannedCount -gt 0) { "PASS" } else { "NOT_RUN" }

    $partialFailures = @()
    if ($code -eq 0 -and (Test-Path -LiteralPath $reportJson -PathType Leaf)) {
        $rawReport = Get-Content -Raw -Path $reportJson
        if (-not [string]::IsNullOrWhiteSpace($rawReport)) {
            $parsed = $rawReport | ConvertFrom-Json
            if ($parsed.PSObject.Properties["partial_failures"] -and $null -ne $parsed.partial_failures) {
                $partialFailures = @($parsed.partial_failures)
            }
        }
    }

    $status = if ($code -ne 0) {
        "FAIL"
    } elseif ($partialFailures.Count -gt 0) {
        "PARTIAL"
    } else {
        "PASS"
    }
    $reason = if ($status -eq "PASS") { "Discovery succeeded with 0 partial failures" } elseif ($status -eq "PARTIAL") { "Discovery succeeded with $($partialFailures.Count) partial failure(s)" } else { "Discovery CLI exited with code $code" }

    Write-AcceptanceEvidence -Path $evidencePath -Status $status -ExitCode $code -Region $Region -ProfileName $Profile `
        -DurationSeconds $duration -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount $partialFailures.Count `
        -SecretLeakCheck $secretCheck -Reason $reason
    Write-Host "Wrote AWS manual acceptance evidence: $evidencePath (status=$status)"
    if ($code -ne 0) { exit $code }
} finally {
    if ($hadCredEnv) {
        $env:AWS_SHARED_CREDENTIALS_FILE = $prevCredEnv
    } else {
        Remove-Item Env:AWS_SHARED_CREDENTIALS_FILE -ErrorAction SilentlyContinue
    }
    Pop-Location
}
