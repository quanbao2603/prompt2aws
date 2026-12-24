<#
.SYNOPSIS
Contract-derived release manifest generator for `prompt2aws` (F-R17-12).

.DESCRIPTION
Extracts live contract constants directly from Rust source modules and (when -McpBinaryPath is
provided) cross-checks `tools/list` output from the compiled `prompt2aws-mcp` binary.
Fails loudly if any contract constant cannot be parsed, drifts, or mismatches the compiled binary.
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = "",
    [string]$OutputPath = "",
    [string]$ArtifactsDir = "",
    [string]$McpBinaryPath = "",
    [string]$ReleaseVersion = "v0.0.0-dev",
    [string]$Commit = "",
    [string]$SigningStatus = "unsigned-preview",
    [string]$AwsLiveStatus = "automated-wire-verified-manual-sandbox-pending",
    [string]$DependencyRiskRegister = "docs/DEPENDENCY_RISK_REGISTER.md",
    [switch]$CheckOnly
)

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

function Read-RequiredFile {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "MANIFEST_CONTRACT_ERROR: required contract source file not found: $Path"
    }
    return [System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8)
}

function Parse-RequiredMatch {
    param(
        [string]$Content,
        [string]$Pattern,
        [string]$Label,
        [string]$SourcePath
    )
    $m = [regex]::Match($Content, $Pattern)
    if (-not $m.Success -or [string]::IsNullOrWhiteSpace($m.Groups[1].Value)) {
        throw "MANIFEST_CONTRACT_ERROR: could not derive '$Label' from '$SourcePath' using pattern '$Pattern'"
    }
    return $m.Groups[1].Value.Trim()
}

function Strip-RustComments {
    param([string]$Source)
    return [regex]::Replace(
        $Source,
        '(?s)(?<str>(?<![A-Za-z0-9_])(?:b|c)?r(#*)"[\s\S]*?"\2|(?<![A-Za-z0-9_])(?:b|c)?"(?:\\.|[^"\\])*")|//[^\r\n]*|/\*[\s\S]*?\*/',
        {
            param($m)
            if ($m.Groups["str"].Success) { return $m.Value }
            return " "
        }
    )
}

function Get-SourceMcpTools {
    param([string]$Root)
    $toolsModPath = Join-PathParts $Root @("apps", "prompt2aws-mcp", "src", "tools", "mod.rs")
    $toolsModSrc = Strip-RustComments (Read-RequiredFile $toolsModPath)

    $allFnMatch = [regex]::Match($toolsModSrc, '(?s)fn\s+all_registered_tools\s*\(\s*\)\s*->\s*Vec<\s*RegisteredTool\s*>\s*\{(.*?)\n\}')
    if (-not $allFnMatch.Success) {
        throw "MANIFEST_CONTRACT_ERROR: could not locate all_registered_tools() in '$toolsModPath'"
    }
    $allFnBody = $allFnMatch.Groups[1].Value
    $moduleMatches = [regex]::Matches($allFnBody, '\b([a-z_][a-z0-9_]*)::[a-z_][a-z0-9_]*_registered_tools\s*\(\s*\)')
    if ($moduleMatches.Count -eq 0) {
        throw "MANIFEST_CONTRACT_ERROR: no *_registered_tools() module calls found in all_registered_tools()"
    }

    $seenNames = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    $orderedNames = New-Object 'System.Collections.Generic.List[string]'

    foreach ($mm in $moduleMatches) {
        $modName = $mm.Groups[1].Value
        $modFile = Join-PathParts $Root @("apps", "prompt2aws-mcp", "src", "tools", ($modName + ".rs"))
        $modSrc = Strip-RustComments (Read-RequiredFile $modFile)
        $toolMatches = [regex]::Matches($modSrc, 'build_tool\s*::\s*<[^>]+>\s*\(\s*"([^"]+)"')
        if ($toolMatches.Count -eq 0) {
            throw "MANIFEST_CONTRACT_ERROR: module '$modFile' registered 0 tools via build_tool::<...>"
        }
        foreach ($tm in $toolMatches) {
            $toolName = $tm.Groups[1].Value.Trim()
            if ([string]::IsNullOrWhiteSpace($toolName)) {
                throw "MANIFEST_CONTRACT_ERROR: empty tool name in '$modFile'"
            }
            if ($seenNames.Add($toolName)) {
                $orderedNames.Add($toolName)
            }
        }
    }

    if ($orderedNames.Count -le 0) {
        throw "MANIFEST_CONTRACT_ERROR: derived 0 MCP tools from source registry"
    }
    return @($orderedNames)
}

function Get-RuntimeMcpTools {
    param(
        [string]$BinaryPath,
        [string]$RepoRootPath
    )
    if (-not (Test-Path -LiteralPath $BinaryPath -PathType Leaf)) {
        throw "MANIFEST_CONTRACT_ERROR: -McpBinaryPath not found: $BinaryPath"
    }

    $tempWs = Join-Path ([System.IO.Path]::GetTempPath()) ("p2a_mcp_probe_" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $tempWs | Out-Null
    try {
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = (Resolve-Path -LiteralPath $BinaryPath).Path
        $psi.Arguments = "--workspace `"$tempWs`""
        $psi.WorkingDirectory = $RepoRootPath
        $psi.UseShellExecute = $false
        $psi.RedirectStandardInput = $true
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
        $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8

        $proc = [System.Diagnostics.Process]::Start($psi)
        if ($null -eq $proc) {
            throw "MANIFEST_CONTRACT_ERROR: failed to launch MCP binary '$BinaryPath'"
        }

        try {
            $requests = @(
                '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"release-manifest-probe"}}}',
                '{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}',
                '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"limit":200}}'
            ) -join "`n"
            $proc.StandardInput.WriteLine($requests)
            $proc.StandardInput.Close()

            $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
            $stderrTask = $proc.StandardError.ReadToEndAsync()

            if (-not $proc.WaitForExit(30000)) {
                try { $proc.Kill() } catch {}
                throw "MANIFEST_CONTRACT_ERROR: MCP binary '$BinaryPath' timed out after 30s during tools/list probe"
            }

            $stdout = $stdoutTask.GetAwaiter().GetResult()
            $stderr = $stderrTask.GetAwaiter().GetResult()
            if ($proc.ExitCode -ne 0) {
                throw "MANIFEST_CONTRACT_ERROR: MCP binary '$BinaryPath' exited with code $($proc.ExitCode). stderr: $stderr"
            }
        } finally {
            $proc.Dispose()
        }

        $initReply = $null
        $toolsListReply = $null
        foreach ($line in ($stdout -split "\r?\n")) {
            $trimmed = $line.Trim()
            if ([string]::IsNullOrWhiteSpace($trimmed)) { continue }
            $msg = $trimmed | ConvertFrom-Json
            if ($msg.id -eq 1) { $initReply = $msg }
            elseif ($msg.id -eq 2) { $toolsListReply = $msg }
        }

        if ($null -eq $initReply -or $null -eq $initReply.result -or [string]::IsNullOrWhiteSpace($initReply.result.protocolVersion)) {
            throw "MANIFEST_CONTRACT_ERROR: MCP binary '$BinaryPath' did not return valid initialize response. stdout: $stdout"
        }
        if ($null -eq $toolsListReply -or $null -ne $toolsListReply.error -or $null -eq $toolsListReply.result) {
            throw "MANIFEST_CONTRACT_ERROR: MCP binary '$BinaryPath' failed tools/list: $($toolsListReply | ConvertTo-Json -Compress -Depth 6)"
        }
        if ($null -ne $toolsListReply.result.nextCursor -and -not [string]::IsNullOrWhiteSpace([string]$toolsListReply.result.nextCursor)) {
            throw "MANIFEST_CONTRACT_ERROR: MCP tools/list returned unexpected nextCursor pagination despite limit=200"
        }

        $toolNames = @($toolsListReply.result.tools | ForEach-Object { [string]$_.name } | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
        if ($toolNames.Count -le 0) {
            throw "MANIFEST_CONTRACT_ERROR: MCP binary '$BinaryPath' returned 0 tools from tools/list"
        }
        return $toolNames
    } finally {
        Remove-Item -LiteralPath $tempWs -Recurse -Force -ErrorAction SilentlyContinue
    }
}

if ([string]::IsNullOrWhiteSpace($RepoRoot)) {
    $RepoRoot = Split-Path -Parent $PSScriptRoot
}
$resolvedRoot = (Resolve-Path -LiteralPath $RepoRoot).Path

# 1. p2a-schema constants
$schemaLibPath = Join-PathParts $resolvedRoot @("crates", "p2a-schema", "src", "lib.rs")
$schemaLibSrc = Read-RequiredFile $schemaLibPath
$schemaVersion = [int](Parse-RequiredMatch $schemaLibSrc 'pub\s+const\s+CURRENT_SCHEMA_VERSION\s*:\s*u32\s*=\s*(\d+)\s*;' "CURRENT_SCHEMA_VERSION" $schemaLibPath)
$specRevision = Parse-RequiredMatch $schemaLibSrc 'pub\s+const\s+CURRENT_SPEC_REVISION\s*:\s*&str\s*=\s*"([^"]+)"\s*;' "CURRENT_SPEC_REVISION" $schemaLibPath

# 2. p2a-persistence DB migration version
$migrationsPath = Join-PathParts $resolvedRoot @("crates", "p2a-persistence", "src", "sqlite", "migrations.rs")
$migrationsSrc = Read-RequiredFile $migrationsPath
$dbMigrationVersion = [int](Parse-RequiredMatch $migrationsSrc 'pub\s+const\s+CURRENT_DB_MIGRATION_VERSION\s*:\s*i64\s*=\s*(\d+)\s*;' "CURRENT_DB_MIGRATION_VERSION" $migrationsPath)

# 3. prompt2aws-server API contract version
$serverDtoPath = Join-PathParts $resolvedRoot @("apps", "prompt2aws-server", "src", "dto.rs")
$serverDtoSrc = Read-RequiredFile $serverDtoPath
$apiContractVersion = Parse-RequiredMatch $serverDtoSrc 'pub\s+const\s+API_CONTRACT_VERSION\s*:\s*&str\s*=\s*"([^"]+)"\s*;' "API_CONTRACT_VERSION" $serverDtoPath

# 4. prompt2aws-mcp schema version & tool registry count (plus optional runtime cross-check)
$mcpTypesPath = Join-PathParts $resolvedRoot @("apps", "prompt2aws-mcp", "src", "tools", "types.rs")
$mcpTypesSrc = Read-RequiredFile $mcpTypesPath
$mcpSchemaVersion = [int](Parse-RequiredMatch $mcpTypesSrc 'pub\s+const\s+MCP_TOOL_SCHEMA_VERSION\s*:\s*u32\s*=\s*(\d+)\s*;' "MCP_TOOL_SCHEMA_VERSION" $mcpTypesPath)

$sourceMcpTools = Get-SourceMcpTools -Root $resolvedRoot
$mcpToolsCount = $sourceMcpTools.Count

if (-not [string]::IsNullOrWhiteSpace($McpBinaryPath)) {
    $runtimeMcpTools = Get-RuntimeMcpTools -BinaryPath $McpBinaryPath -RepoRootPath $resolvedRoot
    if ($runtimeMcpTools.Count -ne $sourceMcpTools.Count) {
        throw "MANIFEST_CONTRACT_ERROR: MCP runtime tools/list count ($($runtimeMcpTools.Count)) != source registry count ($($sourceMcpTools.Count))"
    }
    $sourceSet = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($t in $sourceMcpTools) { [void]$sourceSet.Add($t) }
    $runtimeSet = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($t in $runtimeMcpTools) { [void]$runtimeSet.Add($t) }
    if (-not $sourceSet.SetEquals($runtimeSet)) {
        $missingInRuntime = @($sourceMcpTools | Where-Object { -not $runtimeSet.Contains($_) })
        $extraInRuntime = @($runtimeMcpTools | Where-Object { -not $sourceSet.Contains($_) })
        throw "MANIFEST_CONTRACT_ERROR: MCP runtime tools/list set mismatch vs source registry. missing=[$($missingInRuntime -join ',')] extra=[$($extraInRuntime -join ',')]"
    }
}

# 5. p2a-well-architected ECA ruleset version
$waRulesModPath = Join-PathParts $resolvedRoot @("crates", "p2a-well-architected", "src", "rules", "mod.rs")
$waRulesModSrc = Read-RequiredFile $waRulesModPath
$ecaRulesetVersion = Parse-RequiredMatch $waRulesModSrc 'pub\s+const\s+RULESET_VERSION\s*:\s*&str\s*=\s*"([^"]+)"\s*;' "RULESET_VERSION" $waRulesModPath

# 6. Embedded catalog content_hash sanity check
$embeddedCatalogPath = Join-PathParts $resolvedRoot @("crates", "p2a-catalog", "data", "catalog.generated.sample.json")
$embeddedCatalog = (Read-RequiredFile $embeddedCatalogPath) | ConvertFrom-Json
$embeddedCatalogHash = [string]$embeddedCatalog.content_hash
if ([string]::IsNullOrWhiteSpace($embeddedCatalogHash) -or (-not $embeddedCatalogHash.StartsWith("sha256:")) -or $embeddedCatalogHash.Contains("metadata-only")) {
    throw "MANIFEST_CONTRACT_ERROR: embedded catalog content_hash is invalid or placeholder: '$embeddedCatalogHash'"
}

# 7. Commit resolution
$resolvedCommit = $Commit.Trim()
if ([string]::IsNullOrWhiteSpace($resolvedCommit)) {
    $gitCmd = Get-Command git -ErrorAction SilentlyContinue
    if ($gitCmd) {
        $gitOut = (& git -C $resolvedRoot rev-parse HEAD 2>$null | Out-String).Trim()
        if ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace($gitOut)) {
            $resolvedCommit = $gitOut
        }
    }
    if ([string]::IsNullOrWhiteSpace($resolvedCommit)) {
        $resolvedCommit = "unknown"
    }
}

# 8. Artifacts inventory (optional)
$artifactEntries = @()
if (-not [string]::IsNullOrWhiteSpace($ArtifactsDir)) {
    if (-not (Test-Path -LiteralPath $ArtifactsDir -PathType Container)) {
        throw "MANIFEST_CONTRACT_ERROR: -ArtifactsDir does not exist: $ArtifactsDir"
    }
    $resolvedArtifactsDir = (Resolve-Path -LiteralPath $ArtifactsDir).Path
    $resolvedOutNorm = if ([string]::IsNullOrWhiteSpace($OutputPath)) { "" } else { [System.IO.Path]::GetFullPath($OutputPath) }
    $files = Get-ChildItem -LiteralPath $resolvedArtifactsDir -File -Recurse | Sort-Object FullName
    foreach ($f in $files) {
        if (-not [string]::IsNullOrWhiteSpace($resolvedOutNorm) -and ([System.IO.Path]::GetFullPath($f.FullName) -eq $resolvedOutNorm)) {
            continue
        }
        $rel = $f.FullName.Substring($resolvedArtifactsDir.Length).TrimStart('\', '/').Replace('\', '/')
        $hash = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        $artifactEntries += [ordered]@{
            file = $rel
            sha256 = $hash
            bytes = $f.Length
        }
    }
}

$manifest = [ordered]@{
    release_version = $ReleaseVersion
    commit = $resolvedCommit
    signing_status = $SigningStatus
    aws_live_status = $AwsLiveStatus
    dependency_risk_register = $DependencyRiskRegister
    schema_version = $schemaVersion
    spec_revision = $specRevision
    db_migration_version = $dbMigrationVersion
    api_contract_version = $apiContractVersion
    mcp_schema_version = $mcpSchemaVersion
    mcp_tools_count = $mcpToolsCount
    eca_ruleset_version = $ecaRulesetVersion
    embedded_catalog_content_hash = $embeddedCatalogHash
    artifacts = $artifactEntries
}

$json = $manifest | ConvertTo-Json -Depth 6

if ($CheckOnly) {
    Write-Output $json
    exit 0
}

if ([string]::IsNullOrWhiteSpace($OutputPath)) {
    throw "MANIFEST_CONTRACT_ERROR: -OutputPath is required unless -CheckOnly is specified"
}

$outParent = Split-Path -Parent $OutputPath
if (-not [string]::IsNullOrWhiteSpace($outParent) -and -not (Test-Path -LiteralPath $outParent)) {
    New-Item -ItemType Directory -Force -Path $outParent | Out-Null
}
[System.IO.File]::WriteAllText($OutputPath, $json + "`n", (New-Object System.Text.UTF8Encoding($false)))
Write-Host "Generated contract-derived release manifest: $OutputPath (db_migration_version=$dbMigrationVersion, mcp_tools_count=$mcpToolsCount, schema_version=$schemaVersion, spec_revision=$specRevision, eca_ruleset_version=$ecaRulesetVersion)"
