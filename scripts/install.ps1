# Windows PowerShell installer for prompt2aws (CLI, Local Web Server, MCP Server).
# Always verifies SHA256SUMS.txt before extracting or installing binaries.
[CmdletBinding()]
param(
    [string]$Repo = $(if ($env:PROMPT2AWS_REPO) { $env:PROMPT2AWS_REPO } else { "quanbao2603/prompt2aws" }),
    [string]$Version = $(if ($env:PROMPT2AWS_VERSION) { $env:PROMPT2AWS_VERSION } else { "latest" }),
    [string]$InstallDir = $(if ($env:PROMPT2AWS_INSTALL_DIR) { $env:PROMPT2AWS_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "Programs\prompt2aws\bin" }),
    [switch]$VerifyAttestation
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
$target = switch ($arch.ToString()) {
    "X64"   { "x86_64-pc-windows-msvc" }
    "Arm64" { "aarch64-pc-windows-msvc" }
    default { throw "Unsupported Windows architecture '$arch'. Install via cargo or build from source." }
}

$baseUrl = if ($Version -eq "latest") {
    "https://github.com/$Repo/releases/latest/download"
} else {
    $tag = if ($Version.StartsWith("v")) { $Version } else { "v$Version" }
    "https://github.com/$Repo/releases/download/$tag"
}

$archive = "prompt2aws-$target.zip"
$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("p2a_install_" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    $archivePath = Join-Path $tmpDir $archive
    $sumsPath = Join-Path $tmpDir "SHA256SUMS.txt"

    Write-Host "Downloading $archive and SHA256SUMS.txt..."
    Invoke-WebRequest -Uri "$baseUrl/$archive" -OutFile $archivePath -UseBasicParsing
    Invoke-WebRequest -Uri "$baseUrl/SHA256SUMS.txt" -OutFile $sumsPath -UseBasicParsing

    $expectedLine = Get-Content -Path $sumsPath | Where-Object { $_ -match "(^|\s)$([regex]::Escape($archive))$" } | Select-Object -First 1
    if (-not $expectedLine) {
        throw "SHA256SUMS.txt does not contain an entry for $archive"
    }
    $expectedHash = ($expectedLine -split '\s+')[0].Trim().ToLowerInvariant()
    $actualHash = (Get-FileHash -Path $archivePath -Algorithm SHA256).Hash.Trim().ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA-256 verification failed for $archive (expected $expectedHash, got $actualHash)"
    }
    Write-Host "SHA-256 verified ($actualHash)."

    if ($VerifyAttestation -and (Get-Command gh -ErrorAction SilentlyContinue)) {
        & gh attestation verify $archivePath --repo $Repo
        if ($LASTEXITCODE -ne 0) { throw "GitHub attestation verification failed" }
    }

    $extractDir = Join-Path $tmpDir "extracted"
    Expand-Archive -Path $archivePath -DestinationPath $extractDir -Force
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

    $stageDir = Join-Path $extractDir "prompt2aws-$target"
    $searchRoot = if (Test-Path -LiteralPath (Join-Path $stageDir "prompt2aws.exe")) { $stageDir } else { $extractDir }
    $installedCount = 0
    foreach ($bin in @("prompt2aws.exe", "prompt2aws-server.exe", "prompt2aws-mcp.exe")) {
        $src = Join-Path $searchRoot $bin
        if (Test-Path -LiteralPath $src) {
            Copy-Item -LiteralPath $src -Destination (Join-Path $InstallDir $bin) -Force
            $installedCount++
        }
    }
    if ($installedCount -eq 0) {
        throw "Archive $archive did not contain any expected prompt2aws binaries (prompt2aws.exe, prompt2aws-server.exe, prompt2aws-mcp.exe)."
    }
    Write-Host "Installed $installedCount binary(ies) (prompt2aws, prompt2aws-server, prompt2aws-mcp) to $InstallDir"
} finally {
    Remove-Item -LiteralPath $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
