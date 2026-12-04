# Undoes setup-winusb.ps1: removes the WinUSB package from the Tartarus Pro's
# interfaces 0 and 2 (Windows puts its normal keyboard/mouse drivers back) and
# removes the package's certificate. Must run as administrator.
param([string]$LogPath = "$env:TEMP\tartarus-winusb-remove.log")
$ErrorActionPreference = 'Continue'
Start-Transcript -Path $LogPath -Force | Out-Null

$published = @()
$current = $null
foreach ($line in (pnputil /enum-drivers)) {
    if ($line -match '^\s*Published Name:\s*(\S+)') { $current = $Matches[1] }
    elseif ($line -match '^\s*Original Name:\s*tartarus_winusb\.inf') { $published += $current }
}
foreach ($oem in $published) {
    Write-Host "Removing driver package $oem..."
    pnputil /delete-driver $oem /uninstall /force
}

# Reinstall the interfaces so Windows picks their normal drivers again.
Get-PnpDevice -PresentOnly | Where-Object { $_.InstanceId -match '^USB\\VID_1532&PID_0244&MI_0[02]\\' } | ForEach-Object {
    Write-Host "Reinstalling $($_.InstanceId)..."
    pnputil /remove-device "$($_.InstanceId)"
}
pnputil /scan-devices

foreach ($store in 'Root', 'TrustedPublisher', 'My') {
    Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object Subject -like 'CN=open-tartarus-driver WinUSB package*' | ForEach-Object {
        Write-Host "Removing certificate from LocalMachine\$store"
        Remove-Item $_.PSPath -DeleteKey -ErrorAction SilentlyContinue
        Remove-Item $_.PSPath -ErrorAction SilentlyContinue
    }
}
Write-Host "Done." -ForegroundColor Green
Stop-Transcript | Out-Null
