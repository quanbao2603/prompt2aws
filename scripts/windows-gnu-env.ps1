# Reproducible Windows GNU build environment for prompt2aws.
# Usage (dot-source in PowerShell):
#   . .\scripts\windows-gnu-env.ps1
#   cargo test --workspace -j 2
#   cargo check -p p2a-schema -p p2a-catalog -p p2a-validator -p p2a-layout -p p2a-application --target wasm32-unknown-unknown -j 2

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
$llvmDir = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\MartinStorsjo.LLVM-MinGW.MSVCRT*\*\bin" -Directory -ErrorAction SilentlyContinue |
    Select-Object -First 1 -ExpandProperty FullName

if (-not $llvmDir) {
    Write-Error "LLVM-MinGW toolchain not found under $env:LOCALAPPDATA\Microsoft\WinGet\Packages. Install MartinStorsjo.LLVM-MinGW.MSVCRT via winget."
    return
}

# Remove llvm-mingw from PATH so rustc uses its self-contained GNU linker (which provides libgcc/libgcc_eh)
# for both native binaries and host proc-macro builds during wasm32 cross-checks.
$cleanPath = ($env:PATH -split ';' | Where-Object { $_ -and ($_ -notlike "*llvm-mingw*") }) -join ';'
if ($cleanPath -notlike "*$cargoBin*") {
    $cleanPath = "$cargoBin;$cleanPath"
}
$env:PATH = $cleanPath

# Scope dlltool flag strictly to x86_64-pc-windows-gnu so wasm32-unknown-unknown builds work in the same shell.
Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS = "-C dlltool=$llvmDir\dlltool.exe"
$env:CC = "$llvmDir\x86_64-w64-mingw32-gcc.exe"
$env:AR = "$llvmDir\ar.exe"

Write-Host "Configured prompt2aws Windows GNU environment (self-contained linker + target-scoped dlltool: $llvmDir)"
