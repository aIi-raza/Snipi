//! The "New snip" workflow: hide Snipi, wait, freeze the screen, let the user pick a
//! region on the overlay, then bring Snipi back and hand over the cropped image.
//!
//! Runs on a background thread; results come back over a channel and the UI thread
//! is woken with `request_repaint`.
//!
//! If the editor was out of sight (tray or minimised), it stays there: the snip is copied
//! and a small popup offers to annotate, save or pin it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::settings::{self, Shared};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnipMode {
    #[default]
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
    Captured { image: RgbaImage, copied: bool },
    Cancelled,
    Failed(String),
}

#[derive(Clone)]
pub struct SnipLauncher {
    /// Main window handle (HWND as integer), if known.
    hwnd: Option<isize>,
    ctx: egui::Context,
    tx: Sender<SnipOutcome>,
    busy: Arc<AtomicBool>,
    pub settings: Shared,
}

impl SnipLauncher {
    pub fn new(hwnd: Option<isize>, ctx: egui::Context, tx: Sender<SnipOutcome>, settings: Shared) -> Self {
        Self { hwnd, ctx, tx, busy: Arc::new(AtomicBool::new(false)), settings }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn repaint(&self) {
        self.ctx.request_repaint();
    }

    /// Start a snip after the chosen delay. Returns false if one is already running.
    pub fn launch(&self) -> bool {
        let delay = settings::lock(&self.settings).delay_secs;
        self.start(delay)
    }

    pub fn launch_now(&self) -> bool {
        self.start(0)
    }

    fn start(&self, delay_secs: u32) -> bool {
        if self.busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("snipi-snip".into())
            .spawn(move || run(&me, delay_secs))
            .is_ok()
    }

    fn send(&self, outcome: SnipOutcome) {
        let _ = self.tx.send(outcome);
        self.ctx.request_repaint();
    }
}

pub fn copy_to_clipboard(img: &RgbaImage) -> Result<(), String> {
    let data = arboard::ImageData {
        width: img.width() as usize,
        height: img.height() as usize,
        bytes: img.as_raw().into(),
    };
    arboard::Clipboard::new().and_then(|mut c| c.set_image(data)).map_err(|e| format!("Could not copy: {e}"))
}

/// Ask where to save, starting with a dated name. `None` if the user cancelled.
pub fn save_with_dialog(img: &RgbaImage, name: &str) -> Option<Result<std::path::PathBuf, String>> {
    let path = rfd::FileDialog::new()
        .set_title("Save image")
        .set_file_name(format!("{name}.png"))
        .add_filter("PNG image", &["png"])
        .add_filter("JPEG image", &["jpg", "jpeg"])
        .add_filter("Bitmap image", &["bmp"])
        .save_file()?;
    Some(crate::export::save_image(&path, img.clone()).map(|()| path))
}

#[cfg(windows)]
fn run(me: &SnipLauncher, delay_secs: u32) {
    use crate::float::{self, PopupAction};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWMINNOACTIVE,
    };

    let prefs = settings::lock(&me.settings).clone();
    let hwnd = me.hwnd.map(|h| h as windows_sys::Win32::Foundation::HWND);
    let minimized = hwnd.is_some_and(|h| unsafe { IsIconic(h) } != 0);
    let hidden = hwnd.is_some_and(|h| unsafe { IsWindowVisible(h) } == 0);
    let out_of_sight = minimized || hidden;
    float::close_popup();
    if let Some(h) = hwnd {
        unsafe { ShowWindow(h, SW_HIDE) };
    }
    // Give DWM time to actually remove our window (and finish any animation).
    let settle = if out_of_sight { 60 } else { 250 };
    std::thread::sleep(Duration::from_millis(settle) + Duration::from_secs(delay_secs as u64));

    let show_editor = || {
        if let Some(h) = hwnd {
            unsafe {
                ShowWindow(h, if minimized { SW_RESTORE } else { SW_SHOW });
                SetForegroundWindow(h);
            }
        }
    };
    // Put the window back the way it was before the snip.
    let put_back = || {
        if !out_of_sight {
            show_editor();
        } else if let Some(h) = hwnd.filter(|_| minimized) {
            unsafe { ShowWindow(h, SW_SHOWMINNOACTIVE) };
        }
    };

    let captured = capture(prefs.snip_mode);
    me.busy.store(false, Ordering::SeqCst);
    let (image, at) = match captured {
        Ok(Some(c)) => c,
        Ok(None) => {
            put_back();
            return me.send(SnipOutcome::Cancelled);
        }
        Err(e) => {
            show_editor();
            return me.send(SnipOutcome::Failed(e));
        }
    };
    let copied = prefs.auto_copy && copy_to_clipboard(&image).is_ok();
    if prefs.keep_recent {
        // Losing the history entry must not lose the snip.
        let copy = image.clone();
        std::thread::spawn(move || crate::recent::add(&copy, prefs.recent_limit));
    }
    if !(out_of_sight && prefs.popup) {
        show_editor();
        return me.send(SnipOutcome::Captured { image, copied });
    }
    put_back();
    match float::run_popup(&image, copied, prefs.theme.is_dark()) {
        PopupAction::Annotate => {
            show_editor();
            me.send(SnipOutcome::Captured { image, copied });
        }
        PopupAction::Save => {
            let name = format!("Snip {}", crate::recent::timestamp(false));
            if let Some(Err(e)) = save_with_dialog(&image, &name) {
                show_editor();
                me.send(SnipOutcome::Captured { image, copied });
                me.send(SnipOutcome::Failed(e));
            }
        }
        PopupAction::Pin => float::pin(image, Some(at)),
        PopupAction::Dismiss => {}
    }
}

type Snip = (RgbaImage, (i32, i32));

/// Freeze the screen and let the user choose. `None` if cancelled. The second value is
/// where on the screen the snip came from.
#[cfg(windows)]
fn capture(mode: SnipMode) -> Result<Option<Snip>, String> {
    use crate::capture::{capture_virtual_screen, visible_windows};
    use crate::overlay::{select_region, OverlayMode, OverlayResult};

    let shot = capture_virtual_screen()?;
    let result = match mode {
        SnipMode::FullScreen => OverlayResult::FullScreen,
        SnipMode::Rectangle => select_region(&shot, &visible_windows(), OverlayMode::Rectangle),
        SnipMode::Window => select_region(&shot, &visible_windows(), OverlayMode::Window),
    };
    Ok(match result {
        OverlayResult::Cancelled => None,
        OverlayResult::FullScreen => Some((shot.image, shot.origin)),
        OverlayResult::Region(r) => shot.crop(r).map(|img| (img, (r.left, r.top))),
    })
}

#[cfg(not(windows))]
fn run(me: &SnipLauncher, _delay_secs: u32) {
    me.busy.store(false, Ordering::SeqCst);
    me.send(SnipOutcome::Failed("Screen capture is only implemented for Windows.".into()));
}
