# Architecture Gates 2.0 — 10 Automated Hexagonal, Security, Boundary & Quality Gates (Wave R16)
# Cross-platform: Windows PowerShell 5.1+ AND PowerShell 7+ (`pwsh`) on Linux/macOS.
# Fails with non-zero exit code if ANY architecture invariant is violated.
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot

function Get-RelPath {
    param(
        [string]$Root,
        [string]$FullPath
    )
    $normRoot = $Root.TrimEnd('\', '/').Replace('\', '/')
    $normPath = $FullPath.Replace('\', '/')
    if ($normPath.StartsWith($normRoot + "/", [System.StringComparison]::OrdinalIgnoreCase)) {
        return $normPath.Substring($normRoot.Length + 1)
    }
    return $normPath
}

# Compiled regex stripping Rust comments, raw/normal/byte/c strings, and char literals while preserving newlines.
$script:RustNonCodeRegex = [regex]::new(
    '(?s)//[^\r\n]*|/\*[\s\S]*?\*/|(?<![A-Za-z0-9_])(?:b|c)?r(#*)"[\s\S]*?"\1|(?<![A-Za-z0-9_])(?:b|c)?"(?:\\.|[^"\\])*"|(?<![A-Za-z0-9_])b?''(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^''\\\r\n])''',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

# Compiled regex stripping Rust comments only (leaving string literals intact for SQL inspection).
$script:RustCommentsRegex = [regex]::new(
    '(?s)(?<str>(?<![A-Za-z0-9_])(?:b|c)?r(#*)"[\s\S]*?"\2|(?<![A-Za-z0-9_])(?:b|c)?"(?:\\.|[^"\\])*")|//[^\r\n]*|/\*[\s\S]*?\*/',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

# Compiled regex extracting Rust string literals (normal & raw) from comment-free source.
$script:RustStringLiteralRegex = [regex]::new(
    '(?s)(?<![A-Za-z0-9_])(?:b|c)?r(#*)"([\s\S]*?)"\1|(?<![A-Za-z0-9_])(?:b|c)?"((?:\\.|[^"\\])*)"',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

# Compiled regex stripping JS/TS comments while preserving strings & newlines.
$script:JsCommentsRegex = [regex]::new(
    '(?s)(?<str>"(?:\\.|[^"\\])*"|''(?:\\.|[^''\\])*''|`(?:\\.|[^`\\])*`)|//[^\r\n]*|/\*[\s\S]*?\*/',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

function Strip-RustNonCode {
    param([string]$Source)
    if ([string]::IsNullOrEmpty($Source)) { return "" }
    return $script:RustNonCodeRegex.Replace($Source, {
        param($m)
        return [regex]::Replace($m.Value, '[^\r\n]', ' ')
    })
}

function Strip-RustCommentsOnly {
    param([string]$Source)
    if ([string]::IsNullOrEmpty($Source)) { return "" }
    return $script:RustCommentsRegex.Replace($Source, {
        param($m)
        if ($m.Groups["str"].Success) { return $m.Value }
        return [regex]::Replace($m.Value, '[^\r\n]', ' ')
    })
}

function Strip-JsComments {
    param([string]$Source)
    if ([string]::IsNullOrEmpty($Source)) { return "" }
    return $script:JsCommentsRegex.Replace($Source, {
        param($m)
        if ($m.Groups["str"].Success) { return $m.Value }
        return [regex]::Replace($m.Value, '[^\r\n]', ' ')
    })
}

# Brace-tracked #[cfg(test)] filter over comment/string-stripped Rust source.
# Tracks brace depth `{`/`}` (and `[`/`]` + `(`/`)` before `{` or `;`) so scanning
# immediately resumes after any `#[cfg(test)]` block or inline item closes.
function Get-RustProductionLines {
    param([string]$StrippedSource)
    if ([string]::IsNullOrEmpty($StrippedSource)) { return @() }
    if ($StrippedSource -match '#!\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]') {
        return @()
    }

    $lines = $StrippedSource -split "\r?\n"
    $result = New-Object System.Collections.Generic.List[object]
    $cfgTestPending = $false
    $cfgTestBraceDepth = 0
    $pendingBracketDepth = 0
    $pendingParenDepth = 0

    for ($idx = 0; $idx -lt $lines.Count; $idx++) {
        $line = $lines[$idx]
        if (-not $cfgTestPending -and $cfgTestBraceDepth -eq 0 -and ($line -notmatch '#\[\s*cfg\s*\(\s*test\s*\)\s*\]')) {
            if ($line.Trim().Length -gt 0) {
                $result.Add([PSCustomObject]@{ LineNumber = ($idx + 1); Text = $line })
            }
            continue
        }

        $sb = New-Object System.Text.StringBuilder
        $len = $line.Length
        $p = 0
        while ($p -lt $len) {
            if (-not $cfgTestPending -and $cfgTestBraceDepth -eq 0) {
                if ($line[$p] -eq '#') {
                    $sub = $line.Substring($p)
                    $m = [regex]::Match($sub, '^#\[\s*cfg\s*\(\s*test\s*\)\s*\]')
                    if ($m.Success) {
                        $cfgTestPending = $true
                        $pendingBracketDepth = 0
                        $pendingParenDepth = 0
                        $p += $m.Length
                        continue
                    }
                }
                [void]$sb.Append($line[$p])
                $p++
            } elseif ($cfgTestPending) {
                $ch = $line[$p]
                if ($ch -eq '[') {
                    $pendingBracketDepth++
                } elseif ($ch -eq ']') {
                    if ($pendingBracketDepth -gt 0) { $pendingBracketDepth-- }
                } elseif ($ch -eq '(') {
                    $pendingParenDepth++
                } elseif ($ch -eq ')') {
                    if ($pendingParenDepth -gt 0) { $pendingParenDepth-- }
                } elseif ($ch -eq '{' -and $pendingBracketDepth -eq 0 -and $pendingParenDepth -eq 0) {
                    $cfgTestPending = $false
                    $cfgTestBraceDepth = 1
                } elseif ($ch -eq ';' -and $pendingBracketDepth -eq 0 -and $pendingParenDepth -eq 0) {
                    $cfgTestPending = $false
                }
                $p++
            } else {
                $ch = $line[$p]
                if ($ch -eq '{') {
                    $cfgTestBraceDepth++
                } elseif ($ch -eq '}') {
                    $cfgTestBraceDepth--
                }
                $p++
            }
        }

        $prodText = $sb.ToString()
        if ($prodText.Trim().Length -gt 0) {
            $result.Add([PSCustomObject]@{ LineNumber = ($idx + 1); Text = $prodText })
        }
    }
    return $result
}

function Get-LineNumberAtOffset {
    param(
        [string]$Text,
        [int]$Offset
    )
    if ($Offset -le 0) { return 1 }
    $prefix = $Text.Substring(0, [Math]::Min($Offset, $Text.Length))
    return ([regex]::Matches($prefix, "`n").Count + 1)
}

Push-Location $repoRoot
try {
    # Discover Rust production source files once (includes crates/*/src, apps/*/src, apps/prompt2aws-desktop/src-tauri/src).
    $allRustSrcFiles = @(Get-ChildItem -Path crates, apps -Recurse -Filter *.rs | Where-Object {
        $rel = Get-RelPath $repoRoot $_.FullName
        ($rel -match '(^|/)src/') -and ($rel -notmatch '(^|/)target/') -and ($_.Name -notmatch '_test\.rs$')
    } | Sort-Object FullName)
    if ($allRustSrcFiles.Count -eq 0) {
        throw "ARCHITECTURE GATE ERROR: No production Rust source files discovered under crates/ or apps/"
    }

    $appRustSrcFiles = @($allRustSrcFiles | Where-Object {
        (Get-RelPath $repoRoot $_.FullName).StartsWith("apps/")
    })
    if ($appRustSrcFiles.Count -eq 0) {
        throw "ARCHITECTURE GATE ERROR: No inbound app source files discovered under apps/"
    }

    # Pre-strip and filter production code per Rust file for fast multi-gate analysis.
    $rustCache = @{}
    foreach ($f in $allRustSrcFiles) {
        $raw = Get-Content -Path $f.FullName -Raw
        if ($null -eq $raw) { $raw = "" }
        $stripped = Strip-RustNonCode $raw
        $prodLines = Get-RustProductionLines $stripped
        $prodText = ($prodLines | ForEach-Object { $_.Text }) -join "`n"
        $rustCache[$f.FullName] = [PSCustomObject]@{
            RelPath   = Get-RelPath $repoRoot $f.FullName
            Raw       = $raw
            Stripped  = $stripped
            ProdLines = $prodLines
            ProdText  = $prodText
        }
    }

    # =========================================================================
    # GATE 1/10 — Strict Cargo Dependency Graph (incl. src-tauri)
    # =========================================================================
    Write-Output "=== [Gate 1/10] Strict Cargo Dependency Graph (incl. src-tauri) ==="
    $metaRaw = cargo metadata --format-version 1 --no-deps
    if ($LASTEXITCODE -ne 0) {
        throw "Gate 1 FAILED: cargo metadata exited with code $LASTEXITCODE"
    }
    $metaJson = ($metaRaw -join "`n") | ConvertFrom-Json
    $pkgMap = @{}
    foreach ($p in $metaJson.packages) {
        $pkgMap[$p.name] = $p
    }

    $pureCrates = @(
        "p2a-schema", "p2a-catalog", "p2a-validator", "p2a-layout",
        "p2a-export", "p2a-ai", "p2a-ports", "p2a-application",
        "p2a-iac", "p2a-simulation", "p2a-security-core", "p2a-drift",
        "p2a-well-architected"
    )
    $forbiddenInPure = @(
        "getrandom", "zip", "rand", "rand_core", "rand_chacha", "rand_pcg",
        "libc", "nix", "windows-sys", "windows-link",
        "tokio", "axum", "rusqlite", "libsqlite3-sys", "reqwest", "ureq",
        "keyring", "hyper", "socket2", "mio",
        "p2a-security", "p2a-adapters", "p2a-persistence", "p2a-infrastructure"
    )
    $pureResolvedAllowlist = @(
        "adler2", "base64", "block-buffer", "cfg-if", "cpufeatures",
        "crc32fast", "crypto-common", "digest", "dyn-clone", "equivalent",
        "flate2", "generic-array", "hashbrown", "hex", "indexmap",
        "itoa", "memchr", "miniz_oxide", "proc-macro2", "quote",
        "ryu", "schemars", "schemars_derive", "serde", "serde_core",
        "serde_derive", "serde_derive_internals", "serde_json", "serde_yaml_ng", "sha2",
        "simd-adler32", "syn", "thiserror", "thiserror-impl", "typenum",
        "unicode-ident", "unsafe-libyaml", "version_check", "zeroize", "zeroize_derive",
        "zmij"
    ) + $pureCrates

    foreach ($crateName in $pureCrates) {
        $pkg = $pkgMap[$crateName]
        if (-not $pkg) {
            throw "Gate 1 FAILED: Expected pure workspace crate '$crateName' not found in cargo metadata"
        }
        foreach ($dep in $pkg.dependencies) {
            if ($dep.kind -eq "dev") { continue }
            if ($dep.optional -and ($crateName -in @("p2a-export", "p2a-catalog"))) { continue }
            if (($forbiddenInPure -contains $dep.name) -or ($dep.name -like "aws-sdk-*")) {
                throw "Gate 1 FAILED (HEXAGONAL): Pure core crate '$crateName' depends on forbidden dependency '$($dep.name)'"
            }
        }

        # Inspect individual pure-crate manifest & resolved transitive dependency/feature graph (ADR-016).
        $crateManifest = Join-Path (Join-Path "crates" $crateName) "Cargo.toml"
        $crateMetaArgs = @("metadata", "--format-version", "1", "--manifest-path", $crateManifest)
        if ($crateName -eq "p2a-export") {
            $crateMetaArgs += "--no-default-features"
        }
        $crateMetaRaw = & cargo @crateMetaArgs
        if ($LASTEXITCODE -ne 0) {
            throw "Gate 1 FAILED: cargo metadata for '$crateManifest' exited with code $LASTEXITCODE"
        }
        $crateMeta = ($crateMetaRaw -join "`n") | ConvertFrom-Json
        $cratePkg = $crateMeta.packages | Where-Object { $_.name -eq $crateName } | Select-Object -First 1
        if (-not $cratePkg) {
            throw "Gate 1 FAILED: Package '$crateName' not found in '$crateManifest'"
        }
        if ($crateName -eq "p2a-catalog") {
            $catDefaultFeats = @($cratePkg.features.default)
            if ($catDefaultFeats -contains "archive") {
                throw "Gate 1 FAILED (PURE CATALOG): p2a-catalog default features must not enable 'archive'"
            }
        }
        if ($crateName -eq "p2a-export") {
            $expDefaultFeats = @($cratePkg.features.default)
            if ($expDefaultFeats -contains "png") {
                throw "Gate 1 FAILED (PURE EXPORT): p2a-export default features must not enable 'png'"
            }
        }

        # Resolve per-crate transitive graph without sibling-crate feature unification.
        $treeArgs = @("tree", "-p", $crateName, "-e", "normal,build", "--prefix", "none", "--format", "{p} [{f}]")
        if ($crateName -eq "p2a-export") {
            $treeArgs += "--no-default-features"
        }
        $treeLines = & cargo @treeArgs
        if ($LASTEXITCODE -ne 0) {
            throw "Gate 1 FAILED: cargo tree for '$crateName' exited with code $LASTEXITCODE"
        }
        foreach ($line in $treeLines) {
            $trimmed = $line.Trim()
            if ([string]::IsNullOrEmpty($trimmed)) { continue }
            $depName = ($trimmed -split '\s+')[0]
            if ([string]::IsNullOrEmpty($depName)) { continue }
            if (($forbiddenInPure -contains $depName) -or ($depName -like "aws-sdk-*")) {
                throw "Gate 1 FAILED (RESOLVED PURE GRAPH): Pure core crate '$crateName' transitively resolves forbidden crate '$depName' ($trimmed)"
            }
            if ($pureResolvedAllowlist -notcontains $depName) {
                throw "Gate 1 FAILED (PURE ALLOWLIST): Pure core crate '$crateName' resolved unallowlisted transitive crate '$depName' ($trimmed). Update ADR & allowlist if genuinely pure."
            }
            if ($depName -eq "p2a-catalog" -and $trimmed -match '\[[^\]]*\barchive\b[^\]]*\]') {
                throw "Gate 1 FAILED (PURE FEATURE): Pure core crate '$crateName' activated p2a-catalog/archive feature ($trimmed)"
            }
            if ($depName -eq "p2a-export" -and $trimmed -match '\[[^\]]*\bpng\b[^\]]*\]') {
                throw "Gate 1 FAILED (PURE FEATURE): Pure core crate '$crateName' activated p2a-export/png feature ($trimmed)"
            }
        }
    }

    # Verify p2a-security-core has zero OS entropy / predictable fallback symbols (ADR-016).
    $secCoreSrcFiles = @($allRustSrcFiles | Where-Object {
        (Get-RelPath $repoRoot $_.FullName).StartsWith("crates/p2a-security-core/src/")
    })
    foreach ($f in $secCoreSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($pl in $entry.ProdLines) {
            if ($pl.Text -match '\bFALLBACK_SEQ\b|\brandom_nonce_128\b|\bfn\s+new_random\b|\bgetrandom\b') {
                throw "Gate 1 FAILED (ENTROPY BOUNDARY): $($entry.RelPath):$($pl.LineNumber): forbidden CSPRNG/fallback symbol in p2a-security-core: $($pl.Text.Trim())"
            }
        }
    }

    # p2a-layout workspace isolation: may only depend on p2a-schema within workspace
    $layoutPkg = $pkgMap["p2a-layout"]
    foreach ($dep in $layoutPkg.dependencies) {
        if ($dep.kind -eq "dev") { continue }
        if ($dep.name -like "p2a-*" -and $dep.name -ne "p2a-schema") {
            throw "Gate 1 FAILED (HEXAGONAL): p2a-layout may only depend on p2a-schema within workspace, found '$($dep.name)'"
        }
    }

    # p2a-adapters MUST NOT depend on p2a-iac or p2a-application
    $adaptersPkg = $pkgMap["p2a-adapters"]
    if (-not $adaptersPkg) {
        throw "Gate 1 FAILED: Expected crate 'p2a-adapters' not found in cargo metadata"
    }
    foreach ($dep in $adaptersPkg.dependencies) {
        if ($dep.kind -eq "dev") { continue }
        if ($dep.name -eq "p2a-iac" -or $dep.name -eq "p2a-application") {
            throw "Gate 1 FAILED (REVERSE DEP): p2a-adapters must not depend on '$($dep.name)'"
        }
    }

    # p2a-infrastructure MUST depend on p2a-application (Single Composition Root)
    $infraPkg = $pkgMap["p2a-infrastructure"]
    if (-not $infraPkg) {
        throw "Gate 1 FAILED: Expected crate 'p2a-infrastructure' not found in cargo metadata"
    }
    $infraHasApp = $false
    foreach ($dep in $infraPkg.dependencies) {
        if ($dep.kind -eq "dev") { continue }
        if ($dep.name -eq "p2a-application") { $infraHasApp = $true; break }
    }
    if (-not $infraHasApp) {
        throw "Gate 1 FAILED (COMPOSITION ROOT): p2a-infrastructure MUST depend on p2a-application"
    }

    # Inbound apps + src-tauri MUST NOT depend on outer/domain-bypass crates
    $forbiddenInInbound = @("p2a-adapters", "p2a-persistence", "p2a-security", "ureq", "p2a-simulation", "p2a-iac")
    $inboundApps = @("prompt2aws-server", "prompt2aws-cli", "prompt2aws-mcp", "prompt2aws-desktop")
    foreach ($appName in $inboundApps) {
        $pkg = $pkgMap[$appName]
        if (-not $pkg) {
            throw "Gate 1 FAILED: Expected inbound crate '$appName' not found in cargo metadata"
        }
        foreach ($dep in $pkg.dependencies) {
            if ($dep.kind -eq "dev") { continue }
            if ($forbiddenInInbound -contains $dep.name) {
                throw "Gate 1 FAILED (INBOUND BOUNDARY): '$appName' depends on forbidden crate '$($dep.name)'"
            }
        }
    }

    # Check excluded Tauri manifest (apps/prompt2aws-desktop/src-tauri/Cargo.toml)
    $tauriManifest = Join-Path (Join-Path (Join-Path "apps" "prompt2aws-desktop") "src-tauri") "Cargo.toml"
    if (-not (Test-Path $tauriManifest)) {
        throw "Gate 1 FAILED: Expected Tauri manifest at '$tauriManifest'"
    }
    $tauriMetaRaw = cargo metadata --format-version 1 --no-deps --manifest-path $tauriManifest
    if ($LASTEXITCODE -ne 0) {
        throw "Gate 1 FAILED: cargo metadata for src-tauri exited with code $LASTEXITCODE"
    }
    $tauriMeta = ($tauriMetaRaw -join "`n") | ConvertFrom-Json
    $tauriPkg = $tauriMeta.packages | Where-Object { $_.name -eq "prompt2aws-tauri-app" } | Select-Object -First 1
    if (-not $tauriPkg) {
        throw "Gate 1 FAILED: Package 'prompt2aws-tauri-app' not found in $tauriManifest"
    }
    foreach ($dep in $tauriPkg.dependencies) {
        if ($dep.kind -eq "dev") { continue }
        if ($forbiddenInInbound -contains $dep.name) {
            throw "Gate 1 FAILED (TAURI BOUNDARY): 'prompt2aws-tauri-app' depends on forbidden crate '$($dep.name)'"
        }
    }
    $tauriToml = Get-Content -Path $tauriManifest -Raw
    $hasWorkspaceLints = $tauriToml -match '(?m)^\[lints\]\s*\r?\n\s*workspace\s*=\s*true'
    if (-not $hasWorkspaceLints) {
        $requiredTauriLints = @(
            'unsafe_code\s*=\s*"forbid"',
            'unwrap_used\s*=\s*"deny"',
            'expect_used\s*=\s*"deny"',
            'panic\s*=\s*"deny"'
        )
        foreach ($lintPat in $requiredTauriLints) {
            if ($tauriToml -notmatch $lintPat) {
                throw "Gate 1 FAILED (TAURI LINTS): '$tauriManifest' is missing required lint matching '$lintPat'"
            }
        }
    }
    Write-Output "PASS [Gate 1/10]: 13 pure core crates, p2a-layout isolation, p2a-adapters/infrastructure direction, 4 inbound crates + src-tauri lints verified."

    # =========================================================================
    # GATE 2/10 — Single Composition Root & Narrow AppServices Boundary Guard
    # =========================================================================
    Write-Output "=== [Gate 2/10] Single Composition Root & Narrow AppServices Boundary Guard ==="
    $compositionRootAllowlist = @(
        "apps/prompt2aws-server/src/main.rs",
        "apps/prompt2aws-cli/src/composition.rs",
        "apps/prompt2aws-mcp/src/main.rs",
        "apps/prompt2aws-desktop/src/main.rs",
        "apps/prompt2aws-desktop/src-tauri/src/main.rs"
    )
    $rawUniquePortRegex = [regex]::new(
        '\.(chat_history|approval_verifier|secret_store|cloud_discovery_factory|aws_profiles|workspace_iac|cloud_pricing|drift_intents|workspace_lease|entropy)\b',
        [System.Text.RegularExpressions.RegexOptions]::Compiled
    )
    $rawServicesPortRegex = [regex]::new(
        '(?:services(?:\(\))?)\s*\.(docs|versions|audit|policy|runs)\b|\.(docs|versions|audit|policy|runs)\s*\.\s*(?:as_ref|clone|get_document|save_document|list_documents|delete_document|commit_document|create_version|list_versions|get_version_snapshot|get_history_cursor|restore_version|record_event|list_events|evaluate_approval|save_run|get_run|list_runs|save_proposal|get_proposal|transition_run_cas|query_proposals_paged|list_proposal_sync_summaries_paged|get_terminal_receipt|purge_expired)',
        [System.Text.RegularExpressions.RegexOptions]::Compiled
    )
    $forbiddenAppServicesTestHelpersRegex = [regex]::new(
        '\b(?:AppServicePorts|AppServicePortOverrides|from_ports|with_port_overrides|with_wrapped_versions|seed_raw_document_for_test|try_acquire_write_lease_for_test)\b',
        [System.Text.RegularExpressions.RegexOptions]::Compiled
    )
    $g2Violations = @()
    foreach ($f in $appRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        $rel = $entry.RelPath
        $isRoot = $compositionRootAllowlist -contains $rel
        $isDesktopLib = ($rel -eq "apps/prompt2aws-desktop/src/lib.rs")
        foreach ($pl in $entry.ProdLines) {
            if ($pl.Text -match 'wiring\.repo\.|\bRuntimeWiring\b|\bSqliteRepository\b') {
                $g2Violations += "${rel}:$($pl.LineNumber): forbidden legacy/concrete persistence symbol: $($pl.Text.Trim())"
            }
            if ($isDesktopLib) {
                # Only `use p2a_infrastructure::AppContainer;` is permitted in desktop lib.rs (for from_container).
                if (($pl.Text -match 'p2a_infrastructure::') -and ($pl.Text -notmatch '^\s*use\s+p2a_infrastructure::AppContainer\s*;\s*$')) {
                    $g2Violations += "${rel}:$($pl.LineNumber): only 'use p2a_infrastructure::AppContainer;' is permitted in desktop lib.rs: $($pl.Text.Trim())"
                }
            } elseif ((-not $isRoot) -and ($pl.Text -match 'p2a_infrastructure::')) {
                $g2Violations += "${rel}:$($pl.LineNumber): p2a_infrastructure:: outside composition root allowlist: $($pl.Text.Trim())"
            }
        }
        foreach ($m in $rawUniquePortRegex.Matches($entry.ProdText)) {
            $ln = Get-LineNumberAtOffset $entry.ProdText $m.Index
            $g2Violations += "${rel}:${ln}: inbound app accesses raw AppServices port '$($m.Value)' (F-R17-08)"
        }
        foreach ($m in $rawServicesPortRegex.Matches($entry.ProdText)) {
            $ln = Get-LineNumberAtOffset $entry.ProdText $m.Index
            $g2Violations += "${rel}:${ln}: inbound app accesses raw AppServices port '$($m.Value)' (F-R17-08)"
        }
        foreach ($m in $forbiddenAppServicesTestHelpersRegex.Matches($entry.ProdText)) {
            $ln = Get-LineNumberAtOffset $entry.ProdText $m.Index
            $g2Violations += "${rel}:${ln}: inbound production code references composition/test-only AppServices API '$($m.Value)'"
        }
    }
    $wiringRel = "crates/p2a-application/src/app_services/wiring.rs"
    $wiringFile = $allRustSrcFiles | Where-Object { (Get-RelPath $repoRoot $_.FullName) -eq $wiringRel } | Select-Object -First 1
    if (-not $wiringFile) {
        $g2Violations += "${wiringRel}: missing AppServices wiring module"
    } else {
        $wiringProd = $rustCache[$wiringFile.FullName].ProdText
        if ($wiringProd -match '(?s)pub\s+struct\s+AppServices\s*\{([^}]*)\}') {
            $appServicesBody = $Matches[1]
            if ($appServicesBody -match '\bpub\s+(docs|versions|audit|chat_history|policy|approval_verifier|cloud_discovery_factory|aws_profiles|workspace_iac|workspace_lease|cloud_pricing|secret_store|entropy)\s*:') {
                $g2Violations += "${wiringRel}: AppServices raw port field MUST be pub(crate), found public field '$($Matches[0])'"
            }
        } else {
            $g2Violations += "${wiringRel}: could not locate 'pub struct AppServices { ... }'"
        }
    }
    $infraSrcFiles = @($allRustSrcFiles | Where-Object {
        (Get-RelPath $repoRoot $_.FullName).StartsWith("crates/p2a-infrastructure/src/")
    })
    foreach ($f in $infraSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($pl in $entry.ProdLines) {
            if ($pl.Text -match '\bpub\s+use\s+p2a_adapters\b') {
                $g2Violations += "$($entry.RelPath):$($pl.LineNumber): forbidden 'pub use p2a_adapters' re-export in p2a-infrastructure"
            }
        }
    }
    if ($g2Violations.Count -gt 0) {
        throw ("Gate 2 FAILED (COMPOSITION ROOT VIOLATION):`n" + ($g2Violations -join "`n"))
    }
    Write-Output "PASS [Gate 2/10]: Single Composition Root & narrow AppServices boundary (zero raw port accesses) enforced across $($appRustSrcFiles.Count) app files and $($infraSrcFiles.Count) infrastructure files."

    # =========================================================================
    # GATE 3/10 — Production Panic/Unsafe Hygiene (Brace-Tracked, incl. src-tauri)
    # =========================================================================
    Write-Output "=== [Gate 3/10] Production Panic/Unsafe Hygiene (Brace-Tracked) ==="
    $g3Pattern = '\.unwrap\s*\(|\.expect\s*\(|\bpanic!\s*\(|\btodo!\s*\(|\bunimplemented!\s*\(|\bunreachable!\s*\(|\bunsafe\b'
    $g3Violations = @()
    foreach ($f in $allRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($pl in $entry.ProdLines) {
            if ($pl.Text -match $g3Pattern) {
                $g3Violations += "$($entry.RelPath):$($pl.LineNumber): $($pl.Text.Trim())"
            }
        }
    }
    if ($g3Violations.Count -gt 0) {
        throw ("Gate 3 FAILED (FORBIDDEN PRODUCTION PANIC/UNSAFE):`n" + ($g3Violations -join "`n"))
    }
    Write-Output "PASS [Gate 3/10]: Zero .unwrap()/.expect()/panic!/todo!/unimplemented!/unreachable!/unsafe across $($allRustSrcFiles.Count) production Rust files (brace-tracked)."

    # =========================================================================
    # GATE 4/10 — Zero Direct SQL & Concrete Repo in Inbound Apps
    # =========================================================================
    Write-Output "=== [Gate 4/10] Zero Direct SQL & Concrete Repo in Inbound Apps ==="
    $sqlLiteralRegex = [regex]::new(
        '(?is)\bSELECT\s+[\s\S]*?\s+FROM\b|\bINSERT\s+INTO\b|\bUPDATE\s+[A-Za-z_][A-Za-z0-9_]*\s+SET\b|\bDELETE\s+FROM\b|\bCREATE\s+TABLE\b|\bDROP\s+TABLE\b|\bPRAGMA\s+[A-Za-z_]',
        [System.Text.RegularExpressions.RegexOptions]::Compiled
    )
    $g4Violations = @()
    foreach ($f in $appRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($pl in $entry.ProdLines) {
            if ($pl.Text -match '\brusqlite\b|\.repo\.') {
                $g4Violations += "$($entry.RelPath):$($pl.LineNumber): forbidden rusqlite/.repo. reference: $($pl.Text.Trim())"
            }
        }
        $noComments = Strip-RustCommentsOnly $entry.Raw
        $litMatches = $script:RustStringLiteralRegex.Matches($noComments)
        foreach ($lm in $litMatches) {
            $litBody = if ($lm.Groups[2].Success) { $lm.Groups[2].Value } else { $lm.Groups[3].Value }
            if ($sqlLiteralRegex.IsMatch($litBody)) {
                $ln = Get-LineNumberAtOffset $noComments $lm.Index
                $snippet = ($litBody -replace '\s+', ' ').Trim()
                if ($snippet.Length -gt 80) { $snippet = $snippet.Substring(0, 80) + "..." }
                $g4Violations += "$($entry.RelPath):${ln}: direct SQL statement detected in string literal: `"$snippet`""
            }
        }
    }
    if ($g4Violations.Count -gt 0) {
        throw ("Gate 4 FAILED (DIRECT SQL / CONCRETE REPO IN APPS):`n" + ($g4Violations -join "`n"))
    }
    Write-Output "PASS [Gate 4/10]: Zero direct SQL queries, rusqlite, or .repo. references across $($appRustSrcFiles.Count) files under apps/*/src & src-tauri/src."

    # =========================================================================
    # GATE 5/10 — Shell / Subprocess Execution Boundary
    # =========================================================================
    Write-Output "=== [Gate 5/10] Shell / Subprocess Execution Boundary ==="
    $subprocessAllowlist = @("crates/p2a-adapters/src/iac_sandbox.rs")
    $g5Pattern = '\bCommand::new\b|std::process::Command\b|tokio::process::Command\b|\bprocess::Command\b'
    $g5Violations = @()
    foreach ($f in $allRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        if ($subprocessAllowlist -contains $entry.RelPath) { continue }
        foreach ($pl in $entry.ProdLines) {
            if ($pl.Text -match $g5Pattern) {
                $g5Violations += "$($entry.RelPath):$($pl.LineNumber): forbidden subprocess execution outside iac_sandbox.rs: $($pl.Text.Trim())"
            }
        }
    }
    if ($g5Violations.Count -gt 0) {
        throw ("Gate 5 FAILED (SUBPROCESS BOUNDARY VIOLATION):`n" + ($g5Violations -join "`n"))
    }
    Write-Output "PASS [Gate 5/10]: Subprocess execution strictly confined to crates/p2a-adapters/src/iac_sandbox.rs."

    # =========================================================================
    # GATE 6/10 — Typed Error Boundary Guard
    # =========================================================================
    Write-Output "=== [Gate 6/10] Typed Error Boundary Guard ==="
    $typedErrorRegex = [regex]::new(
        '(?s)\bpub\s+(?:async\s+)?fn\s+[A-Za-z_][A-Za-z0-9_]*\s*(?:<[^>{;]*>)?\s*\([^;{]*\)\s*->\s*(?:[A-Za-z0-9_:]+::)?Result\s*<[^;{}]*?,\s*String\s*,?\s*>',
        [System.Text.RegularExpressions.RegexOptions]::Compiled
    )
    $crateRustSrcFiles = @($allRustSrcFiles | Where-Object {
        (Get-RelPath $repoRoot $_.FullName) -match '^crates/p2a-[^/]+/src/'
    })
    $g6Violations = @()
    foreach ($f in $crateRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        $matches = $typedErrorRegex.Matches($entry.ProdText)
        foreach ($m in $matches) {
            $sig = ($m.Value -replace '\s+', ' ').Trim()
            $g6Violations += "$($entry.RelPath): public boundary returns Result<..., String>: $sig"
        }
    }
    if ($g6Violations.Count -gt 0) {
        throw ("Gate 6 FAILED (UNTYPED STRING ERROR AT CRATE BOUNDARY):`n" + ($g6Violations -join "`n"))
    }
    Write-Output "PASS [Gate 6/10]: Zero 'pub fn ... -> Result<..., String>' signatures across $($crateRustSrcFiles.Count) files in crates/p2a-*/src/."

    # =========================================================================
    # GATE 7/10 — Legacy Naming Hygiene (Full Repo Scope)
    # =========================================================================
    Write-Output "=== [Gate 7/10] Legacy Naming Hygiene (Full Repo Scope) ==="
    $g7Files = New-Object System.Collections.Generic.List[string]
    $g7Files.Add((Join-Path $repoRoot "Cargo.toml"))
    foreach ($toml in (Get-ChildItem -Path crates, apps -Recurse -Filter Cargo.toml | Where-Object { (Get-RelPath $repoRoot $_.FullName) -notmatch '(^|/)target/' })) {
        $g7Files.Add($toml.FullName)
    }
    $tauriConf = Join-Path (Join-Path (Join-Path "apps" "prompt2aws-desktop") "src-tauri") "tauri.conf.json"
    if (Test-Path $tauriConf) { $g7Files.Add((Join-Path $repoRoot $tauriConf)) }
    foreach ($rs in $allRustSrcFiles) {
        $g7Files.Add($rs.FullName)
    }
    $feWebSrc = Join-Path (Join-Path "frontend" "web") "src"
    if (Test-Path $feWebSrc) {
        foreach ($fe in (Get-ChildItem -Path $feWebSrc -Recurse -File)) {
            $g7Files.Add($fe.FullName)
        }
    }
    $g7Hits = Select-String -Path $g7Files.ToArray() -Pattern 'archflow|openarchflow' -CaseSensitive:$false
    if ($g7Hits) {
        $formatted = $g7Hits | ForEach-Object { "$(Get-RelPath $repoRoot $_.Path):$($_.LineNumber): $($_.Line.Trim())" }
        throw ("Gate 7 FAILED (LEGACY NAMING VIOLATION):`n" + ($formatted -join "`n"))
    }
    Write-Output "PASS [Gate 7/10]: Zero legacy archflow/openarchflow identifiers across $($g7Files.Count) repo files."

    # =========================================================================
    # GATE 8/10 — Frontend Security & Core-Boundary Guard
    # =========================================================================
    Write-Output "=== [Gate 8/10] Frontend Security & Core-Boundary Guard ==="
    $g8Files = New-Object System.Collections.Generic.List[object]
    if (Test-Path $feWebSrc) {
        foreach ($f in (Get-ChildItem -Path $feWebSrc -Recurse -File | Where-Object {
            ($_.Extension -eq ".ts" -or $_.Extension -eq ".tsx") -and $_.Name -notmatch '\.(test|spec)\.tsx?$'
        })) {
            $g8Files.Add($f)
        }
    }
    $g8Pattern = '\blocalStorage\b|\bsessionStorage\b|\bdocument\.cookie\b|\bindexedDB\b|\bdangerouslySetInnerHTML\b|\.innerHTML\b|\bCONTAINER_ALLOWED_PARENTS\b|\bplanVisualHierarchySync\b|\bcollectUnpinnedLayoutAnchors\b'
    $g8Violations = @()
    foreach ($f in $g8Files) {
        $raw = Get-Content -Path $f.FullName -Raw
        if ([string]::IsNullOrEmpty($raw)) { continue }
        $clean = if ($f.Extension -eq ".html") { $raw } else { Strip-JsComments $raw }
        $lines = $clean -split "\r?\n"
        $rel = Get-RelPath $repoRoot $f.FullName
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -cmatch $g8Pattern) {
                $g8Violations += "${rel}:$($i + 1): $($lines[$i].Trim())"
            }
        }
    }
    if ($g8Violations.Count -gt 0) {
        throw ("Gate 8 FAILED (FRONTEND SECURITY / CORE-BOUNDARY VIOLATION):`n" + ($g8Violations -join "`n"))
    }
    Write-Output "PASS [Gate 8/10]: Zero browser storage, innerHTML/dangerouslySetInnerHTML, or duplicated AWS core rules across $($g8Files.Count) frontend files."

    # =========================================================================
    # GATE 9/10 — Structural Size Guard (Anti-God-File)
    # =========================================================================
    Write-Output "=== [Gate 9/10] Structural Size Guard (Anti-God-File: soft >450, hard >600 LOC) ==="
    $softLocLimit = 450
    $hardLocLimit = 600
    $g9Files = New-Object System.Collections.Generic.List[object]
    foreach ($rs in $allRustSrcFiles) {
        if ($rs.Name -notmatch '\.generated\.') { $g9Files.Add($rs) }
    }
    if (Test-Path $feWebSrc) {
        foreach ($f in (Get-ChildItem -Path $feWebSrc -Recurse -File | Where-Object {
            ($_.Extension -eq ".ts" -or $_.Extension -eq ".tsx") -and $_.Name -notmatch '\.(test|spec)\.tsx?$' -and $_.Name -notmatch '\.generated\.'
        })) {
            $g9Files.Add($f)
        }
    }

    $g9HardViolations = @()
    $g9SoftWarnings = @()
    $maxLoc = 0
    $maxLocFile = ""
    foreach ($f in $g9Files) {
        $lineCount = @(Get-Content -Path $f.FullName).Count
        $rel = Get-RelPath $repoRoot $f.FullName
        if ($lineCount -gt $maxLoc) {
            $maxLoc = $lineCount
            $maxLocFile = $rel
        }
        if ($lineCount -gt $hardLocLimit) {
            $g9HardViolations += "${rel}: $lineCount LOC (exceeds hard limit $hardLocLimit LOC)"
        } elseif ($lineCount -gt $softLocLimit) {
            $g9SoftWarnings += "${rel}: $lineCount LOC (soft warning > $softLocLimit LOC)"
        }
    }
    if ($g9SoftWarnings.Count -gt 0) {
        Write-Output "WARN [Gate 9/10]: $($g9SoftWarnings.Count) file(s) between $($softLocLimit + 1)-$hardLocLimit LOC (soft threshold):"
        foreach ($w in ($g9SoftWarnings | Sort-Object)) {
            Write-Output "  - $w"
        }
    }
    if ($g9HardViolations.Count -gt 0) {
        throw ("Gate 9 FAILED (GOD-FILE HARD LIMIT > $hardLocLimit LOC):`n" + ($g9HardViolations -join "`n"))
    }
    Write-Output "PASS [Gate 9/10]: All $($g9Files.Count) production files <= $hardLocLimit LOC (largest: $maxLocFile at $maxLoc LOC)."

    # =========================================================================
    # GATE 10/10 — Bundle Budget & Vendor Allowlist Guard
    # =========================================================================
    Write-Output "=== [Gate 10/10] Bundle Budget & Vendor Allowlist Guard ==="
    $budgetScript = Join-Path (Join-Path (Join-Path "frontend" "web") "scripts") "check-bundle-budget.mjs"
    if (-not (Test-Path $budgetScript)) {
        throw "Gate 10 FAILED: Missing bundle budget script '$budgetScript'"
    }
    $budgetSource = Get-Content -Path $budgetScript -Raw
    if ($budgetSource -notmatch 'VENDOR_CHUNK_PREFIXES\s*=\s*\[\s*"react-vendor-"\s*,\s*"react-flow-"\s*,\s*"icons-vendor-"\s*\]') {
        throw "Gate 10 FAILED: '$budgetScript' must enforce exact VENDOR_CHUNK_PREFIXES allowlist ['react-vendor-', 'react-flow-', 'icons-vendor-']"
    }

    $distAssetsDir = Join-Path (Join-Path (Join-Path "frontend" "web") "dist") "assets"
    if (Test-Path $distAssetsDir) {
        $nodeCmd = Get-Command node -ErrorAction SilentlyContinue
        if (-not $nodeCmd) {
            throw "Gate 10 FAILED: '$distAssetsDir' exists but 'node' is not installed to run '$budgetScript'"
        }
        & node $budgetScript
        if ($LASTEXITCODE -ne 0) {
            throw "Gate 10 FAILED: Bundle budget check failed (exit code $LASTEXITCODE)"
        }
        Write-Output "PASS [Gate 10/10]: Strict vendor-chunk allowlist and live dist/ bundle budget verified."
    } else {
        Write-Output "INFO [Gate 10/10]: frontend/web/dist/assets not built yet in this job; verified check-bundle-budget.mjs strict vendor allowlist."
        Write-Output "PASS [Gate 10/10]: Bundle budget policy & vendor allowlist verified."
    }

    Write-Output "ALL_ARCHITECTURE_GATES_PASSED (10/10)"
} finally {
    Pop-Location
}
