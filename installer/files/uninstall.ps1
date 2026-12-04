# Removes the Tartarus Pro driver (installed copy lives next to this script).
$ErrorActionPreference = 'Continue'
$dest = Join-Path $env:LOCALAPPDATA 'Programs\TartarusDriver'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Tartarus Driver'

Write-Host "`n=== Uninstall Tartarus Pro driver ===`n" -ForegroundColor Cyan
Get-Process tartarus_settings, tartarus_driver -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 2
if (Get-Process tartarus_driver -ErrorAction SilentlyContinue) {
    Write-Host "The driver is still running (maybe as administrator). Quit it from its tray icon and run this again." -ForegroundColor Red
    Read-Host "Press Enter to close"; exit 1
}

Remove-Item (Join-Path ([Environment]::GetFolderPath('Startup')) 'Tartarus Driver.lnk') -Force -ErrorAction SilentlyContinue
Remove-Item $menu -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item ([IO.Path]::Combine([Environment]::GetFolderPath('Desktop'), 'Tartarus Settings.lnk')) -Force -ErrorAction SilentlyContinue

$cfg = Join-Path $dest 'config.toml'
if (Test-Path $cfg) {
    $backup = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'tartarus-config-backup.toml'
    Copy-Item $cfg $backup -Force
    Write-Host "Saved your key binds to $backup"
}

# Give the D-pad/wheel interfaces back to Windows' normal keyboard/mouse drivers.
$removeScript = Join-Path $dest 'winusb\remove-winusb.ps1'
$onWinUsb = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
    Where-Object { $_.InstanceId -like 'USB\VID_1532&PID_0244&MI_0[02]\*' } |
    Where-Object { (Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName DEVPKEY_Device_Service).Data -eq 'WINUSB' }
$staged = (pnputil /enum-drivers) -match 'tartarus_winusb\.inf'
if (($onWinUsb -or $staged) -and (Test-Path $removeScript)) {
    Write-Host "Restoring the D-pad and wheel's normal Windows drivers. Click Yes on the administrator prompt."
    $tmp = Join-Path $env:TEMP 'tartarus-remove-winusb.ps1'
    Copy-Item $removeScript $tmp -Force
    $p = Start-Process powershell.exe -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$tmp`"" -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -eq 0) { Write-Host "D-pad and wheel restored." -ForegroundColor Green }
    else { Write-Host "Couldn't restore them (cancelled?). Run winusb\remove-winusb.ps1 as administrator later." -ForegroundColor Red }
}

# Delete the program folder after this script exits (it lives inside it).
# (plus the settings window's WebView2 cache in %LOCALAPPDATA%\TartarusDriver)
$cache = Join-Path $env:LOCALAPPDATA 'TartarusDriver'
Start-Process cmd.exe -ArgumentList "/c timeout /t 2 >nul & rmdir /s /q `"$dest`" & rmdir /s /q `"$cache`"" -WindowStyle Hidden
Write-Host "`nTartarus driver removed." -ForegroundColor Cyan
Read-Host "Press Enter to close"
