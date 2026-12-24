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

use crate::overlay::Purpose;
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
    /// Shown as is.
    Note(String),
    Failed(String),
}

#[derive(Clone)]
pub struct SnipLauncher {
    /// Main window handle (HWND as integer), if known.
    hwnd: Option<isize>,
    ctx: egui::Context,
    tx: Sender<SnipOutcome>,
    busy: Arc<AtomicBool>,
    /// Asks a clip or scrolling snip to finish.
    stop: Arc<AtomicBool>,
    pub settings: Shared,
}

impl SnipLauncher {
    pub fn new(hwnd: Option<isize>, ctx: egui::Context, tx: Sender<SnipOutcome>, settings: Shared) -> Self {
        Self { hwnd, ctx, tx, busy: Arc::default(), stop: Arc::default(), settings }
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
        self.start(delay, Purpose::Snip)
    }

    /// For the hotkeys. Also finishes a clip or scrolling snip that is running.
    pub fn launch_now(&self) -> bool {
        self.start(0, Purpose::Snip)
    }

    /// Start with a scrolling snip or a clip already chosen.
    pub fn launch_for(&self, purpose: Purpose) -> bool {
        let delay = settings::lock(&self.settings).delay_secs;
        self.start(delay, purpose)
    }

    fn start(&self, delay_secs: u32, purpose: Purpose) -> bool {
        if self.busy.swap(true, Ordering::SeqCst) {
            self.stop.store(true, Ordering::SeqCst);
            return false;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("snipi-snip".into())
            .spawn(move || run(&me, delay_secs, purpose))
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
fn run(me: &SnipLauncher, delay_secs: u32, purpose: Purpose) {
    use crate::float::{self, PopupAction, PopupText};
    use crate::scroll::Ending;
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

    let captured = capture(me, &prefs, purpose);
    me.busy.store(false, Ordering::SeqCst);
    let (image, at, ending) = match captured {
        Ok(Some(Taken::Snip(image, at, ending))) => (image, at, ending),
        Ok(Some(Taken::Clip(clip))) => {
            put_back();
            if let Err(e) = offer_clip(&clip, prefs.theme.is_dark()) {
                show_editor();
                me.send(SnipOutcome::Failed(e));
            }
            return;
        }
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
    let about = match ending {
        Some(Ending::NothingScrolled) => Some("Nothing scrolled there."),
        Some(Ending::TooTall) => Some("Stopped at 16,000 pixels."),
        Some(Ending::LostTrack) => Some("Stopped early: it changed."),
        Some(Ending::Done) | None => None,
    };
    if !(out_of_sight && prefs.popup) {
        show_editor();
        me.send(SnipOutcome::Captured { image, copied });
        if let Some(about) = about {
            me.send(SnipOutcome::Note(about.into()));
        }
        return;
    }
    put_back();
    let text = PopupText {
        title: if copied { "Snip copied" } else { "Snip ready" }.into(),
        note: about.unwrap_or(if copied { "Ready to paste anywhere." } else { "Choose what to do with it." }).into(),
        actions: PopupAction::SNIP,
    };
    match float::run_popup(&image, &text, prefs.theme.is_dark()) {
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
        _ => {}
    }
}

/// Put a finished clip on the clipboard, as a file, and say so.
#[cfg(windows)]
fn offer_clip(clip: &crate::record::Clip, dark: bool) -> Result<(), String> {
    use crate::float::{run_popup, PopupAction, PopupText};
    use std::os::windows::process::CommandExt;

    let copied = arboard::Clipboard::new().and_then(|mut c| c.set().file_list(&[&clip.path])).is_ok();
    let text = PopupText {
        title: if copied { "Clip copied" } else { "Clip saved" }.into(),
        note: clip.summary(),
        actions: PopupAction::CLIP,
    };
    let path = clip.path.display();
    let explorer = |args: String| {
        let run = std::process::Command::new("explorer").raw_arg(args).spawn();
        run.map(|_| ()).map_err(|e| format!("Could not open {path}: {e}"))
    };
    match run_popup(&clip.first, &text, dark) {
        PopupAction::Play => explorer(format!("\"{path}\"")),
        PopupAction::Folder => explorer(format!("/select,\"{path}\"")),
        PopupAction::Delete => std::fs::remove_file(&clip.path).map_err(|e| format!("Could not delete the clip: {e}")),
        _ => Ok(()),
    }
}

#[cfg(windows)]
enum Taken {
    /// The picture, where on the screen it came from, and how scrolling ended if it did.
    Snip(RgbaImage, (i32, i32), Option<crate::scroll::Ending>),
    Clip(crate::record::Clip),
}

/// Freeze the screen, let the user choose, and capture that. `None` if cancelled.
#[cfg(windows)]
fn capture(me: &SnipLauncher, prefs: &settings::Settings, purpose: Purpose) -> Result<Option<Taken>, String> {
    use crate::capture::{capture_virtual_screen, monitor_under_cursor, visible_windows};
    use crate::overlay::{select_region, OverlayMode, OverlayResult};

    let shot = capture_virtual_screen()?;
    let (result, purpose) = match prefs.snip_mode {
        SnipMode::FullScreen if purpose == Purpose::Snip => (OverlayResult::FullScreen, purpose),
        SnipMode::Window if purpose == Purpose::Snip => {
            select_region(&shot, &visible_windows(), OverlayMode::Window, purpose)
        }
        _ => select_region(&shot, &visible_windows(), OverlayMode::Rectangle, purpose),
    };
    let area = match result {
        OverlayResult::Cancelled => return Ok(None),
        OverlayResult::Region(r) => r.intersect(&shot.bounds()),
        OverlayResult::FullScreen if purpose == Purpose::Snip => shot.bounds(),
        OverlayResult::FullScreen => monitor_under_cursor(),
    };
    me.stop.store(false, Ordering::SeqCst);
    let stop = || me.stop.load(Ordering::SeqCst);
    let dark = prefs.theme.is_dark();
    // Let the overlay disappear before looking at the live screen again.
    if purpose != Purpose::Snip {
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(match purpose {
        Purpose::Snip => shot.crop(area).map(|img| Taken::Snip(img, (area.left, area.top), None)),
        Purpose::Scroll => crate::scroll::capture(area, dark, stop)?
            .map(|(img, ending)| Taken::Snip(img, (area.left, area.top), Some(ending))),
        Purpose::Clip => crate::record::record(area, monitor_under_cursor(), dark, stop)?.map(Taken::Clip),
    })
}

#[cfg(not(windows))]
fn run(me: &SnipLauncher, _delay_secs: u32, _: Purpose) {
    me.busy.store(false, Ordering::SeqCst);
    me.send(SnipOutcome::Failed("Screen capture is only implemented for Windows.".into()));
}
