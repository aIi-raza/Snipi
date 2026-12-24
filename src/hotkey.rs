//! System-wide "new snip" hotkeys (Print Screen and Alt+Shift+S), served by a small
//! message-loop thread.
//!
//! Print Screen only reaches Snipi if Windows is not using it for its own Snipping
//! Tool: Settings > Accessibility > Keyboard > "Use the Print screen key to open
//! screen capture" must be Off.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use crate::snip::SnipLauncher;

pub const HOTKEY_LABEL: &str = "PrtScn or Alt+Shift+S";

/// Status bits: set once registration has been attempted.
pub const DONE: u8 = 0x80;
/// Status bit: Print Screen is registered.
pub const PRINT_SCREEN_OK: u8 = 0x01;
/// Status bit: Alt+Shift+S is registered.
pub const ALT_SHIFT_S_OK: u8 = 0x02;

/// Register the hotkeys on a background thread; the returned status gets the bits above.
#[cfg(windows)]
pub fn spawn(launcher: SnipLauncher) -> Arc<AtomicU8> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, MOD_ALT, MOD_NOREPEAT, MOD_SHIFT, VK_SNAPSHOT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

    let status = Arc::new(AtomicU8::new(0));
    let thread_status = status.clone();
    let _ = std::thread::Builder::new().name("snipi-hotkey".into()).spawn(move || unsafe {
        let mut bits = 0u8;
        if RegisterHotKey(std::ptr::null_mut(), 1, MOD_NOREPEAT, VK_SNAPSHOT as u32) != 0 {
            bits |= PRINT_SCREEN_OK;
        }
        if RegisterHotKey(std::ptr::null_mut(), 2, MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, b'S' as u32) != 0 {
            bits |= ALT_SHIFT_S_OK;
        }
        thread_status.store(bits | DONE, Ordering::SeqCst);
        if bits == 0 {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_HOTKEY {
                // Hotkey snips skip the delay: the user is already looking at the target.
                let mut settings = *launcher.settings.lock().unwrap_or_else(|e| e.into_inner());
                settings.delay_secs = 0;
                launcher.launch_with(settings);
            }
        }
    });
    status
}

#[cfg(not(windows))]
pub fn spawn(_launcher: SnipLauncher) -> Arc<AtomicU8> {
    Arc::new(AtomicU8::new(DONE))
}

/// Human-readable state of the hotkeys, for the Help menu.
pub fn describe(status: u8) -> Vec<String> {
    if status & DONE == 0 {
        return vec!["Registering hotkeys…".into()];
    }
    let state = |ok: bool| if ok { "active" } else { "unavailable (taken by Windows or another app)" };
    vec![
        format!("Print Screen: {}", state(status & PRINT_SCREEN_OK != 0)),
        format!("Alt+Shift+S: {}", state(status & ALT_SHIFT_S_OK != 0)),
    ]
}
