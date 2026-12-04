# Builds dist\TartarusDriver-Setup-<version>.exe: one installer exe with the
# driver, the settings app, the WinUSB files and the docs embedded.
#   powershell -ExecutionPolicy Bypass -File installer\build-setup.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

foreach ($crate in 'tartarus_driver', 'tartarus_settings') {
    Push-Location (Join-Path $root $crate)
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed in $crate" }
    Pop-Location
}

$payload = Join-Path $root 'tartarus_setup\payload'
Remove-Item $payload -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force (Join-Path $payload 'winusb') | Out-Null
Copy-Item (Join-Path $root 'tartarus_driver\target\release\tartarus_driver.exe') $payload
Copy-Item (Join-Path $root 'tartarus_settings\target\release\tartarus_settings.exe') $payload
foreach ($f in 'config.example.toml', 'README.md', 'USAGE.md', 'CHANGELOG.md', 'LICENSE') {
    Copy-Item (Join-Path $root $f) $payload
}
Copy-Item (Join-Path $root 'installer\files\winusb\*') (Join-Path $payload 'winusb')

Push-Location (Join-Path $root 'tartarus_setup')
cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed in tartarus_setup' }
Pop-Location

$version = (Select-String -Path (Join-Path $root 'tartarus_setup\Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
$out = Join-Path $dist "TartarusDriver-Setup-$version.exe"
Copy-Item (Join-Path $root 'tartarus_setup\target\release\tartarus_setup.exe') $out -Force
Write-Host "Built $out ($([math]::Round((Get-Item $out).Length / 1MB, 1)) MB)"
