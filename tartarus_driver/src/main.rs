use hidapi::HidApi;
use std::env;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

mod config;
mod configui;
mod dpad;
mod emulate;
mod hypershift;
mod lighting;
mod tray;
mod vkname;
mod winusb;
mod repeat;
mod presets;
use windows::Win32::Foundation::BOOL;
use windows::Win32::System::Console::{FreeConsole, SetConsoleCtrlHandler};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, VIRTUAL_KEY, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT,
};

// ===========================================================================
// Locating config.toml / logs/run.log relative to where the binary is
// actually running from
// ===========================================================================
//
// A prior version resolved these paths at COMPILE time via
// `env!("CARGO_MANIFEST_DIR")`. That bakes in the absolute path of whichever
// machine built the binary — harmless for a local `cargo build`, but it means
// a binary built on a CI runner (e.g. `D:\a\open-tartarus-driver\...`) ships
// with that CI path hardcoded, so config.toml/run.log can never be found on
// a user's machine no matter where the exe is placed (confirmed in the wild
// via the GitHub Actions release build). Resolved at runtime instead:
//   - Distributed build: the exe sits next to config.toml/logs/ (the
//     packaged release layout), so its own directory is the right base.
//   - Dev build (`cargo run`/`cargo build`, debug or release): the exe lives
//     under `tartarus_driver/target/<profile>/`, so walk back up past
//     `target/<profile>` and the crate dir to the repo root, matching where
//     config.toml has always lived for development.
pub fn app_root() -> std::path::PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let looks_like_build_profile_dir = exe_dir
        .file_name()
        .is_some_and(|n| n == "debug" || n == "release");
    if looks_like_build_profile_dir
        && let Some(target_dir) = exe_dir.parent()
        && target_dir.file_name().is_some_and(|n| n == "target")
        && let Some(repo_root) = target_dir.parent().and_then(|p| p.parent())
    {
        return repo_root.to_path_buf();
    }
    exe_dir
}

pub fn config_path() -> std::path::PathBuf {
    app_root().join("config.toml")
}

fn log_path() -> std::path::PathBuf {
    app_root().join("logs").join("run.log")
}

// v1.0.6 hot-reload: config.toml's current mtime, or None if it can't be
// stat'd (missing, or some other I/O error) — a plain sentinel rather than
// panicking/crashing, since "no file" is an ordinary, already-handled state
// (config::load()/try_reload() both fall back gracefully). Comparing two
// `Option<SystemTime>` values with `!=` also means a config.toml that's
// created for the first time WHILE the driver is already running (None ->
// Some(...)) is correctly detected as a change, not just edits to an
// existing file.
fn config_mtime_now() -> Option<std::time::SystemTime> {
    std::fs::metadata(config_path()).and_then(|m| m.modified()).ok()
}

// ===========================================================================
// Always-on file logging
// ===========================================================================
//
// Piping stdout through `Tee-Object` from PowerShell has repeatedly failed in
// practice (wrong shell cwd, mangled multi-line pastes, etc.), losing test
// output. So the program writes its own log directly, independent of however
// it's invoked.
//
// The actual disk write happens on its own background thread, off of
// whichever thread called println!/eprintln!. This matters because the
// D-pad/wheel/Hypershift path (dpad.rs) and the analog key-read loop below
// both log on every single keystroke/wheel-notch transition, on the same
// thread that's also responsible for actually forwarding/remapping that
// event as fast as possible — a synchronous file write (a syscall, however
// fast) sitting in that path directly adds to input latency, which runs
// against this project's whole point. println!/eprintln! now only do a
// cheap in-memory channel send; the writer thread does the real I/O
// whenever it gets to it, however far behind that ends up being.
static LOG_SENDER: OnceLock<std::sync::mpsc::Sender<String>> = OnceLock::new();

fn init_log_file() {
    let path = log_path();
    // After an automatic reconnect (tray --after <pid>), keep the previous
    // run's log: it says why the reconnect happened.
    if std::env::args().any(|a| a == "--after") {
        let _ = std::fs::copy(&path, path.with_file_name("run-before-restart.log"));
    }
    // `logs/` is gitignored and not part of a fresh clone/release download
    // (see .gitignore), so it may not exist yet; File::create alone would
    // fail since it never creates missing parent directories.
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::File::create(&path) {
        Ok(mut file) => {
            let (tx, rx) = std::sync::mpsc::channel::<String>();
            let _ = LOG_SENDER.set(tx);
            std::thread::spawn(move || {
                use std::io::{Seek, Write};
                // `tray` mode is meant to run for days at a time, and every
                // keystroke/wheel-notch transition logs a line — cap the
                // file at ~5 MiB instead of growing it unbounded for the
                // life of the process. Restarting the file (rather than
                // deleting/renaming) keeps this thread's single open handle
                // valid throughout.
                const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
                let mut written: u64 = 0;
                for line in rx {
                    if written >= MAX_LOG_BYTES {
                        let _ = file.set_len(0);
                        let _ = file.rewind();
                        let _ = file.write_all(b"[log truncated at ~5 MiB; continuing]\n");
                        written = 0;
                    }
                    written += line.len() as u64 + 1;
                    let _ = file.write_all(line.as_bytes());
                    let _ = file.write_all(b"\n");
                }
            });
            std::println!("Logging to {}", path.display());
        }
        Err(e) => std::eprintln!(
            "WARNING: could not open log file {}: {e} (console-only)",
            path.display()
        ),
    }
}

// Shadow println!/eprintln! everywhere below this point so every existing
// call site gets file logging for free, with zero other changes needed.
// #[macro_export] (rather than relying on textual scoping) so config/'s
// submodules / configui.rs can use them too via `crate::{println, eprintln}`
// regardless of where `mod config;` etc. appear relative to these definitions.
#[macro_export]
macro_rules! println {
    () => {{ std::println!(); }};
    ($($arg:tt)*) => {{
        let s = format!($($arg)*);
        std::println!("{s}");
        if let Some(tx) = $crate::LOG_SENDER.get() {
            let _ = tx.send(s);
        }
    }};
}
#[macro_export]
macro_rules! eprintln {
    () => {{ std::eprintln!(); }};
    ($($arg:tt)*) => {{
        let s = format!($($arg)*);
        std::eprintln!("{s}");
        if let Some(tx) = $crate::LOG_SENDER.get() {
            let _ = tx.send(s);
        }
    }};
}

// Phase 4: loaded at startup (config.toml if present, else built-in
// placeholder defaults — see config/load.rs). v1.0.6: an `RwLock<Option<Arc<_>>>`
// rather than the earlier `OnceLock` specifically so `run_driver`'s loop can
// hot-swap it when config.toml changes on disk (see its ~1s mtime-poll
// block) without needing a reference threaded through every function —
// the Interception thread and the main analog-read loop both just call
// `cfg()` fresh whenever they need it. Reads (`cfg()`) are a cheap
// refcount-bump `Arc` clone; writes (reloads) happen at most ~once/sec, so
// there's no meaningful lock contention either way.
static CONFIG: RwLock<Option<Arc<config::DriverConfig>>> = RwLock::new(None);
fn cfg() -> Arc<config::DriverConfig> {
    CONFIG
        .read()
        .unwrap()
        .clone()
        .expect("CONFIG must be set at the start of main() before anything reads it")
}
fn set_cfg(new_cfg: config::DriverConfig) {
    *CONFIG.write().unwrap() = Some(Arc::new(new_cfg));
}

const VID: u16 = 0x1532;
const PID: u16 = 0x0244;

// Interface 1 / endpoint 0x82 emits this report ID for the 20 analog keys.
// Reverse-engineered via USBPcap capture on 2026-07-18 (docs/reference/logs/capture.pcap):
// byte[0] = report ID, byte[1..=20] = one 0-255 depth value per physical key.
// Confirmed 2026-07-18 (docs/reference/logs/keymap_log.txt): byte offset N == the number
// printed on keycap N (identity mapping, no permutation).
const ANALOG_REPORT_ID: u8 = 0x06;
const NUM_KEYS: usize = 20;

// Phase v1.0.5 (Hyper Shift redesign): the analog keymap now holds up to 3
// layers (index 0 = Default, 1 = Layer1, 2 = Layer2) instead of two fixed
// fields. Toggle-style Hypershift can cycle through 2 or 3 of them
// (config.toml's [hypershift] layer_count); momentary style always uses
// exactly layers 0/1 regardless of layer_count (see hypershift.rs).
pub const MAX_LAYERS: usize = 3;

// Hysteresis thresholds per docs/DESIGN.md §6.1 (recommended values). Phase 4:
// these are now specifically the BUILT-IN DEFAULT used by the config module
// whenever config.toml has no [actuation] section (or an invalid t_on/t_off
// pair) — see config::DriverConfig::defaults(). The actual analog loop below
// always reads the live values via cfg().actuation, never these consts
// directly.
const T_ON: u8 = 100;
const T_OFF: u8 = 80;

// TEST/PLACEHOLDER keymap — not a real layout, just enough to prove the
// hysteresis + SendInput pipeline end to end. key01..key20 -> '1'..'9','0','A'..'J'.
// Phase 4: this is now specifically the BUILT-IN DEFAULT used by the config module
// whenever config.toml doesn't override a given key (or doesn't exist at
// all) — see config::DriverConfig::defaults(). Editing this array changes
// what a machine with no config.toml (or an incomplete one) falls back to.
const TEST_KEYMAP: [VIRTUAL_KEY; NUM_KEYS] = [
    VIRTUAL_KEY(0x31), // key01 -> '1'
    VIRTUAL_KEY(0x32), // key02 -> '2'
    VIRTUAL_KEY(0x33), // key03 -> '3'
    VIRTUAL_KEY(0x34), // key04 -> '4'
    VIRTUAL_KEY(0x35), // key05 -> '5'
    VIRTUAL_KEY(0x36), // key06 -> '6'
    VIRTUAL_KEY(0x37), // key07 -> '7'
    VIRTUAL_KEY(0x38), // key08 -> '8'
    VIRTUAL_KEY(0x39), // key09 -> '9'
    VIRTUAL_KEY(0x30), // key10 -> '0'
    VIRTUAL_KEY(0x41), // key11 -> 'A'
    VIRTUAL_KEY(0x42), // key12 -> 'B'
    VIRTUAL_KEY(0x43), // key13 -> 'C'
    VIRTUAL_KEY(0x44), // key14 -> 'D'
    VIRTUAL_KEY(0x45), // key15 -> 'E'
    VIRTUAL_KEY(0x46), // key16 -> 'F'
    VIRTUAL_KEY(0x47), // key17 -> 'G'
    VIRTUAL_KEY(0x48), // key18 -> 'H'
    VIRTUAL_KEY(0x49), // key19 -> 'I'
    VIRTUAL_KEY(0x4A), // key20 -> 'J'
];

// TEST/PLACEHOLDER Layer1 (Hypershift) keymap — not a real layout, just enough
// to prove the layer switch end to end. key01..key20 -> F1..F20 so Layer1 hits
// are trivially distinguishable from the Default layer during testing.
const LAYER1_TEST_KEYMAP: [VIRTUAL_KEY; NUM_KEYS] = [
    VIRTUAL_KEY(0x70), // key01 -> F1
    VIRTUAL_KEY(0x71), // key02 -> F2
    VIRTUAL_KEY(0x72), // key03 -> F3
    VIRTUAL_KEY(0x73), // key04 -> F4
    VIRTUAL_KEY(0x74), // key05 -> F5
    VIRTUAL_KEY(0x75), // key06 -> F6
    VIRTUAL_KEY(0x76), // key07 -> F7
    VIRTUAL_KEY(0x77), // key08 -> F8
    VIRTUAL_KEY(0x78), // key09 -> F9
    VIRTUAL_KEY(0x79), // key10 -> F10
    VIRTUAL_KEY(0x7A), // key11 -> F11
    VIRTUAL_KEY(0x7B), // key12 -> F12
    VIRTUAL_KEY(0x7C), // key13 -> F13
    VIRTUAL_KEY(0x7D), // key14 -> F14
    VIRTUAL_KEY(0x7E), // key15 -> F15
    VIRTUAL_KEY(0x7F), // key16 -> F16
    VIRTUAL_KEY(0x80), // key17 -> F17
    VIRTUAL_KEY(0x81), // key18 -> F18
    VIRTUAL_KEY(0x82), // key19 -> F19
    VIRTUAL_KEY(0x83), // key20 -> F20
];

// TEST/PLACEHOLDER Layer2 (Hypershift toggle, 3rd layer) keymap — same
// throwaway style as TEST_KEYMAP/LAYER1_TEST_KEYMAP, only reachable when
// config.toml sets [hypershift] switch_style="toggle", layer_count=3. Reuses
// vkname.rs's 20 named specials (LEFT..INSERT) so it's trivially
// distinguishable from both other layers during testing without needing any
// new vkname vocabulary.
const LAYER2_TEST_KEYMAP: [VIRTUAL_KEY; NUM_KEYS] = [
    VIRTUAL_KEY(0x25), // key01 -> LEFT
    VIRTUAL_KEY(0x26), // key02 -> UP
    VIRTUAL_KEY(0x27), // key03 -> RIGHT
    VIRTUAL_KEY(0x28), // key04 -> DOWN
    VIRTUAL_KEY(0x20), // key05 -> SPACE
    VIRTUAL_KEY(0x0D), // key06 -> ENTER
    VIRTUAL_KEY(0x09), // key07 -> TAB
    VIRTUAL_KEY(0x1B), // key08 -> ESCAPE
    VIRTUAL_KEY(0x08), // key09 -> BACKSPACE
    VIRTUAL_KEY(0xA0), // key10 -> LSHIFT
    VIRTUAL_KEY(0xA1), // key11 -> RSHIFT
    VIRTUAL_KEY(0xA2), // key12 -> LCTRL
    VIRTUAL_KEY(0xA3), // key13 -> RCTRL
    VIRTUAL_KEY(0xA4), // key14 -> LALT
    VIRTUAL_KEY(0xA5), // key15 -> RALT
    VIRTUAL_KEY(0x24), // key16 -> HOME
    VIRTUAL_KEY(0x23), // key17 -> END
    VIRTUAL_KEY(0x21), // key18 -> PAGEUP
    VIRTUAL_KEY(0x22), // key19 -> PAGEDOWN
    VIRTUAL_KEY(0x2D), // key20 -> INSERT
];

// Set by console_ctrl_handler (Ctrl+C, Ctrl+Break, console window closed,
// logoff, or shutdown) so the main analog-read loop can notice and exit its
// own way — running the existing "force-release any key still logically
// held" cleanup at the bottom of main() — instead of Windows just killing
// the process outright, which would skip that cleanup and could leave a key
// stuck down on the OS. The loop's sleep granularity (500us) means this is
// noticed almost immediately, well within the few seconds Windows grants a
// console handler to actually exit.
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

// Set when the keypad's connection is lost (Windows resets USB devices on
// sleep/wake, or it was unplugged). The main loop then ends like a shutdown,
// and tray mode starts a fresh copy of itself that waits for the keypad and
// sets everything up again (WinUSB claims, the analog unlock, lighting).
pub(crate) static RESTART_REQUESTED: AtomicBool = AtomicBool::new(false);

// D-pad / thumb button / wheel state, for the settings page's "set it up"
// prompt: they only work once their USB interfaces are switched to WinUSB,
// which needs the keypad plugged in (the installer skips it otherwise).
pub(crate) const DPAD_WAITING: u8 = 0; // keypad not opened yet
pub(crate) const DPAD_ACTIVE: u8 = 1;
pub(crate) const DPAD_NEEDS_SETUP: u8 = 2;
pub(crate) const DPAD_SETTING_UP: u8 = 3;
pub(crate) static DPAD_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(DPAD_WAITING);
// Outcome of the last setup run from the settings page: done / failed /
// cancelled / missing. Kept for the page to report.
pub(crate) static DPAD_SETUP_RESULT: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);
// Only tray mode can restart itself, so only it offers the setup.
pub(crate) static TRAY_MODE: AtomicBool = AtomicBool::new(false);
// Set by the settings page: the restarted copy runs the WinUSB setup before
// it opens the keypad (the setup re-plugs the interfaces, so it can't run
// while this copy holds them open).
pub(crate) static SETUP_DPAD_ON_RESTART: AtomicBool = AtomicBool::new(false);

/// Runs installer/winusb/setup-winusb.ps1 elevated (Windows asks for
/// permission) and waits for it. Returns done / failed / cancelled / missing.
fn run_dpad_setup() -> &'static str {
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let root = app_root();
    let Some(script) = [root.join("winusb").join("setup-winusb.ps1"), root.join("installer").join("files").join("winusb").join("setup-winusb.ps1")]
        .into_iter()
        .find(|p| p.exists())
    else {
        eprintln!("[setup] setup-winusb.ps1 not found next to the driver; reinstall to set up the D-pad and wheel.");
        return "missing";
    };
    let log = std::env::temp_dir().join("tartarus-winusb-setup.log");
    println!("[setup] Setting up the D-pad, thumb button and wheel (Windows will ask for permission)...");
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let verb = wide("runas");
    let file = wide("powershell.exe");
    let params = wide(&format!(
        "-NoProfile -ExecutionPolicy Bypass -File \"{}\" -LogPath \"{}\"",
        script.display(),
        log.display()
    ));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: windows::core::PCWSTR(verb.as_ptr()),
        lpFile: windows::core::PCWSTR(file.as_ptr()),
        lpParameters: windows::core::PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                println!("[setup] Permission wasn't given; the D-pad and wheel stay as they are.");
                return "cancelled";
            }
            eprintln!("[setup] Couldn't start the setup: {e}");
            return "failed";
        }
        let _ = WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if code == 0 {
            println!("[setup] D-pad, thumb button and wheel set up.");
            "done"
        } else {
            eprintln!("[setup] Setup failed (exit code {code}); details in {}", log.display());
            "failed"
        }
    }
}

pub(crate) fn request_restart(reason: &str) {
    if !RESTART_REQUESTED.swap(true, Ordering::SeqCst) {
        println!("Reconnecting to the keypad: {reason}.");
    }
}

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
    BOOL(1) // handled: don't run Windows' default action (immediate termination)
}

// Left/Right pairs whose scan codes SendInput's own wVk-only path (wScan=0,
// no KEYEVENTF_SCANCODE — what every other key here relies on) does not
// reliably preserve. Confirmed on real hardware/Valorant (2026-07-27):
// LSHIFT arrived as RSHIFT, and RSHIFT arrived as nothing at all. Unlike
// Ctrl/Alt, Shift's two sides don't share a base scan code distinguished by
// the extended-key flag — they are genuinely different PC/AT Set 1 codes
// (0x2A vs 0x36) with no such flag to fall back on, so this pair is where
// Windows' own wVk->scancode derivation is known to fail. Ctrl/Alt use the
// same base code (Ctrl=0x1D, Alt=0x38) as their Left variant, extended for
// Right — included here too since they share the same theoretical risk
// (SendInput deriving the wrong one from wVk alone), even though only Shift
// has been confirmed broken in practice so far.
//
// Every other key (letters, digits, F-keys, media keys, etc.) keeps using
// the plain wVk-only path below unchanged, since that's already
// hardware-verified working — this table only overrides the handful of
// keys where it isn't.
fn explicit_scan_code(vk: VIRTUAL_KEY) -> Option<(u16, bool)> {
    // (scan code, is_extended)
    match vk {
        VK_LSHIFT => Some((0x2A, false)),
        VK_RSHIFT => Some((0x36, false)),
        VK_LCONTROL => Some((0x1D, false)),
        VK_RCONTROL => Some((0x1D, true)),
        VK_LMENU => Some((0x38, false)),
        VK_RMENU => Some((0x38, true)),
        _ => None,
    }
}

// Sends one key event. A VIRTUAL_KEY carrying vkname's modifier flags (a
// shortcut like CTRL+Z from config.toml) expands to: modifiers down, key
// down on press; key up, modifiers up (reverse order) on release.
pub(crate) fn send_key(vk: VIRTUAL_KEY, key_up: bool) {
    use vkname::{BASE_MASK, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN, PASSTHROUGH, RIGHT_CLICK};
    if vk == PASSTHROUGH || vk == RIGHT_CLICK {
        return;
    }
    let flags = vk.0 & !BASE_MASK;
    let base = VIRTUAL_KEY(vk.0 & BASE_MASK);
    // Software auto-repeat (see repeat.rs): SendInput keys never repeat on
    // their own. Shortcuts repeat only their base key.
    if key_up {
        repeat::key_up(base);
    } else {
        repeat::key_down(base);
    }
    if flags == 0 {
        return send_single_key(vk, key_up);
    }
    let mods: Vec<VIRTUAL_KEY> = [
        (MOD_CTRL, VK_LCONTROL),
        (MOD_SHIFT, VK_LSHIFT),
        (MOD_ALT, VK_LMENU),
        (MOD_WIN, VK_LWIN),
    ]
    .iter()
    .filter(|(f, _)| flags & f != 0)
    .map(|(_, k)| *k)
    .collect();
    if key_up {
        send_single_key(base, true);
        for m in mods.iter().rev() {
            send_single_key(*m, true);
        }
    } else {
        for m in &mods {
            send_single_key(*m, false);
        }
        send_single_key(base, false);
    }
}

/// One auto-repeat key-down (repeat.rs), like a real keyboard's typematic
/// repeat: another key-down with no key-up in between.
pub(crate) fn send_repeat(vk: VIRTUAL_KEY) {
    send_single_key(vk, false);
}

fn send_single_key(vk: VIRTUAL_KEY, key_up: bool) {
    let key_up_flag = if key_up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    let ki = match explicit_scan_code(vk) {
        // Scan-code-based send: wVk is ignored by SendInput once
        // KEYEVENTF_SCANCODE is set, so it's left at 0 per the documented
        // contract for that flag.
        Some((scan, extended)) => {
            let mut flags = key_up_flag | KEYEVENTF_SCANCODE;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            }
        }
        // Unchanged, hardware-verified path for every other key.
        None => KEYBDINPUT {
            wVk: vk,
            wScan: 0,
            dwFlags: key_up_flag,
            time: 0,
            dwExtraInfo: 0,
        },
    };
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

// docs/DESIGN.md §6② step 3: on the transition BACK TO Default (from any other
// layer — not on every transition, and specifically not on the Default ->
// Layer1/Layer2 press edge), force-send KeyUp for every key still logically
// down so nothing stays stuck sending a non-Default layer's key after
// returning to Default. (If the physical key is still past T_ON afterwards,
// the next report re-presses it fresh under Default.) A key already held
// when Hyper Shift engages (leaving Default) deliberately keeps sending
// whatever it was pressed with for the rest of that hold — this is the
// original, hardware-verified momentary design, and generalizing it to fire
// on every transition (tried briefly during v1.0.5 development) turned out
// to be a real regression: it force-released+re-pressed an already-held key
// the instant Hyper Shift engaged, sending both the Default and the new
// layer's key back-to-back instead of a clean switch. Shared by the real
// driver loop and `emulate` mode (see emulate.rs) so both exercise this edge
// exactly the same way.
pub(crate) fn force_keyup_on_layer_change(
    pressed_vk: &mut [Option<VIRTUAL_KEY>; NUM_KEYS],
    start: Instant,
) {
    for (i, slot) in pressed_vk.iter_mut().enumerate() {
        if let Some(vk) = slot.take() {
            send_key(vk, true);
            println!(
                "[t={:>8.3}s] key{:02} UP   (forced: Hyper Shift layer changed)",
                start.elapsed().as_secs_f64(),
                i + 1
            );
        }
    }
}

fn layer_name(layer: usize) -> String {
    if layer == 0 {
        "Default".to_string()
    } else {
        format!("Layer{layer}")
    }
}

// Runs the hysteresis + keymap + SendInput decision for one already-parsed
// analog report: `depths[i]` is the 0-255 depth for key(i+1) (report ID 6,
// bytes[1..=NUM_KEYS]). `layer` is the active Hyper Shift layer index (0 =
// Default, per hypershift::CURRENT_LAYER — always < MAX_LAYERS). Shared by
// the real driver loop (fed from an actual HID read) and `emulate` mode (fed
// from a synthetic depth array typed at a terminal — see emulate.rs), so
// both exercise identical logic bit-for-bit.
pub(crate) fn process_key_depths(
    depths: &[u8; NUM_KEYS],
    layer: usize,
    pressed_vk: &mut [Option<VIRTUAL_KEY>; NUM_KEYS],
    start: Instant,
) {
    for i in 0..NUM_KEYS {
        let depth = depths[i];
        let (t_on, t_off) = cfg().actuation.for_key(i);
        if pressed_vk[i].is_none() && depth > t_on {
            let vk = cfg().analog.layers[layer][i];
            pressed_vk[i] = Some(vk);
            send_key(vk, false);
            println!(
                "[t={:>8.3}s] key{:02} DOWN (depth={:#04x}, layer={})",
                start.elapsed().as_secs_f64(),
                i + 1,
                depth,
                layer_name(layer)
            );
        } else if depth < t_off
            && let Some(vk) = pressed_vk[i].take()
        {
            send_key(vk, true);
            println!(
                "[t={:>8.3}s] key{:02} UP   (depth={:#04x})",
                start.elapsed().as_secs_f64(),
                i + 1,
                depth
            );
        }
    }
}

// Filters hidapi's device list down to the Tartarus Pro's collections that
// are actually readable: matching VID/PID, minus the two boot collections
// (Usage Page 0x01, Usage 0x02 "Mouse" / 0x06 "Keyboard") that Windows' HID
// class driver claims exclusively (ReadFile on them always fails with
// ACCESS_DENIED). Shared by open_analog_devices below (which exits the
// process if this comes back empty — fine for the driver's fail-fast CLI
// startup) and configui's try_open_analog_devices (which must fail soft
// instead, since it runs inside the long-lived config web server).
pub(crate) fn analog_device_infos(api: &HidApi) -> Vec<hidapi::DeviceInfo> {
    api.device_list()
        .filter(|d| d.vendor_id() == VID && d.product_id() == PID)
        .filter(|d| !(d.usage_page() == 0x0001 && (d.usage() == 0x0002 || d.usage() == 0x0006)))
        .cloned()
        .collect()
}

fn open_analog_devices(api: &HidApi) -> Vec<(i32, hidapi::HidDevice)> {
    let infos = analog_device_infos(api);

    if infos.is_empty() {
        eprintln!(
            "Tartarus Pro (VID {:#06x} / PID {:#06x}) not found. Is it plugged in?",
            VID, PID
        );
        std::process::exit(1);
    }

    let mut devices = Vec::new();
    for info in &infos {
        match info.open_device(api) {
            Ok(device) => {
                if let Err(e) = device.set_blocking_mode(false) {
                    eprintln!(
                        "[if{}] failed to set non-blocking mode: {e}",
                        info.interface_number()
                    );
                    continue;
                }
                devices.push((info.interface_number(), device));
            }
            Err(e) => {
                eprintln!(
                    "[if{}] failed to open (skipping): {e}",
                    info.interface_number()
                );
            }
        }
    }

    if devices.is_empty() {
        eprintln!("No interfaces could be opened.");
        std::process::exit(1);
    }

    devices
}

// Interface 2's control channel (analog unlock, lighting). Normally an HID
// feature report; when interface 2 is bound to WinUSB (installer/winusb) the
// HID collection no longer exists and the same report goes out as a WinUSB
// control transfer instead.
pub(crate) enum ControlChannel {
    Hid(hidapi::HidDevice),
    WinUsb(&'static winusb::WinUsbDevice),
}

impl ControlChannel {
    pub(crate) fn send_feature_report(&self, data: &[u8]) -> Result<(), String> {
        match self {
            ControlChannel::Hid(d) => d.send_feature_report(data).map_err(|e| e.to_string()),
            ControlChannel::WinUsb(d) => d.send_feature_report(data),
        }
    }
}

fn open_razer_control_device(api: &HidApi) -> Option<ControlChannel> {
    let info = api
        .device_list()
        .find(|d| d.vendor_id() == VID && d.product_id() == PID && d.usage_page() == 0x0001 && d.usage() == 0x0002)
        .cloned();
    if let Some(info) = info {
        match info.open_device(api) {
            Ok(d) => return Some(ControlChannel::Hid(d)),
            Err(e) => eprintln!("[razer] Interface 2 (Razer Control Device) open failed: {e}"),
        }
    }
    winusb::device().map(ControlChannel::WinUsb)
}

// Build an arbitrary razer_report (91 bytes incl. leading report-ID 0 byte).
// CRC = XOR of struct bytes 2..88 (i.e. buf[3..89] here, after the report-ID byte).
fn build_razer_cmd(txn: u8, class: u8, cmd: u8, args: &[u8]) -> [u8; 91] {
    let mut buf = [0u8; 91];
    buf[2] = txn;
    buf[6] = args.len() as u8; // data_size
    buf[7] = class;
    buf[8] = cmd;
    buf[9..9 + args.len()].copy_from_slice(args);
    let mut crc = 0u8;
    for b in &buf[3..89] {
        crc ^= *b;
    }
    buf[89] = crc;
    buf
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    init_log_file();
    println!("tartarus_driver v{VERSION}");

    let subcommand = env::args().nth(1);
    match subcommand.as_deref() {
        Some("configui") => {
            configui::run_configui_server();
            return;
        }
        Some("tray") => {
            run_tray_mode();
            return;
        }
        Some("emulate") => {
            emulate::run_emulator();
            return;
        }
        _ => {}
    }

    // Historical one-shot investigation subcommands (`razerheartbeat`,
    // `razermode`, `razerinit`/`razerburst`, `enumall`, and the earlier
    // `rawinputlog`) were removed 2026-07-20 once Phase 1-3 and the
    // Interception-based D-pad/wheel/middle-click remap were all fully
    // verified on real hardware and superseded them — their findings are
    // preserved in `docs/research_internal.md` and this file's other doc comments
    // (e.g. the device-mode-3 unlock sequence right below, and the
    // Interception module doc comment above `run_interception_thread`).
    // Interception's own per-event "[dpad] Interception device N hardware
    // id: ... -> TARTARUS/other" log line gives the same device-
    // classification observability during normal operation that
    // `rawinputlog`/`enumall` used to provide standalone.

    // No argument (the normal day-to-day invocation) -> run indefinitely,
    // stopped only by Ctrl+C/console close (see console_ctrl_handler below).
    // An explicit numeric argument still time-boxes the run, as before —
    // useful for scripted tests. 0 explicitly also means "forever".
    let duration_secs: u64 = subcommand.and_then(|s| s.parse().ok()).unwrap_or(0);
    let run_forever = duration_secs == 0;

    unsafe {
        if SetConsoleCtrlHandler(Some(console_ctrl_handler), true).is_err() {
            eprintln!(
                "WARNING: failed to install Ctrl+C handler — stopping via Ctrl+C may leave a \
                 key stuck down if one happens to be held at that exact moment. Ctrl+C still \
                 works to end the process, just without the usual cleanup."
            );
        }
    }

    run_driver(run_forever, duration_secs);
}

// `tray` subcommand: a background, console-window-free mode with a system
// tray icon instead (see tray.rs). Detaches the console (best-effort —
// there may not even be one, e.g. if launched from a shortcut) so this
// doesn't leave a window open, starts configui's web server so the tray
// menu's "設定を開く" always has something to point the browser at, spawns
// the tray icon itself, then runs the exact same driver loop as the normal
// path — indefinitely, stopped by the tray menu's "終了" (or Ctrl+C, on the
// off chance a console is still attached after all).
fn run_tray_mode() {
    unsafe {
        let _ = FreeConsole();
    }

    // Started by an automatic reconnect: wait for the old copy to finish
    // exiting, so the keypad, the WinUSB interfaces and the settings port
    // are free before this one claims them.
    // After sleep, the old copy can take many seconds to exit: Windows only
    // lets it go once its I/O on the dead USB connections has been torn down.
    let args: Vec<String> = std::env::args().collect();
    let after_pid = args
        .iter()
        .position(|a| a == "--after")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse::<u32>().ok());
    if let Some(pid) = after_pid {
        println!("Restarted to reconnect the keypad; waiting for the previous copy (pid {pid}) to exit...");
        unsafe {
            use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let _ = WaitForSingleObject(h, 60_000);
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
        }
    }

    // Only one tray driver at a time: a second copy would fight the first
    // for the keypad and send every key twice. The mutex handle is leaked on
    // purpose so it lives as long as this process. A restarted copy keeps
    // trying for a minute, in case the old one is still on its way out.
    let give_up = Instant::now() + Duration::from_secs(if after_pid.is_some() { 60 } else { 0 });
    loop {
        let taken = unsafe {
            use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
            use windows::Win32::System::Threading::CreateMutexW;
            match CreateMutexW(None, true, windows::core::w!("Local\\TartarusDriverTray")) {
                Ok(h) if GetLastError() == ERROR_ALREADY_EXISTS => {
                    let _ = CloseHandle(h);
                    false
                }
                // Never closed: the handle holds the lock until exit.
                Ok(_) => true,
                Err(_) => true,
            }
        };
        if taken {
            break;
        }
        if Instant::now() >= give_up {
            println!("tartarus_driver is already running; this copy exits.");
            // Let the log thread write that line before the process ends.
            std::thread::sleep(Duration::from_millis(300));
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if after_pid.is_some() {
        println!("Previous copy has exited; reconnecting.");
    }

    TRAY_MODE.store(true, Ordering::SeqCst);
    std::thread::spawn(configui::run_configui_server);
    tray::spawn_tray_icon_thread();

    // Asked for from the settings page: set up the D-pad, thumb button and
    // wheel before opening the keypad, then let Windows finish re-plugging
    // those interfaces.
    if args.iter().any(|a| a == "--setup-dpad") {
        DPAD_STATE.store(DPAD_SETTING_UP, Ordering::SeqCst);
        let result = run_dpad_setup();
        if let Ok(mut r) = DPAD_SETUP_RESULT.lock() {
            *r = Some(result);
        }
        DPAD_STATE.store(DPAD_WAITING, Ordering::SeqCst);
        if result == "done" {
            std::thread::sleep(Duration::from_secs(3));
        }
    }

    // Started at sign-in, the keypad may not be plugged in (or ready) yet:
    // wait for it instead of exiting. The tray icon and settings page stay
    // available meanwhile.
    let mut announced = false;
    loop {
        if let Ok(api) = HidApi::new()
            && !analog_device_infos(&api).is_empty()
        {
            break;
        }
        if SHUTDOWN_REQUESTED.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if !announced {
            println!("Waiting for the Tartarus Pro to be plugged in...");
            announced = true;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    if announced {
        // Give Windows a moment to finish setting up all of its interfaces.
        std::thread::sleep(Duration::from_secs(2));
    }

    // A wake-from-sleep while still waiting for the keypad needs no restart:
    // everything below is opened fresh anyway.
    RESTART_REQUESTED.store(false, Ordering::SeqCst);
    run_driver(true, 0);

    if RESTART_REQUESTED.load(Ordering::SeqCst) && !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
        tray::remove_icon();
        match std::env::current_exe() {
            Ok(exe) => {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                let mut args = vec!["tray".to_string(), "--after".to_string(), std::process::id().to_string()];
                if SETUP_DPAD_ON_RESTART.load(Ordering::SeqCst) {
                    args.push("--setup-dpad".to_string());
                }
                let spawned = std::process::Command::new(exe)
                    .args(&args)
                    .current_dir(app_root())
                    .creation_flags(CREATE_NO_WINDOW)
                    // This process has no console, so its standard handles
                    // may be invalid; passing them on makes the spawn fail.
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
                if let Err(e) = spawned {
                    eprintln!("Couldn't restart the driver: {e}. Start it again from the Start menu.");
                }
            }
            Err(e) => eprintln!("Couldn't restart the driver: {e}. Start it again from the Start menu."),
        }
        // Give the log thread a moment, then end at once. A normal exit runs
        // every library's shutdown code, which can hang on the keypad's dead
        // USB handles after sleep and keep the new copy waiting.
        std::thread::sleep(Duration::from_millis(200));
        unsafe {
            use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
            let _ = TerminateProcess(GetCurrentProcess(), 0);
        }
        std::process::exit(0);
    }
}

// The actual analog-key-read + hysteresis + SendInput driver loop, shared by
// the normal (console) invocation and `tray` mode. `duration_secs` is
// ignored when `run_forever` is true.
fn run_driver(run_forever: bool, duration_secs: u64) {
    let api = HidApi::new().expect("hidapi init failed");

    // Reverse-engineered 2026-07-18 (see try_razer_mode / docs/research_internal.md
    // §2): the device only streams analog reports on Interface 1
    // after Interface 2 (Razer Control Device) is told to enter "device mode 3"
    // via this class-0x00/cmd-0x04 feature report. Synapse sends this at
    // startup and mode 0 on exit; this is the *entire* lock/unlock mechanism —
    // no Synapse process needs to be running, we just need to send this once.
    let devices = open_analog_devices(&api);

    // Phase 4: load config.toml (or built-in placeholder defaults) once,
    // before either the Hypershift hook thread or the Interception thread
    // starts — both read it via cfg() fresh on every event, and v1.0.6's
    // hot-reload (below) is the only thing that ever calls set_cfg() again
    // after this. Loaded here (rather than after the unlock block below)
    // because the lighting command, if any is configured, is sent once at
    // startup right alongside the mode-3 unlock, using the same Interface 2
    // handle.
    set_cfg(config::load());
    let mut config_mtime = config_mtime_now();
    let mut last_reload_check = Instant::now();

    // Kept open (not just a local inside this block) for the lifetime of the
    // function: the layer-indicator LED (below) needs to send a command on
    // every Hypershift press/release, using this same Interface 2 handle.
    let ctrl = open_razer_control_device(&api);
    match &ctrl {
        Some(ctrl) => {
            let cmd = build_razer_cmd(0x01, 0x00, 0x04, &[0x03, 0x00]);
            match ctrl.send_feature_report(&cmd) {
                Ok(()) => println!("Sent device-mode-3 unlock command to Interface 2."),
                Err(e) => eprintln!("WARNING: failed to send unlock command: {e} (analog data may not flow)"),
            }
            if let Some(lighting_cfg) = &cfg().lighting {
                lighting::apply(ctrl, lighting_cfg);
            }
            if let Some(indicator) = &cfg().layer_indicator {
                // Start in the "off" (Default layer) state; the loop below
                // sends the "on" state the moment Hypershift is first held.
                lighting::set_layer_indicator(ctrl, &indicator.color, false);
            }
        }
        None => eprintln!("WARNING: Interface 2 (Razer Control Device) not found; analog data may not flow."),
    }

    if run_forever {
        println!(
            "Opened {} HID interface(s). Running until Ctrl+C — press keys on the Tartarus Pro now.",
            devices.len()
        );
    } else {
        println!(
            "Opened {} HID interface(s). Running for {duration_secs}s — press keys on the Tartarus Pro now.",
            devices.len()
        );
    }

    // D-pad / thumb / wheel remapping goes through WinUSB only (see
    // winusb.rs). The Interception kernel filter is deliberately never used:
    // kernel-level anti-cheat flags it. Without WinUSB set up, those inputs
    // simply stay as Windows' normal arrows / Alt / wheel and nothing hooks
    // or blocks the user's real keyboard.
    let dpad_ok = winusb::spawn_input_threads();
    DPAD_STATE.store(if dpad_ok { DPAD_ACTIVE } else { DPAD_NEEDS_SETUP }, Ordering::SeqCst);
    if !dpad_ok {
        eprintln!(
            "WARNING: WinUSB isn't set up for the keypad, so the D-pad, thumb button and wheel keep their normal Windows behavior (no remapping). Run installer/winusb/setup-winusb.ps1 as administrator to enable it."
        );
    }

    // NOTE: reading these HidDevice handles from a *different* thread than the
    // one that opened them silently returned zero reports in testing on
    // Windows (2026-07-18) even though the exact same read loop works fine
    // on the opening thread. So for now this stays single-threaded: read +
    // hysteresis + SendInput all happen in the same loop. Revisit docs/DESIGN.md's
    // two-thread split later if this turns out to matter for latency.
    // Per-key "logically down" tracking. Some(vk) = down, storing the VK that
    // was actually sent at press time, so KeyUp (normal, forced-by-layer-exit,
    // or forced-at-shutdown) always releases under the keymap the key was
    // pressed with, even if the layer changed in between.
    let mut pressed_vk: [Option<VIRTUAL_KEY>; NUM_KEYS] = [None; NUM_KEYS];
    let mut layer_prev: usize = 0;
    let start = Instant::now();
    let deadline = Duration::from_secs(duration_secs);
    let mut buf = [0u8; 64];

    // Last time any analog interface answered a read (with data or "nothing
    // new"). Reads only fail like this once the device is gone.
    let mut last_alive = Instant::now();

    while !SHUTDOWN_REQUESTED.load(Ordering::SeqCst)
        && !RESTART_REQUESTED.load(Ordering::SeqCst)
        && (run_forever || start.elapsed() < deadline)
    {
        // v1.0.6 hot-reload: check config.toml's mtime at most once/sec (a
        // stat() syscall on every 500us tick would be wasteful; ~1s is
        // still plenty responsive for "saved via configui or a text
        // editor"). try_reload() either returns a fully-parsed new config
        // (swapped in below) or None (old config kept as-is) — see its doc
        // comment in config/load.rs for why a syntax error must never fall back
        // to hardcoded defaults on a live reload the way startup's load()
        // does.
        if last_reload_check.elapsed() >= Duration::from_secs(1) {
            last_reload_check = Instant::now();
            let mtime = config_mtime_now();
            if mtime != config_mtime {
                config_mtime = mtime;
                match config::try_reload() {
                    Some(new_cfg) => {
                        set_cfg(new_cfg);
                        println!("config.toml reloaded — new settings now active.");
                        // Any keymap/actuation/layer meaning a currently-held
                        // key had may no longer be valid under the new
                        // config: force a clean reset, same spirit as the
                        // "returned to Default" edge below.
                        force_keyup_on_layer_change(&mut pressed_vk, start);
                        hypershift::CURRENT_LAYER.store(0, Ordering::SeqCst);
                        if let Some(ctrl) = &ctrl {
                            if let Some(lighting_cfg) = &cfg().lighting {
                                lighting::apply(ctrl, lighting_cfg);
                            }
                            if let Some(indicator) = &cfg().layer_indicator {
                                lighting::set_layer_indicator(ctrl, &indicator.color, false);
                            }
                        }
                    }
                    None => eprintln!(
                        "WARNING: config.toml changed but could not be reloaded (missing or \
                         invalid TOML) — keeping the previous settings until this is fixed."
                    ),
                }
            }
        }

        let layer = hypershift::CURRENT_LAYER.load(Ordering::SeqCst) as usize;

        // On any Hyper Shift layer change: reflect it on the indicator LED
        // (if configured — on for any non-Default layer, off for Default;
        // TASK-009: unverified on real hardware whether this LED actually
        // lights, kept as a harmless opt-in regardless).
        if layer != layer_prev
            && let Some(ctrl) = &ctrl
            && let Some(indicator) = &cfg().layer_indicator
        {
            lighting::set_layer_indicator(ctrl, &indicator.color, layer != 0);
        }
        // Force-send KeyUp for every key still logically down, but ONLY on
        // the transition back to Default (from any other layer) — NOT on
        // every transition. This matches the original, hardware-verified
        // momentary design exactly (docs/DESIGN.md §6② step 3): a key already
        // held when Hyper Shift engages keeps sending whatever it was
        // pressed with for the rest of that hold, and only gets forcibly
        // reset when the layer returns to Default. v1.0.5 initially
        // generalized this to fire on EVERY transition (including the
        // Default->Layer1 press edge), which turned out to be a real
        // regression: an analog key already held under Default would get an
        // immediate KeyUp+KeyDown pair the instant Hyper Shift engaged,
        // visibly sending BOTH the Default and Layer1 key in quick
        // succession (e.g. "1" then "6") instead of a clean switch —
        // reverted back to this narrower, originally-verified condition.
        if layer_prev != 0 && layer == 0 {
            force_keyup_on_layer_change(&mut pressed_vk, start);
        }
        layer_prev = layer;

        let mut any_alive = false;
        for (_interface, device) in &devices {
            if let Ok(len) = device.read(&mut buf) {
                any_alive = true;
                if len < 1 + NUM_KEYS || buf[0] != ANALOG_REPORT_ID {
                    continue;
                }
                let depths: [u8; NUM_KEYS] = buf[1..1 + NUM_KEYS].try_into().unwrap();
                process_key_depths(&depths, layer, &mut pressed_vk, start);
            }
        }
        if any_alive {
            last_alive = Instant::now();
        } else if run_forever && last_alive.elapsed() > Duration::from_secs(3) {
            request_restart("the keypad stopped responding (sleep, or unplugged)");
        }
        std::thread::sleep(Duration::from_micros(500));
    }

    // Safety: force-release any key still held when the loop ends so we
    // never leave a stuck key pressed on the OS.
    for slot in pressed_vk.iter_mut() {
        if let Some(vk) = slot.take() {
            send_key(vk, true);
        }
    }
    dpad::release_held_dpad_test_keys();

    println!("Done.");
}
