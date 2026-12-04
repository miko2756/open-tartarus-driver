Tartarus Pro driver (no Synapse, no Interception)
=================================================

INSTALL
  1. Unzip this folder anywhere.
  2. Double-click Install.bat, with the Tartarus Pro plugged in.
     - Click Yes when Windows asks for admin permission. That switches the
       keypad's D-pad and scroll wheel to Microsoft's built-in WinUSB driver
       so they can be remapped. No restart needed.
  The driver then starts by itself every time you sign in (tray icon).

CHANGE KEY BINDS
  Open "Tartarus Settings" (desktop shortcut or Start menu), or click the
  tray icon. It shows the keypad: click any key, the D-pad, the scroll
  wheel or the thumb button, then pick a key, record a shortcut
  (e.g. Ctrl+Shift+Z), or toggle Ctrl / Shift / Alt / Win. Click Save.
  The Standard / Hypershift switch above the keypad picks which layer you
  are editing. The Actuation tab sets how deep keys must be pressed; the
  Lighting tab sets the LEDs. It starts the driver if it isn't running.
  Held keys repeat like a normal keyboard, using your Windows repeat
  delay and rate (Control Panel > Keyboard).

INCLUDED KEY BINDS
  files\config.toml is the "drawing lmao" profile. Re-running Install.bat
  keeps whatever key binds are already installed; to go back to the bundled
  ones run:  Install.bat -ResetConfig

NOTES
  - The D-pad, thumb button and wheel only work while the driver is
    running (Windows no longer treats them as a keyboard/mouse).
  - Quit Razer Synapse before using it, or keys can type twice.
    The installer offers to stop Synapse from starting at sign-in.
  - No third-party kernel driver is installed. WinUSB ships with Windows.
    Windows requires a signature even for a package that only uses
    WinUSB, so setup makes a single-use certificate, trusts it on this PC
    and deletes its private key so nothing else can be signed with it.
  - Some anti-cheat (e.g. Easy Anti-Cheat) ignores keys sent by any
    remapping program. Quit the driver for those games.
  - Uninstall: Start menu > Tartarus Driver > Uninstall Tartarus Driver.
    It puts Windows' normal D-pad/wheel drivers back and saves your key
    binds to Documents\tartarus-config-backup.toml.
  - Modified build of open-tartarus-driver v1.0.7
    by ultramonaka (GPL-3.0); source in
    files\source.
