// Software key auto-repeat.
//
// Windows' typematic repeat (holding a key types it again and again) comes
// from the keyboard driver stack, not from SendInput: a key this driver
// sends with SendInput produces exactly one key-down however long it's held.
// That's fine for games that poll "is the key down", but text fields, arrow
// nudging and held shortcuts like Ctrl+Z never repeat.
//
// This module recreates real-keyboard behavior: after the user's Windows
// "Repeat delay", the most recently pressed held key is sent again at the
// user's "Repeat rate" (Control Panel > Keyboard), until it's released or
// another key is pressed. Modifier keys don't repeat. For shortcuts like
// CTRL+Z only the Z is repeated, since Ctrl stays held.
//
// main.rs's send_key calls key_down/key_up for every key event, so every
// input path (analog keys, D-pad, wheel-click keys) gets this.

use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETKEYBOARDDELAY, SPI_GETKEYBOARDSPEED, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

struct Held {
    vk: VIRTUAL_KEY,
    next: Instant,
    interval: Duration,
}

struct Repeater {
    held: Mutex<Option<Held>>,
    wake: Condvar,
}

static REPEATER: OnceLock<Repeater> = OnceLock::new();

fn repeater() -> &'static Repeater {
    REPEATER.get_or_init(|| {
        std::thread::spawn(run);
        Repeater { held: Mutex::new(None), wake: Condvar::new() }
    })
}

fn is_modifier(vk: VIRTUAL_KEY) -> bool {
    [VK_LSHIFT, VK_RSHIFT, VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN].contains(&vk)
}

/// (initial delay, interval) from the user's Windows keyboard settings.
fn system_timing() -> (Duration, Duration) {
    let mut delay: u32 = 1; // Windows default: ~500 ms
    let mut speed: u32 = 31; // Windows default: ~30 repeats/s
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETKEYBOARDDELAY, 0, Some(&mut delay as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let _ = SystemParametersInfoW(SPI_GETKEYBOARDSPEED, 0, Some(&mut speed as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    // Delay 0..=3 -> 250..1000 ms. Speed 0..=31 -> about 2.5..30 repeats/s.
    let delay_ms = (delay.min(3) as u64 + 1) * 250;
    let per_sec = 2.5 + speed.min(31) as f64 * (27.5 / 31.0);
    (Duration::from_millis(delay_ms), Duration::from_secs_f64(1.0 / per_sec))
}

/// A key (base VK, modifier flags already stripped by the caller) went down.
pub fn key_down(vk: VIRTUAL_KEY) {
    let r = repeater();
    let mut held = r.held.lock().unwrap();
    if is_modifier(vk) {
        return; // modifiers don't repeat, and don't cancel the current repeat
    }
    let (delay, interval) = system_timing();
    *held = Some(Held { vk, next: Instant::now() + delay, interval });
    r.wake.notify_one();
}

/// A key went up: stop repeating it if it's the one repeating.
pub fn key_up(vk: VIRTUAL_KEY) {
    let r = repeater();
    let mut held = r.held.lock().unwrap();
    if held.as_ref().is_some_and(|h| h.vk == vk) {
        *held = None;
    }
}

fn run() {
    // Wait until REPEATER is initialized (this thread is spawned from inside
    // its initializer).
    let r = loop {
        if let Some(r) = REPEATER.get() {
            break r;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut held = r.held.lock().unwrap();
    loop {
        match held.as_mut() {
            None => held = r.wake.wait(held).unwrap(),
            Some(h) => {
                let now = Instant::now();
                if now >= h.next {
                    let vk = h.vk;
                    h.next += h.interval;
                    if h.next < now {
                        h.next = now + h.interval; // don't burst after a stall
                    }
                    crate::send_repeat(vk);
                } else {
                    let wait = h.next - now;
                    held = r.wake.wait_timeout(held, wait).unwrap().0;
                }
            }
        }
    }
}
