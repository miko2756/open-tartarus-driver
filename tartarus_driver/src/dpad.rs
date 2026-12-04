// D-pad / wheel / wheel-click shared bits.
//
// The input itself is read in winusb.rs (interfaces 0 and 2 bound to
// Microsoft's WinUSB driver). The Interception kernel filter this module used
// to rely on was removed: kernel-level anti-cheat flags it.

use crate::send_key;
use std::sync::Mutex;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

// Built-in defaults for the D-pad/wheel/middle-click when config.toml doesn't
// set them (see config::DriverConfig::defaults()). Placeholder letters chosen
// to avoid the analog keys' placeholder keymaps.
pub const DPAD_ARROW_TEST_KEYMAP_LEFT: VIRTUAL_KEY = VIRTUAL_KEY(0x4B); // 'K'
pub const DPAD_ARROW_TEST_KEYMAP_UP: VIRTUAL_KEY = VIRTUAL_KEY(0x57); // 'W'
pub const DPAD_ARROW_TEST_KEYMAP_RIGHT: VIRTUAL_KEY = VIRTUAL_KEY(0x4C); // 'L'
pub const DPAD_ARROW_TEST_KEYMAP_DOWN: VIRTUAL_KEY = VIRTUAL_KEY(0x53); // 'S'
pub const WHEEL_UP_TEST_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0x4F); // wheel up -> 'O' (tap per notch)
pub const WHEEL_DOWN_TEST_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0x50); // wheel down -> 'P' (tap per notch)
pub const MIDDLE_CLICK_TEST_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0x4D); // middle click -> 'M' (held)

// Remapped keys currently held down (D-pad arrows / middle-click), so
// main.rs's run_driver can force-release them at shutdown exactly like the
// analog keys.
static DPAD_HELD_TEST_KEYS: Mutex<Vec<VIRTUAL_KEY>> = Mutex::new(Vec::new());

pub(crate) fn dpad_send_test_key(vk: VIRTUAL_KEY, key_up: bool) {
    send_key(vk, key_up);
    let Ok(mut held) = DPAD_HELD_TEST_KEYS.lock() else {
        return;
    };
    if key_up {
        held.retain(|k| *k != vk);
    } else if !held.contains(&vk) {
        held.push(vk);
    }
}

// Shutdown safety: force-release any remapped D-pad/middle-click key still
// logically held so we never leave a stuck key on the OS.
pub fn release_held_dpad_test_keys() {
    let held: Vec<VIRTUAL_KEY> = match DPAD_HELD_TEST_KEYS.lock() {
        Ok(mut h) => h.drain(..).collect(),
        Err(_) => return,
    };
    for vk in held {
        send_key(vk, true);
    }
}
