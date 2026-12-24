# Architecture Gates 4.0 — 11 Automated Hexagonal, Security, Boundary, Parity & Release Truth Gates (Wave S5)
# Cross-platform: Windows PowerShell 5.1+ AND PowerShell 7+ (`pwsh`) on Linux/macOS.
# Fails with non-zero exit code if ANY architecture invariant is violated.
[CmdletBinding()]
param(
    [switch]$FunctionsOnly
)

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

$script:PureCoreCrates = @(
    "p2a-schema", "p2a-catalog", "p2a-validator", "p2a-layout",
    "p2a-export", "p2a-ai", "p2a-ports", "p2a-application",
    "p2a-iac", "p2a-simulation", "p2a-security-core", "p2a-drift",
    "p2a-well-architected"
)

$script:ForbiddenInPureCrates = @(
    "getrandom", "zip", "rand", "rand_core", "rand_chacha", "rand_pcg",
    "libc", "nix", "windows-sys", "windows-link",
    "tokio", "axum", "rusqlite", "libsqlite3-sys", "reqwest", "ureq",
    "keyring", "hyper", "socket2", "mio",
    "p2a-security", "p2a-adapters", "p2a-persistence", "p2a-infrastructure"
)

# Verified 65 pure-core resolved packages (52 third-party pure packages + 13 pure workspace crates).
$script:PureResolvedPackageAllowlist = @(
    "adler2", "annotate-snippets", "anstyle", "arraydeque", "autocfg",
    "base64", "block-buffer", "cfg-if", "core_detect", "cpufeatures",
    "crc32fast", "crypto-common", "digest", "dyn-clone", "encoding_rs",
    "encoding_rs_io", "flate2", "generic-array", "granit-parser", "hex",
    "itoa", "memchr", "miniz_oxide", "multiversion_no_op", "nohash-hasher",
    "num-traits", "proc-macro2", "quote", "rustversion", "schemars",
    "schemars_derive", "scopeguard", "serde", "serde_core", "serde_derive",
    "serde_derive_internals", "serde_json", "serde-saphyr", "sha2", "simd-adler32",
    "simdutf8", "smallvec", "syn", "thiserror", "thiserror-impl",
    "typenum", "unicode-ident", "unicode-width", "version_check", "zeroize",
    "zeroize_derive", "zmij"
) + $script:PureCoreCrates

$script:RawUniquePortRegex = [regex]::new(
    '\.(chat_history|approval_verifier|secret_reader|secret_writer|secret_store|cloud_discovery_factory|aws_profiles|workspace_iac_reader|workspace_iac_writer|workspace_iac|cloud_pricing(?!\s*\()|cloud_logs|watermark|endpoint_validator|workspace_files|workspace_waivers|runtime_descriptor_store|catalog_archive_sync|drift_intents|workspace_lease|entropy)\b',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

$script:RawServicesPortRegex = [regex]::new(
    '(?:services(?:\(\))?)\s*\.(doc_reads|doc_writes|history_cursor|docs|versions|audit|policy|run_store|proposal_lifecycle|proposal_queries|runs)\b|\.(doc_reads|doc_writes|history_cursor|docs|versions|audit|policy|run_store|proposal_lifecycle|proposal_queries|runs)\s*\.\s*(?:as_ref|clone|get_document|save_document|commit_atomic|list_documents|delete_document|commit_document|create_version|list_versions|get_version_snapshot|get_history_cursor|restore_version|record_event|list_events|evaluate_approval|save_run|get_run|list_runs|save_proposal|get_proposal|transition_run_cas|query_proposals_paged|list_proposal_sync_summaries_paged|get_terminal_receipt|purge_expired)',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

$script:ForbiddenAppServicesTestHelpersRegex = [regex]::new(
    '\b(?:AppServicePorts|AppServicePortOverrides|from_ports|with_port_overrides|with_wrapped_versions|seed_raw_document_for_test|try_acquire_write_lease_for_test)\b',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

$script:SqlLiteralRegex = [regex]::new(
    '(?is)\bSELECT\s+[\s\S]*?\s+FROM\b|\bINSERT\s+INTO\b|\bUPDATE\s+[A-Za-z_][A-Za-z0-9_]*\s+SET\b|\bDELETE\s+FROM\b|\bCREATE\s+TABLE\b|\bDROP\s+TABLE\b|\bPRAGMA\s+[A-Za-z_]',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

$script:DirectFsMutationRegex = [regex]::new(
    '\b(?:std::)?fs::(?:write|remove_file|remove_dir|remove_dir_all|rename|create_dir|create_dir_all)\b|\b(?:std::fs::|fs::)?File::create\b|\b(?:std::fs::|fs::)?OpenOptions\b',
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

function Test-PureCoreTreeGraph {
    param(
        [string]$CrateName,
        [string[]]$TreeLines,
        [string[]]$PureResolvedAllowlist = $script:PureResolvedPackageAllowlist,
        [string[]]$ForbiddenInPure = $script:ForbiddenInPureCrates
    )
    $violations = New-Object System.Collections.Generic.List[string]
    if ($null -eq $TreeLines -or $TreeLines.Count -eq 0) {
        $violations.Add("Gate 1 FAILED (RESOLVED PURE GRAPH): empty cargo tree output for '$CrateName'")
        return $violations.ToArray()
    }
    foreach ($line in $TreeLines) {
        $trimmed = $line.Trim()
        if ([string]::IsNullOrEmpty($trimmed)) { continue }
        $depName = ($trimmed -split '\s+')[0]
        if ([string]::IsNullOrEmpty($depName)) { continue }
        if (($ForbiddenInPure -contains $depName) -or ($depName -like "aws-sdk-*")) {
            $violations.Add("Gate 1 FAILED (RESOLVED PURE GRAPH): Pure core crate '$CrateName' transitively resolves forbidden crate '$depName' ($trimmed)")
            continue
        }
        if ($PureResolvedAllowlist -notcontains $depName) {
            $violations.Add("Gate 1 FAILED (PURE ALLOWLIST): Pure core crate '$CrateName' resolved unallowlisted transitive crate '$depName' ($trimmed). Update ADR & allowlist if genuinely pure.")
        }
        if ($depName -eq "p2a-catalog" -and $trimmed -match '\[[^\]]*\barchive\b[^\]]*\]') {
            $violations.Add("Gate 1 FAILED (PURE FEATURE): Pure core crate '$CrateName' activated p2a-catalog/archive feature ($trimmed)")
        }
        if ($depName -eq "p2a-export" -and $trimmed -match '\[[^\]]*\bpng\b[^\]]*\]') {
            $violations.Add("Gate 1 FAILED (PURE FEATURE): Pure core crate '$CrateName' activated p2a-export/png feature ($trimmed)")
        }
    }
    return $violations.ToArray()
}

function Test-PureCoreNoClockLeak {
    param(
        [string]$RelPath,
        [object[]]$ProdLines
    )
    $violations = New-Object System.Collections.Generic.List[string]
    foreach ($pl in $ProdLines) {
        if ($pl.Text -match '\b(?:std::time::(?:Instant|SystemTime)|Instant::now|SystemTime::now)\b') {
            $violations.Add("${RelPath}:$($pl.LineNumber): forbidden wall/monotonic clock call in pure core crate (use ClockPort): $($pl.Text.Trim())")
        }
    }
    return $violations.ToArray()
}

function Test-PngDeterministicFontDefault {
    param(
        [string]$RelPath,
        [string]$ProdText
    )
    $violations = New-Object System.Collections.Generic.List[string]
    if ($ProdText -notmatch 'EMBEDDED_FALLBACK_FONT' -or $ProdText -notmatch 'include_bytes!\s*\(') {
        $violations.Add("${RelPath}: missing embedded deterministic fallback font (EMBEDDED_FALLBACK_FONT)")
    }
    $exportDefault = Get-RustFunctionBody -ProdText $ProdText -FnName "default"
    if ($null -eq $exportDefault) {
        $violations.Add("${RelPath}: missing Default impl for PngExportOptions/PngPreviewOptions")
    }
    $defaultFalseCount = ([regex]::Matches($ProdText, '\ballow_system_font_fallback\s*:\s*false\b')).Count
    if ($defaultFalseCount -lt 2) {
        $violations.Add("${RelPath}: both PngExportOptions::default and PngPreviewOptions::default must set 'allow_system_font_fallback: false' (found $defaultFalseCount)")
    }
    if ($ProdText -match '\ballow_system_font_fallback\s*:\s*true\b') {
        $violations.Add("${RelPath}: 'allow_system_font_fallback: true' is forbidden in production defaults")
    }
    $sysFontCalls = [regex]::Matches($ProdText, '\bload_system_fonts\s*\(')
    if ($sysFontCalls.Count -gt 0) {
        if ($sysFontCalls.Count -gt 1) {
            $violations.Add("${RelPath}: load_system_fonts() may appear at most once inside opt-in helper (found $($sysFontCalls.Count))")
        }
        $buildFn = Get-RustFunctionBody -ProdText $ProdText -FnName "build_fontdb_with_fallback"
        if ($null -eq $buildFn -or ($buildFn -notmatch '(?s)\bif\s+(?:load_system|allow_system_font_fallback)\s*\{[^}]*\.load_system_fonts\s*\(')) {
            $violations.Add("${RelPath}: unconditional load_system_fonts() is forbidden; must be gated behind explicit opt-in flag (ADR-022)")
        }
    }
    return $violations.ToArray()
}

function Test-AdaptersInternalDag {
    param(
        [string]$RelPath,
        [object[]]$ProdLines
    )
    $violations = New-Object System.Collections.Generic.List[string]
    if ($RelPath -match '^crates/p2a-adapters/src/ai/') {
        foreach ($pl in $ProdLines) {
            if ($pl.Text -match '\bcrate::cloud\b') {
                $violations.Add("${RelPath}:$($pl.LineNumber): forbidden ai -> cloud cycle ('crate::cloud'): $($pl.Text.Trim())")
            }
        }
    } elseif ($RelPath -match '^crates/p2a-adapters/src/cloud/') {
        foreach ($pl in $ProdLines) {
            if ($pl.Text -match '\bcrate::ai\b') {
                $violations.Add("${RelPath}:$($pl.LineNumber): forbidden cloud -> ai cycle ('crate::ai'): $($pl.Text.Trim())")
            }
        }
    }
    return $violations.ToArray()
}

function Test-InfraManifestThin {
    param([string]$CargoTomlContent)
    $violations = New-Object System.Collections.Generic.List[string]
    $lines = $CargoTomlContent -split "\r?\n"
    $section = ""
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $noComment = ([regex]::Replace($lines[$i], '#[^\r\n]*', '')).Trim()
        if ([string]::IsNullOrWhiteSpace($noComment)) { continue }
        if ($noComment -match '^\[([^\]]+)\]') {
            $section = $Matches[1].Trim()
            continue
        }
        if ($section -eq "dev-dependencies") { continue }
        if ($noComment -match '^\s*(ureq|reqwest)\b') {
            $violations.Add("crates/p2a-infrastructure/Cargo.toml:$($i + 1): forbidden HTTP client dependency '$($Matches[1])' in thin composition root")
        }
        if (($noComment -match '^\s*p2a-catalog\b' -and $noComment -match '"archive"') -or ($section -eq "features" -and $noComment -match 'p2a-catalog/archive')) {
            $violations.Add("crates/p2a-infrastructure/Cargo.toml:$($i + 1): p2a-infrastructure must not activate p2a-catalog 'archive' feature")
        }
    }
    return $violations.ToArray()
}

function Test-GetrandomBoundary {
    param(
        [string]$RelPath,
        [object[]]$ProdLines
    )
    $violations = New-Object System.Collections.Generic.List[string]
    if ($RelPath.StartsWith("crates/p2a-security/src/")) {
        return $violations.ToArray()
    }
    foreach ($pl in $ProdLines) {
        if ($pl.Text -match '\bgetrandom\b') {
            $violations.Add("${RelPath}:$($pl.LineNumber): direct getrandom usage is forbidden outside crates/p2a-security/src/ (inject EntropySourcePort): $($pl.Text.Trim())")
        }
    }
    return $violations.ToArray()
}

function Test-AppServicesFacades {
    param(
        [string]$WiringRelPath,
        [string]$WiringProdText,
        [string]$FacadesModProdText,
        [string]$FacadeAccessorsProdText
    )
    $violations = New-Object System.Collections.Generic.List[string]
    if ($WiringProdText -match '(?s)pub\s+struct\s+AppServices\s*\{([^}]*)\}') {
        $appServicesBody = $Matches[1]
        if ($appServicesBody -match '\bpub\s+(doc_reads|doc_writes|history_cursor|docs|versions|audit|chat_history|policy|run_store|proposal_lifecycle|proposal_queries|drift_intents|approval_verifier|cloud_discovery_factory|aws_profiles|workspace_iac_reader|workspace_iac_writer|workspace_iac|workspace_lease|watermark|cloud_pricing|cloud_logs|secret_reader|secret_writer|secret_store|entropy|endpoint_validator|workspace_files|workspace_waivers|runtime_descriptor_store|catalog_archive_sync)\s*:') {
            $violations.Add("${WiringRelPath}: AppServices raw port field MUST be pub(crate), found public field '$($Matches[0])'")
        }
        if ($appServicesBody -match '\bpub\s+[a-z_][a-z0-9_]*\s*:\s*(?:Option<\s*)?Arc<\s*dyn\b') {
            $violations.Add("${WiringRelPath}: AppServices trait-object port field MUST be pub(crate), found '$($Matches[0])'")
        }
    } else {
        $violations.Add("${WiringRelPath}: could not locate 'pub struct AppServices { ... }'")
    }

    $requiredFacades = @(
        @{ Type = "DocumentCommands"; Accessor = "document_commands" },
        @{ Type = "DocumentQueries"; Accessor = "document_queries" },
        @{ Type = "PageCommands"; Accessor = "page_commands" },
        @{ Type = "VersionHistoryFacade"; Accessor = "version_history" },
        @{ Type = "ProposalWorkflowFacade"; Accessor = "proposal_workflow" },
        @{ Type = "AiArchitectFacade"; Accessor = "ai_architect" },
        @{ Type = "RenderExportFacade"; Accessor = "render_export" },
        @{ Type = "GovernanceDriftFacade"; Accessor = "governance_drift" },
        @{ Type = "CloudPricingFacade"; Accessor = "cloud_pricing" },
        @{ Type = "AuthModelFacade"; Accessor = "auth_model" },
        @{ Type = "WorkspacePolicyFacade"; Accessor = "workspace_policy" }
    )
    foreach ($fac in $requiredFacades) {
        if ($FacadesModProdText -notmatch "\b$([regex]::Escape($fac.Type))\b") {
            $violations.Add("crates/p2a-application/src/facades/mod.rs: missing required domain facade export '$($fac.Type)'")
        }
        if ($FacadeAccessorsProdText -notmatch "\bpub\s+fn\s+$([regex]::Escape($fac.Accessor))\s*\(\s*&self\s*\)\s*->\s*$([regex]::Escape($fac.Type))\b") {
            $violations.Add("crates/p2a-application/src/app_services/facade_accessors.rs: missing AppServices::$($fac.Accessor)(&self) -> $($fac.Type)")
        }
    }
    return $violations.ToArray()
}

function Test-InboundAppBoundary {
    param(
        [string]$RelPath,
        [object[]]$ProdLines,
        [string]$ProdText,
        [string[]]$CompositionRootAllowlist
    )
    $violations = New-Object System.Collections.Generic.List[string]
    $isRoot = $CompositionRootAllowlist -contains $RelPath

    foreach ($pl in $ProdLines) {
        if ($pl.Text -match 'wiring\.repo\.|\bRuntimeWiring\b|\bSqliteRepository\b') {
            $violations.Add("${RelPath}:$($pl.LineNumber): forbidden legacy/concrete persistence symbol: $($pl.Text.Trim())")
        }
        if ((-not $isRoot) -and ($pl.Text -match 'p2a_infrastructure::')) {
            $violations.Add("${RelPath}:$($pl.LineNumber): p2a_infrastructure:: outside composition root allowlist: $($pl.Text.Trim())")
        }
    }
    foreach ($m in $script:RawUniquePortRegex.Matches($ProdText)) {
        $ln = Get-LineNumberAtOffset $ProdText $m.Index
        $violations.Add("${RelPath}:${ln}: inbound app accesses raw AppServices port '$($m.Value)' (F-R17-08)")
    }
    foreach ($m in $script:RawServicesPortRegex.Matches($ProdText)) {
        $ln = Get-LineNumberAtOffset $ProdText $m.Index
        $violations.Add("${RelPath}:${ln}: inbound app accesses raw AppServices port '$($m.Value)' (F-R17-08)")
    }
    foreach ($m in $script:ForbiddenAppServicesTestHelpersRegex.Matches($ProdText)) {
        $ln = Get-LineNumberAtOffset $ProdText $m.Index
        $violations.Add("${RelPath}:${ln}: inbound production code references composition/test-only AppServices API '$($m.Value)'")
    }
    return $violations.ToArray()
}

function Get-RustFunctionBody {
    param(
        [string]$ProdText,
        [string]$FnName
    )
    $m = [regex]::Match($ProdText, "(?m)\bfn\s+$([regex]::Escape($FnName))\b")
    if (-not $m.Success) { return $null }

    $len = $ProdText.Length
    $p = $m.Index + $m.Length
    $parenDepth = 0
    $bracketDepth = 0
    $angleDepth = 0
    $seenParamList = $false
    $bodyStart = -1

    while ($p -lt $len) {
        $ch = $ProdText[$p]
        $prev = if ($p -gt 0) { $ProdText[$p - 1] } else { [char]0 }
        if ($ch -eq '(') {
            $parenDepth++
            $seenParamList = $true
        } elseif ($ch -eq ')') {
            if ($parenDepth -gt 0) { $parenDepth-- }
        } elseif ($ch -eq '[') {
            $bracketDepth++
        } elseif ($ch -eq ']') {
            if ($bracketDepth -gt 0) { $bracketDepth-- }
        } elseif ($ch -eq '<') {
            $angleDepth++
        } elseif ($ch -eq '>' -and $prev -ne '-') {
            if ($angleDepth -gt 0) { $angleDepth-- }
        } elseif ($seenParamList -and $parenDepth -eq 0 -and $bracketDepth -eq 0 -and $angleDepth -eq 0) {
            if ($ch -eq ';') {
                return $null
            }
            if ($ch -eq '{') {
                $bodyStart = $p
                break
            }
        }
        $p++
    }
    if ($bodyStart -lt 0) { return $null }

    $braceDepth = 0
    $q = $bodyStart
    while ($q -lt $len) {
        $c = $ProdText[$q]
        if ($c -eq '{') {
            $braceDepth++
        } elseif ($c -eq '}') {
            $braceDepth--
            if ($braceDepth -eq 0) {
                return $ProdText.Substring($bodyStart, $q - $bodyStart + 1)
            }
        }
        $q++
    }
    return $null
}

function Test-RustFunctionRequiredCalls {
    param(
        [string]$RelPath,
        [string]$ProdText,
        [string]$FnName,
        [string[]]$RequiredPatterns
    )
    $violations = New-Object System.Collections.Generic.List[string]
    $body = Get-RustFunctionBody -ProdText $ProdText -FnName $FnName
    if ($null -eq $body) {
        $violations.Add("${RelPath}: missing required function '$FnName'")
        return $violations.ToArray()
    }
    foreach ($pat in $RequiredPatterns) {
        if ($body -notmatch $pat) {
            $violations.Add("${RelPath}: function '$FnName' does not invoke required contract matching '$pat'")
        }
    }
    return $violations.ToArray()
}

function Test-PortMethodsNoDefaultBody {
    param(
        [string]$RelPath,
        [string]$ProdText,
        [string[]]$RequiredMethods
    )
    $violations = New-Object System.Collections.Generic.List[string]
    foreach ($methodName in $RequiredMethods) {
        $matches = [regex]::Matches($ProdText, "(?m)\bfn\s+$([regex]::Escape($methodName))\b")
        if ($matches.Count -eq 0) {
            $violations.Add("${RelPath}: missing required port trait method '$methodName'")
            continue
        }
        foreach ($m in $matches) {
            $len = $ProdText.Length
            $p = $m.Index + $m.Length
            $parenDepth = 0
            $bracketDepth = 0
            $angleDepth = 0
            $seenParamList = $false
            $terminated = $false

            while ($p -lt $len) {
                $ch = $ProdText[$p]
                $prev = if ($p -gt 0) { $ProdText[$p - 1] } else { [char]0 }
                if ($ch -eq '(') {
                    $parenDepth++
                    $seenParamList = $true
                } elseif ($ch -eq ')') {
                    if ($parenDepth -gt 0) { $parenDepth-- }
                } elseif ($ch -eq '[') {
                    $bracketDepth++
                } elseif ($ch -eq ']') {
                    if ($bracketDepth -gt 0) { $bracketDepth-- }
                } elseif ($ch -eq '<') {
                    $angleDepth++
                } elseif ($ch -eq '>' -and $prev -ne '-') {
                    if ($angleDepth -gt 0) { $angleDepth-- }
                } elseif ($seenParamList -and $parenDepth -eq 0 -and $bracketDepth -eq 0 -and $angleDepth -eq 0) {
                    if ($ch -eq ';') {
                        $terminated = $true
                        break
                    }
                    if ($ch -eq '{') {
                        $ln = Get-LineNumberAtOffset $ProdText $m.Index
                        $violations.Add("${RelPath}:${ln}: port method '$methodName' has forbidden silent-downgrade default body '{ ... }'")
                        $terminated = $true
                        break
                    }
                }
                $p++
            }
            if (-not $terminated) {
                $ln = Get-LineNumberAtOffset $ProdText $m.Index
                $violations.Add("${RelPath}:${ln}: could not determine termination (';' vs '{') for port method '$methodName'")
            }
        }
    }
    return $violations.ToArray()
}

function Test-InboundMutationEntrypoint {
    param(
        [string]$RelPath,
        [string]$RawSource,
        [object[]]$ProdLines,
        [string]$ProdText
    )
    $violations = New-Object System.Collections.Generic.List[string]
    foreach ($pl in $ProdLines) {
        if ($pl.Text -match '\brusqlite\b|\.repo\.|\bConnection::open\b|\bSqliteRepository\b') {
            $violations.Add("${RelPath}:$($pl.LineNumber): forbidden rusqlite/.repo./Connection::open reference: $($pl.Text.Trim())")
        }
    }

    $noComments = Strip-RustCommentsOnly $RawSource
    $litMatches = $script:RustStringLiteralRegex.Matches($noComments)
    foreach ($lm in $litMatches) {
        $litBody = if ($lm.Groups[2].Success) { $lm.Groups[2].Value } else { $lm.Groups[3].Value }
        if ($script:SqlLiteralRegex.IsMatch($litBody)) {
            $ln = Get-LineNumberAtOffset $noComments $lm.Index
            $snippet = ($litBody -replace '\s+', ' ').Trim()
            if ($snippet.Length -gt 80) { $snippet = $snippet.Substring(0, 80) + "..." }
            $violations.Add("${RelPath}:${ln}: direct SQL statement detected in string literal: `"$snippet`"")
        }
    }

    $isMutatingEntrypointDir = $RelPath -match '^(?:apps/prompt2aws-server/src/|apps/prompt2aws-mcp/src/handlers/|apps/prompt2aws-cli/src/commands/)'
    if ($isMutatingEntrypointDir) {
        foreach ($pl in $ProdLines) {
            if ($script:DirectFsMutationRegex.IsMatch($pl.Text)) {
                $violations.Add("${RelPath}:$($pl.LineNumber): direct filesystem mutation outside application/persistence boundary: $($pl.Text.Trim())")
            }
        }
    }
    return $violations.ToArray()
}

$script:ServerGetMutatingCallRegex = [regex]::new(
    '\.(?:commit_atomic|save_document|delete_document|delete_document_with_receipt_atomic|save_run|record_run|save_proposal|transition_run_cas|apply_history_cursor_transition_atomic|create_version|restore_version|save_waivers|save_waivers_atomic|write_iac_files_atomic|write_descriptor|cleanup_descriptor|delete_page|add_page|rename_page|commit_approved_proposal|decide_mcp_proposal|decide_proposal_cas|apply_topology_patch|apply_layout_patch|duplicate_elements|move_node_parent|save_profile|delete_profile|set_session_provider_secret|delete_session_provider_secret|record_event|clear_messages|sync_official_aws_icons|sync_from_archive_bytes|write_scoped_bytes_atomic|write_scoped_directory_staged|document_commands|page_commands)\s*\(',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

function Test-ServerGetHandlersReadOnly {
    param([hashtable]$ServerProdTextByRel)
    $violations = New-Object System.Collections.Generic.List[string]
    $getHandlers = New-Object 'System.Collections.Generic.List[object]'
    $seenHandlers = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)

    foreach ($rel in ($ServerProdTextByRel.Keys | Sort-Object)) {
        $text = [string]$ServerProdTextByRel[$rel]
        if ($text -notmatch '\bRouter::new\b|\baxum::routing::') { continue }

        foreach ($m in [regex]::Matches($text, '(?<![A-Za-z0-9_.])(?:axum::routing::)?get\s*\(\s*([A-Za-z_][A-Za-z0-9_:]*)\s*\)')) {
            $rawTarget = $m.Groups[1].Value.Trim()
            $fnName = ($rawTarget -split '::')[-1]
            if ($seenHandlers.Add($rawTarget)) {
                $getHandlers.Add([PSCustomObject]@{ RouteFile = $rel; RawTarget = $rawTarget; FnName = $fnName })
            }
        }
        foreach ($m in [regex]::Matches($text, '(?:axum::routing::)?(?:post|put|patch|delete|head|options)\s*\([^)]+\)\s*(?:\.[A-Za-z_]+\s*\([^)]+\)\s*)*\.\s*get\s*\(\s*([A-Za-z_][A-Za-z0-9_:]*)\s*\)')) {
            $rawTarget = $m.Groups[1].Value.Trim()
            $fnName = ($rawTarget -split '::')[-1]
            if ($seenHandlers.Add($rawTarget)) {
                $getHandlers.Add([PSCustomObject]@{ RouteFile = $rel; RawTarget = $rawTarget; FnName = $fnName })
            }
        }
    }

    if ($getHandlers.Count -eq 0) {
        $violations.Add("Gate 4 FAILED (READ-ONLY GET): no HTTP GET route handlers discovered in server router modules")
        return $violations.ToArray()
    }

    foreach ($h in $getHandlers) {
        $ownerRel = $null
        $ownerText = $null
        $fnBody = $null
        $candidateKeys = @($ServerProdTextByRel.Keys | Sort-Object)
        if ($h.RawTarget -match '([a-z_][a-z0-9_]*)::[a-z_][a-z0-9_]*$') {
            $modHint = $Matches[1]
            $preferred = @($candidateKeys | Where-Object { $_ -match "/$([regex]::Escape($modHint))(?:/mod)?\.rs$" })
            $rest = @($candidateKeys | Where-Object { $preferred -notcontains $_ })
            $candidateKeys = $preferred + $rest
        }
        foreach ($rel in $candidateKeys) {
            $candidateText = [string]$ServerProdTextByRel[$rel]
            $candidateBody = Get-RustFunctionBody -ProdText $candidateText -FnName $h.FnName
            if ($null -ne $candidateBody) {
                $ownerRel = $rel
                $ownerText = $candidateText
                $fnBody = $candidateBody
                break
            }
        }
        if ($null -eq $fnBody) {
            $violations.Add("Gate 4 FAILED (READ-ONLY GET): could not locate GET handler fn '$($h.FnName)' registered in '$($h.RouteFile)'")
            continue
        }

        $visited = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
        $queue = New-Object 'System.Collections.Generic.Queue[string]'
        [void]$visited.Add($h.FnName)
        $queue.Enqueue($fnBody)

        while ($queue.Count -gt 0) {
            $body = $queue.Dequeue()
            foreach ($mm in $script:ServerGetMutatingCallRegex.Matches($body)) {
                $mutCall = $mm.Value.TrimEnd("(")
                $violations.Add("${ownerRel}: HTTP GET handler '$($h.FnName)' invokes mutating method '$mutCall'")
            }
            if ($script:DirectFsMutationRegex.IsMatch($body)) {
                $violations.Add("${ownerRel}: HTTP GET handler '$($h.FnName)' performs direct filesystem mutation")
            }
            foreach ($cm in [regex]::Matches($body, '(?<![A-Za-z0-9_.:])([a-z_][a-z0-9_]*)\s*\(')) {
                $callee = $cm.Groups[1].Value
                if ($visited.Add($callee)) {
                    $helperBody = Get-RustFunctionBody -ProdText $ownerText -FnName $callee
                    if ($null -ne $helperBody) {
                        $queue.Enqueue($helperBody)
                    }
                }
            }
        }
    }
    return $violations.ToArray()
}

function Test-TooManyArgumentsBudget {
    param(
        [hashtable]$ProdTextByRel,
        [int]$MaxAllowed = 5
    )
    $hits = New-Object System.Collections.Generic.List[string]
    $attrRegex = [regex]::new('#\s*\[\s*allow\s*\([^]]*\bclippy::too_many_arguments\b[^]]*\)\s*\]', [System.Text.RegularExpressions.RegexOptions]::Compiled)
    foreach ($rel in ($ProdTextByRel.Keys | Sort-Object)) {
        $text = [string]$ProdTextByRel[$rel]
        foreach ($m in $attrRegex.Matches($text)) {
            $ln = Get-LineNumberAtOffset $text $m.Index
            $hits.Add("${rel}:${ln}: $($m.Value -replace '\s+', ' ')")
        }
    }
    return [PSCustomObject]@{
        Count = $hits.Count
        MaxAllowed = $MaxAllowed
        Hits = $hits.ToArray()
        Passed = ($hits.Count -le $MaxAllowed)
    }
}

function Test-NoForbiddenUtilNames {
    param([string[]]$CandidateRelPaths)
    $violations = New-Object System.Collections.Generic.List[string]
    $forbidden = @("utils", "common", "misc")
    foreach ($rel in $CandidateRelPaths) {
        $segments = $rel.Replace('\', '/') -split '/'
        foreach ($seg in $segments) {
            $stem = [System.IO.Path]::GetFileNameWithoutExtension($seg).ToLowerInvariant()
            if ($forbidden -contains $stem) {
                $violations.Add("${rel}: forbidden generic utility name '$seg' (Gate 9 requires domain-owned module names)")
                break
            }
        }
    }
    return $violations.ToArray()
}

function Test-AdaptersNoHardcodedCatalogIds {
    param([object[]]$AdapterEntries)
    $violations = New-Object System.Collections.Generic.List[string]
    foreach ($entry in $AdapterEntries) {
        $rawLines = (Strip-RustCommentsOnly $entry.Raw) -split "\r?\n"
        foreach ($pl in $entry.ProdLines) {
            $idx = $pl.LineNumber - 1
            if ($idx -lt 0 -or $idx -ge $rawLines.Count) { continue }
            $lineNoComments = $rawLines[$idx]
            foreach ($m in [regex]::Matches($lineNoComments, '"(?:service|resource):[^"]*"')) {
                $violations.Add("$($entry.RelPath):$($pl.LineNumber): forbidden hardcoded catalog ID literal $($m.Value) in p2a-adapters (emit CloudResourceKind and resolve in core)")
            }
        }
    }
    return $violations.ToArray()
}

function Test-CargoAuditTomlParity {
    param(
        [string]$AuditTomlContent,
        [string]$RiskRegisterContent,
        [string]$CargoLockContent
    )
    $violations = New-Object System.Collections.Generic.List[string]

    $lockPackages = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($pm in [regex]::Matches($CargoLockContent, '(?m)^\[\[package\]\]\r?\nname\s*=\s*"([^"]+)"\r?\nversion\s*=\s*"([^"]+)"')) {
        [void]$lockPackages.Add("$($pm.Groups[1].Value)@$($pm.Groups[2].Value)")
    }
    if ($lockPackages.Count -eq 0) {
        $violations.Add("Gate 11 FAILED (AUDIT TOML): could not parse any [[package]] entries from Cargo.lock")
        return $violations.ToArray()
    }

    $registeredAdvisories = @{}
    foreach ($rm in [regex]::Matches($RiskRegisterContent, '(?m)^\|\s*`(RUSTSEC-\d{4}-\d+)`\s*\|\s*`([^`\s]+)\s+([^`\s]+)`\s*\|')) {
        $registeredAdvisories[$rm.Groups[1].Value] = "$($rm.Groups[2].Value)@$($rm.Groups[3].Value)"
    }

    $ignoreMatch = [regex]::Match($AuditTomlContent, '(?ms)^\s*ignore\s*=\s*\[(.*?)^\s*\]')
    if (-not $ignoreMatch.Success) {
        $violations.Add("Gate 11 FAILED (AUDIT TOML): .cargo/audit.toml must declare [advisories] ignore = [...]")
        return $violations.ToArray()
    }

    $ignoreBlock = $ignoreMatch.Groups[1].Value
    foreach ($line in ($ignoreBlock -split "\r?\n")) {
        $trimmed = $line.Trim()
        if ([string]::IsNullOrWhiteSpace($trimmed) -or $trimmed.StartsWith("#")) { continue }
        $advMatch = [regex]::Match($trimmed, '"(RUSTSEC-\d{4}-\d+)"')
        if (-not $advMatch.Success) { continue }
        $advId = $advMatch.Groups[1].Value

        if ($trimmed -match '#\s*([A-Za-z0-9_-]+)\s+(\d+\.\d+\.\d+)') {
            $commentPkgKey = "$($Matches[1])@$($Matches[2])"
            if (-not $lockPackages.Contains($commentPkgKey)) {
                $violations.Add("Gate 11 FAILED (AUDIT TOML STALE): .cargo/audit.toml ignores '$advId' for '$commentPkgKey' which is not in Cargo.lock")
                continue
            }
        }

        if (-not $registeredAdvisories.ContainsKey($advId)) {
            $violations.Add("Gate 11 FAILED (AUDIT TOML STALE): .cargo/audit.toml ignores '$advId' which has no active tracked crate entry in docs/DEPENDENCY_RISK_REGISTER.md")
            continue
        }
        $pkgKey = [string]$registeredAdvisories[$advId]
        if (-not $lockPackages.Contains($pkgKey)) {
            $violations.Add("Gate 11 FAILED (AUDIT TOML STALE): .cargo/audit.toml ignores '$advId' for '$pkgKey' which is no longer present in Cargo.lock")
        }
    }
    return $violations.ToArray()
}

function Test-SsotRegistryParity {
    param(
        [string]$AwsCapsSrc,
        [string]$AwsDiscoverySrc,
        [string]$AwsActionsSrc,
        [string]$McpToolsModSrc,
        [string]$McpProfilesSrc,
        [string]$McpRegistryTestsSrc,
        [string]$CliMainSrc
    )
    $violations = New-Object System.Collections.Generic.List[string]

    if ($AwsCapsSrc -notmatch '\bpub\s+fn\s+aws_live_capabilities\b') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): missing aws_live_capabilities() in p2a-adapters/src/cloud/capabilities.rs")
    }
    if ($AwsCapsSrc -notmatch '\bpub\s+fn\s+mock_capabilities\b') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): missing mock_capabilities() in p2a-adapters/src/cloud/capabilities.rs")
    }
    if ($AwsCapsSrc -match '"wafv2"') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): aws_live_capabilities() contains legacy drifted key 'wafv2' (expected 'waf')")
    }
    if ($AwsActionsSrc -notmatch '\bstruct\s+AwsDiscovererRegistry\b') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): missing AwsDiscovererRegistry in p2a-adapters/src/cloud/aws_live/actions.rs")
    }
    if ($AwsDiscoverySrc -notmatch '\bfn\s+aws_live_capabilities_and_extractors_have_100_percent_parity\b') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): missing aws_live_capabilities_and_extractors_have_100_percent_parity test in p2a-adapters/src/cloud/aws_live/discovery.rs")
    }

    if ($McpToolsModSrc -notmatch '\bpub\s+const\s+MCP_TOOL_REGISTRY\s*:\s*&\s*\[\s*McpToolEntry\s*\]') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): missing pub const MCP_TOOL_REGISTRY in apps/prompt2aws-mcp/src/tools/mod.rs")
    }
    if ($McpProfilesSrc -notmatch 'MCP_TOOL_REGISTRY|find_tool_entry') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): apps/prompt2aws-mcp/src/tools/profiles.rs must derive membership from MCP_TOOL_REGISTRY")
    }
    if ($McpRegistryTestsSrc -notmatch '\bfn\s+registry_has_unique_names_and_valid_schemas_for_all_tools\b' -or
        $McpRegistryTestsSrc -notmatch '\bfn\s+registry_drives_profiles_async_ui_policy_and_scopes_with_full_parity\b') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): missing MCP_TOOL_REGISTRY parity tests in apps/prompt2aws-mcp/src/tools/registry_tests.rs")
    }

    if ($CliMainSrc -notmatch '\bconst\s+HELP_COMMAND_GROUPS\s*:\s*&str\b') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): missing HELP_COMMAND_GROUPS in apps/prompt2aws-cli/src/main.rs")
    }
    if ($CliMainSrc -notmatch '\bfn\s+help_command_groups_covers_all_visible_subcommands\b') {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): missing help_command_groups_covers_all_visible_subcommands test in apps/prompt2aws-cli/src/main.rs")
    }

    $helpMatch = [regex]::Match($CliMainSrc, '(?s)const\s+HELP_COMMAND_GROUPS\s*:\s*&str\s*=\s*"(.*?)";')
    $enumMatch = [regex]::Match($CliMainSrc, '(?s)enum\s+Commands\s*\{(.*?)\n\}')
    if (-not $helpMatch.Success -or -not $enumMatch.Success) {
        $violations.Add("Gate 11 FAILED (SSOT PARITY): could not parse HELP_COMMAND_GROUPS and enum Commands in apps/prompt2aws-cli/src/main.rs")
        return $violations.ToArray()
    }

    $listedCmds = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    $helpRaw = $helpMatch.Groups[1].Value -replace '\\\r?\n', "`n"
    foreach ($line in (($helpRaw -split "\r?\n") | Select-Object -Skip 1)) {
        $trimmed = $line.Trim()
        if ([string]::IsNullOrWhiteSpace($trimmed)) { continue }
        $idx = $trimmed.IndexOf("  ")
        if ($idx -lt 0) { continue }
        $cmdsPart = $trimmed.Substring($idx).Trim()
        foreach ($item in ($cmdsPart -split ',')) {
            $name = $item.Trim()
            if (-not [string]::IsNullOrWhiteSpace($name)) { [void]$listedCmds.Add($name) }
        }
    }

    $enumBody = Strip-RustCommentsOnly $enumMatch.Groups[1].Value
    $pendingHidden = $false
    $pendingName = $null
    $braceDepth = 0
    foreach ($rawLine in ($enumBody -split "\r?\n")) {
        $line = $rawLine.Trim()
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        if ($braceDepth -eq 0) {
            if ($line -match 'hide\s*=\s*true') { $pendingHidden = $true }
            if ($line -match '#\[\s*command\s*\([^)]*\bname\s*=\s*"([^"]+)"') { $pendingName = $Matches[1] }
            if ($line -match '^([A-Z][A-Za-z0-9]*)\s*(?:\(|{|,)') {
                $variant = $Matches[1]
                $cmdName = if ($null -ne $pendingName) {
                    $pendingName
                } else {
                    ([regex]::Replace($variant, '([a-z0-9])([A-Z])', '$1-$2')).ToLowerInvariant()
                }
                if (-not $pendingHidden -and (-not $listedCmds.Contains($cmdName))) {
                    $violations.Add("Gate 11 FAILED (SSOT PARITY): visible CLI subcommand '$cmdName' (variant $variant) is missing from HELP_COMMAND_GROUPS")
                }
                $pendingHidden = $false
                $pendingName = $null
            }
        }
        $braceDepth += ([regex]::Matches($line, '\{')).Count
        $braceDepth -= ([regex]::Matches($line, '\}')).Count
        if ($braceDepth -lt 0) { $braceDepth = 0 }
    }
    return $violations.ToArray()
}

function Test-WellArchitectedAuthorityParity {
    param(
        [string]$RegistrySrc,
        [string]$AuthoritySrc,
        [string[]]$RuleImplSources
    )
    $violations = New-Object System.Collections.Generic.List[string]

    $regNoComments = Strip-RustCommentsOnly $RegistrySrc
    $defaultFnMatch = [regex]::Match($regNoComments, '(?s)fn\s+default_aws_rules\s*\([^)]*\)\s*->\s*Self\s*\{(.*?)\n\s*\}')
    if (-not $defaultFnMatch.Success) {
        $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): could not locate RuleRegistry::default_aws_rules() in registry.rs")
        return $violations.ToArray()
    }

    $registeredStructs = New-Object System.Collections.Generic.List[string]
    foreach ($m in [regex]::Matches($defaultFnMatch.Groups[1].Value, '\.with_rule\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)')) {
        $registeredStructs.Add($m.Groups[1].Value)
    }
    if ($registeredStructs.Count -eq 0) {
        $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): no .with_rule(...) registrations found in RuleRegistry::default_aws_rules()")
        return $violations.ToArray()
    }

    $structToRuleId = @{}
    foreach ($src in $RuleImplSources) {
        $clean = Strip-RustCommentsOnly $src
        $implMatches = [regex]::Matches($clean, '(?s)impl\s+WellArchitectedRule\s+for\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{(?:.*?)\bfn\s+id\s*\(\s*&self\s*\)\s*->\s*&''static\s+str\s*\{\s*"([^"]+)"\s*\}')
        foreach ($im in $implMatches) {
            $structToRuleId[$im.Groups[1].Value] = $im.Groups[2].Value
        }
    }

    $registeredRuleIds = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($structName in $registeredStructs) {
        if (-not $structToRuleId.ContainsKey($structName)) {
            $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): registered rule struct '$structName' has no parsable WellArchitectedRule::id() implementation")
            continue
        }
        [void]$registeredRuleIds.Add($structToRuleId[$structName])
    }

    $authClean = Strip-RustCommentsOnly $AuthoritySrc
    $authTableMatch = [regex]::Match($authClean, '(?s)BUILTIN_RULE_AUTHORITIES\s*:\s*&\s*\[\s*BuiltinRuleAuthorityEntry\s*\]\s*=\s*&\[(.*?)\];')
    if (-not $authTableMatch.Success) {
        $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): missing BUILTIN_RULE_AUTHORITIES table in rules/authority.rs")
        return $violations.ToArray()
    }

    $authorityRuleIds = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    $entryRegex = '(?s)auth\s*\(\s*"([^"]*)"\s*,\s*"([^"]*)"\s*,\s*(?:Some\(\s*"[^"]*"\s*\)|None)\s*,\s*(?:Some\(\s*"[^"]*"\s*\)|None)\s*,\s*"([^"]*)"\s*,\s*[A-Za-z0-9_:]+\s*,?\s*\)'
    $entryMatches = [regex]::Matches($authTableMatch.Groups[1].Value, $entryRegex)
    if ($entryMatches.Count -eq 0) {
        $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): no auth(...) entries parsed in BUILTIN_RULE_AUTHORITIES")
        return $violations.ToArray()
    }

    foreach ($em in $entryMatches) {
        $ruleId = $em.Groups[1].Value.Trim()
        $waBpId = $em.Groups[2].Value.Trim()
        $docUrl = $em.Groups[3].Value.Trim()

        if ([string]::IsNullOrWhiteSpace($ruleId)) {
            $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): authority.rs contains an entry with empty rule_id")
            continue
        }
        if (-not $authorityRuleIds.Add($ruleId)) {
            $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): duplicate rule_id '$ruleId' in rules/authority.rs")
        }
        if ($waBpId -notmatch '^(?:GEN)?(?:SEC|REL|OPS|PERF|COST|SUS)[0-9]{2}-BP[0-9]{2}$') {
            $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): rule '$ruleId' has malformed Well-Architected best-practice ID '$waBpId'")
        }
        if ($docUrl -notmatch '^https://docs\.aws\.amazon\.com/[A-Za-z0-9._~/-]+$') {
            $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): rule '$ruleId' has unsafe/non-canonical aws_doc_url '$docUrl' (expected https://docs.aws.amazon.com/<path> without Markdown delimiters)")
        }
    }

    foreach ($regId in $registeredRuleIds) {
        if (-not $authorityRuleIds.Contains($regId)) {
            $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): registered rule '$regId' is missing from crates/p2a-well-architected/src/rules/authority.rs")
        }
    }
    foreach ($authId in $authorityRuleIds) {
        if (-not $registeredRuleIds.Contains($authId)) {
            $violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): orphan entry '$authId' in rules/authority.rs is not registered in registry.rs")
        }
    }

    return $violations.ToArray()
}

function Test-SampleRegistryParity {
    param(
        [string]$RustSampleTemplatesSrc,
        [string]$TsDocumentTypesSrc,
        [string]$TsSampleDropdownSrc
    )
    $violations = New-Object System.Collections.Generic.List[string]
    $rustClean = Strip-RustCommentsOnly $RustSampleTemplatesSrc
    $canonicalMatch = [regex]::Match($rustClean, '(?s)pub\s+const\s+CANONICAL_SAMPLE_KEYS\s*:\s*&\s*\[\s*&\s*str\s*\]\s*=\s*&\[(.*?)\]\s*;')
    if (-not $canonicalMatch.Success) {
        $violations.Add("Gate 11 FAILED (SAMPLE PARITY): could not locate CANONICAL_SAMPLE_KEYS in sample_templates.rs")
        return $violations.ToArray()
    }
    $rustKeys = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($m in [regex]::Matches($canonicalMatch.Groups[1].Value, '"([^"]+)"')) {
        [void]$rustKeys.Add($m.Groups[1].Value)
    }

    $tsTypesClean = Strip-JsComments $TsDocumentTypesSrc
    $sampleIdMatch = [regex]::Match($tsTypesClean, '(?s)export\s+type\s+SampleId\s*=\s*(.*?);')
    if (-not $sampleIdMatch.Success) {
        $violations.Add("Gate 11 FAILED (SAMPLE PARITY): could not locate 'export type SampleId = ...;' in document.ts")
        return $violations.ToArray()
    }
    $tsTypeKeys = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($m in [regex]::Matches($sampleIdMatch.Groups[1].Value, '"([^"]+)"')) {
        [void]$tsTypeKeys.Add($m.Groups[1].Value)
    }

    $dropdownClean = Strip-JsComments $TsSampleDropdownSrc
    $dropdownKeys = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($m in [regex]::Matches($dropdownClean, '\bid\s*:\s*"([^"]+)"')) {
        [void]$dropdownKeys.Add($m.Groups[1].Value)
    }
    foreach ($m in [regex]::Matches($dropdownClean, 'onCreateSample\s*\(\s*"([^"]+)"')) {
        [void]$dropdownKeys.Add($m.Groups[1].Value)
    }

    if ($rustKeys.Count -eq 0) {
        $violations.Add("Gate 11 FAILED (SAMPLE PARITY): CANONICAL_SAMPLE_KEYS is empty")
    }
    $missingInTsType = @($rustKeys | Where-Object { -not $tsTypeKeys.Contains($_) } | Sort-Object)
    $extraInTsType = @($tsTypeKeys | Where-Object { -not $rustKeys.Contains($_) } | Sort-Object)
    if ($missingInTsType.Count -gt 0 -or $extraInTsType.Count -gt 0) {
        $violations.Add("Gate 11 FAILED (SAMPLE PARITY): SampleId in document.ts drifted from CANONICAL_SAMPLE_KEYS (missing=[$($missingInTsType -join ',')], extra=[$($extraInTsType -join ',')])")
    }

    $missingInDropdown = @($rustKeys | Where-Object { -not $dropdownKeys.Contains($_) } | Sort-Object)
    $extraInDropdown = @($dropdownKeys | Where-Object { -not $rustKeys.Contains($_) } | Sort-Object)
    if ($missingInDropdown.Count -gt 0 -or $extraInDropdown.Count -gt 0) {
        $violations.Add("Gate 11 FAILED (SAMPLE PARITY): SampleDropdown.tsx options drifted from CANONICAL_SAMPLE_KEYS (missing=[$($missingInDropdown -join ',')], extra=[$($extraInDropdown -join ',')])")
    }
    return $violations.ToArray()
}

function Test-ReleaseWorkflowTruth {
    param(
        [string]$ReleaseYmlContent,
        [string]$ManifestGeneratorContent
    )
    $violations = New-Object System.Collections.Generic.List[string]
    $stalePatterns = @(
        @{ Name = "hardcoded MCP 26 tools"; Regex = '(?i)\bMCP\s+26\s+tools\b' },
        @{ Name = "hardcoded mcp_tools_count 26"; Regex = '(?i)\bmcp_tools_count\s*[:=]\s*26\b' },
        @{ Name = "hardcoded tools count 26"; Regex = '(?i)tools\.(?:Count|length)\s*(?:-|==|!=)\s*(?:eq|ne)?\s*26\b' },
        @{ Name = "hardcoded db_migration_version 4"; Regex = '(?i)\bdb_migration_version\s*[:=]\s*4\b' },
        @{ Name = "hardcoded DB v4"; Regex = '(?i)\bDB\s*v?4\b' }
    )
    foreach ($pat in $stalePatterns) {
        if ($ReleaseYmlContent -match $pat.Regex) {
            $violations.Add("Gate 11 FAILED (RELEASE TRUTH): .github/workflows/release.yml contains stale $($pat.Name)")
        }
        if ($ManifestGeneratorContent -match $pat.Regex) {
            $violations.Add("Gate 11 FAILED (RELEASE TRUTH): scripts/generate-release-manifest.ps1 contains stale $($pat.Name)")
        }
    }
    if ($ReleaseYmlContent -match 'prompt2aws-desktop|src-tauri|build-desktop-tauri|sbom-tauri|prompt2aws-tauri-app|Tauri desktop installer') {
        $violations.Add("Gate 11 FAILED (RELEASE TRUTH): .github/workflows/release.yml still references retired Desktop/Tauri packaging")
    }
    foreach ($supportedSbom in @('sbom-cli', 'sbom-server', 'sbom-mcp')) {
        if ($ReleaseYmlContent -notmatch [regex]::Escape($supportedSbom)) {
            $violations.Add("Gate 11 FAILED (RELEASE TRUTH): .github/workflows/release.yml SBOM aggregation is missing '$supportedSbom'")
        }
    }
    if ($ReleaseYmlContent -notmatch 'generate-release-manifest\.ps1') {
        $violations.Add("Gate 11 FAILED (RELEASE TRUTH): .github/workflows/release.yml must invoke scripts/generate-release-manifest.ps1")
    }
    return $violations.ToArray()
}

function Test-EmbeddedCatalogDigest {
    param([string]$CatalogJsonContent)
    $violations = New-Object System.Collections.Generic.List[string]
    try {
        $parsed = $CatalogJsonContent | ConvertFrom-Json
    } catch {
        $violations.Add("Gate 11 FAILED (CATALOG DIGEST): could not parse catalog.generated.sample.json: $($_.Exception.Message)")
        return $violations.ToArray()
    }
    $hash = [string]$parsed.content_hash
    if ([string]::IsNullOrWhiteSpace($hash)) {
        $violations.Add("Gate 11 FAILED (CATALOG DIGEST): catalog.generated.sample.json content_hash is empty")
    } elseif ($hash -match 'metadata-only|embedded-baseline') {
        $violations.Add("Gate 11 FAILED (CATALOG DIGEST): catalog.generated.sample.json uses placeholder content_hash '$hash'")
    } elseif ($hash -notmatch '^sha256:[0-9a-f]{64}$') {
        $violations.Add("Gate 11 FAILED (CATALOG DIGEST): catalog.generated.sample.json content_hash '$hash' is not a canonical sha256:<64 hex> digest")
    }
    return $violations.ToArray()
}

function Test-DesktopRetired {
    param(
        [string[]]$WorkspacePackageNames,
        [bool]$DesktopAppPresent,
        [bool]$TauriTransportPresent,
        [bool]$TauriRouteHandlersPresent,
        [bool]$TauriParityTestPresent,
        [string]$ClientSource,
        [string]$ViteConfigSource,
        [string]$CiYmlContent,
        [string]$ReleaseYmlContent,
        [string]$ReadmeContent,
        [string]$ContributingContent,
        [string]$ReleaseGuideContent
    )
    $violations = New-Object System.Collections.Generic.List[string]
    $expectedInbound = @("prompt2aws-cli", "prompt2aws-server", "prompt2aws-mcp")
    foreach ($required in $expectedInbound) {
        if ($WorkspacePackageNames -notcontains $required) {
            $violations.Add("Gate 11 FAILED (ENTRYPOINT SET): required inbound app '$required' is missing")
        }
    }
    $actualInbound = @($WorkspacePackageNames | Where-Object { $_ -like "prompt2aws-*" } | Sort-Object)
    $expectedInboundSorted = @($expectedInbound | Sort-Object)
    if (($actualInbound -join ",") -ne ($expectedInboundSorted -join ",")) {
        $violations.Add("Gate 11 FAILED (ENTRYPOINT SET): expected exactly CLI/server/MCP inbound apps; found [$($actualInbound -join ',')]")
    }
    if ($WorkspacePackageNames -contains "prompt2aws-desktop") {
        $violations.Add("Gate 11 FAILED (DESKTOP RETIREMENT): prompt2aws-desktop remains in the Cargo workspace")
    }
    if ($DesktopAppPresent) {
        $violations.Add("Gate 11 FAILED (DESKTOP RETIREMENT): apps/prompt2aws-desktop still exists")
    }
    if ($TauriTransportPresent -or $TauriRouteHandlersPresent -or $TauriParityTestPresent) {
        $violations.Add("Gate 11 FAILED (DESKTOP RETIREMENT): Tauri transport, route handlers, or parity test remains in frontend/web/src/api")
    }
    if ($ClientSource -match 'isTauriRuntime|__TAURI_INTERNALS__|TauriTransport|DESKTOP_IPC_UNSUPPORTED') {
        $violations.Add("Gate 11 FAILED (DESKTOP RETIREMENT): frontend API client still auto-detects or dispatches Tauri IPC")
    }
    if ($ViteConfigSource -match 'tauri-transport|tauriTransport|tauriRouteHandlers') {
        $violations.Add("Gate 11 FAILED (DESKTOP RETIREMENT): Vite still declares a Tauri transport chunk")
    }
    if (($CiYmlContent + $ReleaseYmlContent) -match 'prompt2aws-desktop|src-tauri|build-desktop-tauri|sbom-tauri|prompt2aws-tauri-app|Tauri desktop installer') {
        $violations.Add("Gate 11 FAILED (DESKTOP RETIREMENT): CI or release workflow still builds or packages Desktop/Tauri")
    }
    if ($ReadmeContent -match 'prompt2aws-desktop|Tauri v2 Desktop|four thin entrypoints') {
        $violations.Add("Gate 11 FAILED (DOCS TRUTH): README still describes Desktop as a supported entrypoint")
    }
    if ($ReadmeContent -notmatch '(?s)exactly three supported entrypoints.*Local Web Canvas.*CLI.*MCP Server') {
        $violations.Add("Gate 11 FAILED (DOCS TRUTH): README must identify exactly CLI, Local Web Canvas, and MCP Server as supported entrypoints")
    }
    if ($ContributingContent -match 'prompt2aws-desktop|src-tauri|tauriParity|Tauri Desktop') {
        $violations.Add("Gate 11 FAILED (DOCS TRUTH): CONTRIBUTING.md still requires Desktop/Tauri-specific development checks")
    }
    if ($ReleaseGuideContent -match 'apps/prompt2aws-desktop|src-tauri/Cargo.toml|sbom-tauri|TAURI_SIGNING_PRIVATE_KEY') {
        $violations.Add("Gate 11 FAILED (DOCS TRUTH): release guide still documents Desktop/Tauri artifacts or updater secrets")
    }
    return $violations.ToArray()
}

function Test-CiWorkflowParity {
    param([string]$CiYmlContent)
    $violations = New-Object System.Collections.Generic.List[string]
    if ($CiYmlContent -notmatch '(?m)^\s*run:\s*npm run lint\b|\bnpm run lint\b') {
        $violations.Add("Gate 11 FAILED (CI TRUTH): .github/workflows/ci.yml must execute 'npm run lint'")
    }
    if ($CiYmlContent -notmatch 'cargo test --workspace --all-features') {
        $violations.Add("Gate 11 FAILED (CI TRUTH): .github/workflows/ci.yml must execute 'cargo test --workspace --all-features' (covering offline/local-first tests)")
    }
    if ($CiYmlContent -notmatch 'npm run test:e2e') {
        $violations.Add("Gate 11 FAILED (CI TRUTH): .github/workflows/ci.yml must execute the Local Web Canvas browser E2E suite")
    }
    if ($CiYmlContent -match 'prompt2aws-desktop|src-tauri|Tauri v2|WebKitGTK') {
        $violations.Add("Gate 11 FAILED (CI TRUTH): .github/workflows/ci.yml still contains retired Desktop/Tauri build steps")
    }
    if ($CiYmlContent -notmatch 'cargo test -p prompt2aws-cli -p prompt2aws-mcp -p p2a-adapters') {
        $violations.Add("Gate 11 FAILED (CI TRUTH): windows-cross-check must cover CLI, MCP, and outbound adapters")
    }
    return $violations.ToArray()
}

function Test-DependencyRiskRegisterParity {
    param(
        [string]$RiskRegisterContent,
        [string]$DenyTomlContent,
        [string]$CargoLockContent
    )
    $violations = New-Object System.Collections.Generic.List[string]

    if ($RiskRegisterContent -match '(?i)src-tauri|prompt2aws-desktop|tauri-only|\btauri\b') {
        $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): docs/DEPENDENCY_RISK_REGISTER.md still references retired Desktop/Tauri crates")
    }

    $lockPackages = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($pm in [regex]::Matches($CargoLockContent, '(?m)^\[\[package\]\]\r?\nname\s*=\s*"([^"]+)"\r?\nversion\s*=\s*"([^"]+)"')) {
        [void]$lockPackages.Add("$($pm.Groups[1].Value)@$($pm.Groups[2].Value)")
    }
    if ($lockPackages.Count -eq 0) {
        $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): could not parse any [[package]] entries from Cargo.lock")
        return $violations.ToArray()
    }

    $trackedAdvisories = @(
        @{ Id = "RUSTSEC-2026-0206"; Crate = "rustybuzz"; Version = "0.20.1" },
        @{ Id = "RUSTSEC-2026-0192"; Crate = "ttf-parser"; Version = "0.25.1" }
    )
    foreach ($adv in $trackedAdvisories) {
        if ($RiskRegisterContent -notmatch [regex]::Escape($adv.Id)) {
            $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): docs/DEPENDENCY_RISK_REGISTER.md is missing tracked advisory '$($adv.Id)'")
        }
        $crateVerPattern = "$([regex]::Escape($adv.Crate))\s+$([regex]::Escape($adv.Version))"
        if ($RiskRegisterContent -notmatch $crateVerPattern) {
            $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): docs/DEPENDENCY_RISK_REGISTER.md does not document '$($adv.Crate) $($adv.Version)' for '$($adv.Id)'")
        }
        $pkgKey = "$($adv.Crate)@$($adv.Version)"
        if (-not $lockPackages.Contains($pkgKey)) {
            $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): tracked advisory '$($adv.Id)' references '$pkgKey' which no longer matches Cargo.lock; update register and verify")
        }
    }

    foreach ($reqKeyword in @('Milestones', 'Exit Criteria', 'Quarterly', 'cargo audit', 'cargo deny check', 'p2a-export --no-default-features')) {
        if ($RiskRegisterContent -notmatch [regex]::Escape($reqKeyword)) {
            $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): docs/DEPENDENCY_RISK_REGISTER.md missing required roadmap governance detail '$reqKeyword'")
        }
    }

    $ignoreMatch = [regex]::Match($DenyTomlContent, '(?ms)^\s*ignore\s*=\s*\[(.*?)\]')
    if (-not $ignoreMatch.Success) {
        $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): deny.toml must explicitly declare '[advisories] ignore = []'")
    } else {
        $ignoreBody = ([regex]::Replace($ignoreMatch.Groups[1].Value, '#[^\r\n]*', '')).Trim()
        if (-not [string]::IsNullOrWhiteSpace($ignoreBody)) {
            $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): deny.toml [advisories].ignore must be empty; found [$ignoreBody]")
        }
    }

    $skipMatch = [regex]::Match($DenyTomlContent, '(?ms)^\s*skip\s*=\s*\[(.*?)^\s*\]')
    if ($skipMatch.Success) {
        $skipBody = [regex]::Replace($skipMatch.Groups[1].Value, '#[^\r\n]*', '')
        foreach ($sm in [regex]::Matches($skipBody, 'crate\s*=\s*"([^"@]+)@([^"]+)"')) {
            $skipCrate = $sm.Groups[1].Value.Trim()
            $skipVer = $sm.Groups[2].Value.Trim()
            $skipKey = "$skipCrate@$skipVer"
            if (-not $lockPackages.Contains($skipKey)) {
                $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): deny.toml skip entry '$skipKey' is stale (not present in Cargo.lock)")
            }
            $docCratePattern = if ($skipCrate -like 'windows_*') { 'windows_\*' } else { [regex]::Escape($skipCrate) }
            if ($RiskRegisterContent -notmatch $docCratePattern -or $RiskRegisterContent -notmatch [regex]::Escape($skipVer)) {
                $violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): deny.toml skip entry '$skipKey' is not documented in docs/DEPENDENCY_RISK_REGISTER.md")
            }
        }
    }

    return $violations.ToArray()
}

if ($FunctionsOnly) {
    return
}

Push-Location $repoRoot
try {
    # Discover Rust production source files once (includes crates/*/src and the three supported apps/*/src).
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
    $rustByRel = @{}
    foreach ($f in $allRustSrcFiles) {
        $raw = Get-Content -Path $f.FullName -Raw
        if ($null -eq $raw) { $raw = "" }
        $stripped = Strip-RustNonCode $raw
        $prodLines = Get-RustProductionLines $stripped
        $prodText = ($prodLines | ForEach-Object { $_.Text }) -join "`n"
        $rel = Get-RelPath $repoRoot $f.FullName
        $entry = [PSCustomObject]@{
            RelPath   = $rel
            Raw       = $raw
            Stripped  = $stripped
            ProdLines = $prodLines
            ProdText  = $prodText
        }
        $rustCache[$f.FullName] = $entry
        $rustByRel[$rel] = $entry
    }

    # =========================================================================
    # GATE 1/11 — Resolved Dependency & Feature Allowlist (13 pure core crates + 3 inbound apps)
    # =========================================================================
    Write-Output "=== [Gate 1/11] Resolved Dependency & Feature Allowlist (three inbound apps) ==="
    $metaRaw = cargo metadata --format-version 1 --no-deps
    if ($LASTEXITCODE -ne 0) {
        throw "Gate 1 FAILED: cargo metadata exited with code $LASTEXITCODE"
    }
    $metaJson = ($metaRaw -join "`n") | ConvertFrom-Json
    $pkgMap = @{}
    foreach ($p in $metaJson.packages) {
        $pkgMap[$p.name] = $p
    }

    $pureCrates = $script:PureCoreCrates
    $forbiddenInPure = $script:ForbiddenInPureCrates
    $pureResolvedAllowlist = $script:PureResolvedPackageAllowlist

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
        $g1Violations = @(Test-PureCoreTreeGraph -CrateName $crateName -TreeLines $treeLines -PureResolvedAllowlist $pureResolvedAllowlist -ForbiddenInPure $forbiddenInPure)
        if ($g1Violations.Count -gt 0) {
            throw ($g1Violations -join "`n")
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

    # The three supported inbound apps MUST NOT depend on outer/domain-bypass crates
    $forbiddenInInbound = @("p2a-adapters", "p2a-persistence", "p2a-security", "ureq", "p2a-simulation", "p2a-iac")
    $inboundApps = @("prompt2aws-server", "prompt2aws-cli", "prompt2aws-mcp")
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

    $retiredDesktopPkg = $pkgMap["prompt2aws-desktop"]
    if ($retiredDesktopPkg) {
        throw "Gate 1 FAILED (DESKTOP RETIREMENT): prompt2aws-desktop must not remain in the Cargo workspace"
    }

    # Gate 1A (Gates 4.0): Ban std::time::Instant / SystemTime::now in all 13 pure core crates.
    $g1PurityViolations = New-Object System.Collections.Generic.List[string]
    foreach ($f in $allRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($pureCrate in $pureCrates) {
            if ($entry.RelPath.StartsWith("crates/$pureCrate/src/")) {
                foreach ($v in (Test-PureCoreNoClockLeak -RelPath $entry.RelPath -ProdLines $entry.ProdLines)) {
                    $g1PurityViolations.Add($v)
                }
                break
            }
        }
    }

    # Gate 1B (Gates 4.0): Embedded deterministic font must be default in crates/p2a-export/src/png.rs (ADR-022).
    $pngRel = "crates/p2a-export/src/png.rs"
    if (-not $rustByRel[$pngRel]) {
        $g1PurityViolations.Add("${pngRel}: missing PNG export module")
    } else {
        foreach ($v in (Test-PngDeterministicFontDefault -RelPath $pngRel -ProdText $rustByRel[$pngRel].ProdText)) {
            $g1PurityViolations.Add($v)
        }
    }

    # Gate 1C (Gates 4.0): Internal DAG inside crates/p2a-adapters/src/ (no ai <-> cloud cycle).
    foreach ($f in $allRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        if ($entry.RelPath.StartsWith("crates/p2a-adapters/src/ai/") -or $entry.RelPath.StartsWith("crates/p2a-adapters/src/cloud/")) {
            foreach ($v in (Test-AdaptersInternalDag -RelPath $entry.RelPath -ProdLines $entry.ProdLines)) {
                $g1PurityViolations.Add($v)
            }
        }
    }

    # Gate 1D (Gates 4.0): p2a-infrastructure/Cargo.toml must stay thin (zero ureq, reqwest, or p2a-catalog/archive).
    $infraCargoPath = "crates/p2a-infrastructure/Cargo.toml"
    if (-not (Test-Path $infraCargoPath)) {
        $g1PurityViolations.Add("${infraCargoPath}: missing p2a-infrastructure Cargo.toml")
    } else {
        foreach ($v in (Test-InfraManifestThin -CargoTomlContent (Get-Content -Path $infraCargoPath -Raw))) {
            $g1PurityViolations.Add($v)
        }
    }

    # Gate 1E (Gates 4.0): getrandom calls forbidden outside crates/p2a-security/src/ in production src/.
    foreach ($f in $allRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($v in (Test-GetrandomBoundary -RelPath $entry.RelPath -ProdLines $entry.ProdLines)) {
            $g1PurityViolations.Add($v)
        }
    }

    if ($g1PurityViolations.Count -gt 0) {
        throw ("Gate 1 FAILED (GATES 4.0 PURITY / DAG / FONT / ENTROPY):`n" + ($g1PurityViolations -join "`n"))
    }
    Write-Output "PASS [Gate 1/11]: 13 pure core crates ($($pureResolvedAllowlist.Count)-pkg allowlist, zero clock/getrandom leaks), deterministic PNG font default, acyclic p2a-adapters DAG, thin p2a-infrastructure manifest, and 3 inbound apps verified."

    # =========================================================================
    # GATE 2/11 — Single Composition Root & Narrow AppServices Boundary Guard
    # =========================================================================
    Write-Output "=== [Gate 2/11] Single Composition Root & Narrow AppServices Boundary Guard ==="
    $compositionRootAllowlist = @(
        "apps/prompt2aws-server/src/main.rs",
        "apps/prompt2aws-cli/src/composition.rs",
        "apps/prompt2aws-mcp/src/main.rs"
    )
    $g2Violations = New-Object System.Collections.Generic.List[string]
    foreach ($f in $appRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($v in (Test-InboundAppBoundary -RelPath $entry.RelPath -ProdLines $entry.ProdLines -ProdText $entry.ProdText -CompositionRootAllowlist $compositionRootAllowlist)) {
            $g2Violations.Add($v)
        }
    }
    $wiringRel = "crates/p2a-application/src/app_services/wiring.rs"
    $facadesModRel = "crates/p2a-application/src/facades/mod.rs"
    $facadeAccessorsRel = "crates/p2a-application/src/app_services/facade_accessors.rs"
    $wiringEntry = $rustByRel[$wiringRel]
    $facadesModEntry = $rustByRel[$facadesModRel]
    $facadeAccessorsEntry = $rustByRel[$facadeAccessorsRel]
    if (-not $wiringEntry) {
        $g2Violations.Add("${wiringRel}: missing AppServices wiring module")
    } elseif (-not $facadesModEntry) {
        $g2Violations.Add("${facadesModRel}: missing AppServices domain facades module")
    } elseif (-not $facadeAccessorsEntry) {
        $g2Violations.Add("${facadeAccessorsRel}: missing AppServices facade accessors module")
    } else {
        foreach ($v in (Test-AppServicesFacades `
            -WiringRelPath $wiringRel `
            -WiringProdText $wiringEntry.ProdText `
            -FacadesModProdText $facadesModEntry.ProdText `
            -FacadeAccessorsProdText $facadeAccessorsEntry.ProdText)) {
            $g2Violations.Add($v)
        }
    }
    $infraSrcFiles = @($allRustSrcFiles | Where-Object {
        (Get-RelPath $repoRoot $_.FullName).StartsWith("crates/p2a-infrastructure/src/")
    })
    foreach ($f in $infraSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($pl in $entry.ProdLines) {
            if ($pl.Text -match '\bpub\s+use\s+p2a_adapters\b') {
                $g2Violations.Add("$($entry.RelPath):$($pl.LineNumber): forbidden 'pub use p2a_adapters' re-export in p2a-infrastructure")
            }
        }
    }
    if ($g2Violations.Count -gt 0) {
        throw ("Gate 2 FAILED (COMPOSITION ROOT VIOLATION):`n" + ($g2Violations -join "`n"))
    }
    Write-Output "PASS [Gate 2/11]: Single Composition Root & narrow AppServices boundary (zero raw port accesses) enforced across $($appRustSrcFiles.Count) app files and $($infraSrcFiles.Count) infrastructure files."

    # =========================================================================
    # GATE 3/11 — Production Panic/Unsafe Hygiene (Brace-Tracked across workspace apps)
    # =========================================================================
    Write-Output "=== [Gate 3/11] Production Panic/Unsafe Hygiene (Brace-Tracked) ==="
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
    Write-Output "PASS [Gate 3/11]: Zero .unwrap()/.expect()/panic!/todo!/unimplemented!/unreachable!/unsafe across $($allRustSrcFiles.Count) production Rust files (brace-tracked)."

    # =========================================================================
    # GATE 4/11 — Mutation, Limits/Validator & Port Conformance Contract
    # =========================================================================
    Write-Output "=== [Gate 4/11] Mutation, Limits/Validator & Port Conformance Contract ==="
    $g4Violations = New-Object System.Collections.Generic.List[string]

    # 4A. Zero direct SQL, concrete repo, or unapproved FS mutation in inbound apps & entrypoints.
    foreach ($f in $appRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        foreach ($v in (Test-InboundMutationEntrypoint -RelPath $entry.RelPath -RawSource $entry.Raw -ProdLines $entry.ProdLines -ProdText $entry.ProdText)) {
            $g4Violations.Add($v)
        }
    }

    # 4B. Whole-document save, import/replace, page mutations & SQLite prepare_document enforce limits + validator.
    $wsModRel = "crates/p2a-application/src/workspace_service/mod.rs"
    $wsSaveRel = "crates/p2a-application/src/workspace_service/save_replace.rs"
    $wsImportRel = "crates/p2a-application/src/workspace_service/import_replace.rs"
    $wsPagesRel = "crates/p2a-application/src/workspace_service/pages.rs"
    $sqliteModRel = "crates/p2a-persistence/src/sqlite/mod.rs"

    if (-not $rustByRel[$wsModRel] -or -not $rustByRel[$wsSaveRel]) {
        $g4Violations.Add("Gate 4: missing workspace_service/mod.rs or save_replace.rs")
    } else {
        $saveDocBody = Get-RustFunctionBody -ProdText $rustByRel[$wsModRel].ProdText -FnName "save_document"
        if ($null -eq $saveDocBody) {
            $g4Violations.Add("${wsModRel}: missing DocumentLifecycleService::save_document")
        } elseif ($saveDocBody -match '\bsave_document_validated\b') {
            foreach ($v in (Test-RustFunctionRequiredCalls -RelPath $wsSaveRel -ProdText $rustByRel[$wsSaveRel].ProdText -FnName "save_document_validated" -RequiredPatterns @('\bcheck_document_limits\b', '\bArchitectureValidator\b'))) {
                $g4Violations.Add($v)
            }
        } else {
            foreach ($v in (Test-RustFunctionRequiredCalls -RelPath $wsModRel -ProdText $rustByRel[$wsModRel].ProdText -FnName "save_document" -RequiredPatterns @('\bcheck_document_limits\b', '\bArchitectureValidator\b'))) {
                $g4Violations.Add($v)
            }
        }
    }

    if (-not $rustByRel[$wsImportRel]) {
        $g4Violations.Add("Gate 4: missing $wsImportRel")
    } else {
        foreach ($v in (Test-RustFunctionRequiredCalls -RelPath $wsImportRel -ProdText $rustByRel[$wsImportRel].ProdText -FnName "import_or_replace_document" -RequiredPatterns @('\bcheck_document_limits\b', '\bArchitectureValidator\b'))) {
            $g4Violations.Add($v)
        }
    }

    if (-not $rustByRel[$wsPagesRel]) {
        $g4Violations.Add("Gate 4: missing $wsPagesRel")
    } else {
        foreach ($fn in @("add_page", "rename_page", "delete_page")) {
            foreach ($v in (Test-RustFunctionRequiredCalls -RelPath $wsPagesRel -ProdText $rustByRel[$wsPagesRel].ProdText -FnName $fn -RequiredPatterns @('\bcommit_page_mutation\b'))) {
                $g4Violations.Add($v)
            }
        }
        foreach ($v in (Test-RustFunctionRequiredCalls -RelPath $wsPagesRel -ProdText $rustByRel[$wsPagesRel].ProdText -FnName "commit_page_mutation" -RequiredPatterns @('\bcheck_document_limits\b'))) {
            $g4Violations.Add($v)
        }
    }

    if (-not $rustByRel[$sqliteModRel]) {
        $g4Violations.Add("Gate 4: missing $sqliteModRel")
    } else {
        foreach ($v in (Test-RustFunctionRequiredCalls -RelPath $sqliteModRel -ProdText $rustByRel[$sqliteModRel].ProdText -FnName "prepare_document" -RequiredPatterns @('\bcheck_document_limits\b'))) {
            $g4Violations.Add($v)
        }
    }

    # 4C. Zero silent-downgrade default bodies on required p2a-ports methods.
    $portContracts = @(
        @{
            RelPath = "crates/p2a-ports/src/persistence_iac.rs"
            Methods = @("write_iac_files_atomic")
        },
        @{
            RelPath = "crates/p2a-ports/src/model_profile.rs"
            Methods = @(
                "save_profile_with_clear",
                "persistent_storage_mode",
                "get_session_provider_secret",
                "set_session_provider_secret",
                "delete_session_provider_secret",
                "get_openai_compatible_base_url",
                "set_openai_compatible_base_url"
            )
        },
        @{
            RelPath = "crates/p2a-ports/src/persistence.rs"
            Methods = @(
                "commit_atomic",
                "delete_document_with_receipt_atomic",
                "apply_history_cursor_transition_atomic",
                "get_history_cursor"
            )
        },
        @{
            RelPath = "crates/p2a-ports/src/persistence_runs.rs"
            Methods = @(
                "save_proposal",
                "get_proposal",
                "transition_run_cas",
                "query_proposals_paged",
                "list_proposal_sync_summaries_paged",
                "get_terminal_receipt",
                "purge_expired_with_retention"
            )
        }
    )
    $checkedPortMethods = 0
    foreach ($pc in $portContracts) {
        $entry = $rustByRel[$pc.RelPath]
        if (-not $entry) {
            $g4Violations.Add("Gate 4: missing port file '$($pc.RelPath)'")
            continue
        }
        $checkedPortMethods += $pc.Methods.Count
        foreach ($v in (Test-PortMethodsNoDefaultBody -RelPath $pc.RelPath -ProdText $entry.ProdText -RequiredMethods $pc.Methods)) {
            $g4Violations.Add($v)
        }
    }

    # 4D. Server HTTP GET handlers remain strictly read-only (zero persistence/proposal/FS mutations).
    $serverProdTextByRel = @{}
    foreach ($f in $appRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        if ($entry.RelPath.StartsWith("apps/prompt2aws-server/src/")) {
            $serverProdTextByRel[$entry.RelPath] = $entry.ProdText
        }
    }
    foreach ($v in (Test-ServerGetHandlersReadOnly -ServerProdTextByRel $serverProdTextByRel)) {
        $g4Violations.Add($v)
    }

    if ($g4Violations.Count -gt 0) {
        throw ("Gate 4 FAILED (MUTATION / PORT CONFORMANCE VIOLATION):`n" + ($g4Violations -join "`n"))
    }
    Write-Output "PASS [Gate 4/11]: Mutation limits/validator, zero direct SQL/FS across 100% of server/MCP/CLI entrypoints, read-only GET handlers, and $checkedPortMethods required p2a-ports methods verified."

    # =========================================================================
    # GATE 5/11 — Shell / Subprocess Execution Boundary
    # =========================================================================
    Write-Output "=== [Gate 5/11] Shell / Subprocess Execution Boundary ==="
    $subprocessAllowlist = @(
        "crates/p2a-adapters/src/iac_sandbox.rs",
        "apps/prompt2aws-cli/src/browser_launch.rs"
    )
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
    Write-Output "PASS [Gate 5/11]: Subprocess execution strictly confined to crates/p2a-adapters/src/iac_sandbox.rs."

    # =========================================================================
    # GATE 6/11 — Typed Error Boundary & Argument-Count Hygiene Guard
    # =========================================================================
    Write-Output "=== [Gate 6/11] Typed Error Boundary & Argument-Count Hygiene Guard ==="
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
    $allProdTextByRel = @{}
    foreach ($f in $allRustSrcFiles) {
        $entry = $rustCache[$f.FullName]
        $allProdTextByRel[$entry.RelPath] = $entry.ProdText
    }
    $tooManyArgsBudget = Test-TooManyArgumentsBudget -ProdTextByRel $allProdTextByRel -MaxAllowed 5
    if (-not $tooManyArgsBudget.Passed) {
        $g6Violations += "Gate 6 FAILED (TOO_MANY_ARGUMENTS > $($tooManyArgsBudget.MaxAllowed)): found $($tooManyArgsBudget.Count) #[allow(clippy::too_many_arguments)] attributes across crates/*/src and apps/*/src:`n" + ($tooManyArgsBudget.Hits -join "`n")
    }
    if ($g6Violations.Count -gt 0) {
        throw ("Gate 6 FAILED (TYPED ERROR / ARGUMENT BUDGET):`n" + ($g6Violations -join "`n"))
    }
    Write-Output "PASS [Gate 6/11]: Zero 'pub fn ... -> Result<..., String>' across $($crateRustSrcFiles.Count) crate files and $($tooManyArgsBudget.Count)/$($tooManyArgsBudget.MaxAllowed) #[allow(clippy::too_many_arguments)] across $($allRustSrcFiles.Count) Rust src files."

    # =========================================================================
    # GATE 7/11 — Legacy Naming Hygiene (Full Repo Scope)
    # =========================================================================
    Write-Output "=== [Gate 7/11] Legacy Naming Hygiene (Full Repo Scope) ==="
    $g7Files = New-Object System.Collections.Generic.List[string]
    $g7Files.Add((Join-Path $repoRoot "Cargo.toml"))
    foreach ($toml in (Get-ChildItem -Path crates, apps -Recurse -Filter Cargo.toml | Where-Object { (Get-RelPath $repoRoot $_.FullName) -notmatch '(^|/)target/' })) {
        $g7Files.Add($toml.FullName)
    }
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
    Write-Output "PASS [Gate 7/11]: Zero legacy archflow/openarchflow identifiers across $($g7Files.Count) repo files."

    # =========================================================================
    # GATE 8/11 — Frontend Security & Core-Boundary Guard
    # =========================================================================
    Write-Output "=== [Gate 8/11] Frontend Security & Core-Boundary Guard ==="
    $g8Files = New-Object System.Collections.Generic.List[object]
    if (Test-Path $feWebSrc) {
        foreach ($f in (Get-ChildItem -Path $feWebSrc -Recurse -File | Where-Object {
            ($_.Extension -eq ".ts" -or $_.Extension -eq ".tsx") -and $_.Name -notmatch '\.(test|spec)\.tsx?$'
        })) {
            $g8Files.Add($f)
        }
    }
    $g8Pattern = '\blocalStorage\b|\bsessionStorage\b|\bdocument\.cookie\b|\bindexedDB\b|\bdangerouslySetInnerHTML\b|\.innerHTML\b|\bCONTAINER_ALLOWED_PARENTS\b|\bplanVisualHierarchySync\b|\bcollectUnpinnedLayoutAnchors\b|\bisHttpCapable\b'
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
            if ($rel -eq "frontend/web/src/api/sseClient.ts" -and $lines[$i] -cmatch '\.dispose\s*(?:\?\.)?\s*\(') {
                $g8Violations += "${rel}:$($i + 1): forbidden transport.dispose() in sseClient.ts: $($lines[$i].Trim())"
            }
            if ($rel -eq "frontend/web/src/hooks/useWorkbenchState.ts" -and $lines[$i] -cmatch '\bcbRef\b') {
                $g8Violations += "${rel}:$($i + 1): forbidden circular cbRef in useWorkbenchState.ts: $($lines[$i].Trim())"
            }
            if ($rel.StartsWith("frontend/web/src/hooks/") -and $lines[$i] -cmatch '\bdocument_revision\s*(?:\+|-|\+\+|--|\+=|-=)') {
                $g8Violations += "${rel}:$($i + 1): forbidden client-side document_revision arithmetic in hooks/: $($lines[$i].Trim())"
            }
        }
    }
    $feLintScript = Join-Path (Join-Path (Join-Path "frontend" "web") "scripts") "lint.mjs"
    $feTsPkg = Join-Path (Join-Path (Join-Path "frontend" "web") "node_modules") "typescript"
    $nodeCmdForLint = Get-Command node -ErrorAction SilentlyContinue
    if ($nodeCmdForLint -and (Test-Path $feLintScript) -and (Test-Path $feTsPkg)) {
        $lintOut = & node $feLintScript 2>&1
        if ($LASTEXITCODE -ne 0) {
            $g8Violations += ($lintOut -join "`n")
        }
    }
    if ($g8Violations.Count -gt 0) {
        throw ("Gate 8 FAILED (FRONTEND SECURITY / CORE-BOUNDARY VIOLATION):`n" + ($g8Violations -join "`n"))
    }
    Write-Output "PASS [Gate 8/11]: Zero browser storage, unsafe DOM, duplicated AWS core rules, sseClient dispose, isHttpCapable, client revision math, duplicate registry types, or cbRef across $($g8Files.Count) frontend files."

    # =========================================================================
    # GATE 9/11 — Structural Size Guard (Anti-God-File)
    # =========================================================================
    Write-Output "=== [Gate 9/11] Structural Size Guard (Anti-God-File: soft >450, hard >600 LOC) ==="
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
    $g9RelPaths = New-Object System.Collections.Generic.List[string]
    $maxLoc = 0
    $maxLocFile = ""
    foreach ($f in $g9Files) {
        $lineCount = @(Get-Content -Path $f.FullName).Count
        $rel = Get-RelPath $repoRoot $f.FullName
        $g9RelPaths.Add($rel)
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
    foreach ($v in (Test-NoForbiddenUtilNames -CandidateRelPaths $g9RelPaths.ToArray())) {
        $g9HardViolations += $v
    }
    $g9SubDirs = @(Get-ChildItem -Path crates, apps, $feWebSrc -Directory -Recurse -ErrorAction SilentlyContinue | Where-Object {
        (Get-RelPath $repoRoot $_.FullName) -notmatch '(^|/)target(/|$)|(^|/)node_modules(/|$)'
    } | ForEach-Object { Get-RelPath $repoRoot $_.FullName })
    foreach ($v in (Test-NoForbiddenUtilNames -CandidateRelPaths $g9SubDirs)) {
        if ($g9HardViolations -notcontains $v) { $g9HardViolations += $v }
    }
    if ($g9SoftWarnings.Count -gt 0) {
        Write-Output "WARN [Gate 9/11]: $($g9SoftWarnings.Count) file(s) between $($softLocLimit + 1)-$hardLocLimit LOC (soft threshold):"
        foreach ($w in ($g9SoftWarnings | Sort-Object)) {
            Write-Output "  - $w"
        }
    }
    if ($g9HardViolations.Count -gt 0) {
        throw ("Gate 9 FAILED (GOD-FILE / FORBIDDEN UTIL VIOLATION):`n" + ($g9HardViolations -join "`n"))
    }
    Write-Output "PASS [Gate 9/11]: All $($g9Files.Count) production files <= $hardLocLimit LOC (largest: $maxLocFile at $maxLoc LOC) and zero utils/common/misc directories/files."

    # =========================================================================
    # GATE 10/11 — Bundle Budget & Vendor Allowlist Guard
    # =========================================================================
    Write-Output "=== [Gate 10/11] Bundle Budget & Vendor Allowlist Guard ==="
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
        Write-Output "PASS [Gate 10/11]: Strict vendor-chunk allowlist and live dist/ bundle budget verified."
    } else {
        Write-Output "INFO [Gate 10/11]: frontend/web/dist/assets not built yet in this job; verified check-bundle-budget.mjs strict vendor allowlist."
        Write-Output "PASS [Gate 10/11]: Bundle budget policy & vendor allowlist verified."
    }

    # =========================================================================
    # GATE 11/11 — Cross-Entrypoint Parity & Release/Docs Truth
    # =========================================================================
    Write-Output "=== [Gate 11/11] Cross-Entrypoint Parity & Release/Docs Truth ==="
    $g11Violations = New-Object System.Collections.Generic.List[string]

    # 11A. SampleId & SampleDropdown.tsx parity against CANONICAL_SAMPLE_KEYS.
    $sampleTemplatesPath = "crates/p2a-application/src/sample_templates.rs"
    $tsDocTypesPath = "frontend/web/src/api/types/document.ts"
    $tsSampleDropdownPath = "frontend/web/src/components/toolbar/SampleDropdown.tsx"
    foreach ($reqPath in @($sampleTemplatesPath, $tsDocTypesPath, $tsSampleDropdownPath)) {
        if (-not (Test-Path $reqPath)) {
            $g11Violations.Add("Gate 11 FAILED (SAMPLE PARITY): missing required file '$reqPath'")
        }
    }
    if ((Test-Path $sampleTemplatesPath) -and (Test-Path $tsDocTypesPath) -and (Test-Path $tsSampleDropdownPath)) {
        foreach ($v in (Test-SampleRegistryParity `
            -RustSampleTemplatesSrc (Get-Content -Path $sampleTemplatesPath -Raw) `
            -TsDocumentTypesSrc (Get-Content -Path $tsDocTypesPath -Raw) `
            -TsSampleDropdownSrc (Get-Content -Path $tsSampleDropdownPath -Raw))) {
            $g11Violations.Add($v)
        }
    }

    # 11B. Contract-derived release manifest check & release.yml truth.
    $manifestScriptPath = Join-Path $PSScriptRoot "generate-release-manifest.ps1"
    $releaseYmlPath = ".github/workflows/release.yml"
    if (-not (Test-Path $manifestScriptPath)) {
        $g11Violations.Add("Gate 11 FAILED (RELEASE TRUTH): missing '$manifestScriptPath'")
    } else {
        $manifestOut = & $manifestScriptPath -CheckOnly
        if ($LASTEXITCODE -ne 0) {
            $g11Violations.Add("Gate 11 FAILED (RELEASE TRUTH): generate-release-manifest.ps1 -CheckOnly exited with code $LASTEXITCODE")
        } else {
            try {
                $manifestObj = ($manifestOut -join "`n") | ConvertFrom-Json
                if ([int]$manifestObj.db_migration_version -le 0 -or [int]$manifestObj.mcp_tools_count -le 0) {
                    $g11Violations.Add("Gate 11 FAILED (RELEASE TRUTH): manifest CheckOnly returned invalid counts")
                }
            } catch {
                $g11Violations.Add("Gate 11 FAILED (RELEASE TRUTH): generate-release-manifest.ps1 -CheckOnly emitted invalid JSON: $($_.Exception.Message)")
            }
        }
    }
    if (-not (Test-Path $releaseYmlPath)) {
        $g11Violations.Add("Gate 11 FAILED (RELEASE TRUTH): missing '$releaseYmlPath'")
    } elseif (Test-Path $manifestScriptPath) {
        foreach ($v in (Test-ReleaseWorkflowTruth `
            -ReleaseYmlContent (Get-Content -Path $releaseYmlPath -Raw) `
            -ManifestGeneratorContent (Get-Content -Path $manifestScriptPath -Raw))) {
            $g11Violations.Add($v)
        }
    }

    # 11C. Embedded catalog SHA-256 content_hash check.
    $embeddedCatalogPath = "crates/p2a-catalog/data/catalog.generated.sample.json"
    if (-not (Test-Path $embeddedCatalogPath)) {
        $g11Violations.Add("Gate 11 FAILED (CATALOG DIGEST): missing '$embeddedCatalogPath'")
    } else {
        foreach ($v in (Test-EmbeddedCatalogDigest -CatalogJsonContent (Get-Content -Path $embeddedCatalogPath -Raw))) {
            $g11Violations.Add($v)
        }
    }

    # 11D. Retired Desktop/Tauri surface stays absent; exactly three inbound apps remain.
    $ciYmlPath = ".github/workflows/ci.yml"
    $workspacePackageNames = @($metaJson.packages | ForEach-Object { $_.name })
    $desktopPaths = @(
        "apps/prompt2aws-desktop",
        "frontend/web/src/api/tauriTransport.ts",
        "frontend/web/src/api/tauriRouteHandlers.ts",
        "frontend/web/src/api/tauriParity.test.ts",
        "frontend/web/src/api/tauriTransport.test.ts"
    )
    $desktopAppPresent = Test-Path $desktopPaths[0]
    $tauriTransportPresent = Test-Path $desktopPaths[1]
    $tauriRouteHandlersPresent = Test-Path $desktopPaths[2]
    $tauriParityTestPresent = (Test-Path $desktopPaths[3]) -or (Test-Path $desktopPaths[4])
    $clientPath = "frontend/web/src/api/client.ts"
    $vitePath = "frontend/web/vite.config.ts"
    $readmePath = "README.md"
    $contributingPath = "CONTRIBUTING.md"
    $releaseGuidePath = "docs/RELEASE_SECURITY_AND_RECOVERY.md"
    foreach ($requiredPath in @($clientPath, $vitePath, $readmePath, $contributingPath, $releaseGuidePath)) {
        if (-not (Test-Path $requiredPath)) {
            $g11Violations.Add("Gate 11 FAILED (DESKTOP RETIREMENT): required current-state file missing '$requiredPath'")
        }
    }
    if ((Test-Path $clientPath) -and (Test-Path $vitePath) -and (Test-Path $readmePath) -and (Test-Path $contributingPath) -and (Test-Path $releaseGuidePath) -and (Test-Path $ciYmlPath) -and (Test-Path $releaseYmlPath)) {
        foreach ($v in (Test-DesktopRetired `
            -WorkspacePackageNames $workspacePackageNames `
            -DesktopAppPresent $desktopAppPresent `
            -TauriTransportPresent $tauriTransportPresent `
            -TauriRouteHandlersPresent $tauriRouteHandlersPresent `
            -TauriParityTestPresent $tauriParityTestPresent `
            -ClientSource (Get-Content -Path $clientPath -Raw) `
            -ViteConfigSource (Get-Content -Path $vitePath -Raw) `
            -CiYmlContent (Get-Content -Path $ciYmlPath -Raw) `
            -ReleaseYmlContent (Get-Content -Path $releaseYmlPath -Raw) `
            -ReadmeContent (Get-Content -Path $readmePath -Raw) `
            -ContributingContent (Get-Content -Path $contributingPath -Raw) `
            -ReleaseGuideContent (Get-Content -Path $releaseGuidePath -Raw))) {
            $g11Violations.Add($v)
        }
    }

    # 11E. CI workflow lint, browser E2E, Windows CLI/MCP/adapter checks, and offline/local-first tests.
    if (-not (Test-Path $ciYmlPath)) {
        $g11Violations.Add("Gate 11 FAILED (CI TRUTH): missing '$ciYmlPath'")
    } else {
        foreach ($v in (Test-CiWorkflowParity -CiYmlContent (Get-Content -Path $ciYmlPath -Raw))) {
            $g11Violations.Add($v)
        }
    }
    foreach ($offlineTest in @(
        "crates/p2a-infrastructure/tests/offline_denied_egress_tests.rs",
        "apps/prompt2aws-server/tests/offline_local_first_tests.rs"
    )) {
        if (-not (Test-Path $offlineTest)) {
            $g11Violations.Add("Gate 11 FAILED (CI TRUTH): missing offline/local-first test suite '$offlineTest'")
        }
    }

    # 11F. Dependency risk register advisory roadmap & deny.toml skip <-> Cargo.lock parity.
    $riskRegisterPath = "docs/DEPENDENCY_RISK_REGISTER.md"
    $denyTomlPath = "deny.toml"
    $cargoLockPath = "Cargo.lock"
    foreach ($depDocPath in @($riskRegisterPath, $denyTomlPath, $cargoLockPath)) {
        if (-not (Test-Path $depDocPath)) {
            $g11Violations.Add("Gate 11 FAILED (DEPENDENCY REGISTER): missing required file '$depDocPath'")
        }
    }
    if ((Test-Path $riskRegisterPath) -and (Test-Path $denyTomlPath) -and (Test-Path $cargoLockPath)) {
        foreach ($v in (Test-DependencyRiskRegisterParity `
            -RiskRegisterContent (Get-Content -Path $riskRegisterPath -Raw) `
            -DenyTomlContent (Get-Content -Path $denyTomlPath -Raw) `
            -CargoLockContent (Get-Content -Path $cargoLockPath -Raw))) {
            $g11Violations.Add($v)
        }
    }

    # 11G. Zero hardcoded "service:..." / "resource:..." catalog strings in crates/p2a-adapters/src/**.
    $adapterSrcEntries = @($allRustSrcFiles | Where-Object {
        (Get-RelPath $repoRoot $_.FullName).StartsWith("crates/p2a-adapters/src/")
    } | ForEach-Object { $rustCache[$_.FullName] })
    foreach ($v in (Test-AdaptersNoHardcodedCatalogIds -AdapterEntries $adapterSrcEntries)) {
        $g11Violations.Add($v)
    }

    # 11H. .cargo/audit.toml ignored advisories must match active crates in Cargo.lock (zero stale ignores).
    $auditTomlPath = ".cargo/audit.toml"
    if (-not (Test-Path $auditTomlPath)) {
        $g11Violations.Add("Gate 11 FAILED (AUDIT TOML): missing '$auditTomlPath'")
    } elseif ((Test-Path $riskRegisterPath) -and (Test-Path $cargoLockPath)) {
        foreach ($v in (Test-CargoAuditTomlParity `
            -AuditTomlContent (Get-Content -Path $auditTomlPath -Raw) `
            -RiskRegisterContent (Get-Content -Path $riskRegisterPath -Raw) `
            -CargoLockContent (Get-Content -Path $cargoLockPath -Raw))) {
            $g11Violations.Add($v)
        }
    }

    # 11I. SSOT parity checks for aws_live_capabilities(), MCP_TOOL_REGISTRY, and CLI HELP_COMMAND_GROUPS.
    $awsCapsPath = "crates/p2a-adapters/src/cloud/capabilities.rs"
    $awsDiscPath = "crates/p2a-adapters/src/cloud/aws_live/discovery.rs"
    $awsActPath = "crates/p2a-adapters/src/cloud/aws_live/actions.rs"
    $mcpToolsModPath = "apps/prompt2aws-mcp/src/tools/mod.rs"
    $mcpProfilesPath = "apps/prompt2aws-mcp/src/tools/profiles.rs"
    $mcpRegTestsPath = "apps/prompt2aws-mcp/src/tools/registry_tests.rs"
    $cliMainPath = "apps/prompt2aws-cli/src/main.rs"
    $ssotPaths = @($awsCapsPath, $awsDiscPath, $awsActPath, $mcpToolsModPath, $mcpProfilesPath, $mcpRegTestsPath, $cliMainPath)
    $missingSsot = @($ssotPaths | Where-Object { -not (Test-Path $_) })
    if ($missingSsot.Count -gt 0) {
        foreach ($mp in $missingSsot) {
            $g11Violations.Add("Gate 11 FAILED (SSOT PARITY): missing required SSOT file '$mp'")
        }
    } else {
        foreach ($v in (Test-SsotRegistryParity `
            -AwsCapsSrc (Get-Content -Path $awsCapsPath -Raw) `
            -AwsDiscoverySrc (Get-Content -Path $awsDiscPath -Raw) `
            -AwsActionsSrc (Get-Content -Path $awsActPath -Raw) `
            -McpToolsModSrc (Get-Content -Path $mcpToolsModPath -Raw) `
            -McpProfilesSrc (Get-Content -Path $mcpProfilesPath -Raw) `
            -McpRegistryTestsSrc (Get-Content -Path $mcpRegTestsPath -Raw) `
            -CliMainSrc (Get-Content -Path $cliMainPath -Raw))) {
            $g11Violations.Add($v)
        }
    }

    # 11J. Well-Architected authority.rs <-> registry.rs 100% parity & official AWS docs URL guard.
    $waRegistryPath = "crates/p2a-well-architected/src/rules/registry.rs"
    $waAuthorityPath = "crates/p2a-well-architected/src/rules/authority.rs"
    $waRulesDir = "crates/p2a-well-architected/src/rules"
    foreach ($waReq in @($waRegistryPath, $waAuthorityPath)) {
        if (-not (Test-Path $waReq)) {
            $g11Violations.Add("Gate 11 FAILED (WA AUTHORITY PARITY): missing required file '$waReq'")
        }
    }
    if ((Test-Path $waRegistryPath) -and (Test-Path $waAuthorityPath) -and (Test-Path $waRulesDir)) {
        $waRuleImplSources = @(Get-ChildItem -Path $waRulesDir -Recurse -Filter "*.rs" -File | ForEach-Object {
            Get-Content -Path $_.FullName -Raw
        })
        foreach ($v in (Test-WellArchitectedAuthorityParity `
            -RegistrySrc (Get-Content -Path $waRegistryPath -Raw) `
            -AuthoritySrc (Get-Content -Path $waAuthorityPath -Raw) `
            -RuleImplSources $waRuleImplSources)) {
            $g11Violations.Add($v)
        }
    }

    if ($g11Violations.Count -gt 0) {
        throw ("Gate 11 FAILED (CROSS-ENTRYPOINT PARITY / RELEASE TRUTH):`n" + ($g11Violations -join "`n"))
    }
    Write-Output "PASS [Gate 11/11]: SampleId/SampleDropdown parity, release manifest & SBOM truth, catalog SHA-256, three-entrypoint Desktop retirement, zero adapter catalog IDs, audit.toml<->Cargo.lock parity, SSOT registries, WA authority parity, and risk register verified."

    Write-Output "ALL_ARCHITECTURE_GATES_PASSED (11/11)"
} finally {
    Pop-Location
}
