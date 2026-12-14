<#
.SYNOPSIS
Reproducible P0.1 Master Verification & Evidence Manifest runner for `prompt2aws`.
Writes logs and a SHA-256 `manifest.json` under `artifacts/verification/<date>/`.
#>
param(
    [string]$DateStamp = (Get-Date -Format "yyyy-MM-dd"),
    [switch]$IncludeE2E
)

$ErrorActionPreference = "Continue"
$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    if ($IsWindows -or $env:OS -eq "Windows_NT") {
        . (Join-Path $PSScriptRoot "windows-gnu-env.ps1")
    }

    $outDir = Join-Path $repoRoot "artifacts\verification\$DateStamp"
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null

    $results = @()

    function Invoke-Gate {
        param(
            [string]$Name,
            [string]$LogFile,
            [string]$CommandDisplay,
            [scriptblock]$Action
        )
        $logPath = Join-Path $outDir $LogFile
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $exitCode = 0
        try {
            & $Action *> $logPath
            if ($null -ne $LASTEXITCODE -and $LASTEXITCODE -ne 0) {
                $exitCode = $LASTEXITCODE
            }
        } catch {
            $_ | Out-String | Add-Content -Path $logPath
            $exitCode = 1
        }
        $sw.Stop()
        $hash = (Get-FileHash -Path $logPath -Algorithm SHA256).Hash.ToLowerInvariant()
        $status = if ($exitCode -eq 0) { "PASS" } else { "FAIL" }
        Write-Host ("[{0}] {1} ({2:N1}s) -> {3}" -f $status, $Name, $sw.Elapsed.TotalSeconds, $LogFile)
        return [ordered]@{
            name = $Name
            command = $CommandDisplay
            status = $status
            exit_code = $exitCode
            duration_seconds = [Math]::Round($sw.Elapsed.TotalSeconds, 2)
            log_file = "artifacts/verification/$DateStamp/$LogFile"
            log_sha256 = $hash
        }
    }

    $results += Invoke-Gate -Name "architecture-gates" -LogFile "arch-gates.log" `
        -CommandDisplay "powershell ./scripts/check-architecture-gates.ps1" `
        -Action { & (Join-Path $PSScriptRoot "check-architecture-gates.ps1") }

    $results += Invoke-Gate -Name "release-manifest-check" -LogFile "release-manifest.log" `
        -CommandDisplay "powershell ./scripts/generate-release-manifest.ps1 -CheckOnly" `
        -Action { & (Join-Path $PSScriptRoot "generate-release-manifest.ps1") -CheckOnly }

    $results += Invoke-Gate -Name "ps-contract-tests" -LogFile "ps-contract-tests.log" `
        -CommandDisplay "powershell ./scripts/tests/*.ps1" `
        -Action {
            $testFiles = Get-ChildItem -Path (Join-Path $PSScriptRoot "tests") -Filter "*.ps1" | Sort-Object Name
            foreach ($f in $testFiles) {
                $global:LASTEXITCODE = 0
                & $f.FullName
                if ($LASTEXITCODE -ne 0) {
                    throw "Contract test failed: $($f.Name) (exit $LASTEXITCODE)"
                }
            }
        }

    $results += Invoke-Gate -Name "pure-core-no-default-features" -LogFile "no-default-features.log" `
        -CommandDisplay "cargo check -p p2a-export --no-default-features -j 1 && cargo check -p p2a-catalog --no-default-features -j 1" `
        -Action {
            cargo check -p p2a-export --no-default-features -j 1
            if ($LASTEXITCODE -ne 0) { return }
            cargo check -p p2a-catalog --no-default-features -j 1
        }

    $results += Invoke-Gate -Name "cargo-fmt" -LogFile "fmt.log" `
        -CommandDisplay "cargo fmt --all -- --check" `
        -Action { cargo fmt --all -- --check }

    $results += Invoke-Gate -Name "cargo-clippy" -LogFile "clippy.log" `
        -CommandDisplay "cargo clippy --workspace --all-targets --all-features -j 1 -- -D warnings" `
        -Action { cargo clippy --workspace --all-targets --all-features -j 1 -- -D warnings }

    $results += Invoke-Gate -Name "cargo-test" -LogFile "rust-test.log" `
        -CommandDisplay "cargo test --workspace --all-features -j 1" `
        -Action { cargo test --workspace --all-features -j 1 }

    $results += Invoke-Gate -Name "cargo-audit" -LogFile "cargo-audit.log" `
        -CommandDisplay "cargo audit" `
        -Action { cargo audit }

    $results += Invoke-Gate -Name "cargo-deny" -LogFile "cargo-deny.log" `
        -CommandDisplay "cargo deny check" `
        -Action { cargo deny check }

    $results += Invoke-Gate -Name "frontend-test" -LogFile "frontend-test.log" `
        -CommandDisplay "cd frontend/web && npm run typecheck && npm run lint && npm test -- --run" `
        -Action {
            Push-Location (Join-Path $repoRoot "frontend\web")
            try {
                npm run typecheck
                if ($LASTEXITCODE -ne 0) { return }
                npm run lint
                if ($LASTEXITCODE -ne 0) { return }
                npm test -- --run
            } finally {
                Pop-Location
            }
        }

    $results += Invoke-Gate -Name "frontend-build" -LogFile "frontend-build.log" `
        -CommandDisplay "cd frontend/web && npm run build" `
        -Action {
            Push-Location (Join-Path $repoRoot "frontend\web")
            try {
                npm run build
            } finally {
                Pop-Location
            }
        }

    if ($IncludeE2E) {
        $results += Invoke-Gate -Name "frontend-e2e" -LogFile "frontend-e2e.log" `
            -CommandDisplay "cd frontend/web && npm run test:e2e" `
            -Action {
                Push-Location (Join-Path $repoRoot "frontend\web")
                try {
                    npm run test:e2e
                } finally {
                    Pop-Location
                }
            }
    }

    $artifactHashes = @()
    $candidateFiles = @(
        "frontend\web\dist\index.html"
    )
    $distAssets = Join-Path $repoRoot "frontend\web\dist\assets"
    if (Test-Path $distAssets) {
        Get-ChildItem -Path $distAssets -File | Sort-Object Name | ForEach-Object {
            $candidateFiles += ("frontend\web\dist\assets\" + $_.Name)
        }
    }
    foreach ($rel in $candidateFiles) {
        $full = Join-Path $repoRoot $rel
        if (Test-Path $full) {
            $fi = Get-Item $full
            $artifactHashes += [ordered]@{
                path = $rel.Replace("\", "/")
                bytes = $fi.Length
                sha256 = (Get-FileHash -Path $full -Algorithm SHA256).Hash.ToLowerInvariant()
            }
        }
    }

    $gitCommit = (git rev-parse HEAD 2>$null | Out-String).Trim()
    $gitDirty = [bool]((git status --porcelain 2>$null | Out-String).Trim())
    $rustcVer = (rustc --version 2>$null | Out-String).Trim()
    $cargoVer = (cargo --version 2>$null | Out-String).Trim()
    $nodeVer = (node --version 2>$null | Out-String).Trim()

    $knownGaps = @()
    $knownGaps += "Manual AWS Sandbox ReadOnly live discovery acceptance requires an external AWS account profile (automated loopback wire tests run offline in CI)."
    if (-not $IncludeE2E) {
        $knownGaps += "Browser E2E skipped in this run (pass -IncludeE2E to run Playwright)."
    }

    $allPassed = ($results | Where-Object { $_.status -ne "PASS" }).Count -eq 0
    $manifest = [ordered]@{
        schema = "p2a-verification-manifest/1"
        generated_at = (Get-Date -Format "o")
        overall_status = if ($allPassed) { "PASS" } else { "FAIL" }
        release_signing_status = "unsigned-preview"
        aws_live_status = "automated-wire-verified-manual-sandbox-pending"
        dependency_risk_register = "docs/DEPENDENCY_RISK_REGISTER.md"
        git_commit = $gitCommit
        git_dirty = $gitDirty
        environment = [ordered]@{
            os = [System.Environment]::OSVersion.VersionString
            rustc = $rustcVer
            cargo = $cargoVer
            node = $nodeVer
        }
        gates = $results
        artifacts = $artifactHashes
        known_gaps = $knownGaps
    }

    $manifestPath = Join-Path $outDir "manifest.json"
    $manifest | ConvertTo-Json -Depth 6 | Set-Content -Path $manifestPath -Encoding UTF8
    Write-Host "Wrote verification manifest: $manifestPath (overall_status=$($manifest.overall_status))"
    if (-not $allPassed) {
        exit 1
    }
} finally {
    Pop-Location
}
