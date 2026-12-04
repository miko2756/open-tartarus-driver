# Building the setup zip

This folder mirrors the layout of `TartarusDriver-Setup.zip`. To make the zip, add to `files/`:

- `tartarus_driver.exe` (`cargo build --release` in `tartarus_driver/`)
- `config.toml` (the key binds to install), `config.example.toml`, `run-tray.bat`, `LICENSE`, `README.md`, `USAGE.md`, `CHANGELOG.md`
- `interception.dll` (`library\x64` in [Interception v1.0.1](https://github.com/oblitum/Interception/releases/tag/v1.0.1))
- `interception/install-interception.exe` (`command line installer` in the same zip) and its LGPL license
- `source/` (a copy of `tartarus_driver/`'s source, for the GPL)

Then zip the contents of this folder (minus this file). Users unzip it and run `Install.bat`.
