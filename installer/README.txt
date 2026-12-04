TARTARUS PRO DRIVER - SETUP
===========================

INSTALL
  1. Plug in the Tartarus Pro.
  2. Run TartarusDriver-Setup-<version>.exe and click Install.
     - "Start the driver when I sign in to Windows" is on by default.
     - Windows asks for administrator permission once, to put Microsoft's
       WinUSB driver on the D-pad/thumb and scroll wheel. Nothing else
       needs admin; the program installs for your account only, into
       %LOCALAPPDATA%\Programs\TartarusDriver.
  3. Quit Razer Synapse, or keys may type twice.

  Running the installer again updates the program and keeps your key binds
  and presets.

CHANGE KEY BINDS
  Open "Tartarus Settings" from the Start menu or desktop (or left-click the
  driver's tray icon). Click a key, pick what it should do, then Save.
  Presets: switch, create, import (Razer Synapse 4 .synapse4 files) and
  export from the Preset pulldown and its ... menu.

UNINSTALL
  Settings > Apps > Installed apps > Tartarus Pro Driver > Uninstall, or
  "Uninstall Tartarus Driver" in the Start menu. It gives the D-pad and wheel
  back to Windows' normal drivers (admin prompt) and can keep your key binds.

COMMAND LINE
  TartarusDriver-Setup.exe --silent                 install, no window
  uninstall.exe --uninstall --silent [--purge]      uninstall, no window
  (--purge also deletes key binds and presets.) From PowerShell, wait with
  (Start-Process ... -PassThru).WaitForExit(), not Start-Process -Wait, which
  also waits for the driver the installer starts.

ANTI-CHEAT
  No third-party kernel driver is used. Some anti-cheat (e.g. Easy
  Anti-Cheat) ignores keys from any remapping program; quit the driver from
  its tray icon for those games.
