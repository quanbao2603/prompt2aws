<#
.SYNOPSIS
Verifies `MiniStackDiscoveryAdapter` against a local MiniStack endpoint (`127.0.0.1:4566`).
Optional — never required for offline local-first workflows (`T4.2`).
#>
param(
    [string]$Endpoint = "http://127.0.0.1:4566",
    [string]$Region = "us-east-1"
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    if (Test-Path ".\scripts\windows-gnu-env.ps1") {
        . .\scripts\windows-gnu-env.ps1
    }
    Write-Output "Checking MiniStack health at $Endpoint/_ministack/health ..."
    $health = Invoke-WebRequest -Uri "$Endpoint/_ministack/health" -UseBasicParsing -TimeoutSec 5
    Write-Output "Health HTTP $($health.StatusCode)"

    Write-Output "Running prompt2aws discover --target ministack-live --region $Region ..."
    cargo run -q -p prompt2aws-cli -- discover --target ministack-live --region $Region --dry-run
} finally {
    Pop-Location
}
