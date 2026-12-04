# Building the installer

```powershell
powershell -ExecutionPolicy Bypass -File installeruild-setup.ps1
```

This builds `tartarus_driver` and `tartarus_settings`, copies them plus the
docs and `installer/files/winusb/` into `tartarus_setup/payload/`, then builds
`tartarus_setup`, which embeds every payload file. The result is
`dist/TartarusDriver-Setup-<version>.exe`: a single exe with the setup wizard,
start-at-sign-in option, Settings > Apps entry and uninstaller.

No `config.toml` is bundled: a fresh install uses the driver's built-in
defaults, and an existing install keeps its key binds and presets.
