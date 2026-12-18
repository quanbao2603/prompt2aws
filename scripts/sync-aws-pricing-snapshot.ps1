<#
.SYNOPSIS
Syncs the official AWS Public Bulk Price List snapshot into `~/.prompt2aws/pricing/aws-pricing.generated.json`.

.DESCRIPTION
Read-only public HTTPS feed (no AWS credentials required). Wraps `prompt2aws pricing sync`
for offline pricing cache updates in Wave P1.
#>
[CmdletBinding()]
param(
    [string]$Regions = "us-east-1,ap-southeast-1,eu-west-1",
    [string]$Services = "",
    [string]$CliBinary = "",
    [switch]$Json
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot

$argsList = @("pricing", "sync", "--regions", $Regions)
if (-not [string]::IsNullOrWhiteSpace($Services)) {
    $argsList += @("--services", $Services)
}
if ($Json) {
    $argsList += "--json"
}

if (-not [string]::IsNullOrWhiteSpace($CliBinary)) {
    & $CliBinary @argsList
    exit $LASTEXITCODE
}

Push-Location $repoRoot
try {
    & cargo run -p prompt2aws-cli -- @argsList
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
