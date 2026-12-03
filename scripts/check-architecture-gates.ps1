# Automated Hexagonal Dependency Direction & Static Security Gate (Refactor R2)
# Cross-platform (Windows PowerShell 5.1+, PowerShell 7 / pwsh on Linux & macOS).
# Fails with non-zero exit code if any architecture invariant is violated.
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    Write-Output "=== [Gate 1/6] Cargo Metadata Dependency Direction Check ==="
    $metaJson = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    $pkgMap = @{}
    foreach ($p in $metaJson.packages) {
        $pkgMap[$p.name] = $p
    }

    $pureCrates = @(
        "p2a-schema", "p2a-catalog", "p2a-validator", "p2a-layout",
        "p2a-export", "p2a-iac", "p2a-well-architected", "p2a-drift",
        "p2a-simulation", "p2a-ports", "p2a-security", "p2a-ai",
        "p2a-application", "p2a-wasm"
    )
    $forbiddenInPure = @("tokio", "axum", "rusqlite", "reqwest", "ureq", "p2a-adapters", "p2a-persistence", "p2a-infrastructure")

    foreach ($crateName in $pureCrates) {
        $pkg = $pkgMap[$crateName]
        if (-not $pkg) {
            throw "Expected workspace crate '$crateName' not found in cargo metadata"
        }
        foreach ($dep in $pkg.dependencies) {
            if ($dep.kind -eq "dev") { continue }
            if ($forbiddenInPure -contains $dep.name -or $dep.name -like "aws-sdk-*") {
                throw "HEXAGONAL VIOLATION: Pure crate '$crateName' depends on forbidden runtime/adapter dependency '$($dep.name)'"
            }
        }
    }

    # R2.5: p2a-layout workspace dependency MUST only be p2a-schema
    $layoutPkg = $pkgMap["p2a-layout"]
    foreach ($dep in $layoutPkg.dependencies) {
        if ($dep.kind -eq "dev") { continue }
        if ($dep.name -like "p2a-*" -and $dep.name -ne "p2a-schema") {
            throw "HEXAGONAL VIOLATION: p2a-layout may only depend on p2a-schema within workspace, found '$($dep.name)'"
        }
    }

    # R2.1 / R2.2: Inbound apps MUST NOT depend directly on p2a-adapters (must wire via p2a-infrastructure)
    $inboundApps = @("prompt2aws-cli", "prompt2aws-server", "prompt2aws-mcp", "prompt2aws-desktop")
    foreach ($appName in $inboundApps) {
        $pkg = $pkgMap[$appName]
        if (-not $pkg) { continue }
        foreach ($dep in $pkg.dependencies) {
            if ($dep.kind -eq "dev") { continue }
            if ($dep.name -eq "p2a-adapters") {
                throw "COMPOSITION ROOT VIOLATION: Inbound app '$appName' depends directly on 'p2a-adapters'; wire via 'p2a-infrastructure' instead"
            }
        }
    }
    Write-Output "PASS: All $($pureCrates.Count) pure crates, p2a-layout isolation, and inbound app composition roots verified."

    Write-Output "=== [Gate 2/6] Production Panic/Unsafe Hygiene Check ==="
    $srcFiles = @(Get-ChildItem -Path crates, apps -Recurse -Filter *.rs | Where-Object {
        $_.FullName -match '[/\\]src[/\\]' -and $_.Name -notmatch '_test\.rs$'
    })
    if ($srcFiles.Count -eq 0) {
        throw "ARCHITECTURE GATE ERROR: No production Rust source files discovered under crates/ or apps/"
    }
    $forbiddenCalls = '\.unwrap\(\)|\.expect\(|panic!\(|unsafe\s*\{'
    $violations = @()
    foreach ($f in $srcFiles) {
        $lines = Get-Content $f.FullName
        $inTestMod = $false
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match '#\[cfg\(test\)\]') { $inTestMod = $true }
            if ($inTestMod) { continue }
            $trimmed = $lines[$i].TrimStart()
            if ($trimmed.StartsWith("//")) { continue }
            if ($lines[$i] -match $forbiddenCalls) {
                $violations += "$($f.FullName):$($i + 1): $trimmed"
            }
        }
    }
    if ($violations.Count -gt 0) {
        throw ("FORBIDDEN PRODUCTION CALLS:`n" + ($violations -join "`n"))
    }
    Write-Output "PASS: Zero .unwrap()/.expect()/panic!/unsafe in $($srcFiles.Count) production src files."

    Write-Output "=== [Gate 3/6] Zero Direct SQL in Inbound Apps ==="
    $appSrc = @(Get-ChildItem -Path apps -Recurse -Filter *.rs | Where-Object { $_.FullName -match '[/\\]src[/\\]' })
    if ($appSrc.Count -eq 0) {
        throw "ARCHITECTURE GATE ERROR: No inbound app source files discovered under apps/"
    }
    $sqlHits = Select-String -Path ($appSrc | ForEach-Object { $_.FullName }) -Pattern 'rusqlite|SELECT\s+.*\s+FROM|INSERT\s+INTO|UPDATE\s+.*\s+SET' -CaseSensitive:$false
    if ($sqlHits) {
        throw "DIRECT SQL VIOLATION in apps: $($sqlHits | Out-String)"
    }
    Write-Output "PASS: Zero direct SQL queries in $($appSrc.Count) files under apps/*/src."

    Write-Output "=== [Gate 4/6] Zero Terraform Shell Execution ==="
    $srcPaths = @($srcFiles | ForEach-Object { $_.FullName })
    $tfExecHits = Select-String -Path $srcPaths -Pattern 'Command::new\("terraform"\)'
    if ($tfExecHits) {
        throw "TERRAFORM EXEC VIOLATION: $($tfExecHits | Out-String)"
    }
    Write-Output "PASS: Zero terraform CLI shell executions."

    Write-Output "=== [Gate 5/6] Zero Legacy archflow Identifiers in Rust Code ==="
    $legacyHits = Select-String -Path $srcPaths -Pattern 'archflow' -CaseSensitive:$false
    if ($legacyHits) {
        throw "LEGACY NAMING VIOLATION: $($legacyHits | Out-String)"
    }
    Write-Output "PASS: Zero legacy archflow names in crates/*/src and apps/*/src."

    Write-Output "=== [Gate 6/6] Frontend Zero Browser Storage Secret/State Leak ==="
    $feSrcDir = Join-Path (Join-Path "frontend" "web") "src"
    if (Test-Path $feSrcDir) {
        $feFiles = @(Get-ChildItem -Path $feSrcDir -Recurse -File | Where-Object {
            ($_.Extension -eq ".ts" -or $_.Extension -eq ".tsx") -and $_.Name -notmatch '\.test\.ts$'
        })
        $feViolations = @()
        foreach ($f in $feFiles) {
            $lines = Get-Content $f.FullName
            for ($i = 0; $i -lt $lines.Count; $i++) {
                $t = $lines[$i].TrimStart()
                if ($t.StartsWith("//") -or $t.StartsWith("*") -or $t.StartsWith("/*")) { continue }
                if ($t -match '\blocalStorage\b|\bsessionStorage\b') {
                    $feViolations += "$($f.FullName):$($i + 1): $t"
                }
            }
        }
        if ($feViolations.Count -gt 0) {
            throw ("FRONTEND STORAGE VIOLATION:`n" + ($feViolations -join "`n"))
        }
    }
    Write-Output "PASS: Zero localStorage/sessionStorage usage in frontend/web/src."
    Write-Output "ALL_ARCHITECTURE_GATES_PASSED"
} finally {
    Pop-Location
}
