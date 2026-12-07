# Installs Glowstarling for the current user and starts it in the tray.
# Usage (from the repository): powershell -ExecutionPolicy Bypass -File scripts\install.ps1
# Build first with: cargo build --release

$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot '..\target\release'
$target = Join-Path $env:LOCALAPPDATA 'Programs\Glowstarling'

foreach ($exe in 'glowstarling.exe', 'glowstarling-tray.exe') {
    if (-not (Test-Path (Join-Path $source $exe))) {
        throw "$exe is missing in $source. Run 'cargo build --release' first."
    }
}

# A running tray app keeps its file locked; stop it so it can be replaced.
# rgbforge-tray is the same app from before the rename.
Get-Process glowstarling-tray, rgbforge-tray -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500

# Glowstarling used to be called RGBForge: remove that install and shortcut.
# (Its settings folder moves over when the new tray app starts.)
$old = Join-Path $env:LOCALAPPDATA 'Programs\RGBForge'
if (Test-Path $old) { Remove-Item -Recurse -Force $old }
$oldLink = Join-Path ([Environment]::GetFolderPath('Programs')) 'RGBForge.lnk'
if (Test-Path $oldLink) { Remove-Item -Force $oldLink }

New-Item -ItemType Directory -Force -Path $target | Out-Null
Copy-Item (Join-Path $source 'glowstarling.exe'), (Join-Path $source 'glowstarling-tray.exe') $target -Force

# Start menu entry. Opening it while Glowstarling runs opens the settings page.
$programs = [Environment]::GetFolderPath('Programs')
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Join-Path $programs 'Glowstarling.lnk'))
$link.TargetPath = Join-Path $target 'glowstarling-tray.exe'
$link.WorkingDirectory = $target
$link.Description = 'Glowstarling lighting'
$link.Save()

& (Join-Path $target 'glowstarling.exe') autostart on
Start-Process (Join-Path $target 'glowstarling-tray.exe')
Write-Host "Glowstarling is installed in $target and running in the tray."
Write-Host "Optional: add $target to your PATH to use the glowstarling command anywhere."
