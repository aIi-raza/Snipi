<#
.SYNOPSIS
  Build, test or run Snipi with the Rust GNU toolchain.

.DESCRIPTION
  The x86_64-pc-windows-gnu toolchain needs GNU binutils (dlltool + as) to link the
  Windows API crates. This script finds a MinGW-w64 installation (WinLibs via winget,
  MSYS2, or anything already on PATH) and puts it on PATH for this session only.

  If you build with the MSVC toolchain instead (Visual Studio C++ Build Tools
  installed), you don't need this script: plain `cargo build --release` works.

.EXAMPLE
  ./build.ps1            # release build -> target\release\snipi.exe
  ./build.ps1 test       # run the test suite
  ./build.ps1 run        # build and launch (debug)
#>
param([ValidateSet("release", "test", "run", "debug")] [string]$Task = "release")

# Not "Stop": cargo writes normal progress to stderr, which Windows PowerShell 5.1
# would otherwise turn into a terminating error.
$ErrorActionPreference = "Continue"

function Find-MingwBin {
    if (Get-Command as.exe -ErrorAction SilentlyContinue) { return $null } # already usable
    $candidates = @()
    $pkgs = Join-Path $env:LOCALAPPDATA "Microsoft\WinGet\Packages"
    if (Test-Path $pkgs) {
        $candidates += Get-ChildItem $pkgs -Directory -Filter "BrechtSanders.WinLibs*" |
            ForEach-Object { Join-Path $_.FullName "mingw64\bin" }
    }
    $candidates += "C:\msys64\mingw64\bin", "C:\msys64\ucrt64\bin", "C:\mingw64\bin"
    foreach ($c in $candidates) {
        if (Test-Path (Join-Path $c "as.exe")) { return $c }
    }
    throw "MinGW-w64 binutils not found. Install with: winget install BrechtSanders.WinLibs.POSIX.MSVCRT"
}

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (Test-Path $cargoBin) { $env:Path = "$cargoBin;$env:Path" }
$mingw = Find-MingwBin
if ($mingw) { $env:Path = "$mingw;$env:Path"; Write-Host "Using MinGW from $mingw" }

Push-Location $PSScriptRoot
try {
    switch ($Task) {
        "release" {
            cargo build --release
            if ($LASTEXITCODE -eq 0) { Write-Host "`nBuilt: $(Resolve-Path target\release\snipi.exe)" }
        }
        "debug" { cargo build }
        "test" { cargo test }
        "run" { cargo run }
    }
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
