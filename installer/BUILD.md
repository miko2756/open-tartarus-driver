# Building the setup zip

This folder mirrors the layout of `TartarusDriver-Setup.zip`. To make the zip, add to `files/`:

- `tartarus_driver.exe` (`cargo build --release` in `tartarus_driver/`)
- `tartarus_settings.exe` (`cargo build --release` in `tartarus_settings/`): the settings window
- `config.toml` (the key binds to install), `config.example.toml`, `run-tray.bat`, `LICENSE`, `README.md`, `USAGE.md`, `CHANGELOG.md`
- `source/` (a copy of `tartarus_driver/` and `tartarus_settings/` source, for the GPL)

`files/winusb/` (the WinUSB INF plus `setup-winusb.ps1` / `remove-winusb.ps1`) is already here.

Then zip the contents of this folder (minus this file). Users unzip it and run `Install.bat`.
