Tartarus Pro driver (no Synapse needed)
=======================================

INSTALL
  1. Unzip this folder anywhere.
  2. Double-click Install.bat.
     - Click Yes when Windows asks for admin permission (that installs the
       Interception driver, needed for the D-pad and scroll wheel).
     - On a first install, restart your PC when it tells you to.
  The driver then starts by itself every time you sign in (tray icon).

CHANGE KEY BINDS
  Start menu > Tartarus Driver > Tartarus Settings (the driver must be running),
  or right-click the tray icon > Open settings.
  Each key has Ctrl / Shift / Alt / Win toggles for shortcuts, and a
  "Record" button: click it, then press the shortcut (e.g. Ctrl+Shift+Z).
  Special values: PASSTHROUGH = leave the wheel / wheel-click as a normal
  mouse; RIGHT_CLICK = wheel-click acts as right click.

INCLUDED KEY BINDS
  files\config.toml is the "drawing lmao" profile. Re-running Install.bat
  keeps whatever key binds are already installed; to go back to the bundled
  ones run:  Install.bat -ResetConfig

NOTES
  - Quit Razer Synapse before using it, or every key types twice.
    The installer offers to stop Synapse from starting at sign-in.
  - Uninstall: Start menu > Tartarus Driver > Uninstall Tartarus Driver.
    Your key binds are saved to Documents\tartarus-config-backup.toml.
  - This is a modified build of open-tartarus-driver v1.0.7
    (github.com/ultramonaka/open-tartarus-driver, GPL-3.0) with shortcut
    keys, PASSTHROUGH and RIGHT_CLICK added; source in files\source.
    Interception v1.0.1 (github.com/oblitum/Interception) is included
    under its non-commercial LGPL-3.0 license.
