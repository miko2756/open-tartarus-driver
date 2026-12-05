// TartarusDriver-Setup.exe: a single-file installer for the Tartarus Pro
// driver. Every program file is embedded (see build.rs). It installs per user
// into %LOCALAPPDATA%\Programs\TartarusDriver, so it needs no administrator
// rights; only the one-time WinUSB step for the D-pad and wheel asks for them.
//
// The same exe is copied into the install folder as uninstall.exe and
// registered in Settings > Apps; run with --uninstall it shows the uninstall
// page instead. --silent installs without a window (start at sign-in and
// desktop shortcut on); --uninstall --silent uninstalls without one, keeping
// key binds and presets unless --purge is also given.

#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, Theme, WindowBuilder};
use windows::core::HSTRING;
use windows::Win32::Foundation::{ERROR_SUCCESS, GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ,
    RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::CreateMutexW;
use wry::{WebContext, WebViewBuilder};

include!(concat!(env!("OUT_DIR"), "/payload.rs"));

const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_NAME: &str = "Tartarus Pro Driver";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "TartarusDriver";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\TartarusDriver";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

// Start menu / desktop shortcuts, plus cleanup of the old installer's
// Startup-folder shortcut (sign-in start now uses the registry Run key).
const SHORTCUTS_PS: &str = r#"
param([string]$Dest, [int]$Desktop)
$shell = New-Object -ComObject WScript.Shell
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Tartarus Driver'
New-Item -ItemType Directory -Force $menu | Out-Null
function L($path, $target, $arguments, $description) {
    $s = $shell.CreateShortcut($path)
    $s.TargetPath = $target; $s.Arguments = $arguments; $s.WorkingDirectory = $Dest
    $s.IconLocation = "$target,0"; $s.Description = $description; $s.Save()
}
L (Join-Path $menu 'Tartarus Settings.lnk') "$Dest\tartarus_settings.exe" '' 'Change your Tartarus Pro key binds'
L (Join-Path $menu 'Tartarus Driver.lnk') "$Dest\tartarus_driver.exe" 'tray' 'Start the Tartarus Pro driver'
L (Join-Path $menu 'Uninstall Tartarus Driver.lnk') "$Dest\uninstall.exe" '--uninstall' 'Remove the Tartarus Pro driver'
Remove-Item (Join-Path $menu 'Tartarus Settings.url') -Force -ErrorAction SilentlyContinue
$desk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Tartarus Settings.lnk'
if ($Desktop) { L $desk "$Dest\tartarus_settings.exe" '' 'Change your Tartarus Pro key binds' }
else { Remove-Item $desk -Force -ErrorAction SilentlyContinue }
Remove-Item (Join-Path ([Environment]::GetFolderPath('Startup')) 'Tartarus Driver.lnk') -Force -ErrorAction SilentlyContinue
'OK'
"#;

// Puts WinUSB on the D-pad/thumb (MI_00) and wheel (MI_02) interfaces, once.
const WINUSB_PS: &str = r#"
param([string]$Dest)
function S($mi) {
    $d = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like "USB\VID_1532&PID_0244&MI_$mi\*" } | Select-Object -First 1
    if (-not $d) { return $null }
    (Get-PnpDeviceProperty -InstanceId $d.InstanceId -KeyName DEVPKEY_Device_Service).Data
}
$a = S '00'; $b = S '02'
if ($null -eq $a -or $null -eq $b) {
    # Unplugged: if the WinUSB package was set up before, Windows applies it on plug-in.
    if ((pnputil /enum-drivers) -match 'tartarus_winusb\.inf') { 'STAGED' } else { 'NOTFOUND' }
    exit
}
if ($a -eq 'WINUSB' -and $b -eq 'WINUSB') { 'ALREADY'; exit }
$log = Join-Path $env:TEMP 'tartarus-winusb-setup.log'
try {
    $p = Start-Process powershell.exe -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$Dest\winusb\setup-winusb.ps1`" -LogPath `"$log`"" -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -eq 0) { 'DONE' } else { 'FAILED' }
} catch { 'CANCELLED' }
"#;

// Gives the D-pad/wheel back to Windows' own drivers and removes shortcuts.
const REMOVE_PS: &str = r#"
param([string]$Dest)
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Tartarus Driver'
Remove-Item $menu -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item ([IO.Path]::Combine([Environment]::GetFolderPath('Desktop'), 'Tartarus Settings.lnk')) -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path ([Environment]::GetFolderPath('Startup')) 'Tartarus Driver.lnk') -Force -ErrorAction SilentlyContinue
$script = Join-Path $Dest 'winusb\remove-winusb.ps1'
$onWinUsb = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
    Where-Object { $_.InstanceId -like 'USB\VID_1532&PID_0244&MI_0[02]\*' } |
    Where-Object { (Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName DEVPKEY_Device_Service).Data -eq 'WINUSB' }
$staged = (pnputil /enum-drivers) -match 'tartarus_winusb\.inf'
if (-not ($onWinUsb -or $staged) -or -not (Test-Path $script)) { 'NONE'; exit }
$tmp = Join-Path $env:TEMP 'tartarus-remove-winusb.ps1'
Copy-Item $script $tmp -Force
try {
    $p = Start-Process powershell.exe -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$tmp`"" -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -eq 0) { 'DONE' } else { 'FAILED' }
} catch { 'CANCELLED' }
"#;

enum AppEvent {
    Js(String),
    Exit,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).map(|a| a.to_lowercase()).collect();
    let uninstall_mode = args.iter().any(|a| a == "--uninstall" || a == "/uninstall");
    let silent = args.iter().any(|a| a == "--silent" || a == "/s" || a == "/silent");

    if !claim_single_instance() {
        return;
    }
    if silent {
        // --silent installs with start-at-sign-in and the desktop shortcut on;
        // --uninstall --silent keeps key binds and presets unless --purge.
        let result = if uninstall_mode {
            uninstall(!args.iter().any(|a| a == "--purge"), &|_, _| {})
        } else {
            install(true, true, &|_, _| {})
        };
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    run_window(uninstall_mode);
}

fn claim_single_instance() -> bool {
    unsafe {
        let h = CreateMutexW(None, true, windows::core::w!("Local\\TartarusDriverSetup"));
        if h.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            return false;
        }
        std::mem::forget(h);
    }
    true
}

// ------------------------------------------------------------------ paths & small helpers

fn dest() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("Programs").join("TartarusDriver")
}

fn quiet(cmd: &mut Command) -> &mut Command {
    cmd.creation_flags(CREATE_NO_WINDOW)
}

fn run_ps(script: &str, args: &[&str]) -> String {
    let tmp = std::env::temp_dir().join(format!("tartarus-setup-{}.ps1", std::process::id()));
    if std::fs::write(&tmp, script).is_err() {
        return String::new();
    }
    let out = quiet(Command::new("powershell.exe").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(&tmp).args(args))
        .output();
    let _ = std::fs::remove_file(&tmp);
    out.map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").trim().to_string())
        .unwrap_or_default()
}

fn stop_running() -> bool {
    let mut was_running = false;
    for exe in ["tartarus_settings.exe", "tartarus_driver.exe"] {
        if let Ok(o) = quiet(Command::new("taskkill").args(["/F", "/IM", exe])).output() {
            was_running |= o.status.success();
        }
    }
    if was_running {
        std::thread::sleep(Duration::from_millis(1500));
    }
    was_running
}

/// True if a Tartarus process is still running (e.g. one started as
/// administrator, which a normal-user taskkill can't stop).
fn still_running() -> bool {
    ["tartarus_settings.exe", "tartarus_driver.exe"].iter().any(|exe| {
        quiet(Command::new("tasklist").args(["/NH", "/FI", &format!("IMAGENAME eq {exe}")]))
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains(exe))
            .unwrap_or(false)
    })
}

const STILL_RUNNING: &str = "The Tartarus driver or settings app is still running, probably as administrator, so it can't be closed from here. \
Right-click the driver's tray icon and choose Quit, close the Tartarus Settings window, then try again.";

/// Starts a program that should outlive this installer. It is taken out of
/// any job object we were started in, so a caller waiting for this installer
/// (e.g. PowerShell's Start-Process -Wait) isn't kept waiting on the driver,
/// which runs forever. Falls back to a plain start if the job forbids that.
fn spawn_detached(exe: &Path, args: &[&str], dir: &Path) -> std::io::Result<std::process::Child> {
    Command::new(exe)
        .args(args)
        .current_dir(dir)
        .creation_flags(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB)
        .spawn()
        .or_else(|_| Command::new(exe).args(args).current_dir(dir).creation_flags(DETACHED_PROCESS).spawn())
}

fn write_with_retry(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..10 {
        match std::fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    Err(format!("Couldn't write {}: {last}", path.display()))
}

fn dir_size_kb(dir: &Path) -> u32 {
    fn walk(p: &Path) -> u64 {
        std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| {
                let p = e.path();
                if p.is_dir() { walk(&p) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }
            })
            .sum()
    }
    (walk(dir) / 1024) as u32
}

// ------------------------------------------------------------------ registry

fn reg_set_sz(key: &str, name: &str, value: &str) -> bool {
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(data.as_ptr() as *const _),
            (data.len() * 2) as u32,
        ) == ERROR_SUCCESS
    }
}

fn reg_set_dword(key: &str, name: &str, value: u32) -> bool {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_DWORD.0,
            Some(&value as *const u32 as *const _),
            4,
        ) == ERROR_SUCCESS
    }
}

fn reg_get_sz(key: &str, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn reg_delete_value(key: &str, name: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name));
    }
}

fn reg_delete_tree(key: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
        let _ = windows::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key));
    }
}

fn driver_command(dest: &Path) -> String {
    format!("\"{}\" tray", dest.join("tartarus_driver.exe").display())
}

// ------------------------------------------------------------------ install

type Log<'a> = &'a dyn Fn(&str, &str); // (status: "run" | "ok" | "warn" | "err", text)

fn install(startup: bool, desktop: bool, log: Log) -> Result<(), String> {
    let dest = dest();

    log("run", "Closing the driver if it's running…");
    stop_running();
    if still_running() {
        return Err(STILL_RUNNING.into());
    }
    log("ok", "Ready to install.");

    log("run", &format!("Copying files to {}", dest.display()));
    std::fs::create_dir_all(&dest).map_err(|e| format!("Couldn't create {}: {e}", dest.display()))?;
    let mut kept_config = dest.join("config.toml").exists() || dest.join("presets").exists();
    for (rel, bytes) in PAYLOAD {
        let path = dest.join(rel);
        if *rel == "config.toml" && path.exists() {
            kept_config = true;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        write_with_retry(&path, bytes)?;
    }
    // This exe becomes the uninstaller.
    let uninstaller = dest.join("uninstall.exe");
    if let Ok(me) = std::env::current_exe() {
        if !me.eq(&uninstaller) {
            let bytes = std::fs::read(&me).map_err(|e| e.to_string())?;
            write_with_retry(&uninstaller, &bytes)?;
        }
    }
    // Leftovers from the zip-based installer.
    for old in ["uninstall.ps1", "run-tray.bat"] {
        let _ = std::fs::remove_file(dest.join(old));
    }
    log("ok", if kept_config { "Files copied. Your key binds and presets were kept." } else { "Files copied." });

    log("run", "Adding Start menu shortcuts…");
    let r = run_ps(SHORTCUTS_PS, &["-Dest", &dest.to_string_lossy(), "-Desktop", if desktop { "1" } else { "0" }]);
    if r == "OK" {
        log("ok", if desktop { "Shortcuts added to the Start menu and desktop." } else { "Shortcuts added to the Start menu." });
    } else {
        log("warn", "Couldn't add the shortcuts. You can still start Tartarus Settings from the install folder.");
    }

    if startup {
        if reg_set_sz(RUN_KEY, RUN_VALUE, &driver_command(&dest)) {
            log("ok", "The driver will start when you sign in to Windows.");
        } else {
            log("warn", "Couldn't turn on start at sign-in.");
        }
    } else {
        reg_delete_value(RUN_KEY, RUN_VALUE);
        log("ok", "The driver won't start at sign-in. Start it from the Start menu.");
    }

    let settings_exe = dest.join("tartarus_settings.exe");
    let mut ok = reg_set_sz(UNINSTALL_KEY, "DisplayName", APP_NAME);
    ok &= reg_set_sz(UNINSTALL_KEY, "DisplayVersion", VERSION);
    ok &= reg_set_sz(UNINSTALL_KEY, "Publisher", "open-tartarus-driver (miko2756 fork)");
    ok &= reg_set_sz(UNINSTALL_KEY, "DisplayIcon", &format!("{},0", settings_exe.display()));
    ok &= reg_set_sz(UNINSTALL_KEY, "InstallLocation", &dest.to_string_lossy());
    ok &= reg_set_sz(UNINSTALL_KEY, "UninstallString", &format!("\"{}\" --uninstall", uninstaller.display()));
    ok &= reg_set_sz(UNINSTALL_KEY, "URLInfoAbout", "https://github.com/miko2756/open-tartarus-driver");
    ok &= reg_set_dword(UNINSTALL_KEY, "NoModify", 1);
    ok &= reg_set_dword(UNINSTALL_KEY, "NoRepair", 1);
    ok &= reg_set_dword(UNINSTALL_KEY, "EstimatedSize", dir_size_kb(&dest));
    if !ok {
        log("warn", "Couldn't add the entry to Settings › Apps. Uninstall by running uninstall.exe in the install folder.");
    }

    log("run", "Setting up the D-pad, thumb button and wheel. If Windows asks for permission, click Yes.");
    match run_ps(WINUSB_PS, &["-Dest", &dest.to_string_lossy()]).as_str() {
        "DONE" => log("ok", "D-pad, thumb button and wheel set up."),
        "ALREADY" => log("ok", "D-pad, thumb button and wheel were already set up."),
        "STAGED" => log("ok", "D-pad, thumb button and wheel were set up before. The keypad isn't plugged in right now; they work as soon as it is."),
        "NOTFOUND" => log("warn", "The Tartarus Pro isn't plugged in, so the D-pad and wheel weren't set up. Plug it in and open Tartarus Settings: it offers to finish the setup."),
        "CANCELLED" => log("warn", "Skipped the D-pad and wheel setup (permission wasn't given). The 20 keys still work; run the installer again to set them up."),
        _ => log("warn", "The D-pad and wheel setup failed (details in %TEMP%\\tartarus-winusb-setup.log). The 20 keys still work."),
    }

    log("run", "Starting the driver…");
    match spawn_detached(&dest.join("tartarus_driver.exe"), &["tray"], &dest) {
        Ok(_) => log("ok", "The driver is running. Its icon is in the taskbar tray."),
        Err(e) => log("warn", &format!("Couldn't start the driver: {e}")),
    }
    Ok(())
}

// ------------------------------------------------------------------ uninstall

fn uninstall(keep_data: bool, log: Log) -> Result<(), String> {
    let dest = dest();
    log("run", "Closing the driver…");
    stop_running();
    if still_running() {
        return Err(STILL_RUNNING.into());
    }
    log("ok", "Driver closed.");

    log("run", "Removing shortcuts and giving the D-pad and wheel back to Windows. If Windows asks for permission, click Yes.");
    match run_ps(REMOVE_PS, &["-Dest", &dest.to_string_lossy()]).as_str() {
        "DONE" => log("ok", "Shortcuts removed. The D-pad and wheel use Windows' normal drivers again."),
        "NONE" => log("ok", "Shortcuts removed."),
        "CANCELLED" => log("warn", "Shortcuts removed. The D-pad and wheel still use WinUSB (permission wasn't given). They work again after reinstalling, or run winusb\\remove-winusb.ps1 as administrator."),
        _ => log("warn", "Shortcuts removed. Restoring the D-pad and wheel's normal drivers failed."),
    }

    reg_delete_value(RUN_KEY, RUN_VALUE);
    reg_delete_tree(UNINSTALL_KEY);
    log("ok", "Removed from sign-in startup and from Settings › Apps.");

    // Delete the files. The running uninstall.exe (and the folder, if it ends
    // up empty) are removed by a short-lived cmd after this process exits.
    log("run", "Deleting files…");
    // Compare resolved paths: the same folder can be spelled with a long or an
    // 8.3 short name (C:\Users\SPACEH~1\...).
    let me = std::env::current_exe().ok().and_then(|m| m.canonicalize().ok());
    let dest_real = dest.canonicalize().unwrap_or_else(|_| dest.clone());
    for entry in std::fs::read_dir(&dest).into_iter().flatten().flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if keep_data && (name == "config.toml" || name == "presets") {
            continue;
        }
        if me.is_some() && p.canonicalize().ok() == me {
            continue;
        }
        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    }
    let cache = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("TartarusDriver"));
    if let Some(c) = &cache {
        let _ = std::fs::remove_dir_all(c);
    }
    let mut script = String::from("ping -n 3 127.0.0.1 >nul");
    if let Some(m) = &me {
        if m.starts_with(&dest_real) {
            // canonicalize() gives a \\?\ path, which cmd's del doesn't accept.
            let plain = m.to_string_lossy().trim_start_matches(r"\\?\").to_string();
            script.push_str(&format!(" & del /f /q \"{plain}\""));
        }
    }
    script.push_str(&format!(" & rmdir \"{}\" 2>nul", dest.display()));
    // raw_arg: cmd doesn't understand the \" escaping that .arg() would add.
    let _ = quiet(Command::new("cmd.exe").raw_arg(format!("/d /c \"{script}\""))).spawn();
    log(
        "ok",
        if keep_data {
            "Files deleted. Your key binds and presets were kept in the install folder, so reinstalling brings them back."
        } else {
            "Files deleted, including your key binds and presets."
        },
    );
    Ok(())
}

// ------------------------------------------------------------------ window

fn run_window(uninstall_mode: bool) {
    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let icon = Icon::from_rgba(include_bytes!("../assets/icon64.rgba").to_vec(), 64, 64).ok();
    let title = if uninstall_mode { format!("Uninstall {APP_NAME}") } else { format!("{APP_NAME} {VERSION} Setup") };
    let window = WindowBuilder::new()
        .with_title(&title)
        .with_inner_size(LogicalSize::new(640.0, 640.0))
        .with_resizable(false)
        .with_maximizable(false)
        .with_theme(Some(Theme::Dark))
        .with_window_icon(icon)
        .build(&event_loop)
        .expect("could not create the setup window");

    let dest = dest();
    let installed_version = reg_get_sz(UNINSTALL_KEY, "DisplayVersion")
        .or_else(|| dest.join("tartarus_driver.exe").exists().then(|| "an older version".to_string()));
    let init = serde_json::json!({
        "mode": if uninstall_mode { "uninstall" } else { "install" },
        "version": VERSION,
        "dest": dest.to_string_lossy(),
        "installed": installed_version,
        "hasConfig": dest.join("config.toml").exists(),
        "startup": reg_get_sz(RUN_KEY, RUN_VALUE).is_some() || installed_version.is_none() || dest.join("run-tray.bat").exists(),
    });

    // WebView2 keeps its profile in a temp folder so uninstalling leaves nothing behind.
    let data_dir = std::env::temp_dir().join("TartarusDriverSetup.WebView2");
    let mut context = WebContext::new(Some(data_dir.clone()));
    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_background_color((17, 18, 22, 255))
        .with_initialization_script(&format!("window.SETUP = {init};"))
        .with_html(include_str!("ui.html"))
        .with_ipc_handler(move |req| handle_ipc(req.body(), &ipc_proxy))
        .build(&window)
        .expect("could not start WebView2 (is the Microsoft Edge WebView2 Runtime installed?)");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let _ = &context;
        match event {
            Event::UserEvent(AppEvent::Js(js)) => {
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(AppEvent::Exit) => *control_flow = ControlFlow::Exit,
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                // Closing mid-install is blocked by the page (it sends "close" only when allowed).
                let _ = webview.evaluate_script("window.requestClose && requestClose()");
            }
            Event::LoopDestroyed => {
                let _ = std::fs::remove_dir_all(&data_dir);
            }
            _ => {}
        }
    });
}

fn handle_ipc(body: &str, proxy: &EventLoopProxy<AppEvent>) {
    let Ok(msg) = serde_json::from_str::<serde_json::Value>(body) else { return };
    let flag = |k: &str| msg.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    match msg.get("cmd").and_then(|v| v.as_str()).unwrap_or("") {
        "install" | "uninstall" => {
            let is_install = msg["cmd"] == "install";
            let (startup, desktop, keep) = (flag("startup"), flag("desktop"), flag("keep"));
            let proxy = proxy.clone();
            std::thread::spawn(move || {
                let p2 = proxy.clone();
                let log = move |status: &str, text: &str| {
                    let _ = p2.send_event(AppEvent::Js(format!(
                        "step({}, {})",
                        serde_json::to_string(status).unwrap(),
                        serde_json::to_string(text).unwrap()
                    )));
                };
                let result = if is_install { install(startup, desktop, &log) } else { uninstall(keep, &log) };
                let js = match result {
                    Ok(()) => "finished(true, null)".to_string(),
                    Err(e) => format!("finished(false, {})", serde_json::to_string(&e).unwrap()),
                };
                let _ = proxy.send_event(AppEvent::Js(js));
            });
        }
        "open" => {
            let d = dest();
            let _ = spawn_detached(&d.join("tartarus_settings.exe"), &[], &d);
            let _ = proxy.send_event(AppEvent::Exit);
        }
        "close" => {
            let _ = proxy.send_event(AppEvent::Exit);
        }
        _ => {}
    }
}

