# Removes the Tartarus Pro driver (installed copy lives next to this script).
$ErrorActionPreference = 'Continue'
$dest = Join-Path $env:LOCALAPPDATA 'Programs\TartarusDriver'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Tartarus Driver'

Write-Host "`n=== Uninstall Tartarus Pro driver ===`n" -ForegroundColor Cyan
Get-Process tartarus_driver -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 2
if (Get-Process tartarus_driver -ErrorAction SilentlyContinue) {
    Write-Host "The driver is still running (maybe as administrator). Quit it from its tray icon and run this again." -ForegroundColor Red
    Read-Host "Press Enter to close"; exit 1
}

Remove-Item (Join-Path ([Environment]::GetFolderPath('Startup')) 'Tartarus Driver.lnk') -Force -ErrorAction SilentlyContinue
Remove-Item $menu -Recurse -Force -ErrorAction SilentlyContinue

$cfg = Join-Path $dest 'config.toml'
if (Test-Path $cfg) {
    $backup = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'tartarus-config-backup.toml'
    Copy-Item $cfg $backup -Force
    Write-Host "Saved your key binds to $backup"
}

$filters = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4D36E96B-E325-11CE-BFC1-08002BE10318}' -ErrorAction SilentlyContinue).UpperFilters
$icpInstaller = Join-Path $dest 'interception\install-interception.exe'
if (($filters -contains 'keyboard') -and (Test-Path $icpInstaller)) {
    if ((Read-Host "Also remove the Interception driver? Other remapping tools may use it. (y/N)") -match '^[yY]') {
        $p = Start-Process $icpInstaller -ArgumentList '/uninstall' -Verb RunAs -Wait -PassThru -WindowStyle Hidden
        if ($p.ExitCode -eq 0) { Write-Host "Interception removed. Restart your PC to finish." -ForegroundColor Green }
        else { Write-Host "Interception removal failed or was cancelled." -ForegroundColor Red }
    }
}

# Delete the program folder after this script exits (it lives inside it).
Start-Process cmd.exe -ArgumentList "/c timeout /t 2 >nul & rmdir /s /q `"$dest`"" -WindowStyle Hidden
Write-Host "`nTartarus driver removed." -ForegroundColor Cyan
Read-Host "Press Enter to close"
