# Builds the Glowstarling installer: dist\Glowstarling-Setup-<version>.exe
# and its update signature, dist\Glowstarling-Setup-<version>.exe.sig.
# Usage (from the repository): powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
# Then run the installer to install or update Glowstarling on this PC.
#
# Update signature (needed for releases): installed copies only update to an
# installer signed with the release key, so attach BOTH files to the GitHub
# release. The key is %USERPROFILE%\.glowstarling\release-signing.key (or
# $env:GLOWSTARLING_RELEASE_KEY); see crates\sign. For a local test build
# without the key, pass -NoUpdateSignature.
#
# Signing (optional): with a code signing certificate, Windows shows your name
# instead of "Unknown publisher". Set one of these before running the script:
#   $env:GLOWSTARLING_SIGN_THUMBPRINT = '<certificate thumbprint>'   # certificate in Windows' store
#                                                                    # (or on a USB token / cloud signing app)
#   $env:GLOWSTARLING_SIGN_PFX = 'C:\path\to\cert.pfx'; $env:GLOWSTARLING_SIGN_PASSWORD = '...'
# and optionally $env:GLOWSTARLING_SIGN_TIMESTAMP (default http://time.certum.pl).
# Needs signtool.exe from the Windows SDK. Without these, the installer is built unsigned.

param([switch] $NoUpdateSignature)

$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..')

# Signs the given files if a certificate was set up (see above).
function Invoke-Signing([string[]] $files) {
    $thumb = $env:GLOWSTARLING_SIGN_THUMBPRINT
    $pfx = $env:GLOWSTARLING_SIGN_PFX
    if (-not $thumb -and -not $pfx) { return }
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (-not $signtool) { throw 'Signing needs signtool.exe: install the Windows SDK (its "Signing Tools" part).' }
    $stamp = if ($env:GLOWSTARLING_SIGN_TIMESTAMP) { $env:GLOWSTARLING_SIGN_TIMESTAMP } else { 'http://time.certum.pl' }
    $signArgs = @('sign', '/fd', 'sha256', '/tr', $stamp, '/td', 'sha256', '/d', 'Glowstarling')
    if ($thumb) { $signArgs += @('/sha1', $thumb) } else {
        $signArgs += @('/f', $pfx)
        if ($env:GLOWSTARLING_SIGN_PASSWORD) { $signArgs += @('/p', $env:GLOWSTARLING_SIGN_PASSWORD) }
    }
    & $signtool.FullName @signArgs @files
    if ($LASTEXITCODE -ne 0) { throw 'Signing failed.' }
}

Push-Location $root
try {
    # The programs the installer holds.
    cargo build --release -p glowstarling
    if ($LASTEXITCODE -ne 0) { throw 'Building Glowstarling failed.' }
    # Signed before they go into the installer, so the installed copies are signed too.
    Invoke-Signing @('target\release\glowstarling.exe', 'target\release\glowstarling-tray.exe')

    # The installer itself, with the programs above inside it.
    $env:GLOWSTARLING_BIN_DIR = (Join-Path $root 'target\release')
    cargo build --release -p glowstarling-setup
    if ($LASTEXITCODE -ne 0) { throw 'Building the installer failed.' }

    $version = (cargo pkgid -p glowstarling) -replace '.*[#@]', ''
    New-Item -ItemType Directory -Force -Path 'dist' | Out-Null
    $out = Join-Path 'dist' "Glowstarling-Setup-$version.exe"
    Copy-Item 'target\release\glowstarling-setup.exe' $out -Force
    Invoke-Signing @($out)
    # After Authenticode signing, which changes the file.
    Remove-Item "$out.sig" -ErrorAction SilentlyContinue
    if ($NoUpdateSignature) {
        Write-Warning 'No update signature: installed copies will not update to this build by themselves.'
    } else {
        cargo run --quiet --release -p glowstarling-sign -- sign $out
        if ($LASTEXITCODE -ne 0) { throw 'Signing the update failed (or pass -NoUpdateSignature for a local test build).' }
    }
    $signed = if ($env:GLOWSTARLING_SIGN_THUMBPRINT -or $env:GLOWSTARLING_SIGN_PFX) { 'signed' } else { 'unsigned' }
    $size = [math]::Round((Get-Item $out).Length / 1MB, 1)
    Write-Host "Installer ready: $out ($size MB, $signed)"
}
finally {
    Remove-Item Env:\GLOWSTARLING_BIN_DIR -ErrorAction SilentlyContinue
    Pop-Location
}
