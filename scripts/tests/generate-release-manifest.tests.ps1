<#
.SYNOPSIS
Contract & negative tests for scripts/generate-release-manifest.ps1 and .github/workflows/release.yml (F-R17-12).
#>
$ErrorActionPreference = "Stop"

function Join-PathParts {
    param(
        [string]$Base,
        [string[]]$Parts
    )
    $cur = $Base
    foreach ($part in $Parts) {
        $cur = Join-Path $cur $part
    }
    return $cur
}

$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$scriptPath = Join-PathParts $repoRoot @("scripts", "generate-release-manifest.ps1")
$releaseYmlPath = Join-PathParts $repoRoot @(".github", "workflows", "release.yml")

function Assert-True {
    param([bool]$Cond, [string]$Msg)
    if (-not $Cond) { throw "ASSERTION FAILED: $Msg" }
}

$tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("p2a_manifest_test_" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpRoot | Out-Null

try {
    # 1. Generate manifest for real workspace into temp file
    $outPath = Join-Path $tmpRoot "release-manifest-v1.0.json"
    $global:LASTEXITCODE = 0
    & $scriptPath -RepoRoot $repoRoot -OutputPath $outPath -ReleaseVersion "v1.0.0-test" -Commit "deadbeef"
    Assert-True ($? -and ($null -eq $LASTEXITCODE -or $LASTEXITCODE -eq 0)) "generate-release-manifest.ps1 failed on live repo"
    Assert-True (Test-Path -LiteralPath $outPath -PathType Leaf) "Expected manifest file at $outPath"

    $manifest = (Get-Content -Raw -Path $outPath) | ConvertFrom-Json
    Assert-True ($manifest.release_version -eq "v1.0.0-test") "Expected release_version v1.0.0-test"
    Assert-True ($manifest.commit -eq "deadbeef") "Expected commit deadbeef"
    Assert-True ($manifest.db_migration_version -eq 8) "Expected db_migration_version=8, got $($manifest.db_migration_version)"
    Assert-True ($manifest.mcp_tools_count -eq 38) "Expected mcp_tools_count=38, got $($manifest.mcp_tools_count)"
    Assert-True ($manifest.schema_version -eq 1) "Expected schema_version=1, got $($manifest.schema_version)"
    Assert-True ($manifest.spec_revision -eq "1.2") "Expected spec_revision='1.2', got $($manifest.spec_revision)"
    Assert-True ($manifest.api_contract_version -eq "v1") "Expected api_contract_version='v1', got $($manifest.api_contract_version)"
    Assert-True ($manifest.mcp_schema_version -eq 1) "Expected mcp_schema_version=1, got $($manifest.mcp_schema_version)"
    Assert-True ($manifest.eca_ruleset_version -eq "aws-wa-guardrails/1.1") "Expected eca_ruleset_version='aws-wa-guardrails/1.1', got $($manifest.eca_ruleset_version)"
    Assert-True ($manifest.embedded_catalog_content_hash.StartsWith("sha256:")) "Expected sha256 embedded catalog hash"
    Assert-True (-not $manifest.embedded_catalog_content_hash.Contains("metadata-only")) "Embedded catalog hash must not be placeholder"

    # 2. ArtifactsDir hashing & self-exclusion
    $artDir = Join-Path $tmpRoot "artifacts"
    New-Item -ItemType Directory -Force -Path $artDir | Out-Null
    Set-Content -Path (Join-Path $artDir "sample.txt") -Value "hello-p2a" -Encoding UTF8
    $artManifestPath = Join-Path $artDir "release-manifest-v1.0.json"
    $global:LASTEXITCODE = 0
    & $scriptPath -RepoRoot $repoRoot -ArtifactsDir $artDir -OutputPath $artManifestPath -Commit "abc123"
    Assert-True ($? -and ($null -eq $LASTEXITCODE -or $LASTEXITCODE -eq 0)) "generate-release-manifest.ps1 with -ArtifactsDir failed"
    $artManifest = (Get-Content -Raw -Path $artManifestPath) | ConvertFrom-Json
    Assert-True ($artManifest.artifacts.Count -eq 1) "Expected 1 artifact entry, got $($artManifest.artifacts.Count)"
    Assert-True ($artManifest.artifacts[0].file -eq "sample.txt") "Expected artifact file sample.txt"

    # 3. Mock -McpBinaryPath failure when tool count drifts (26 vs 38)
    $isUnix = [System.Runtime.InteropServices.RuntimeInformation]::IsOSPlatform([System.Runtime.InteropServices.OSPlatform]::Linux) -or
        [System.Runtime.InteropServices.RuntimeInformation]::IsOSPlatform([System.Runtime.InteropServices.OSPlatform]::OSX)
    if ($isUnix) {
        $mockBadBin = Join-Path $tmpRoot "mock-mcp-bad.sh"
        $shScript = @'
#!/bin/sh
cat >/dev/null
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}}'
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"p2a_list_documents"}]}}'
exit 0
'@
        [System.IO.File]::WriteAllText($mockBadBin, $shScript.Replace("`r`n", "`n"), (New-Object System.Text.UTF8Encoding($false)))
        & chmod +x $mockBadBin
        if ($LASTEXITCODE -ne 0) { throw "Failed to chmod +x $mockBadBin" }
    } else {
        $mockBadPs = Join-Path $tmpRoot "mock-mcp-bad.ps1"
        $mockBadBin = Join-Path $tmpRoot "mock-mcp-bad.cmd"
        Set-Content -Path $mockBadPs -Encoding ASCII -Value @'
$stdin = [Console]::In.ReadToEnd()
Write-Output '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}}'
Write-Output '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"p2a_list_documents"}]}}'
exit 0
'@
        Set-Content -Path $mockBadBin -Encoding ASCII -Value "@powershell -NoProfile -ExecutionPolicy Bypass -File `"$mockBadPs`" %*"
    }
    $badFailed = $false
    try {
        & $scriptPath -RepoRoot $repoRoot -CheckOnly -McpBinaryPath $mockBadBin | Out-Null
    } catch {
        $badFailed = $true
    }
    Assert-True $badFailed "Expected generate-release-manifest.ps1 to fail loudly when MCP tools/list count mismatches source registry"

    # 4. Placeholder catalog hash fails loudly (copy only minimal contract files)
    $synthRepo = Join-Path $tmpRoot "synth-repo"
    $relFiles = @(
        "crates/p2a-schema/src/lib.rs",
        "crates/p2a-persistence/src/sqlite/migrations.rs",
        "apps/prompt2aws-server/src/dto.rs",
        "apps/prompt2aws-mcp/src/tools/mod.rs",
        "apps/prompt2aws-mcp/src/tools/types.rs",
        "apps/prompt2aws-mcp/src/tools/core.rs",
        "apps/prompt2aws-mcp/src/tools/lifecycle.rs",
        "apps/prompt2aws-mcp/src/tools/ai.rs",
        "apps/prompt2aws-mcp/src/tools/workbench.rs",
        "apps/prompt2aws-mcp/src/tools/eca.rs",
        "crates/p2a-well-architected/src/rules/mod.rs",
        "crates/p2a-catalog/data/catalog.generated.sample.json"
    )
    foreach ($rf in $relFiles) {
        $parts = $rf -split '/'
        $dst = Join-PathParts $synthRepo $parts
        $src = Join-PathParts $repoRoot $parts
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dst) | Out-Null
        Copy-Item -LiteralPath $src -Destination $dst -Force
    }
    $synthCatPath = Join-PathParts $synthRepo @("crates", "p2a-catalog", "data", "catalog.generated.sample.json")
    $synthCat = Get-Content -Raw -Path $synthCatPath
    $synthCat = $synthCat -replace '"content_hash"\s*:\s*"[^"]+"', '"content_hash": "sha256:embedded-baseline-metadata-only-v1"'
    Set-Content -Path $synthCatPath -Value $synthCat -Encoding UTF8
    $catFailed = $false
    try {
        & $scriptPath -RepoRoot $synthRepo -CheckOnly | Out-Null
    } catch {
        $catFailed = $true
    }
    Assert-True $catFailed "Expected generate-release-manifest.ps1 to fail loudly on placeholder embedded catalog hash"

    # 5. Static truth check on .github/workflows/release.yml
    $releaseYml = Get-Content -Raw -Path $releaseYmlPath
    Assert-True ($releaseYml -notmatch 'MCP 26 tools') "release.yml must not hardcode 'MCP 26 tools'"
    Assert-True ($releaseYml -notmatch 'db_migration_version\s*=\s*4') "release.yml must not hardcode db_migration_version = 4"
    Assert-True ($releaseYml -notmatch 'mcp_tools_count\s*=\s*26') "release.yml must not hardcode mcp_tools_count = 26"
    Assert-True ($releaseYml -match 'generate-release-manifest\.ps1') "release.yml must invoke scripts/generate-release-manifest.ps1"
    Assert-True ($releaseYml -notmatch 'apps/prompt2aws-desktop|src-tauri|sbom-tauri|prompt2aws-tauri-app') "release.yml must not build or package retired Desktop/Tauri artifacts"
    foreach ($sbomName in @('sbom-cli', 'sbom-server', 'sbom-mcp')) {
        Assert-True ($releaseYml -match [regex]::Escape($sbomName)) "release.yml SBOM must cover $sbomName"
    }

    Write-Output "PASS: generate-release-manifest.tests.ps1 (all contract, negative, and release.yml checks passed)"
} finally {
    Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue
}
