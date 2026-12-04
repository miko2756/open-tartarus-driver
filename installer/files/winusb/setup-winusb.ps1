# Switches the Tartarus Pro's interfaces 0 (D-pad/thumb) and 2 (wheel/control)
# to Microsoft's inbox WinUSB driver. Must run as administrator.
#
# The package contains only an INF that points at winusb.sys (which ships with
# Windows). Windows still requires a signed catalog for it, so this script:
#   1. makes a one-off self-signed code-signing certificate,
#   2. signs the catalog with it and trusts its PUBLIC half on this PC,
#   3. deletes the private key, so nothing else can ever be signed with it,
#   4. installs the package and forces it onto the two interfaces.
# remove-winusb.ps1 undoes all of it.
param([string]$LogPath = "$env:TEMP\tartarus-winusb-setup.log")
$ErrorActionPreference = 'Stop'
Start-Transcript -Path $LogPath -Force | Out-Null
try {
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw "Run this as administrator." }

    $subject = 'CN=open-tartarus-driver WinUSB package (local, private key deleted)'
    $stage = Join-Path $env:TEMP 'tartarus-winusb'
    Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory $stage | Out-Null
    Copy-Item (Join-Path $PSScriptRoot 'tartarus_winusb.inf') $stage
    $inf = Join-Path $stage 'tartarus_winusb.inf'
    $cat = Join-Path $stage 'tartarus_winusb.cat'

    Write-Host "Creating catalog and signing certificate..."
    New-FileCatalog -Path $inf -CatalogFilePath $cat -CatalogVersion 2.0 | Out-Null
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -CertStoreLocation Cert:\LocalMachine\My -NotAfter (Get-Date).AddYears(20)
    $sig = Set-AuthenticodeSignature -FilePath $cat -Certificate $cert -HashAlgorithm SHA256
    if ($sig.Status -ne 'Valid' -and $sig.Status -ne 'UnknownError') { Write-Host "Signature status: $($sig.Status)" }

    $cer = Join-Path $stage 'signer.cer'
    Export-Certificate -Cert $cert -FilePath $cer | Out-Null
    Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
    Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
    Remove-Item "Cert:\LocalMachine\My\$($cert.Thumbprint)" -DeleteKey
    Write-Host "Certificate trusted; private key deleted."

    Write-Host "Adding driver package..."
    pnputil /add-driver $inf
    if ($LASTEXITCODE -ne 0) { throw "pnputil /add-driver failed ($LASTEXITCODE)" }

    Add-Type -Namespace Tartarus -Name NewDev -MemberDefinition @'
[DllImport("newdev.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern bool UpdateDriverForPlugAndPlayDevices(IntPtr hwnd, string hardwareId, string infPath, uint flags, out bool rebootRequired);
'@
    $INSTALLFLAG_FORCE = 1
    foreach ($hwid in 'USB\VID_1532&PID_0244&MI_00', 'USB\VID_1532&PID_0244&MI_02') {
        $reboot = $false
        Write-Host "Installing WinUSB on $hwid..."
        if (-not [Tartarus.NewDev]::UpdateDriverForPlugAndPlayDevices([IntPtr]::Zero, $hwid, $inf, $INSTALLFLAG_FORCE, [ref]$reboot)) {
            $err = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
            throw ("UpdateDriverForPlugAndPlayDevices failed for $hwid : 0x{0:X8}" -f $err)
        }
        if ($reboot) { Write-Host "  (Windows says a restart is needed)" }
    }
    Write-Host "Done." -ForegroundColor Green
    exit 0
} catch {
    Write-Host "ERROR: $_" -ForegroundColor Red
    exit 1
} finally {
    Stop-Transcript | Out-Null
}
