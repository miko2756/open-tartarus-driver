# Tartarus Pro driver installer (per-user; only the Interception step needs admin).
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

# 3. Interception kernel driver (D-pad / wheel / wheel-click remap). Needs admin + reboot.
$needReboot = $false
$filters = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4D36E96B-E325-11CE-BFC1-08002BE10318}' -ErrorAction SilentlyContinue).UpperFilters
if ($filters -contains 'keyboard') {
    Say "Interception driver: already installed." DarkGray
} else {
    Say "`nInstalling the Interception driver. Windows will ask for administrator permission - click Yes." Yellow
    $installer = Join-Path $dest 'interception\install-interception.exe'
    $p = Start-Process $installer -ArgumentList '/install' -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -eq 0) {
        Say "Interception installed. A restart is needed before the D-pad and wheel settings work." Green
        $needReboot = $true
    } else {
        Say "Interception install failed or was cancelled (code $($p.ExitCode)). Keys still work; D-pad/wheel remap won't." Red
    }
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
$url = Join-Path $menu 'Tartarus Settings.url'
"[InternetShortcut]`r`nURL=http://127.0.0.1:7878/`r`nIconFile=$exe`r`nIconIndex=0" | Set-Content $url -Encoding ASCII
New-Shortcut (Join-Path $menu 'Uninstall Tartarus Driver.lnk') 'powershell.exe' "-NoProfile -ExecutionPolicy Bypass -File `"$dest\uninstall.ps1`"" 'Remove the Tartarus Pro driver'
Say "Added: start at sign-in, and Start menu > Tartarus Driver."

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
Say "Change key binds: Start menu > Tartarus Driver > Tartarus Settings (driver must be running)."
