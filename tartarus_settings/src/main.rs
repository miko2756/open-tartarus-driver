// Tartarus Settings: the settings app for tartarus_driver.
//
// A native window (tao) hosting Microsoft Edge WebView2 (wry), which shows
// the driver's own settings page from its local server on 127.0.0.1:7878.
// If the driver isn't running yet, this starts it (tartarus_driver.exe tray,
// from the same folder) and waits for the page to come up. Only one settings
// window exists at a time: launching it again brings the open one forward.

#![windows_subsystem = "windows"]

use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Icon, Theme, WindowBuilder};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
};
use wry::{WebContext, WebViewBuilder};

const TITLE: &str = "Tartarus Pro Settings";
const PORT: u16 = 7878;
const SETTINGS_URL: &str = "http://127.0.0.1:7878/";

enum AppEvent {
    Ready,
    Failed(String),
    Retry,
}

fn main() {
    if !claim_single_instance() {
        return;
    }

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(1180.0, 800.0))
        .with_min_inner_size(LogicalSize::new(940.0, 640.0))
        .with_theme(Some(Theme::Dark))
        .with_window_icon(load_icon())
        .build(&event_loop)
        .expect("could not create the settings window");

    let data_dir = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("TartarusDriver").join("WebView2"));
    let mut context = WebContext::new(data_dir);

    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_background_color((17, 18, 22, 255))
        .with_html(status_page("Starting the driver…", None))
        .with_navigation_handler(|url| {
            let local = url.starts_with(SETTINGS_URL) || url.starts_with("about:") || url.starts_with("data:");
            if !local && (url.starts_with("http://") || url.starts_with("https://")) {
                // Links to the web open in the normal browser, not in here.
                let _ = std::process::Command::new("explorer").arg(&url).spawn();
            }
            local
        })
        .with_new_window_req_handler(|url, _features| {
            if url.starts_with("http://") || url.starts_with("https://") {
                let _ = std::process::Command::new("explorer").arg(&url).spawn();
            }
            wry::NewWindowResponse::Deny
        })
        .with_ipc_handler(move |req| {
            if req.body() == "retry" {
                let _ = ipc_proxy.send_event(AppEvent::Retry);
            }
        })
        .build(&window)
        .expect("could not start WebView2 (is the Microsoft Edge WebView2 Runtime installed?)");

    spawn_connect(proxy.clone());

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let _ = &context; // keep the WebView2 environment alive as long as the window
        match event {
            Event::UserEvent(AppEvent::Ready) => {
                let _ = webview.load_url(SETTINGS_URL);
            }
            Event::UserEvent(AppEvent::Failed(msg)) => {
                let _ = webview.load_html(&status_page("The driver isn't running", Some(&msg)));
            }
            Event::UserEvent(AppEvent::Retry) => {
                let _ = webview.load_html(&status_page("Starting the driver…", None));
                spawn_connect(proxy.clone());
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

/// Returns false (after focusing the existing window) if another settings
/// window is already open.
fn claim_single_instance() -> bool {
    unsafe {
        let handle = CreateMutexW(None, true, w!("Local\\TartarusProSettingsWindow"));
        if handle.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(hwnd) = FindWindowW(None, &HSTRING::from(TITLE)) {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
            }
            return false;
        }
        // The mutex handle is intentionally leaked: it lives as long as the process.
        std::mem::forget(handle);
    }
    true
}

fn server_up() -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], PORT));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

fn driver_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join("tartarus_driver.exe");
    path.exists().then_some(path)
}

/// Makes sure the driver's settings server is reachable, starting the
/// driver if needed, then reports back to the window.
fn spawn_connect(proxy: tao::event_loop::EventLoopProxy<AppEvent>) {
    std::thread::spawn(move || {
        if server_up() {
            let _ = proxy.send_event(AppEvent::Ready);
            return;
        }
        let Some(exe) = driver_exe() else {
            let _ = proxy.send_event(AppEvent::Failed(
                "tartarus_driver.exe wasn't found next to this app. Reinstall with Install.bat.".into(),
            ));
            return;
        };
        if let Err(e) = std::process::Command::new(&exe)
            .arg("tray")
            .current_dir(exe.parent().unwrap())
            .spawn()
        {
            let _ = proxy.send_event(AppEvent::Failed(format!("Couldn't start the driver: {e}")));
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(300));
            if server_up() {
                let _ = proxy.send_event(AppEvent::Ready);
                return;
            }
        }
        let _ = proxy.send_event(AppEvent::Failed(
            "The driver didn't start. Check that the Tartarus Pro is plugged in, then try again.".into(),
        ));
    });
}

fn load_icon() -> Option<Icon> {
    let rgba = include_bytes!("../assets/icon64.rgba");
    Icon::from_rgba(rgba.to_vec(), 64, 64).ok()
}

fn status_page(title: &str, detail: Option<&str>) -> String {
    let body = match detail {
        Some(d) => format!(
            "<p>{}</p><button onclick=\"window.ipc.postMessage('retry')\">Try again</button>",
            html_escape(d)
        ),
        None => "<div class=spin></div>".to_string(),
    };
    format!(
        r#"<!doctype html><html><head><meta charset=utf-8><style>
body{{margin:0;height:100vh;display:grid;place-items:center;background:#111216;color:#e8e9ee;
font-family:"Segoe UI Variable Text","Segoe UI",system-ui,sans-serif}}
main{{text-align:center;max-width:420px}} h1{{font-size:20px;font-weight:600;margin:0 0 12px}}
p{{color:#9a9cab;font-size:14px;line-height:1.5}}
button{{margin-top:12px;background:#3ddc97;color:#08110c;border:0;border-radius:8px;padding:9px 22px;
font:600 14px "Segoe UI",sans-serif;cursor:pointer}}
.spin{{width:28px;height:28px;margin:18px auto;border:3px solid #2a2c35;border-top-color:#3ddc97;
border-radius:50%;animation:r .8s linear infinite}} @keyframes r{{to{{transform:rotate(360deg)}}}}
</style></head><body><main><h1>{}</h1>{}</main></body></html>"#,
        html_escape(title),
        body
    )
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
