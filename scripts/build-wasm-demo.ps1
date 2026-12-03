<#
.SYNOPSIS
Builds the zero-backend `p2a-wasm` browser bundle (`frontend/wasm-demo/pkg/`) and reports
raw + gzipped `.wasm` artifact sizes (`T5.1`).
#>
$ErrorActionPreference = "Continue"
$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    $pkgDir = Join-Path $repoRoot "frontend\wasm-demo\pkg"
    if (Get-Command wasm-pack -ErrorAction SilentlyContinue) {
        Write-Output "Building p2a-wasm with wasm-pack (--target web --release)..."
        & wasm-pack build crates/p2a-wasm --target web --release --out-dir $pkgDir
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        $wasmFile = Join-Path $pkgDir "p2a_wasm_bg.wasm"
    } else {
        Write-Output "wasm-pack not found locally; building release wasm32-unknown-unknown binary with cargo..."
        & cargo build -p p2a-wasm --target wasm32-unknown-unknown --release
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        $wasmFile = Join-Path $repoRoot "target\wasm32-unknown-unknown\release\p2a_wasm.wasm"
    }

    if (Test-Path $wasmFile) {
        $rawBytes = [System.IO.File]::ReadAllBytes($wasmFile)
        $ms = New-Object System.IO.MemoryStream
        $gz = New-Object System.IO.Compression.GzipStream($ms, [System.IO.Compression.CompressionLevel]::Optimal)
        $gz.Write($rawBytes, 0, $rawBytes.Length)
        $gz.Close()
        $gzLen = $ms.ToArray().Length
        $rawKiB = [Math]::Round($rawBytes.Length / 1024.0, 2)
        $gzKiB = [Math]::Round($gzLen / 1024.0, 2)
        $sha = (Get-FileHash -Path $wasmFile -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Output "WASM_BUILD_OK | file=$wasmFile | raw=${rawKiB} KiB | gzip=${gzKiB} KiB | sha256=$sha"
    } else {
        throw "Expected WASM artifact not found at $wasmFile"
    }
} finally {
    Pop-Location
}
