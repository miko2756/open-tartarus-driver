// System tray icon for the `tray` subcommand. Runs on its own thread with
// its own hidden window and message loop — the same "auxiliary thread, own
// message pump" pattern already used for the Hypershift hook thread
// (spawn_hypershift_hook_thread), just with a real (invisible) window
// instead of a message-only one, because Shell_NotifyIconW needs an HWND
// that can receive the taskbar callback message and TrackPopupMenu needs a
// window to anchor the popup to.
//
// Menu: "Open settings" opens the settings app (assumed already running —
// see run_tray_mode in main.rs, which starts it on its own thread before this
// one) in the default browser; a disabled "バージョン: vX.Y.Z" line for at-a-
// glance version info; "アップデートを確認" opens the public repo's Releases
// page (no auto-update check of any kind — this project makes no background
// network calls on its own, by design; it's just a shortcut to the URL);
// "終了" sets the same SHUTDOWN_REQUESTED flag the console Ctrl handler uses,
// so the main analog-read loop exits through its normal cleanup path (force-
// releasing any held key) exactly the same way either shutdown trigger would.

use crate::{eprintln, println, SHUTDOWN_REQUESTED};
use std::sync::atomic::Ordering;
use windows::core::w;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer,
    RegisterWindowMessageW, SetTimer, WM_TIMER,
    DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, TrackPopupMenu, TranslateMessage, HICON, IDI_APPLICATION, MF_DISABLED,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, SW_SHOWNORMAL, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
    WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSEXW, WS_OVERLAPPED,
};

const WM_TRAYICON: u32 = WM_APP + 1;
const IDM_OPEN_SETTINGS: usize = 1;
const IDM_QUIT: usize = 2;
const IDM_VERSION: usize = 3;
const IDM_CHECK_UPDATES: usize = 4;
const TRAY_ICON_ID: u32 = 1;
const CLASS_NAME: PCWSTR = w!("TartarusDriverTrayWindowClass");
const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_APMRESUMESUSPEND: usize = 0x7;
const PBT_APMRESUMEAUTOMATIC: usize = 0x12;

// The tray window, so the icon can be removed before an automatic restart
// (otherwise a stale icon lingers until the mouse passes over it).
static TRAY_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

static TRAY_ICON: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
// "TaskbarCreated" is broadcast when Explorer (re)starts, which wipes every
// tray icon; the icon has to be added again then.
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const RETRY_TIMER_ID: usize = 1;

fn add_icon(hwnd: HWND) -> bool {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAYICON,
        hIcon: HICON(TRAY_ICON.load(Ordering::SeqCst) as _),
        ..Default::default()
    };
    let tip: Vec<u16> = "Tartarus Driver\0".encode_utf16().collect();
    for (dst, src) in nid.szTip.iter_mut().zip(tip.iter()) {
        *dst = *src;
    }
    unsafe {
        // NIM_ADD can report failure after a timeout even though the icon
        // was added; NIM_MODIFY succeeding means it is there.
        Shell_NotifyIconW(NIM_ADD, &nid).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool()
    }
}

pub fn remove_icon() {
    let raw = TRAY_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    let nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(raw as _),
        uID: TRAY_ICON_ID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

// Public repo's Releases page — where a newer version, if any, would be
// published. This project has no auto-update check of its own (no telemetry,
// no background network calls by design); this menu item just saves the user
// from having to remember the URL.
const RELEASES_URL: &str = "https://github.com/miko2756/open-tartarus-driver/releases";

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            // Pre-NIM_SETVERSION(4) behavior (which we never opt into): lParam
            // is simply the mouse event code, not packed with anything else.
            let event = lparam.0 as u32;
            if event == WM_LBUTTONUP {
                open_settings_page();
            } else if event == WM_RBUTTONUP {
                show_context_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 & 0xffff {
                IDM_OPEN_SETTINGS => open_settings_page(),
                IDM_CHECK_UPDATES => open_releases_page(),
                IDM_QUIT => {
                    println!("[tray] Quit selected; shutting down.");
                    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
                    // The main loop normally exits within milliseconds. If the
                    // driver is stuck elsewhere (still starting up, waiting on
                    // the device), end the process anyway so Quit always works.
                    std::thread::spawn(|| {
                        std::thread::sleep(std::time::Duration::from_secs(3));
                        std::process::exit(0);
                    });
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == RETRY_TIMER_ID => {
            if add_icon(hwnd) {
                unsafe {
                    let _ = KillTimer(hwnd, RETRY_TIMER_ID);
                }
                println!("[tray] tray icon shown.");
            }
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::SeqCst) => {
            if !add_icon(hwnd) {
                unsafe {
                    SetTimer(hwnd, RETRY_TIMER_ID, 2000, None);
                }
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            // Windows resets USB devices across sleep, which leaves the
            // driver's open handles dead. On resume, reconnect from scratch.
            if wparam.0 == PBT_APMRESUMEAUTOMATIC || wparam.0 == PBT_APMRESUMESUSPEND {
                println!("[tray] Windows resumed from sleep.");
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    crate::request_restart("Windows woke from sleep");
                });
            }
            LRESULT(1)
        }
        WM_DESTROY => {
            let nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn show_context_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, IDM_OPEN_SETTINGS, w!("Open settings"));
        let version_label = to_wide(&format!("Version: v{}", crate::VERSION));
        let _ = AppendMenuW(
            menu,
            MF_STRING | MF_GRAYED | MF_DISABLED,
            IDM_VERSION,
            PCWSTR(version_label.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_STRING, IDM_CHECK_UPDATES, w!("Check for updates (GitHub)"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, IDM_QUIT, w!("Quit"));
        let mut point = Default::default();
        let _ = GetCursorPos(&mut point);
        // Undocumented-but-required Win32 gotcha for tray-icon popup menus:
        // without bringing the (invisible) window to the foreground first,
        // TrackPopupMenu's menu can fail to close when the user clicks
        // elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_LEFTALIGN, point.x, point.y, 0, hwnd, None);
    }
}

fn open_settings_page() {
    // Prefer the settings app (Tartarus Settings.exe, installed next to this
    // exe); fall back to the same page in the default browser.
    let app = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("tartarus_settings.exe")))
        .filter(|p| p.exists());
    if let Some(app) = app {
        use std::process::Stdio;
        let spawned = std::process::Command::new(&app)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if spawned.is_ok() {
            return;
        }
    }
    unsafe {
        let _ = ShellExecuteW(None, w!("open"), w!("http://127.0.0.1:7878/"), None, None, SW_SHOWNORMAL);
    }
}

fn open_releases_page() {
    unsafe {
        let url = to_wide(RELEASES_URL);
        let _ = ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn spawn_tray_icon_thread() {
    std::thread::spawn(|| unsafe {
        let hinstance = GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            eprintln!("[tray] WARNING: failed to register tray window class; tray icon disabled.");
            return;
        }

        let hwnd = match CreateWindowExW(
            Default::default(),
            CLASS_NAME,
            w!("Tartarus Driver"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[tray] WARNING: failed to create tray window: {e}; tray icon disabled.");
                return;
            }
        };

        TRAY_HWND.store(hwnd.0 as isize, Ordering::SeqCst);

        // The app icon embedded by build.rs (resource ID 1), else the stock one.
        let icon: HICON = LoadIconW(hinstance, PCWSTR(1 as _))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default();
        TRAY_ICON.store(icon.0 as isize, Ordering::SeqCst);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::SeqCst);

        if add_icon(hwnd) {
            println!("[tray] tray icon shown; right-click it for the menu (Open settings / Quit).");
        } else {
            // Right after sign-in or waking from sleep the taskbar may not be
            // ready yet. Keep trying every 2 seconds until it takes the icon.
            println!("[tray] taskbar not ready yet; will keep trying to add the tray icon.");
            SetTimer(hwnd, RETRY_TIMER_ID, 2000, None);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}
