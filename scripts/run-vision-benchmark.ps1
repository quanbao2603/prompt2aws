# Vision Benchmark Runner for Plan B3 (Windows PowerShell 5.1+ compatible)
# Reads .env.local in RAM only, invokes prompt2aws.exe via AppServices, never leaks secrets.
[CmdletBinding()]
param(
    [ValidateSet("preflight", "baseline", "optimized")]
    [string]$Phase = "baseline",
    [string]$EnvFile = ".env.local",
    [string]$ManifestPath = "fixtures/vision-benchmark/real/manifest.json",
    [string]$ImagesDir = "fixtures/vision-benchmark/images",
    [string]$OutDir = "documents/evidence",
    [ValidateSet("All", "A", "B", "C")]
    [string]$TierFilter = "All",
    [ValidateRange(1, 5)]
    [int]$MaxHeal = 3
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot

function Resolve-RepoPath {
    param([string]$InputPath)
    if ([System.IO.Path]::IsPathRooted($InputPath)) {
        return $InputPath
    }
    return (Join-Path $repoRoot $InputPath)
}

function Write-Utf8NoBom {
    param(
        [string]$Path,
        [string]$Content
    )
    $parent = Split-Path -Parent $Path
    if ($parent -and (-not (Test-Path $parent))) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Parse-DotEnvInMemory {
    param([string]$Path)
    if (-not (Test-Path $Path)) {
        throw "Environment file not found: $Path"
    }
    $map = @{}
    $lines = [System.IO.File]::ReadAllLines($Path)
    foreach ($rawLine in $lines) {
        $line = $rawLine.Trim()
        if ([string]::IsNullOrWhiteSpace($line) -or $line.StartsWith("#")) {
            continue
        }
        if ($line -match '^\s*export\s+(.+)$') {
            $line = $Matches[1].Trim()
        }
        $eqIdx = $line.IndexOf('=')
        if ($eqIdx -le 0) {
            continue
        }
        $key = $line.Substring(0, $eqIdx).Trim()
        $valPart = $line.Substring($eqIdx + 1).Trim()
        $parsedVal = ""
        if ($valPart.Length -ge 2 -and ($valPart.StartsWith('"') -or $valPart.StartsWith("'"))) {
            $quote = $valPart[0]
            $closeIdx = $valPart.IndexOf($quote, 1)
            if ($closeIdx -ge 1) {
                $parsedVal = $valPart.Substring(1, $closeIdx - 1)
            } else {
                $parsedVal = $valPart.Trim($quote)
            }
        } else {
            $commentIdx = $valPart.IndexOf('#')
            if ($commentIdx -ge 0) {
                $parsedVal = $valPart.Substring(0, $commentIdx).Trim()
            } else {
                $parsedVal = $valPart
            }
        }
        $map[$key] = $parsedVal
    }
    return $map
}

function Redact-Secrets {
    param(
        [string]$Text,
        [string]$ExactApiKey
    )
    if ([string]::IsNullOrEmpty($Text)) {
        return ""
    }
    $scrubbed = $Text
    if (-not [string]::IsNullOrEmpty($ExactApiKey) -and $ExactApiKey.Length -ge 4) {
        $scrubbed = $scrubbed.Replace($ExactApiKey, "[REDACTED_API_KEY]")
    }
    $scrubbed = [regex]::Replace($scrubbed, 'sk-[A-Za-z0-9._\-]{8,}', 'sk-[REDACTED]')
    $scrubbed = [regex]::Replace($scrubbed, '(?i)(Bearer\s+)[A-Za-z0-9._\-+/=]{8,}', '$1[REDACTED]')
    $scrubbed = [regex]::Replace($scrubbed, '(?i)(x-api-key["'':=\s]+)[A-Za-z0-9._\-+/=]{8,}', '$1[REDACTED]')
    return $scrubbed
}

function Format-CliArgument {
    param([string]$Arg)
    if ($null -eq $Arg) {
        return '""'
    }
    if ($Arg -notmatch '[\s"]') {
        return $Arg
    }
    $escaped = $Arg -replace '(\\*)"', '$1$1\"'
    $escaped = $escaped -replace '(\\+)$', '$1$1'
    return '"' + $escaped + '"'
}

function Invoke-CliProcess {
    param(
        [string]$ExePath,
        [string[]]$ArgList
    )
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $ExePath
    $quotedArgs = @()
    foreach ($a in $ArgList) {
        $quotedArgs += (Format-CliArgument $a)
    }
    $psi.Arguments = ($quotedArgs -join " ")
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.WorkingDirectory = $repoRoot
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $psi.StandardOutputEncoding = $utf8
    $psi.StandardErrorEncoding = $utf8

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    [void]$proc.Start()
    $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
    $stderrTask = $proc.StandardError.ReadToEndAsync()
    $proc.WaitForExit()
    $sw.Stop()

    return [PSCustomObject]@{
        ExitCode  = $proc.ExitCode
        StdOut    = $stdoutTask.GetAwaiter().GetResult()
        StdErr    = $stderrTask.GetAwaiter().GetResult()
        ElapsedMs = [int64]$sw.ElapsedMilliseconds
    }
}

function ConvertTo-JsonArraySafe {
    param([System.Collections.IList]$Items)
    if ($null -eq $Items -or $Items.Count -eq 0) {
        return "[]"
    }
    if ($Items.Count -eq 1) {
        return "[`n" + ($Items[0] | ConvertTo-Json -Depth 100) + "`n]"
    }
    return ($Items.ToArray() | ConvertTo-Json -Depth 100)
}

$resolvedEnvFile = Resolve-RepoPath $EnvFile
$resolvedManifest = Resolve-RepoPath $ManifestPath
$resolvedImagesDir = Resolve-RepoPath $ImagesDir
$resolvedOutDir = Resolve-RepoPath $OutDir

$envMap = Parse-DotEnvInMemory -Path $resolvedEnvFile
$providerRaw = [string]$envMap["PROVIDER"]
$baseUrl = [string]$envMap["BASE_URL"]
$modelId = [string]$envMap["MODEL_ID"]
$apiKey = [string]$envMap["API_KEY"]

if ([string]::IsNullOrWhiteSpace($providerRaw) -or
    [string]::IsNullOrWhiteSpace($baseUrl) -or
    [string]::IsNullOrWhiteSpace($modelId) -or
    [string]::IsNullOrWhiteSpace($apiKey)) {
    throw "Missing required PROVIDER, BASE_URL, MODEL_ID, or API_KEY in $resolvedEnvFile"
}

$cliProvider = ([regex]::Replace($providerRaw.Trim().ToLowerInvariant(), '[\s_]+', '-'))
$childEnvVar = switch ($cliProvider) {
    "openai-compatible" { "P2A_OPENAI_COMPATIBLE_API_KEY" }
    "anthropic-compatible" { "P2A_ANTHROPIC_COMPATIBLE_API_KEY" }
    "openai" { "P2A_OPENAI_API_KEY" }
    "gemini" { "P2A_GEMINI_API_KEY" }
    default { throw "Unsupported PROVIDER '$providerRaw' in $resolvedEnvFile" }
}

$prevChildEnvVal = [Environment]::GetEnvironmentVariable($childEnvVar, "Process")
$tempBatchPath = Join-Path ([System.IO.Path]::GetTempPath()) ("p2a-vision-batch-" + [Guid]::NewGuid().ToString("N") + ".json")

Push-Location $repoRoot
try {
    [Environment]::SetEnvironmentVariable($childEnvVar, $apiKey, "Process")

    $gnuEnvScript = Join-Path $PSScriptRoot "windows-gnu-env.ps1"
    if (Test-Path $gnuEnvScript) {
        . $gnuEnvScript
    }

    Write-Host "Building prompt2aws-cli..."
    & cargo build -p prompt2aws-cli
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build -p prompt2aws-cli failed with exit code $LASTEXITCODE"
    }

    $cliExe = Join-Path (Join-Path (Join-Path $repoRoot "target") "debug") "prompt2aws.exe"
    if (-not (Test-Path $cliExe)) {
        throw "Built CLI binary not found at $cliExe"
    }

    if (-not (Test-Path $resolvedManifest)) {
        throw "Manifest not found at $resolvedManifest"
    }
    $manifest = (Get-Content -Path $resolvedManifest -Raw) | ConvertFrom-Json
    $selectedCases = @($manifest.cases)
    if ($Phase -eq "preflight") {
        $preflightCases = @($selectedCases | Where-Object { $_.is_preflight -eq $true })
        if ($preflightCases.Count -eq 0) {
            $preflightCases = @($selectedCases | Where-Object { $_.image_file -eq "15.png" })
        }
        $selectedCases = $preflightCases
    } elseif ($TierFilter -ne "All") {
        $selectedCases = @($selectedCases | Where-Object { $_.tier -eq $TierFilter })
    }

    if ($selectedCases.Count -eq 0) {
        throw "No benchmark cases selected for Phase='$Phase', TierFilter='$TierFilter'"
    }

    $visionPrompt = "Reconstruct the AWS architecture diagram in this image as a complete, valid canonical topology with all containers, services, non-AWS actors/systems, and directed/bidirectional edges."
    $batchResults = New-Object System.Collections.Generic.List[object]

    Write-Host ("Running Phase='{0}' Provider='{1}' Model='{2}' Cases={3}" -f $Phase, $cliProvider, $modelId, $selectedCases.Count)

    foreach ($caseEntry in $selectedCases) {
        $imgPath = Join-Path $resolvedImagesDir $caseEntry.image_file
        if (-not (Test-Path $imgPath)) {
            throw ("Benchmark image not found for case '{0}': {1}" -f $caseEntry.case_id, $imgPath)
        }

        Write-Host ("  -> [{0}] {1} ({2})" -f $caseEntry.tier, $caseEntry.case_id, $caseEntry.image_file)
        $cliArgs = @(
            "generate",
            $visionPrompt,
            "--provider", $cliProvider,
            "--base-url", $baseUrl,
            "--model", $modelId,
            "--image", $imgPath,
            "--max-heal", ([string]$MaxHeal),
            "--dry-run",
            "--json-report"
        )

        $procRes = Invoke-CliProcess -ExePath $cliExe -ArgList $cliArgs
        $stdoutRedacted = Redact-Secrets -Text $procRes.StdOut -ExactApiKey $apiKey
        $stderrRedacted = Redact-Secrets -Text $procRes.StdErr -ExactApiKey $apiKey

        $parsedJson = $null
        $trimmedOut = $stdoutRedacted.Trim()
        if ($trimmedOut.StartsWith("{")) {
            try {
                $parsedJson = $trimmedOut | ConvertFrom-Json
            } catch {
                $parsedJson = $null
            }
        }

        $hasFatalPattern = ($stderrRedacted -match '(?i)after\s+5/5\s+attempts|HTTP\s+(?:status\s+)?(?:401|403|400)\b|status[=:\s]+(?:401|403|400)\b')
        $isCircuitBreaker = ($procRes.ExitCode -eq 2) -or (($procRes.ExitCode -ne 0) -and ($null -eq $parsedJson) -and $hasFatalPattern)

        if ($isCircuitBreaker) {
            $errMsg = if (-not [string]::IsNullOrWhiteSpace($stderrRedacted)) { $stderrRedacted.Trim() } else { "Provider runtime failure (exit code $($procRes.ExitCode))" }
            $batchResults.Add([PSCustomObject]@{
                case_id             = $caseEntry.case_id
                status              = "error"
                predicted           = $null
                pass1_predicted     = $null
                elapsed_ms          = $procRes.ElapsedMs
                total_tokens        = $null
                rounds_used         = $null
                validation_errors   = 0
                validation_warnings = 0
                error               = $errMsg
            })

            if ($Phase -eq "preflight") {
                $preflightPath = Join-Path $resolvedOutDir "b3-preflight-result.json"
                $preflightObj = [PSCustomObject]@{
                    phase      = $Phase
                    provider   = $cliProvider
                    model      = $modelId
                    endpoint   = $baseUrl
                    case_id    = $caseEntry.case_id
                    exit_code  = $procRes.ExitCode
                    elapsed_ms = $procRes.ElapsedMs
                    error      = $errMsg
                }
                $preflightJson = Redact-Secrets -Text ($preflightObj | ConvertTo-Json -Depth 100) -ExactApiKey $apiKey
                Write-Utf8NoBom -Path $preflightPath -Content ($preflightJson + "`n")
            } else {
                $partialName = if ($Phase -eq "optimized") { "b3-optimized-partial.json" } else { "b3-baseline-partial.json" }
                $partialPath = Join-Path $resolvedOutDir $partialName
                $partialJson = Redact-Secrets -Text (ConvertTo-JsonArraySafe -Items $batchResults) -ExactApiKey $apiKey
                Write-Utf8NoBom -Path $partialPath -Content ($partialJson + "`n")
            }

            Write-Host ""
            Write-Host "CIRCUIT BREAKER TRIGGERED: $errMsg" -ForegroundColor Red
            Write-Host "Please check or switch your API key or model in $EnvFile before retrying." -ForegroundColor Yellow
            exit 1
        }

        if ($Phase -eq "preflight") {
            $preflightOk = ($procRes.ExitCode -eq 0) -and ($null -ne $parsedJson) -and ($parsedJson.status -eq "ready_for_approval") -and ($null -ne $parsedJson.proposed_document)
            $preflightPath = Join-Path $resolvedOutDir "b3-preflight-result.json"
            $preflightObj = [PSCustomObject]@{
                phase             = $Phase
                provider          = $cliProvider
                model             = $modelId
                endpoint          = $baseUrl
                case_id           = $caseEntry.case_id
                exit_code         = $procRes.ExitCode
                elapsed_ms        = $procRes.ElapsedMs
                status            = if ($null -ne $parsedJson) { $parsedJson.status } else { "error" }
                rounds_used       = if ($null -ne $parsedJson) { $parsedJson.rounds_used } else { $null }
                cumulative_tokens = if ($null -ne $parsedJson) { $parsedJson.cumulative_tokens } else { $null }
                proposed_document = if ($null -ne $parsedJson) { $parsedJson.proposed_document } else { $null }
                pass1_document    = if ($null -ne $parsedJson) { $parsedJson.pass1_document } else { $null }
                validation        = if ($null -ne $parsedJson) { $parsedJson.validation } else { $null }
                error             = if ($preflightOk) { $null } else { $stderrRedacted.Trim() }
            }
            $preflightJson = Redact-Secrets -Text ($preflightObj | ConvertTo-Json -Depth 100) -ExactApiKey $apiKey
            Write-Utf8NoBom -Path $preflightPath -Content ($preflightJson + "`n")
            if (-not $preflightOk) {
                Write-Host "Preflight failed for $($caseEntry.case_id): $($stderrRedacted.Trim())" -ForegroundColor Red
                exit 1
            }
            Write-Host ("Preflight PASSED: {0} ({1} ms, tokens={2})" -f $caseEntry.case_id, $procRes.ElapsedMs, $parsedJson.cumulative_tokens) -ForegroundColor Green
            exit 0
        }

        $isValidValidationFailed = ($procRes.ExitCode -eq 1) -and ($null -ne $parsedJson) -and ($null -ne $parsedJson.status) -and ($null -ne $parsedJson.traces) -and ($null -ne $parsedJson.validation) -and ($null -ne $parsedJson.cumulative_tokens)
        if ($procRes.ExitCode -eq 0 -and ($null -ne $parsedJson)) {
            $warnCount = 0
            $errCount = 0
            if ($null -ne $parsedJson.validation -and $null -ne $parsedJson.validation.issues) {
                foreach ($iss in @($parsedJson.validation.issues)) {
                    if ($iss.severity -eq "warning") { $warnCount++ }
                    elseif ($iss.severity -eq "error") { $errCount++ }
                }
            }
            $totalTokensVal = if ($null -ne $parsedJson.cumulative_tokens) { [uint32]$parsedJson.cumulative_tokens } else { $null }
            $roundsUsedVal = if ($null -ne $parsedJson.rounds_used) { [byte]$parsedJson.rounds_used } else { $null }
            $batchResults.Add([PSCustomObject]@{
                case_id             = $caseEntry.case_id
                status              = [string]$parsedJson.status
                predicted           = $parsedJson.proposed_document
                pass1_predicted     = $parsedJson.pass1_document
                elapsed_ms          = $procRes.ElapsedMs
                total_tokens        = $totalTokensVal
                rounds_used         = $roundsUsedVal
                validation_errors   = $errCount
                validation_warnings = $warnCount
                error               = $null
            })
        } elseif ($isValidValidationFailed) {
            $warnCount = 0
            $errCount = 0
            if ($null -ne $parsedJson.validation.issues) {
                foreach ($iss in @($parsedJson.validation.issues)) {
                    if ($iss.severity -eq "warning") { $warnCount++ }
                    elseif ($iss.severity -eq "error") { $errCount++ }
                }
            }
            $totalTokensVal = if ($null -ne $parsedJson.cumulative_tokens) { [uint32]$parsedJson.cumulative_tokens } else { $null }
            $roundsUsedVal = if ($null -ne $parsedJson.rounds_used) { [byte]$parsedJson.rounds_used } else { $null }
            $batchResults.Add([PSCustomObject]@{
                case_id             = $caseEntry.case_id
                status              = "validation_failed"
                predicted           = $parsedJson.proposed_document
                pass1_predicted     = $parsedJson.pass1_document
                elapsed_ms          = $procRes.ElapsedMs
                total_tokens        = $totalTokensVal
                rounds_used         = $roundsUsedVal
                validation_errors   = $errCount
                validation_warnings = $warnCount
                error               = if (-not [string]::IsNullOrWhiteSpace($stderrRedacted)) { $stderrRedacted.Trim() } else { "Validation failed" }
            })
        } else {
            $errMsg = if (-not [string]::IsNullOrWhiteSpace($stderrRedacted)) { $stderrRedacted.Trim() } else { "Unexpected CLI failure (exit code $($procRes.ExitCode))" }
            $batchResults.Add([PSCustomObject]@{
                case_id             = $caseEntry.case_id
                status              = "error"
                predicted           = $null
                pass1_predicted     = $null
                elapsed_ms          = $procRes.ElapsedMs
                total_tokens        = $null
                rounds_used         = $null
                validation_errors   = 0
                validation_warnings = 0
                error               = $errMsg
            })
        }
    }

    $batchJsonText = Redact-Secrets -Text (ConvertTo-JsonArraySafe -Items $batchResults) -ExactApiKey $apiKey
    Write-Utf8NoBom -Path $tempBatchPath -Content ($batchJsonText + "`n")

    if ($Phase -eq "baseline") {
        $outJsonPath = Join-Path $resolvedOutDir "b3-baseline-results.json"
        $outMdPath = Join-Path $resolvedOutDir "b3-baseline-report.md"
    } else {
        $outJsonPath = Join-Path $resolvedOutDir "b3-optimized-results.json"
        $outMdPath = Join-Path $resolvedOutDir "b3-final-f1-report.md"
    }

    $scoreArgs = @(
        "vision-score",
        "--batch", $tempBatchPath,
        "--manifest", $resolvedManifest,
        "--out-json", $outJsonPath,
        "--out-md", $outMdPath,
        "--phase", $Phase,
        "--provider", $cliProvider,
        "--model", $modelId,
        "--endpoint", $baseUrl
    )
    if ($Phase -eq "optimized") {
        $baselinePath = Join-Path $resolvedOutDir "b3-baseline-results.json"
        if (Test-Path $baselinePath) {
            $scoreArgs += @("--baseline", $baselinePath)
        }
    }

    $scoreRes = Invoke-CliProcess -ExePath $cliExe -ArgList $scoreArgs
    if ($scoreRes.ExitCode -ne 0) {
        $scoreErr = Redact-Secrets -Text $scoreRes.StdErr -ExactApiKey $apiKey
        throw "vision-score failed (exit $($scoreRes.ExitCode)): $scoreErr"
    }

    # Belt-and-suspenders secret scrub on written artifacts
    foreach ($artifact in @($outJsonPath, $outMdPath)) {
        if (Test-Path $artifact) {
            $rawArtifact = [System.IO.File]::ReadAllText($artifact)
            $cleanArtifact = Redact-Secrets -Text $rawArtifact -ExactApiKey $apiKey
            if ($cleanArtifact -ne $rawArtifact) {
                Write-Utf8NoBom -Path $artifact -Content $cleanArtifact
            }
        }
    }

    Write-Host "Vision benchmark '$Phase' complete:" -ForegroundColor Green
    Write-Host "  JSON: $outJsonPath"
    Write-Host "  MD:   $outMdPath"
} finally {
    if ($null -eq $prevChildEnvVal) {
        Remove-Item "Env:$childEnvVar" -ErrorAction SilentlyContinue
    } else {
        [Environment]::SetEnvironmentVariable($childEnvVar, $prevChildEnvVal, "Process")
    }
    $apiKey = $null
    $envMap = $null
    if (Test-Path $tempBatchPath) {
        Remove-Item -Path $tempBatchPath -Force -ErrorAction SilentlyContinue
    }
    Pop-Location
}
