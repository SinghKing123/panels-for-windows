# Installs Panels for this Windows account, or removes it.
#
#   Install or update:  powershell -ExecutionPolicy Bypass -File install.ps1
#   Remove:             powershell -ExecutionPolicy Bypass -File install.ps1 -Uninstall
#
# Install copies panels.exe to %LOCALAPPDATA%\Programs\Panels, adds "Panels" to
# the Start menu and starts it with Windows. No admin rights are needed.
param([switch]$Uninstall, [string]$From)

$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\Panels'
$dest = Join-Path $dir 'panels.exe'
$menu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

function Stop-Panels {
    # Ask every running copy to quit properly, so it puts the taskbar back.
    $procs = @(Get-Process panels, glass-desktop -ErrorAction SilentlyContinue)
    foreach ($p in $procs) {
        if ($p.Path) { & $p.Path --quit 2>$null }
    }
    for ($i = 0; $i -lt 20 -and (Get-Process panels, glass-desktop -ErrorAction SilentlyContinue); $i++) {
        Start-Sleep -Milliseconds 250
    }
    $left = @(Get-Process panels, glass-desktop -ErrorAction SilentlyContinue)
    if ($left) {
        $left | Stop-Process -Force
        Start-Sleep -Milliseconds 500
        $exe = @($left | Where-Object Path | Select-Object -First 1).Path
        if ($exe) { & $exe --restore }
    }
}

if ($Uninstall) {
    Stop-Panels
    Remove-ItemProperty -Path $run -Name 'Panels' -ErrorAction SilentlyContinue
    Remove-Item (Join-Path $menu 'Panels.lnk') -ErrorAction SilentlyContinue
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host 'Panels is removed. Your settings stay in' (Join-Path $env:APPDATA 'app.panels.desktop')
    return
}

# Find the program to install.
$candidates = @(@(
    $From,
    (Join-Path $PSScriptRoot 'panels.exe'),
    (Join-Path $PSScriptRoot 'src-tauri\target\release\panels.exe')
) | Where-Object { $_ -and (Test-Path $_) })
if (-not $candidates) {
    throw 'No panels.exe found. Build it first (cd src-tauri; cargo build --release) or put panels.exe next to this script.'
}
$src = (Resolve-Path $candidates[0]).Path

Stop-Panels
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item $src $dest -Force

# Start menu shortcut (and remove the one from when it was called Glass).
$sh = New-Object -ComObject WScript.Shell
$lnk = $sh.CreateShortcut((Join-Path $menu 'Panels.lnk'))
$lnk.TargetPath = $dest
$lnk.WorkingDirectory = $dir
$lnk.Description = 'Panels for Windows'
$lnk.Save()
Remove-Item (Join-Path $menu 'Glass.lnk') -ErrorAction SilentlyContinue

# Start with Windows.
Set-ItemProperty -Path $run -Name 'Panels' -Value "`"$dest`""
Remove-ItemProperty -Path $run -Name 'Glass' -ErrorAction SilentlyContinue

# Start it now. Going through Explorer keeps it running after this window closes.
Start-Process explorer.exe -ArgumentList "`"$dest`""
Write-Host "Panels is installed in $dir and starts with Windows."
Write-Host 'If the taskbar ever goes missing, run "Restore taskbar.cmd" or press Ctrl+Alt+Q.'
