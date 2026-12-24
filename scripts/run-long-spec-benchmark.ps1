<#
.SYNOPSIS
Wave B7-4 Bilingual Long-Spec Benchmark Runner (Offline Contract + Optional Redacted Live Probe).
Windows PowerShell 5.1 compatible; zero secret echo; never fakes live PASS with Mock.
#>
param(
    [ValidateSet("offline", "live", "all")]
    [string]$Mode = "offline",
    [string]$EnvFile = ".env.local",
    [string]$OutPath = "documents/evidence/b7-benchmark-results.json",
    [ValidateRange(1, 5)]
    [int]$MaxRetries = 5,
    [string]$CliBinary = ""
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot

function Redact-Secrets {
    param([string]$Text, [string]$ExactApiKey = "")
    if ([string]::IsNullOrEmpty($Text)) { return "" }
    $s = $Text
    if (-not [string]::IsNullOrEmpty($ExactApiKey) -and $ExactApiKey.Length -ge 4) {
        $s = $s.Replace($ExactApiKey, "[REDACTED_API_KEY]")
    }
    $s = [regex]::Replace($s, '(?i)(Bearer\s+)[A-Za-z0-9._\-+/=]{8,}', '$1[REDACTED]')
    $s = [regex]::Replace($s, '(?i)(x-api-key["'':=\s]+)[A-Za-z0-9._\-+/=]{8,}', '$1[REDACTED]')
    $s = [regex]::Replace($s, '(?-i)\b(sk-[A-Za-z0-9._\-]{8,}|AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16})\b', '[REDACTED]')
    $s = [regex]::Replace($s, '(?i)(api[_-]?key|token|secret|password)\s*[:=]\s*[^\s,;"]+', '$1=[REDACTED]')
    return $s
}

function Resolve-CliExe {
    param([string]$ExplicitPath, [string]$Root)
    if (-not [string]::IsNullOrWhiteSpace($ExplicitPath)) { return $ExplicitPath }
    & cargo build -j 1 -p prompt2aws-cli | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Failed building prompt2aws-cli" }
    $exe = Join-Path $Root "target\debug\prompt2aws.exe"
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { $exe = Join-Path $Root "target\debug\prompt2aws" }
    return $exe
}

function Invoke-CliJson {
    param([string]$Exe, [string[]]$CliArgs, [string]$ExactApiKey = "")
    $tmpOut = [System.IO.Path]::GetTempFileName()
    $tmpErr = [System.IO.Path]::GetTempFileName()
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    try {
        & $Exe @CliArgs 1> $tmpOut 2> $tmpErr
        $code = $LASTEXITCODE
    } finally {
        $sw.Stop()
        $ErrorActionPreference = $prevEap
    }
    $stdout = if (Test-Path -LiteralPath $tmpOut) { [System.IO.File]::ReadAllText($tmpOut, [System.Text.Encoding]::UTF8) } else { "" }
    $stderr = if (Test-Path -LiteralPath $tmpErr) { [System.IO.File]::ReadAllText($tmpErr, [System.Text.Encoding]::UTF8) } else { "" }
    Remove-Item -LiteralPath $tmpOut, $tmpErr -Force -ErrorAction SilentlyContinue
    $parsed = $null
    if ($code -eq 0 -and -not [string]::IsNullOrWhiteSpace($stdout)) {
        try { $parsed = $stdout | ConvertFrom-Json } catch { $parsed = $null }
    }
    return @{
        exit_code    = $code
        elapsed_ms   = [int64]$sw.ElapsedMilliseconds
        json         = $parsed
        err_redacted = (Redact-Secrets -Text $stderr -ExactApiKey $ExactApiKey)
    }
}

function Summarize-CliRun {
    param($Fixture, $RunRes)
    $pages = 0; $nodes = 0; $edges = 0
    if ($null -ne $RunRes.json -and $null -ne $RunRes.json.proposed_document) {
        $doc = $RunRes.json.proposed_document
        if ($null -ne $doc.pages) {
            $pages = @($doc.pages).Count
            foreach ($p in @($doc.pages)) {
                if ($null -ne $p.topology.nodes) { $nodes += @($p.topology.nodes).Count }
                if ($null -ne $p.topology.edges) { $edges += @($p.topology.edges).Count }
            }
        }
    }
    $cov = if ($null -ne $RunRes.json -and $null -ne $RunRes.json.coverage_report) { $RunRes.json.coverage_report.coverage_pct } else { $null }
    $digest = if ($null -ne $RunRes.json -and $null -ne $RunRes.json.source_digest) { $RunRes.json.source_digest } else { "" }
    $fb = if ($null -ne $RunRes.json -and $null -ne $RunRes.json.long_spec_provenance) { [bool]$RunRes.json.long_spec_provenance.used_fallback_single_page } else { $false }
    $lspTok = if ($null -ne $RunRes.json -and $null -ne $RunRes.json.long_spec_provenance) { [int]$RunRes.json.long_spec_provenance.cumulative_tokens } else { 0 }
    $tok = if ($lspTok -gt 0) { $lspTok } elseif ($null -ne $RunRes.json -and $null -ne $RunRes.json.cumulative_tokens) { [int]$RunRes.json.cumulative_tokens } else { 0 }
    $st = if ($null -ne $RunRes.json -and $null -ne $RunRes.json.status) { [string]$RunRes.json.status } else { "failed" }
    return [ordered]@{
        id                        = $Fixture.id
        language                  = $Fixture.language
        sha256                    = $Fixture.sha256
        bytes                     = $Fixture.bytes
        chars                     = $Fixture.chars
        section_count             = $Fixture.section_count
        source_digest             = $digest
        status                    = $st
        exit_code                 = $RunRes.exit_code
        pages                     = $pages
        nodes                     = $nodes
        edges                     = $edges
        coverage_pct              = $cov
        cumulative_tokens         = $tok
        used_fallback_single_page = $fb
        elapsed_ms                = $RunRes.elapsed_ms
        error_redacted            = if ($RunRes.exit_code -ne 0) { $RunRes.err_redacted } else { "" }
    }
}

function Parse-DotEnvMap {
    param([string]$Path)
    $map = @{}
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $map }
    foreach ($rawLine in [System.IO.File]::ReadAllLines((Resolve-Path $Path), [System.Text.Encoding]::UTF8)) {
        $line = $rawLine.Trim()
        if ([string]::IsNullOrWhiteSpace($line) -or $line.StartsWith("#")) { continue }
        if ($line -match '^\s*export\s+(.+)$') { $line = $Matches[1].Trim() }
        $idx = $line.IndexOf("=")
        if ($idx -le 0) { continue }
        $k = $line.Substring(0, $idx).Trim()
        $v = $line.Substring($idx + 1).Trim()
        if ($v.Length -ge 2 -and ($v.StartsWith('"') -or $v.StartsWith("'"))) {
            $q = $v[0]; $endQ = $v.IndexOf($q, 1)
            $v = if ($endQ -ge 1) { $v.Substring(1, $endQ - 1) } else { $v.Trim($q) }
        } else {
            $hashIdx = $v.IndexOf('#')
            if ($hashIdx -ge 0) { $v = $v.Substring(0, $hashIdx).Trim() }
        }
        if (-not [string]::IsNullOrWhiteSpace($k)) { $map[$k] = $v }
    }
    return $map
}

function Get-FirstConfigValue {
    param([hashtable]$EnvMap, [string[]]$Names)
    foreach ($n in $Names) {
        if ($EnvMap.ContainsKey($n) -and -not [string]::IsNullOrWhiteSpace([string]$EnvMap[$n])) {
            return ([string]$EnvMap[$n]).Trim()
        }
        $procVal = [System.Environment]::GetEnvironmentVariable($n, "Process")
        if (-not [string]::IsNullOrWhiteSpace($procVal)) { return $procVal.Trim() }
    }
    return ""
}

function Invoke-CliPreflight {
    param([string]$Exe, [string]$CliProvider, [string]$BaseUrl, [string]$Model, [string]$ApiKey, [int]$Attempts)
    $cliArgs = @("generate", "single S3 bucket", "--provider", $CliProvider, "--spec-mode", "standard", "--dry-run", "--json-report")
    if (-not [string]::IsNullOrWhiteSpace($BaseUrl)) { $cliArgs += @("--base-url", $BaseUrl) }
    if (-not [string]::IsNullOrWhiteSpace($Model)) { $cliArgs += @("--model", $Model) }
    $lastErr = ""
    for ($i = 1; $i -le $Attempts; $i++) {
        $res = Invoke-CliJson -Exe $Exe -CliArgs $cliArgs -ExactApiKey $ApiKey
        if ($res.exit_code -eq 0 -and $null -ne $res.json) {
            return @{ ok = $true; attempts = $i; status_code = 200; reason = "OK (cli-dry-run)" }
        }
        $lastErr = $res.err_redacted
        if ($lastErr -match '(?i)\b(401|403|PORT_AUTH_FAILED)\b') { break }
        if ($i -lt $Attempts) { Start-Sleep -Seconds ([Math]::Min(4, $i)) }
    }
    return @{ ok = $false; attempts = [Math]::Min($i, $Attempts); status_code = $null; reason = (Redact-Secrets -Text $lastErr -ExactApiKey $ApiKey) }
}

function Invoke-LivePreflight {
    param([string]$Exe, [string]$CliProvider, [string]$BaseUrl, [string]$Model, [string]$ApiKey, [int]$Attempts)
    if ([string]::IsNullOrWhiteSpace($ApiKey)) {
        return @{ ok = $false; attempts = 0; status_code = $null; reason = "Missing live API_KEY in RAM environment" }
    }
    if (($CliProvider -eq "openai-compatible" -or $CliProvider -eq "openai") -and -not [string]::IsNullOrWhiteSpace($BaseUrl)) {
        $probeUrl = $BaseUrl.TrimEnd("/")
        if ($probeUrl.EndsWith("/chat/completions")) { $probeUrl = $probeUrl.Substring(0, $probeUrl.Length - 17) + "/models" }
        elseif (-not $probeUrl.EndsWith("/models")) { $probeUrl = $probeUrl + "/models" }
        $lastErr = ""; $lastCode = $null; $fallbackToCli = $false
        for ($i = 1; $i -le $Attempts; $i++) {
            try {
                $resp = Invoke-WebRequest -Uri $probeUrl -Method Get -Headers @{ Authorization = "Bearer $ApiKey" } -TimeoutSec 15 -UseBasicParsing
                if ($resp.StatusCode -ge 200 -and $resp.StatusCode -lt 300) {
                    return @{ ok = $true; attempts = $i; status_code = [int]$resp.StatusCode; reason = "OK" }
                }
                $lastCode = [int]$resp.StatusCode; $lastErr = "HTTP $lastCode"
            } catch {
                $ex = $_.Exception
                if ($null -ne $ex.Response -and $null -ne $ex.Response.StatusCode) {
                    $lastCode = [int]$ex.Response.StatusCode; $lastErr = "HTTP $lastCode"
                    if ($lastCode -eq 404 -or $lastCode -eq 405) { $fallbackToCli = $true; break }
                    if ($lastCode -eq 401 -or $lastCode -eq 403) { break }
                } else {
                    $lastErr = Redact-Secrets -Text $ex.Message -ExactApiKey $ApiKey
                }
            }
            if ($i -lt $Attempts) { Start-Sleep -Seconds ([Math]::Min(4, $i)) }
        }
        if (-not $fallbackToCli) {
            return @{ ok = $false; attempts = [Math]::Min($i, $Attempts); status_code = $lastCode; reason = (Redact-Secrets -Text $lastErr -ExactApiKey $ApiKey) }
        }
    }
    return (Invoke-CliPreflight -Exe $Exe -CliProvider $CliProvider -BaseUrl $BaseUrl -Model $Model -ApiKey $ApiKey -Attempts $Attempts)
}

$savedEnv = @{}
Push-Location $repoRoot
try {
    if ($IsWindows -or $env:OS -eq "Windows_NT") {
        if ([string]::IsNullOrWhiteSpace($CliBinary)) { . (Join-Path $PSScriptRoot "windows-gnu-env.ps1") }
    }
    $manifest = Get-Content -Raw -Path (Join-Path $repoRoot "fixtures\long-spec-benchmark\manifest.json") -Encoding UTF8 | ConvertFrom-Json
    $exe = Resolve-CliExe -ExplicitPath $CliBinary -Root $repoRoot

    $offlineStatus = "SKIPPED"; $offlineTestResult = $null; $offlineCliRuns = @()
    if ($Mode -eq "offline" -or $Mode -eq "all") {
        $swTest = [System.Diagnostics.Stopwatch]::StartNew()
        $prevEap = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        & cargo test -j 1 -p p2a-application --test long_spec_benchmark_tests --all-features
        $testCode = $LASTEXITCODE; $ErrorActionPreference = $prevEap; $swTest.Stop()
        $offlineTestResult = [ordered]@{ exit_code = $testCode; elapsed_ms = [int64]$swTest.ElapsedMilliseconds }
        $allCliOk = ($testCode -eq 0)
        foreach ($fx in $manifest.fixtures) {
            $cliSpecMode = ([string]$fx.budget_profile.spec_mode) -replace '_', '-'
            $res = Invoke-CliJson -Exe $exe -CliArgs @(
                "generate", "--prompt-file", $fx.path, "--provider", "mock",
                "--spec-mode", $cliSpecMode, "--max-pages", "$($fx.budget_profile.max_pages)", "--dry-run", "--json-report"
            )
            if ($res.exit_code -ne 0) { $allCliOk = $false }
            $offlineCliRuns += (Summarize-CliRun -Fixture $fx -RunRes $res)
        }
        $offlineStatus = if ($allCliOk) { "OFFLINE-CONTRACT-VERIFIED" } else { "FAIL" }
    }

    $liveStatus = "NOT_RUN"; $livePreflight = $null; $liveRuns = @()
    if ($Mode -eq "live" -or $Mode -eq "all") {
        $envFilePath = Join-Path $repoRoot $EnvFile
        $envFilePresent = (Test-Path -LiteralPath $envFilePath -PathType Leaf)
        $envMap = Parse-DotEnvMap -Path $envFilePath
        $providerRaw = Get-FirstConfigValue -EnvMap $envMap -Names @("PROVIDER", "P2A_AI_PROVIDER", "AI_PROVIDER")
        if ([string]::IsNullOrWhiteSpace($providerRaw)) { $providerRaw = "openai-compatible" }
        $cliProvider = ([regex]::Replace($providerRaw.Trim().ToLowerInvariant(), '[\s_]+', '-'))
        $childEnvVar = switch ($cliProvider) {
            "openai-compatible"    { "P2A_OPENAI_COMPATIBLE_API_KEY" }
            "anthropic-compatible" { "P2A_ANTHROPIC_COMPATIBLE_API_KEY" }
            "openai"               { "P2A_OPENAI_API_KEY" }
            "gemini"               { "P2A_GEMINI_API_KEY" }
            default                { "" }
        }
        $apiKey = Get-FirstConfigValue -EnvMap $envMap -Names @("API_KEY", $childEnvVar, "P2A_OPENAI_COMPATIBLE_API_KEY", "P2A_ANTHROPIC_COMPATIBLE_API_KEY", "P2A_OPENAI_API_KEY", "P2A_GEMINI_API_KEY", "OPENAI_COMPATIBLE_API_KEY", "OPENAI_API_KEY")
        $baseUrl = Get-FirstConfigValue -EnvMap $envMap -Names @("BASE_URL", "P2A_OPENAI_COMPATIBLE_BASE_URL", "P2A_ANTHROPIC_COMPATIBLE_BASE_URL", "OPENAI_COMPATIBLE_BASE_URL", "OPENAI_BASE_URL", "OPENAI_API_BASE", "AI_BASE_URL")
        $model = Get-FirstConfigValue -EnvMap $envMap -Names @("MODEL_ID", "P2A_OPENAI_COMPATIBLE_MODEL", "P2A_ANTHROPIC_COMPATIBLE_MODEL", "OPENAI_COMPATIBLE_MODEL", "OPENAI_MODEL", "AI_MODEL")
        if (-not [string]::IsNullOrWhiteSpace($childEnvVar) -and -not [string]::IsNullOrWhiteSpace($apiKey)) {
            $savedEnv[$childEnvVar] = [System.Environment]::GetEnvironmentVariable($childEnvVar, "Process")
            [System.Environment]::SetEnvironmentVariable($childEnvVar, $apiKey, "Process")
        }
        $endpointHost = ""
        if (-not [string]::IsNullOrWhiteSpace($baseUrl)) {
            try { $endpointHost = ([uri]$baseUrl).Host } catch { $endpointHost = "invalid-uri" }
        }
        if ([string]::IsNullOrWhiteSpace($childEnvVar)) {
            $pre = @{ ok = $false; attempts = 0; status_code = $null; reason = "Unsupported PROVIDER '$cliProvider'" }
        } else {
            $pre = Invoke-LivePreflight -Exe $exe -CliProvider $cliProvider -BaseUrl $baseUrl -Model $model -ApiKey $apiKey -Attempts $MaxRetries
        }
        $livePreflight = [ordered]@{
            env_file_present = $envFilePresent; provider = $cliProvider; endpoint_host = $endpointHost
            model_configured = (-not [string]::IsNullOrWhiteSpace($model)); ok = $pre.ok
            attempts = $pre.attempts; status_code = $pre.status_code; reason_redacted = $pre.reason
        }
        if (-not $pre.ok) {
            $liveStatus = "blocked"
        } else {
            $liveAllOk = $true
            foreach ($fx in $manifest.fixtures) {
                $cliSpecMode = ([string]$fx.budget_profile.spec_mode) -replace '_', '-'
                $cliArgs = @("generate", "--prompt-file", $fx.path, "--provider", $cliProvider, "--spec-mode", $cliSpecMode, "--max-pages", "$($fx.budget_profile.max_pages)", "--dry-run", "--json-report")
                if (-not [string]::IsNullOrWhiteSpace($baseUrl)) { $cliArgs += @("--base-url", $baseUrl) }
                if (-not [string]::IsNullOrWhiteSpace($model)) { $cliArgs += @("--model", $model) }
                $res = $null
                for ($attempt = 1; $attempt -le $MaxRetries; $attempt++) {
                    $res = Invoke-CliJson -Exe $exe -CliArgs $cliArgs -ExactApiKey $apiKey
                    if ($res.exit_code -eq 0 -and $null -ne $res.json) { break }
                    if ($res.err_redacted -match '(?i)\b(401|403|PORT_AUTH_FAILED)\b') { break }
                    if ($attempt -lt $MaxRetries) { Start-Sleep -Seconds ([Math]::Min(4, $attempt)) }
                }
                if ($res.exit_code -ne 0 -or $null -eq $res.json) { $liveAllOk = $false }
                $liveRuns += (Summarize-CliRun -Fixture $fx -RunRes $res)
            }
            $liveStatus = if ($liveAllOk) { "LIVE-VERIFIED" } else { "blocked" }
        }
    }

    $summary = [ordered]@{
        schema = "p2a-long-spec-benchmark-results/1"; executed_at_utc = [DateTime]::UtcNow.ToString("o")
        git_commit = (git rev-parse HEAD 2>$null | Out-String).Trim(); mode = $Mode
        offline_status = $offlineStatus; provider_live = $liveStatus
        offline_tests = $offlineTestResult; offline_cli_runs = $offlineCliRuns
        live_preflight = $livePreflight; live_runs = $liveRuns
    }
    $outFull = Join-Path $repoRoot $OutPath
    $outDir = Split-Path -Parent $outFull
    if (-not [string]::IsNullOrWhiteSpace($outDir)) { New-Item -ItemType Directory -Force -Path $outDir | Out-Null }
    $summary | ConvertTo-Json -Depth 6 | Set-Content -Path $outFull -Encoding UTF8
    Write-Host "B7-4 Benchmark complete: offline_status=$offlineStatus provider_live=$liveStatus out=$OutPath"
    if (($Mode -eq "offline" -or $Mode -eq "all") -and $offlineStatus -ne "OFFLINE-CONTRACT-VERIFIED") { exit 1 }
    if ($Mode -eq "live" -and $liveStatus -ne "LIVE-VERIFIED") { exit 2 }
} finally {
    foreach ($k in $savedEnv.Keys) { [System.Environment]::SetEnvironmentVariable($k, $savedEnv[$k], "Process") }
    Pop-Location
}
