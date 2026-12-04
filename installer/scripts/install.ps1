# Tartarus Pro driver installer (per-user; only the WinUSB step needs admin).
param([switch]$ResetConfig)
$ErrorActionPreference = 'Stop'

$pkg     = Split-Path -Parent $PSScriptRoot
$dest    = Join-Path $env:LOCALAPPDATA 'Programs\TartarusDriver'
$exe     = Join-Path $dest 'tartarus_driver.exe'
$startup = [Environment]::GetFolderPath('Startup')
$menu    = Join-Path ([Environment]::GetFolderPath('Programs')) 'Tartarus Driver'

function Say($msg, $color = 'Gray') { Write-Host $msg -ForegroundColor $color }

Say "`n=== Tartarus Pro driver setup ===`n" Cyan

# 1. Stop a running copy so its files can be replaced.
Get-Process tartarus_settings -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
$running = Get-Process tartarus_driver -ErrorAction SilentlyContinue
if ($running) {
    Say "Stopping the running driver..."
    try { $running | Stop-Process -Force -ErrorAction Stop }
    catch {
        Say "Couldn't stop it (it may be running as administrator). Quit it from its tray icon, then run Install again." Red
        exit 1
    }
    Start-Sleep 2
}

# 2. Copy program files. An existing config.toml (your key binds) is kept.
Say "Installing to $dest"
New-Item -ItemType Directory -Force $dest | Out-Null
Get-ChildItem (Join-Path $pkg 'files') | Where-Object Name -ne 'config.toml' |
    Copy-Item -Destination $dest -Recurse -Force
$cfg = Join-Path $dest 'config.toml'
if ($ResetConfig -or -not (Test-Path $cfg)) {
    Copy-Item (Join-Path $pkg 'files\config.toml') $cfg -Force
    Say "Installed the bundled key binds (config.toml)."
} else {
    Say "Kept your existing key binds (config.toml)." DarkGray
}

# 3. WinUSB for the D-pad/thumb (interface 0) and wheel (interface 2), so the
#    driver can remap them without any third-party kernel driver. Needs admin
#    once; no restart. Interface 1 (analog keys) keeps the normal HID driver.
$needReboot = $false
function Get-InterfaceService($mi) {
    $dev = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like "USB\VID_1532&PID_0244&MI_$mi\*" } | Select-Object -First 1
    if (-not $dev) { return $null }
    (Get-PnpDeviceProperty -InstanceId $dev.InstanceId -KeyName DEVPKEY_Device_Service).Data
}
$svc0 = Get-InterfaceService '00'; $svc2 = Get-InterfaceService '02'
if ($null -eq $svc0 -or $null -eq $svc2) {
    Say "`nTartarus Pro not found. Plug it in and run Install.bat again to set up the D-pad and wheel." Yellow
} elseif ($svc0 -eq 'WINUSB' -and $svc2 -eq 'WINUSB') {
    Say "D-pad/wheel (WinUSB): already set up." DarkGray
} else {
    Say "`nSetting up the D-pad and wheel (Microsoft WinUSB driver). Windows will ask for administrator permission - click Yes." Yellow
    $log = Join-Path $env:TEMP 'tartarus-winusb-setup.log'
    $p = Start-Process powershell.exe -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$dest\winusb\setup-winusb.ps1`" -LogPath `"$log`"" -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -eq 0) {
        Say "D-pad and wheel set up." Green
    } else {
        Say "D-pad/wheel setup failed or was cancelled (details: $log). The 20 keys still work; the D-pad and wheel keep their normal behavior." Red
    }
}

# Interception (the original project's kernel filter) is no longer used, and
# kernel-level anti-cheat flags it.
$filters = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4D36E96B-E325-11CE-BFC1-08002BE10318}' -ErrorAction SilentlyContinue).UpperFilters
if ($filters -contains 'keyboard') {
    Say "`nNote: the Interception driver is installed on this PC. This version doesn't need it, and anti-cheat may flag it." Yellow
    Say "Remove it with its own installer: install-interception.exe /uninstall (as administrator), then restart." Yellow
}

# 4. Shortcuts: start at sign-in, plus Start menu entries.
$shell = New-Object -ComObject WScript.Shell
function New-Shortcut($path, $target, $arguments, $description) {
    $s = $shell.CreateShortcut($path)
    $s.TargetPath = $target
    $s.Arguments = $arguments
    $s.WorkingDirectory = $dest
    $s.IconLocation = "$exe,0"
    $s.Description = $description
    $s.Save()
}
New-Item -ItemType Directory -Force $menu | Out-Null
New-Shortcut (Join-Path $startup 'Tartarus Driver.lnk') $exe 'tray' 'Tartarus Pro driver (tray)'
New-Shortcut (Join-Path $menu 'Tartarus Driver.lnk') $exe 'tray' 'Start the Tartarus Pro driver'
Remove-Item (Join-Path $menu 'Tartarus Settings.url') -Force -ErrorAction SilentlyContinue  # older versions
$settingsExe = Join-Path $dest 'tartarus_settings.exe'
New-Shortcut (Join-Path $menu 'Tartarus Settings.lnk') $settingsExe '' 'Change your Tartarus Pro key binds'
$s = $shell.CreateShortcut((Join-Path $menu 'Tartarus Settings.lnk')); $s.IconLocation = "$settingsExe,0"; $s.Save()
New-Shortcut ([IO.Path]::Combine([Environment]::GetFolderPath('Desktop'), 'Tartarus Settings.lnk')) $settingsExe '' 'Change your Tartarus Pro key binds'
$s = $shell.CreateShortcut([IO.Path]::Combine([Environment]::GetFolderPath('Desktop'), 'Tartarus Settings.lnk')); $s.IconLocation = "$settingsExe,0"; $s.Save()
New-Shortcut (Join-Path $menu 'Uninstall Tartarus Driver.lnk') 'powershell.exe' "-NoProfile -ExecutionPolicy Bypass -File `"$dest\uninstall.ps1`"" 'Remove the Tartarus Pro driver'
Say "Added: start at sign-in, a Tartarus Settings desktop shortcut, and Start menu > Tartarus Driver."

# 5. Synapse would double every key press.
$synapseStartup = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue).RazerAppEngine
if ($synapseStartup) {
    $approved = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run' -ErrorAction SilentlyContinue).RazerAppEngine
    if (-not $approved -or $approved[0] -eq 2) {
        Say "`nRazer Synapse starts at sign-in. Running both makes every key type twice." Yellow
        if ((Read-Host "Stop Synapse from starting at sign-in? (Y/n)") -notmatch '^[nN]') {
            $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
            New-Item -Force $key -ErrorAction SilentlyContinue | Out-Null
            Set-ItemProperty $key -Name RazerAppEngine -Type Binary -Value ([byte[]](3,0,0,0) + [BitConverter]::GetBytes([DateTime]::Now.ToFileTime()))
            Say "Done. (Undo: Task Manager > Startup apps > RazerAppEngine > Enable.)" Green
        }
    }
}
if (Get-Process RazerAppEngine -ErrorAction SilentlyContinue) {
    Say "Synapse is open right now - quit it from its tray icon before using the keypad." Yellow
}

# 6. Start it.
if ($needReboot) {
    Say "`nSetup finished. Restart your PC; the driver starts automatically after sign-in." Cyan
} else {
    Start-Process $exe -ArgumentList 'tray' -WorkingDirectory $dest
    Say "`nSetup finished. The driver is running in the system tray." Cyan
}
Say "Change key binds: open Tartarus Settings (desktop or Start menu), or click the tray icon."
