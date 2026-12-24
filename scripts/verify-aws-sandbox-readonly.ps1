<#
.SYNOPSIS
Manual AWS ReadOnly Sandbox Acceptance harness for `prompt2aws discover --target aws`.
Requires an external least-privilege ReadOnly AWS profile (see `examples/aws-readonly-policy.json`)
or ambient STS/IAM environment credentials (`-UseEnvCredentials`).
Writes redacted acceptance evidence to `artifacts/verification/<date>/aws-manual-acceptance.json`.
#>
param(
    [string]$Profile = "",
    [switch]$UseEnvCredentials,
    [string]$Region = "us-east-1",
    [string]$DateStamp = (Get-Date -Format "yyyy-MM-dd"),
    [string]$CredentialsFile = "",
    [string]$OutputDir = "",
    [string]$CliBinary = "",
    [switch]$VerifyCallerIdentity,
    [switch]$VerifyGovernanceLive,
    [switch]$VerifyPricingLive,
    [switch]$RequireFixtureResources,
    [string]$ExpectPartialFailureService = ""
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
        [string]$Reason,
        [bool]$CallerIdentityVerified = $false,
        [string]$CallerAccountMasked = "",
        [bool]$ValidatePassed = $false,
        [int]$ValidateErrorCount = 0,
        [int]$ValidateWarningCount = 0,
        [string[]]$DiscoveredFixtureServices = @(),
        [string[]]$MissingFixtureServices = @(),
        [bool]$ExpectedPartialFailureVerified = $false,
        [bool]$AwsLiveStatusEligible = $false,
        [string]$GovernanceLiveStatus = "SKIPPED",
        [string]$PricingLiveStatus = "SKIPPED"
    )
    $evidence = [ordered]@{
        schema                           = "p2a-aws-manual-acceptance/1"
        executed_at                      = (Get-Date -Format "o")
        status                           = $Status
        exit_code                        = $ExitCode
        region                           = $Region
        profile_name                     = $ProfileName
        duration_seconds                 = $DurationSeconds
        caller_identity_verified         = $CallerIdentityVerified
        caller_account_masked            = $CallerAccountMasked
        preview_written                  = (Test-Path -LiteralPath $PreviewYaml -PathType Leaf)
        preview_bytes                    = if (Test-Path -LiteralPath $PreviewYaml -PathType Leaf) { (Get-Item -LiteralPath $PreviewYaml).Length } else { 0 }
        report_written                   = (Test-Path -LiteralPath $ReportJson -PathType Leaf)
        validate_passed                  = $ValidatePassed
        validate_error_count             = $ValidateErrorCount
        validate_warning_count           = $ValidateWarningCount
        discovered_fixture_services      = @($DiscoveredFixtureServices)
        missing_fixture_services         = @($MissingFixtureServices)
        partial_failure_count            = $PartialFailureCount
        expected_partial_failure_verified = $ExpectedPartialFailureVerified
        governance_live_status           = $GovernanceLiveStatus
        pricing_live_status              = $PricingLiveStatus
        secret_leak_check                = $SecretLeakCheck
        aws_live_status_eligible         = $AwsLiveStatusEligible
        reason                           = $Reason
        git_commit                       = (git rev-parse HEAD 2>$null | Out-String).Trim()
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

function Get-FixtureServicePresence {
    param([string]$PreviewContent)
    $checks = [ordered]@{
        vpc         = '(?m)^\s+kind:\s*vpc\b'
        subnet      = '(?m)^\s+kind:\s*(?:public_subnet|private_subnet)\b'
        igw         = 'vpc-internet-gateway|resource_id:\s*igw-'
        s3          = 'amazon-simple-storage-service|arn:aws:s3:::'
        lambda      = 'aws-lambda|:function:'
        apigateway  = 'amazon-api-gateway|arn:aws:apigateway:'
        dynamodb    = 'amazon-dynamodb|resource_id:\s*ddb:'
        sqs         = 'amazon-simple-queue-service|sqs\.[^.]+\.amazonaws\.com'
        sns         = 'amazon-simple-notification-service|arn:aws:sns:'
        eventbridge = 'amazon-eventbridge|arn:aws:events:'
    }
    $found = New-Object System.Collections.Generic.List[string]
    $missing = New-Object System.Collections.Generic.List[string]
    foreach ($entry in $checks.GetEnumerator()) {
        if ($PreviewContent -match $entry.Value) {
            $found.Add($entry.Key)
        } else {
            $missing.Add($entry.Key)
        }
    }
    return [PSCustomObject]@{
        Found   = @($found)
        Missing = @($missing)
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

    $outDir = if (-not [string]::IsNullOrWhiteSpace($OutputDir)) {
        $OutputDir
    } else {
        $artifactsDir = Join-Path $repoRoot "artifacts"
        $verifDir = Join-Path $artifactsDir "verification"
        Join-Path $verifDir $DateStamp
    }
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    $previewYaml = Join-Path $outDir "aws-sandbox-preview.p2a.yaml"
    $reportJson = Join-Path $outDir "aws-sandbox-report.json"
    $validateJson = Join-Path $outDir "aws-sandbox-validate.json"
    $validateErr = Join-Path $outDir "aws-sandbox-validate.err.tmp.txt"
    $logFile = Join-Path $outDir "aws-manual-acceptance.log"
    $stsOut = Join-Path $outDir "aws-sts-identity.tmp.json"
    $stsErr = Join-Path $outDir "aws-sts-identity.err.tmp.txt"
    $helpOut = Join-Path $outDir "discover-help.tmp.txt"
    $helpErr = Join-Path $outDir "discover-help.err.tmp.txt"
    $valHelpOut = Join-Path $outDir "validate-help.tmp.txt"
    $valHelpErr = Join-Path $outDir "validate-help.err.tmp.txt"
    $evidencePath = Join-Path $outDir "aws-manual-acceptance.json"

    $effectiveProfileLabel = if ($UseEnvCredentials -and [string]::IsNullOrWhiteSpace($Profile)) { "env-session" } else { $Profile }

    if ($UseEnvCredentials -and [string]::IsNullOrWhiteSpace($Profile)) {
        if ([string]::IsNullOrWhiteSpace($env:AWS_ACCESS_KEY_ID) -or [string]::IsNullOrWhiteSpace($env:AWS_SECRET_ACCESS_KEY)) {
            Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $effectiveProfileLabel `
                -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
                -SecretLeakCheck "NOT_RUN" -Reason "-UseEnvCredentials requires AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY"
            exit 2
        }
    } else {
        if ([string]::IsNullOrWhiteSpace($Profile) -or ($Profile -cnotmatch '^[A-Za-z0-9_.-]{1,64}$') -or ($Profile -match '\.\.')) {
            Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $effectiveProfileLabel `
                -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
                -SecretLeakCheck "NOT_RUN" -Reason "Invalid or missing AWS profile name (pass -Profile or -UseEnvCredentials)"
            exit 2
        }
    }

    if (-not [string]::IsNullOrWhiteSpace($CredentialsFile)) {
        if ((Test-Path -LiteralPath $CredentialsFile -PathType Container) -or -not (Test-Path -LiteralPath $CredentialsFile -PathType Leaf)) {
            Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $effectiveProfileLabel `
                -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
                -SecretLeakCheck "NOT_RUN" -Reason "CredentialsFile missing or points to a directory"
            exit 2
        }
        $env:AWS_SHARED_CREDENTIALS_FILE = $CredentialsFile
    }

    # Preflight 1: verify CLI `discover --help` and `validate --help` expose expected flags before calling AWS.
    $helpCode = Invoke-CliCaptured -CliBinary $CliBinary -CliArgs @("discover", "--help") -StdoutPath $helpOut -StderrPath $helpErr
    $helpText = if (Test-Path -LiteralPath $helpOut -PathType Leaf) { Get-Content -Raw -Path $helpOut } else { "" }
    Remove-Item -LiteralPath $helpOut, $helpErr -Force -ErrorAction SilentlyContinue
    if ($helpCode -ne 0 -or ($helpText -notmatch '--out\b') -or ($helpText -notmatch '--yes\b') -or ($helpText -notmatch '--json-report\b')) {
        Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $effectiveProfileLabel `
            -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
            -SecretLeakCheck "NOT_RUN" -Reason "CLI discover --help preflight mismatch (expected --out, --yes, --json-report)"
        exit 2
    }

    $valHelpCode = Invoke-CliCaptured -CliBinary $CliBinary -CliArgs @("validate", "--help") -StdoutPath $valHelpOut -StderrPath $valHelpErr
    $valHelpText = if (Test-Path -LiteralPath $valHelpOut -PathType Leaf) { Get-Content -Raw -Path $valHelpOut } else { "" }
    Remove-Item -LiteralPath $valHelpOut, $valHelpErr -Force -ErrorAction SilentlyContinue
    if ($valHelpCode -ne 0 -or ($valHelpText -notmatch '--json\b')) {
        Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $effectiveProfileLabel `
            -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
            -SecretLeakCheck "NOT_RUN" -Reason "CLI validate --help preflight mismatch (expected --json)"
        exit 2
    }

    # Preflight 2 (optional): verify caller identity via AWS CLI STS without persisting raw Account/ARN.
    $callerVerified = $false
    $maskedAccount = ""
    if ($VerifyCallerIdentity) {
        $awsCmd = Get-Command aws -ErrorAction SilentlyContinue
        if (-not $awsCmd) {
            Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $effectiveProfileLabel `
                -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
                -SecretLeakCheck "NOT_RUN" -Reason "-VerifyCallerIdentity requested, but 'aws' CLI is not on PATH"
            exit 2
        }
        $stsArgs = @("sts", "get-caller-identity", "--region", $Region, "--output", "json")
        if (-not [string]::IsNullOrWhiteSpace($Profile)) {
            $stsArgs += @("--profile", $Profile)
        }
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try {
            & aws @stsArgs 1> $stsOut 2> $stsErr
            $stsCode = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $prevEap
        }
        if ($stsCode -ne 0 -or -not (Test-Path -LiteralPath $stsOut -PathType Leaf)) {
            Remove-Item -LiteralPath $stsOut, $stsErr -Force -ErrorAction SilentlyContinue
            Write-AcceptanceEvidence -Path $evidencePath -Status "BLOCKED" -ExitCode 2 -Region $Region -ProfileName $effectiveProfileLabel `
                -DurationSeconds 0 -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
                -SecretLeakCheck "NOT_RUN" -Reason "aws sts get-caller-identity failed (exit code $stsCode)"
            exit 2
        }
        $stsParsed = (Get-Content -Raw -Path $stsOut) | ConvertFrom-Json
        $acctStr = [string]$stsParsed.Account
        if ($acctStr.Length -ge 4) {
            $maskedAccount = "****" + $acctStr.Substring($acctStr.Length - 4)
        } elseif (-not [string]::IsNullOrWhiteSpace($acctStr)) {
            $maskedAccount = "****"
        }
        $callerVerified = -not [string]::IsNullOrWhiteSpace($maskedAccount)
        Remove-Item -LiteralPath $stsOut, $stsErr -Force -ErrorAction SilentlyContinue
    }

    Write-Host "Running strictly Read-Only AWS live discovery (profile=$effectiveProfileLabel, region=$Region)..."
    $discoverArgs = @("discover", "--target", "aws", "--region", $Region)
    if (-not [string]::IsNullOrWhiteSpace($Profile)) {
        $discoverArgs += @("--profile", $Profile)
    }
    $discoverArgs += @("--out", $previewYaml, "--json-report", "--yes")

    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $code = Invoke-CliCaptured -CliBinary $CliBinary -CliArgs $discoverArgs -StdoutPath $reportJson -StderrPath $logFile
    $sw.Stop()
    $duration = [Math]::Round($sw.Elapsed.TotalSeconds, 2)

    $validatePassed = $false
    $validateErrors = 0
    $validateWarnings = 0
    if ($code -eq 0 -and (Test-Path -LiteralPath $previewYaml -PathType Leaf)) {
        $valCode = Invoke-CliCaptured -CliBinary $CliBinary -CliArgs @("validate", $previewYaml, "--json") -StdoutPath $validateJson -StderrPath $validateErr
        if (Test-Path -LiteralPath $validateJson -PathType Leaf) {
            $rawVal = Get-Content -Raw -Path $validateJson
            if (-not [string]::IsNullOrWhiteSpace($rawVal)) {
                $valParsed = $rawVal | ConvertFrom-Json
                $validateErrors = [int]$valParsed.error_count
                $validateWarnings = [int]$valParsed.warning_count
                $validatePassed = ($valCode -eq 0) -and ([bool]$valParsed.ok)
            }
        }
    }

    # Optional Read-Only Wave G2 Governance (Security Hub + AWS Config + Well-Architected Tool) check
    $governanceLiveStatus = "SKIPPED"
    $govOut = Join-Path $outDir "aws-governance-live.tmp.json"
    $govErr = Join-Path $outDir "aws-governance-live.err.tmp.txt"
    if ($VerifyGovernanceLive -and (Test-Path -LiteralPath $previewYaml -PathType Leaf)) {
        $govArgs = @("review", $previewYaml, "--live-aws", "--region", $Region, "--json")
        if (-not [string]::IsNullOrWhiteSpace($Profile)) {
            $govArgs += @("--profile", $Profile)
        }
        $govCode = Invoke-CliCaptured -CliBinary $CliBinary -CliArgs $govArgs -StdoutPath $govOut -StderrPath $govErr
        $governanceLiveStatus = if ($govCode -eq 0) { "PASS" } else { "FAIL_EXIT_$govCode" }
    }

    # Optional Read-Only Wave P2 Live Pricing (AWS Price List API GetProducts) check
    $pricingLiveStatus = "SKIPPED"
    $priceOut = Join-Path $outDir "aws-pricing-live.tmp.json"
    $priceErr = Join-Path $outDir "aws-pricing-live.err.tmp.txt"
    if ($VerifyPricingLive -and (Test-Path -LiteralPath $previewYaml -PathType Leaf)) {
        $priceArgs = @("price", $previewYaml, "--online", "--region", $Region, "--json")
        if (-not [string]::IsNullOrWhiteSpace($Profile)) {
            $priceArgs += @("--profile", $Profile)
        }
        $priceOutCode = Invoke-CliCaptured -CliBinary $CliBinary -CliArgs $priceArgs -StdoutPath $priceOut -StderrPath $priceErr
        $rawPrice = if (Test-Path -LiteralPath $priceOut -PathType Leaf) { Get-Content -Raw -Path $priceOut } else { "" }
        if ($priceOutCode -eq 0 -and ($rawPrice -match '"price_source"')) {
            $pricingLiveStatus = "PASS"
        } else {
            $pricingLiveStatus = "FAIL_EXIT_$priceOutCode"
        }
    }

    # Mandatory redaction scan across log, preview YAML, JSON report, and validation output.
    $secretPattern = '(?-i:AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16})|(?i:(?:aws_secret_access_key|aws_session_token|x-amz-security-token)(?!\s*[:=]\s*\[REDACTED\]))'
    $scannedCount = 0
    foreach ($artifact in @($logFile, $previewYaml, $reportJson, $validateJson, $validateErr, $govOut, $govErr, $priceOut, $priceErr)) {
        if (Test-Path -LiteralPath $artifact -PathType Leaf) {
            $scannedCount++
            $content = Get-Content -Raw -Path $artifact
            if ($content -and ($content -match $secretPattern)) {
                Write-AcceptanceEvidence -Path $evidencePath -Status "FAIL" -ExitCode 1 -Region $Region -ProfileName $effectiveProfileLabel `
                    -DurationSeconds $duration -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount 0 `
                    -SecretLeakCheck "FAIL" -Reason "SECRET LEAK DETECTED in output artifact" `
                    -CallerIdentityVerified $callerVerified -CallerAccountMasked $maskedAccount `
                    -ValidatePassed $validatePassed -ValidateErrorCount $validateErrors -ValidateWarningCount $validateWarnings
                throw "SECRET LEAK DETECTED in AWS discovery output! Aborting acceptance evidence."
            }
        }
    }
    $secretCheck = if ($scannedCount -gt 0) { "PASS" } else { "NOT_RUN" }
    Remove-Item -LiteralPath $validateErr, $govOut, $govErr, $priceOut, $priceErr -Force -ErrorAction SilentlyContinue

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

    $foundServices = @()
    $missingServices = @()
    if (Test-Path -LiteralPath $previewYaml -PathType Leaf) {
        $previewContent = Get-Content -Raw -Path $previewYaml
        $svcPresence = Get-FixtureServicePresence -PreviewContent $previewContent
        $foundServices = $svcPresence.Found
        $missingServices = $svcPresence.Missing
    }

    $expectedPartialVerified = $false
    if (-not [string]::IsNullOrWhiteSpace($ExpectPartialFailureService)) {
        $svcEsc = [regex]::Escape($ExpectPartialFailureService.Trim())
        $expectedPartialVerified = @($partialFailures | Where-Object { $_ -match $svcEsc -and $_ -match 'AccessDenied|HTTP 403|HTTP 401' }).Count -gt 0
    }

    $fixtureFailed = $RequireFixtureResources -and ($missingServices.Count -gt 0)
    $partialExpectationFailed = (-not [string]::IsNullOrWhiteSpace($ExpectPartialFailureService)) -and (-not $expectedPartialVerified)

    $status = if ($code -ne 0 -or -not $validatePassed -or $fixtureFailed -or $partialExpectationFailed) {
        "FAIL"
    } elseif ($partialFailures.Count -gt 0) {
        "PARTIAL"
    } else {
        "PASS"
    }

    $reason = if ($code -ne 0) {
        "Discovery CLI exited with code $code"
    } elseif (-not $validatePassed) {
        "prompt2aws validate failed on preview YAML (errors=$validateErrors)"
    } elseif ($fixtureFailed) {
        "Missing expected sandbox fixture service(s) in preview YAML: $($missingServices -join ', ')"
    } elseif ($partialExpectationFailed) {
        "Expected partial failure for '$ExpectPartialFailureService' was not observed in partial_failures"
    } elseif ($partialFailures.Count -gt 0) {
        "Discovery and validate succeeded with $($partialFailures.Count) partial failure(s)"
    } else {
        "Discovery and prompt2aws validate succeeded with 0 partial failures"
    }

    $eligible = ($status -eq "PASS") -and $validatePassed -and ($secretCheck -eq "PASS")
    $finalExitCode = if ($status -eq "FAIL") { if ($code -ne 0) { $code } else { 1 } } else { 0 }

    Write-AcceptanceEvidence -Path $evidencePath -Status $status -ExitCode $finalExitCode -Region $Region -ProfileName $effectiveProfileLabel `
        -DurationSeconds $duration -PreviewYaml $previewYaml -ReportJson $reportJson -PartialFailureCount $partialFailures.Count `
        -SecretLeakCheck $secretCheck -Reason $reason `
        -CallerIdentityVerified $callerVerified -CallerAccountMasked $maskedAccount `
        -ValidatePassed $validatePassed -ValidateErrorCount $validateErrors -ValidateWarningCount $validateWarnings `
        -DiscoveredFixtureServices $foundServices -MissingFixtureServices $missingServices `
        -ExpectedPartialFailureVerified $expectedPartialVerified -AwsLiveStatusEligible $eligible `
        -GovernanceLiveStatus $governanceLiveStatus -PricingLiveStatus $pricingLiveStatus
    Write-Host "Wrote AWS manual acceptance evidence: $evidencePath (status=$status, validate_passed=$validatePassed)"
    if ($finalExitCode -ne 0) { exit $finalExitCode }
} finally {
    if ($hadCredEnv) {
        $env:AWS_SHARED_CREDENTIALS_FILE = $prevCredEnv
    } else {
        Remove-Item Env:AWS_SHARED_CREDENTIALS_FILE -ErrorAction SilentlyContinue
    }
    Pop-Location
}
