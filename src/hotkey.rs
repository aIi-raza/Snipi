//! System-wide "new snip" hotkeys: Print Screen and one combination the user can choose,
//! served by a small message-loop thread.
//!
//! Print Screen only reaches Snipi if Windows is not using it for its own Snipping
//! Tool: Settings > Accessibility > Keyboard > "Use the Print screen key to open
//! screen capture" must be Off.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::snip::SnipLauncher;

/// Status bits: set once registration has been attempted.
const DONE: u8 = 0x80;
const PRINT_SCREEN_OK: u8 = 0x01;
const COMBO_OK: u8 = 0x02;

/// A key with its modifiers, e.g. Alt+Shift+S.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// "A".."Z", "0".."9" or "F1".."F12".
    pub key: String,
}

impl Default for Combo {
    fn default() -> Self {
        Self { ctrl: false, alt: true, shift: true, key: "S".into() }
    }
}

impl Combo {
    /// What was just pressed, if it can serve as a hotkey. Plain letters and Shift+letter
    /// are refused, because they would stop working for typing everywhere.
    pub fn from_press(key: egui::Key, m: egui::Modifiers) -> Option<Combo> {
        let c = Combo { ctrl: m.ctrl, alt: m.alt, shift: m.shift, key: key.name().to_owned() };
        let vk = c.vk()?;
        (c.ctrl || c.alt || vk >= 0x70).then_some(c)
    }

    pub fn vk(&self) -> Option<u32> {
        if let [b @ (b'A'..=b'Z' | b'0'..=b'9')] = self.key.as_bytes() {
            return Some(*b as u32);
        }
        let n: u32 = self.key.strip_prefix('F')?.parse().ok()?;
        (1..=12).contains(&n).then_some(0x70 + n - 1)
    }

    pub fn label(&self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                s.push_str(name);
            }
        }
        s + &self.key
    }
}

/// Handle to the hotkey thread.
#[derive(Clone, Default)]
pub struct Hotkeys {
    status: Arc<AtomicU8>,
    thread: Arc<AtomicU32>,
}

impl Hotkeys {
    /// `None` until registration has been tried.
    fn ok(&self, bit: u8) -> Option<bool> {
        let s = self.status.load(Ordering::SeqCst);
        (s & DONE != 0).then_some(s & bit != 0)
    }

    pub fn print_screen_ok(&self) -> Option<bool> {
        self.ok(PRINT_SCREEN_OK)
    }

    pub fn combo_ok(&self) -> Option<bool> {
        self.ok(COMBO_OK)
    }

    /// Register again after the settings changed.
    pub fn reload(&self) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_APP};
            let id = self.thread.load(Ordering::SeqCst);
            if id != 0 {
                self.status.store(0, Ordering::SeqCst);
                unsafe { PostThreadMessageW(id, WM_APP, 0, 0) };
            }
        }
    }
}

#[cfg(windows)]
pub fn spawn(launcher: SnipLauncher) -> Hotkeys {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_SNAPSHOT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMessageW, PeekMessageW, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY,
    };

    let handle = Hotkeys::default();
    let me = handle.clone();
    let _ = std::thread::Builder::new().name("snipi-hotkey".into()).spawn(move || unsafe {
        let none = std::ptr::null_mut();
        let register = || {
            let (print_screen, combo) = {
                let s = crate::settings::lock(&launcher.settings);
                (s.print_screen, s.hotkey.clone())
            };
            UnregisterHotKey(none, 1);
            UnregisterHotKey(none, 2);
            let mut bits = DONE;
            if print_screen && RegisterHotKey(none, 1, MOD_NOREPEAT, VK_SNAPSHOT as u32) != 0 {
                bits |= PRINT_SCREEN_OK;
            }
            let mut mods = MOD_NOREPEAT;
            for (on, m) in [(combo.ctrl, MOD_CONTROL), (combo.alt, MOD_ALT), (combo.shift, MOD_SHIFT)] {
                if on {
                    mods |= m;
                }
            }
            if combo.vk().is_some_and(|vk| RegisterHotKey(none, 2, mods, vk) != 0) {
                bits |= COMBO_OK;
            }
            me.status.store(bits, Ordering::SeqCst);
            launcher.repaint();
        };
        let mut msg: MSG = std::mem::zeroed();
        // Creates this thread's message queue, so `reload` can post to it.
        PeekMessageW(&mut msg, none, 0, 0, PM_NOREMOVE);
        me.thread.store(GetCurrentThreadId(), Ordering::SeqCst);
        register();
        while GetMessageW(&mut msg, none, 0, 0) > 0 {
            match msg.message {
                WM_APP => register(),
                // Hotkey snips skip the delay: the user is already looking at the target.
                WM_HOTKEY => {
                    launcher.launch_now();
                }
                _ => {}
            }
        }
    });
    handle
}

#[cfg(not(windows))]
pub fn spawn(_launcher: SnipLauncher) -> Hotkeys {
    let h = Hotkeys::default();
    h.status.store(DONE, Ordering::SeqCst);
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    #[test]
    fn combos() {
        assert_eq!(Combo::default().label(), "Alt+Shift+S");
        assert_eq!(Combo::default().vk(), Some(b'S' as u32));
        let c = Combo::from_press(Key::Num4, Modifiers { ctrl: true, ..Modifiers::NONE }).unwrap();
        assert_eq!((c.label().as_str(), c.vk()), ("Ctrl+4", Some(b'4' as u32)));
        assert_eq!(Combo::from_press(Key::F9, Modifiers::NONE).unwrap().vk(), Some(0x78));
        assert!(Combo::from_press(Key::S, Modifiers::SHIFT).is_none());
        assert!(Combo::from_press(Key::Escape, Modifiers::ALT).is_none());
    }
}
