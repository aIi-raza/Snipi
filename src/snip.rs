//! The "New snip" workflow: hide Snipi, wait, freeze the screen, let the user pick a
//! region on the overlay, then bring Snipi back and hand over the cropped image.
//!
//! Runs on a background thread; results come back over a channel and the UI thread
//! is woken with `request_repaint`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use image::RgbaImage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnipMode {
    Rectangle,
    Window,
    FullScreen,
}

impl SnipMode {
    pub const ALL: [SnipMode; 3] = [SnipMode::Rectangle, SnipMode::Window, SnipMode::FullScreen];

    pub fn label(self) -> &'static str {
        match self {
            SnipMode::Rectangle => "Rectangle",
            SnipMode::Window => "Window",
            SnipMode::FullScreen => "Full screen",
        }
    }
}

pub enum SnipOutcome {
    Captured(RgbaImage),
    Cancelled,
    Failed(String),
}

/// Snip settings shared with the global-hotkey thread.
#[derive(Clone, Copy, Debug)]
pub struct SnipSettings {
    pub mode: SnipMode,
    pub delay_secs: u32,
}

#[derive(Clone)]
pub struct SnipLauncher {
    /// Main window handle (HWND as integer), if known.
    hwnd: Option<isize>,
    ctx: egui::Context,
    tx: Sender<SnipOutcome>,
    busy: Arc<AtomicBool>,
    pub settings: Arc<Mutex<SnipSettings>>,
}

impl SnipLauncher {
    pub fn new(hwnd: Option<isize>, ctx: egui::Context, tx: Sender<SnipOutcome>, settings: SnipSettings) -> Self {
        Self { hwnd, ctx, tx, busy: Arc::new(AtomicBool::new(false)), settings: Arc::new(Mutex::new(settings)) }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    /// Start a snip with the current shared settings. Returns false if one is already running.
    pub fn launch(&self) -> bool {
        let settings = *self.settings.lock().unwrap_or_else(|e| e.into_inner());
        self.launch_with(settings)
    }

    pub fn launch_with(&self, settings: SnipSettings) -> bool {
        if self.busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("snipi-snip".into())
            .spawn(move || {
                let outcome = run(me.hwnd, settings);
                me.busy.store(false, Ordering::SeqCst);
                let _ = me.tx.send(outcome);
                me.ctx.request_repaint();
            })
            .is_ok()
    }
}

#[cfg(windows)]
fn run(hwnd: Option<isize>, settings: SnipSettings) -> SnipOutcome {
    use crate::capture;
    use crate::overlay::{self, OverlayMode, OverlayResult};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
    };

    let hwnd = hwnd.map(|h| h as windows_sys::Win32::Foundation::HWND);
    let was_minimized = hwnd.is_some_and(|h| unsafe { IsIconic(h) } != 0);
    // Hidden in the tray when the hotkey was pressed?
    let was_hidden = hwnd.is_some_and(|h| unsafe { IsWindowVisible(h) } == 0);
    if let Some(h) = hwnd {
        unsafe { ShowWindow(h, SW_HIDE) };
    }
    // Give DWM time to actually remove our window (and finish any animation).
    std::thread::sleep(Duration::from_millis(250) + Duration::from_secs(settings.delay_secs as u64));

    let outcome = (|| {
        let shot = capture::capture_virtual_screen()?;
        let result = match settings.mode {
            SnipMode::FullScreen => OverlayResult::FullScreen,
            SnipMode::Rectangle => overlay::select_region(&shot, &capture::visible_windows(), OverlayMode::Rectangle),
            SnipMode::Window => overlay::select_region(&shot, &capture::visible_windows(), OverlayMode::Window),
        };
        Ok::<_, String>(match result {
            OverlayResult::Cancelled => SnipOutcome::Cancelled,
            OverlayResult::FullScreen => SnipOutcome::Captured(shot.image),
            OverlayResult::Region(r) => match shot.crop(r) {
                Some(img) => SnipOutcome::Captured(img),
                None => SnipOutcome::Cancelled,
            },
        })
    })()
    .unwrap_or_else(SnipOutcome::Failed);

    // A cancelled snip leaves a tray-hidden Snipi hidden; anything else shows the result.
    let stay_hidden = was_hidden && matches!(outcome, SnipOutcome::Cancelled);
    if let Some(h) = hwnd.filter(|_| !stay_hidden) {
        unsafe {
            ShowWindow(h, if was_minimized { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(h);
        }
    }
    outcome
}

#[cfg(not(windows))]
fn run(_hwnd: Option<isize>, _settings: SnipSettings) -> SnipOutcome {
    SnipOutcome::Failed("Screen capture is only implemented for Windows.".into())
}
