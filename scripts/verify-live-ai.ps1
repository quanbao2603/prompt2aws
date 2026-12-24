<#
.SYNOPSIS
Manual Live AI Verification Script for prompt2aws (`T2.2`).

.DESCRIPTION
Runs the 10-case AWS benchmark suite (`fixtures/ai-prompts/benchmark-suite.json`) in strict
`--dry-run` preview mode against a configured live AI provider (OpenAI, Gemini, or local Ollama).
Never auto-commits files and never echoes API keys.

.EXAMPLE
.\scripts\verify-live-ai.ps1 -Provider ollama -Model llama3.1:8b
.\scripts\verify-live-ai.ps1 -Provider openai -Model gpt-4o-mini
.\scripts\verify-live-ai.ps1 -Provider gemini -Model gemini-2.5-flash
#>
param(
    [Parameter(Mandatory = $false)]
    [ValidateSet("mock", "ollama", "openai", "gemini", "bedrock")]
    [string]$Provider = "mock",

    [Parameter(Mandatory = $false)]
    [string]$Model = "",

    [Parameter(Mandatory = $false)]
    [int]$Limit = 10
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    if (Test-Path ".\scripts\windows-gnu-env.ps1") {
        . .\scripts\windows-gnu-env.ps1
    }

    $suitePath = Join-Path $repoRoot "fixtures\ai-prompts\benchmark-suite.json"
    $suite = Get-Content $suitePath -Raw | ConvertFrom-Json
    $cases = $suite.cases | Select-Object -First $Limit

    Write-Output "=== prompt2aws Live AI Benchmark Verification ==="
    Write-Output "Provider: $Provider | Model: $(if ($Model) { $Model } else { '<default>' }) | Cases: $($cases.Count)"

    $passed = 0
    $failed = 0
    foreach ($c in $cases) {
        Write-Output "`n--- [$($c.id)] ($($c.mode)) ---"
        $argsList = @("run", "-q", "-p", "prompt2aws-cli", "--")
        if ($c.mode -eq "patch") {
            $argsList += @("edit", "fixtures/schema/aws-workload-discovery.p2a.yaml", $c.prompt)
        } else {
            $argsList += @("generate", $c.prompt)
        }
        $argsList += @("--provider", $Provider, "--dry-run", "--json")
        if ($Model) {
            $argsList += @("--model", $Model)
        }

        $out = & cargo @argsList 2>&1
        if ($LASTEXITCODE -eq 0) {
            Write-Output "PASS: $($c.id)"
            $passed += 1
        } else {
            Write-Output "FAIL: $($c.id) (exit $LASTEXITCODE)"
            $failed += 1
        }
    }

    Write-Output "`n=== Summary: $passed/$($cases.Count) passed, $failed failed ==="
    if ($failed -gt 0) {
        exit 1
    }
} finally {
    Pop-Location
}
