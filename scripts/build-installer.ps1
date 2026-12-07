# Builds the Glowstarling installer: dist\Glowstarling-Setup-<version>.exe
# Usage (from the repository): powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
# Then run the installer to install or update Glowstarling on this PC.

$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..')
Push-Location $root
try {
    # The programs the installer holds.
    cargo build --release -p glowstarling
    if ($LASTEXITCODE -ne 0) { throw 'Building Glowstarling failed.' }

    # The installer itself, with the programs above inside it.
    $env:GLOWSTARLING_BIN_DIR = (Join-Path $root 'target\release')
    cargo build --release -p glowstarling-setup
    if ($LASTEXITCODE -ne 0) { throw 'Building the installer failed.' }

    $version = (cargo pkgid -p glowstarling) -replace '.*[#@]', ''
    New-Item -ItemType Directory -Force -Path 'dist' | Out-Null
    $out = Join-Path 'dist' "Glowstarling-Setup-$version.exe"
    Copy-Item 'target\release\glowstarling-setup.exe' $out -Force
    $size = [math]::Round((Get-Item $out).Length / 1MB, 1)
    Write-Host "Installer ready: $out ($size MB)"
}
finally {
    Remove-Item Env:\GLOWSTARLING_BIN_DIR -ErrorAction SilentlyContinue
    Pop-Location
}
