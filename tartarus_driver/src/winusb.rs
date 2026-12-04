// D-pad / thumb button / wheel / wheel-click input via WinUSB, as an
// replacement for the Interception kernel filter the original project used.
//
// installer/winusb/setup-winusb.ps1 binds Microsoft's inbox WinUSB driver to
// two of the Tartarus Pro's USB interfaces, so Windows no longer treats them
// as a keyboard and a mouse:
//   interface 0 (EP 0x81): boot keyboard, 8-byte reports with no report ID:
//       [modifiers, reserved, key1..key6]. The D-pad sends arrow usages
//       0x4F-0x52; the Hyper Response thumb button sends Left Alt (bit 0x04).
//   interface 2 (EP 0x83): mouse, 8-byte reports with no report ID:
//       [buttons, vendor, vendor, wheel (i8), x lo, x hi, y lo, y hi].
//       The same interface carries Razer's 90-byte feature report (the
//       control channel used for the analog unlock and lighting), reached
//       here with class SET_REPORT control transfers.
// Because the OS never sees these as input devices, nothing has to be
// suppressed: this module reads the raw reports and sends exactly what
// config.toml asks for. No third-party kernel driver is involved.
// Interface 1 (analog keys) stays on the normal HID driver.

use crate::config::DpadKeymap;
use crate::{cfg, dpad, eprintln, hypershift, println, send_key, vkname};
use futures_lite::future::block_on;
use nusb::transfer::{Control, ControlType, Recipient, RequestBuffer};
use std::sync::OnceLock;
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, VIRTUAL_KEY, VK_DOWN,
    VK_LEFT, VK_RIGHT, VK_UP,
};

const VID: u16 = 0x1532;
const PID: u16 = 0x0244;
const KEYBOARD_EP: u8 = 0x81;
const MOUSE_EP: u8 = 0x83;
const CONTROL_INTERFACE: u16 = 2;

pub struct WinUsbDevice {
    keyboard: nusb::Interface,
    mouse: nusb::Interface,
}

static DEVICE: OnceLock<Option<WinUsbDevice>> = OnceLock::new();

/// The process-wide WinUSB handles, opened on first use. None when the
/// interfaces aren't bound to WinUSB (or another process already claimed
/// them), in which case the control channel falls back to HID and the
/// D-pad/thumb/wheel keep their normal Windows behavior.
pub fn device() -> Option<&'static WinUsbDevice> {
    DEVICE.get_or_init(open).as_ref()
}

fn open() -> Option<WinUsbDevice> {
    let info = nusb::list_devices().ok()?.find(|d| d.vendor_id() == VID && d.product_id() == PID)?;
    let dev = match info.open() {
        Ok(d) => d,
        Err(e) => {
            println!("[winusb] not in use (could not open device: {e})");
            return None;
        }
    };
    let keyboard = match dev.claim_interface(0) {
        Ok(i) => i,
        Err(e) => {
            println!("[winusb] not in use (interface 0: {e}) — run installer\\winusb\\setup-winusb.ps1 to enable");
            return None;
        }
    };
    let mouse = match dev.claim_interface(2) {
        Ok(i) => i,
        Err(e) => {
            println!("[winusb] not in use (interface 2: {e})");
            return None;
        }
    };
    println!("[winusb] interfaces 0 and 2 claimed (D-pad, thumb button, wheel, control channel)");
    Some(WinUsbDevice { keyboard, mouse })
}

impl WinUsbDevice {
    /// Same contract as hidapi's send_feature_report: `data[0]` is the report
    /// ID (always 0 on this device) and is not sent on the wire.
    pub fn send_feature_report(&self, data: &[u8]) -> Result<(), String> {
        let payload = data.get(1..).unwrap_or(&[]);
        self.mouse
            .control_out_blocking(
                Control {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: 0x09,  // SET_REPORT
                    value: 0x0300, // feature report, ID 0
                    index: CONTROL_INTERFACE,
                },
                payload,
                Duration::from_secs(1),
            )
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    }
}

/// Starts the D-pad/thumb and wheel reader threads. Returns false (starting
/// nothing) if WinUSB isn't set up, so the caller can fall back.
pub fn spawn_input_threads() -> bool {
    let Some(dev) = device() else {
        return false;
    };
    let keyboard = dev.keyboard.clone();
    let mouse = dev.mouse.clone();
    std::thread::spawn(move || read_loop(keyboard, KEYBOARD_EP, KeyboardState::default(), handle_keyboard_report));
    std::thread::spawn(move || read_loop(mouse, MOUSE_EP, MouseState::default(), handle_mouse_report));
    println!(
        "[winusb] D-pad/thumb/wheel remap running without Interception (D-pad -> {}/{}/{}/{}, wheel -> {}/{}, wheel click -> {})",
        vkname::vk_to_name(cfg().dpad.left),
        vkname::vk_to_name(cfg().dpad.up),
        vkname::vk_to_name(cfg().dpad.right),
        vkname::vk_to_name(cfg().dpad.down),
        vkname::vk_to_name(cfg().dpad.wheel_up),
        vkname::vk_to_name(cfg().dpad.wheel_down),
        vkname::vk_to_name(cfg().dpad.middle_click),
    );
    true
}

fn read_loop<S>(iface: nusb::Interface, ep: u8, mut state: S, handle: fn(&mut S, &[u8])) {
    let mut queue = iface.interrupt_in_queue(ep);
    for _ in 0..4 {
        queue.submit(RequestBuffer::new(8));
    }
    let mut consecutive_errors = 0u32;
    loop {
        let completion = block_on(queue.next_complete());
        match completion.status {
            Ok(()) => {
                consecutive_errors = 0;
                handle(&mut state, &completion.data);
            }
            Err(e) => {
                consecutive_errors += 1;
                if consecutive_errors == 1 {
                    eprintln!("[winusb] read error on endpoint {ep:#04x}: {e:?}");
                }
                if consecutive_errors > 50 {
                    eprintln!(
                        "[winusb] endpoint {ep:#04x} keeps failing (keypad unplugged?) — restart \
                         tartarus_driver after reconnecting it"
                    );
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        queue.submit(RequestBuffer::reuse(completion.data, 8));
    }
}

// ---------------------------------------------------------------- keyboard

#[derive(Default)]
struct KeyboardState {
    alt_down: bool,
    keys: Vec<u8>,
}

const ALT_BITS: u8 = 0x04 | 0x40; // Left Alt | Right Alt

fn handle_keyboard_report(state: &mut KeyboardState, report: &[u8]) {
    if report.len() < 8 {
        return;
    }
    let alt_now = report[0] & ALT_BITS != 0;
    if alt_now != state.alt_down {
        state.alt_down = alt_now;
        println!("[winusb] Hyper Response {}", if alt_now { "DOWN" } else { "UP" });
        hypershift::on_trigger_edge(alt_now);
    }

    // 0x01 = keyboard rollover error: keep the previous state.
    if report[2..8].contains(&0x01) {
        return;
    }
    let keys_now: Vec<u8> = report[2..8].iter().copied().filter(|&k| k != 0).collect();
    let dpad = &cfg().dpad;
    for &k in &state.keys {
        if !keys_now.contains(&k) {
            key_edge(k, false, dpad);
        }
    }
    for &k in &keys_now {
        if !state.keys.contains(&k) {
            key_edge(k, true, dpad);
        }
    }
    state.keys = keys_now;
}

fn key_edge(usage: u8, pressed: bool, dpad: &DpadKeymap) {
    let (mapped, arrow) = match usage {
        0x4F => (dpad.right, VK_RIGHT),
        0x50 => (dpad.left, VK_LEFT),
        0x51 => (dpad.down, VK_DOWN),
        0x52 => (dpad.up, VK_UP),
        other => {
            println!("[winusb] unexpected key usage {other:#04x} on interface 0 (ignored)");
            return;
        }
    };
    let vk: VIRTUAL_KEY = if mapped == vkname::PASSTHROUGH { arrow } else { mapped };
    println!("[winusb] D-pad {usage:#04x} {} -> {}", if pressed { "DOWN" } else { "UP  " }, vkname::vk_to_name(vk));
    dpad::dpad_send_test_key(vk, !pressed);
}

// ------------------------------------------------------------------- mouse

#[derive(Default)]
struct MouseState {
    buttons: u8,
    middle_sent: Option<VIRTUAL_KEY>,
}

fn handle_mouse_report(state: &mut MouseState, report: &[u8]) {
    if report.len() < 4 {
        return;
    }
    let dpad = &cfg().dpad;
    let buttons = report[0] & 0x1F;
    let changed = buttons ^ state.buttons;
    for bit in 0..5u8 {
        let mask = 1 << bit;
        if changed & mask == 0 {
            continue;
        }
        let pressed = buttons & mask != 0;
        if bit == 2 {
            middle_edge(state, pressed, dpad);
        } else {
            let (down, up, data) = match bit {
                0 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
                1 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
                3 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
                _ => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
            };
            send_mouse(if pressed { down } else { up }, data);
        }
    }
    state.buttons = buttons;

    let wheel = report[3] as i8;
    if wheel != 0 {
        let mapped = if wheel > 0 { dpad.wheel_up } else { dpad.wheel_down };
        if mapped == vkname::PASSTHROUGH {
            send_mouse(MOUSEEVENTF_WHEEL, (wheel as i32 * 120) as u32);
        } else if mapped != vkname::RIGHT_CLICK {
            for _ in 0..wheel.unsigned_abs() {
                send_key(mapped, false);
                send_key(mapped, true);
            }
        }
        println!("[winusb] wheel {wheel:+} -> {}", vkname::vk_to_name(mapped));
    }
}

fn middle_edge(state: &mut MouseState, pressed: bool, dpad: &DpadKeymap) {
    let mapped = dpad.middle_click;
    if mapped == vkname::PASSTHROUGH {
        send_mouse(if pressed { MOUSEEVENTF_MIDDLEDOWN } else { MOUSEEVENTF_MIDDLEUP }, 0);
    } else if mapped == vkname::RIGHT_CLICK {
        send_mouse(if pressed { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_RIGHTUP }, 0);
    } else if pressed {
        dpad::dpad_send_test_key(mapped, false);
        state.middle_sent = Some(mapped);
    } else if let Some(vk) = state.middle_sent.take() {
        // Release the key it was pressed with, even if config changed since.
        dpad::dpad_send_test_key(vk, true);
    }
    println!("[winusb] wheel click {} -> {}", if pressed { "DOWN" } else { "UP  " }, vkname::vk_to_name(mapped));
}

fn send_mouse(flags: MOUSE_EVENT_FLAGS, data: u32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}
