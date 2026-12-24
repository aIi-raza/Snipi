//! Small native windows that work while the editor is hidden in the tray: the popup shown
//! after a snip, and snips pinned on top of other windows.
//!
//! Each runs on its own thread with a per-pixel-alpha ("layered") window, drawn with
//! tiny-skia, so the UI thread does not have to be awake.

use egui::{pos2, vec2, Color32, Pos2, Rect};
use image::RgbaImage;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

use crate::export::rgba_to_pixmap;
use crate::icons::Icon;
use crate::model::{FontChoice, TextLayer};
use crate::text_render;
use crate::theme::{self, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupAction {
    Annotate,
    Save,
    Pin,
    Play,
    Folder,
    Delete,
    Dismiss,
}

impl PopupAction {
    pub const SNIP: [PopupAction; 3] = [PopupAction::Annotate, PopupAction::Save, PopupAction::Pin];
    pub const CLIP: [PopupAction; 3] = [PopupAction::Play, PopupAction::Folder, PopupAction::Delete];

    fn look(self) -> (&'static str, Icon) {
        match self {
            PopupAction::Annotate => ("Annotate", Icon::Pen),
            PopupAction::Save => ("Save", Icon::Save),
            PopupAction::Pin => ("Pin", Icon::Pin),
            PopupAction::Play => ("Play", Icon::Play),
            PopupAction::Folder => ("Folder", Icon::Folder),
            PopupAction::Delete => ("Delete", Icon::Trash),
            PopupAction::Dismiss => ("Close", Icon::Close),
        }
    }
}

/// What the popup says and offers.
#[derive(Clone)]
pub struct PopupText {
    pub title: String,
    pub note: String,
    /// The first one stands out.
    pub actions: [PopupAction; 3],
}

/// Transparent space around the popup for its shadow.
const MARGIN: f32 = 28.0;
const POPUP: egui::Vec2 = vec2(400.0, 170.0);

fn paint(c: Color32) -> Paint<'static> {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let mut p = Paint::default();
    p.set_color_rgba8(r, g, b, a);
    p.anti_alias = true;
    p
}

fn rounded(r: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let k = radius * 0.447_715; // distance from the corner to the curve's control point
    let mut p = PathBuilder::new();
    p.move_to(r.min.x + radius, r.min.y);
    p.line_to(r.max.x - radius, r.min.y);
    p.cubic_to(r.max.x - k, r.min.y, r.max.x, r.min.y + k, r.max.x, r.min.y + radius);
    p.line_to(r.max.x, r.max.y - radius);
    p.cubic_to(r.max.x, r.max.y - k, r.max.x - k, r.max.y, r.max.x - radius, r.max.y);
    p.line_to(r.min.x + radius, r.max.y);
    p.cubic_to(r.min.x + k, r.max.y, r.min.x, r.max.y - k, r.min.x, r.max.y - radius);
    p.line_to(r.min.x, r.min.y + radius);
    p.cubic_to(r.min.x, r.min.y + k, r.min.x + k, r.min.y, r.min.x + radius, r.min.y);
    p.close();
    p.finish()
}

struct Canvas {
    map: Pixmap,
    scale: f32,
}

impl Canvas {
    fn fill(&mut self, r: Rect, radius: f32, c: Color32) {
        if let Some(path) = rounded(r, radius) {
            let t = Transform::from_scale(self.scale, self.scale);
            self.map.fill_path(&path, &paint(c), FillRule::Winding, t, None);
        }
    }

    /// Text with its left edge and vertical centre at `at`. Returns its width.
    fn text(&mut self, at: Pos2, text: &str, size: f32, bold: bool, color: Color32) -> f32 {
        let t = TextLayer {
            pos: Pos2::ZERO,
            text: text.to_owned(),
            size,
            color,
            background: Color32::TRANSPARENT,
            bold,
            font: FontChoice::SegoeUi,
        };
        let raster = text_render::rasterize(&t, self.scale);
        let pad = t.padding() * self.scale;
        if let Some(src) = rgba_to_pixmap(&raster) {
            let x = (at.x * self.scale - pad).round() as i32;
            let y = (at.y * self.scale - raster.height() as f32 * 0.5).round() as i32;
            self.map.draw_pixmap(x, y, src.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        raster.width() as f32 / self.scale - 2.0 * t.padding()
    }

    fn icon(&mut self, center: Pos2, size: f32, icon: Icon, color: Color32) {
        let k = size / 24.0;
        let t = Transform::from_scale(self.scale, self.scale);
        let stroke = Stroke { width: 1.8 * k, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        for (pts, closed) in icon.outlines() {
            let mut pb = PathBuilder::new();
            for (i, q) in pts.iter().enumerate() {
                let p = center + (*q - pos2(12.0, 12.0)) * k;
                if i == 0 { pb.move_to(p.x, p.y) } else { pb.line_to(p.x, p.y) }
            }
            if closed {
                pb.close();
            }
            if let Some(path) = pb.finish() {
                self.map.stroke_path(&path, &paint(color), &stroke, t, None);
            }
        }
    }
}

/// Width of bold text.
fn text_width(text: &str, size: f32) -> f32 {
    let t = TextLayer {
        pos: Pos2::ZERO,
        text: text.into(),
        size,
        color: Color32::WHITE,
        background: Color32::TRANSPARENT,
        bold: true,
        font: FontChoice::SegoeUi,
    };
    text_render::measure(&t).x - 2.0 * t.padding()
}

/// Clickable areas, in unscaled popup coordinates.
fn popup_buttons([first, second, third]: [PopupAction; 3]) -> [(PopupAction, Rect); 4] {
    let o = pos2(MARGIN, MARGIN);
    let w = (POPUP.x - 36.0 - 16.0) / 3.0;
    let b = |i: f32| Rect::from_min_size(o + vec2(18.0 + i * (w + 8.0), 108.0), vec2(w, 44.0));
    [
        (first, b(0.0)),
        (second, b(1.0)),
        (third, b(2.0)),
        (PopupAction::Dismiss, Rect::from_min_size(o + vec2(POPUP.x - 44.0, 10.0), vec2(34.0, 34.0))),
    ]
}

fn draw_popup(snip: &RgbaImage, text: &PopupText, p: &Palette, hover: Option<PopupAction>, scale: f32) -> Option<Pixmap> {
    let size = (POPUP + egui::Vec2::splat(MARGIN * 2.0)) * scale;
    let mut c = Canvas { map: Pixmap::new(size.x.ceil() as u32, size.y.ceil() as u32)?, scale };
    let card = Rect::from_min_size(pos2(MARGIN, MARGIN), POPUP);
    for i in 0..12 {
        let spread = i as f32 * 1.8;
        c.fill(card.translate(vec2(0.0, 6.0)).expand(spread), 24.0 + spread, Color32::from_black_alpha(6));
    }
    c.fill(card, 24.0, p.panel);

    // The snip, cropped to fill a 112 x 72 frame.
    let frame = Rect::from_min_size(card.min + vec2(18.0, 18.0), vec2(112.0, 72.0));
    let (iw, ih) = (snip.width() as f32, snip.height() as f32);
    let k = (frame.width() / iw).max(frame.height() / ih);
    let (cw, ch) = ((frame.width() / k).clamp(1.0, iw), (frame.height() / k).clamp(1.0, ih));
    let part = image::imageops::crop_imm(snip, 0, 0, cw as u32, ch as u32).to_image();
    let (tw, th) = ((frame.width() * scale) as u32, (frame.height() * scale) as u32);
    let part = image::imageops::resize(&part, tw.max(1), th.max(1), image::imageops::FilterType::Triangle);
    if let (Some(src), Some(path)) = (rgba_to_pixmap(&part), rounded(frame, 10.0)) {
        let at = Transform::from_translate((frame.min.x * scale).round(), (frame.min.y * scale).round());
        let mut paint = Paint {
            shader: tiny_skia::Pattern::new(
                src.as_ref(),
                tiny_skia::SpreadMode::Pad,
                tiny_skia::FilterQuality::Nearest,
                1.0,
                // The path transform also applies to the shader, so undo its scale.
                Transform::from_scale(1.0 / scale, 1.0 / scale).pre_concat(at),
            ),
            ..Paint::default()
        };
        paint.anti_alias = true;
        c.map.fill_path(&path, &paint, FillRule::Winding, Transform::from_scale(scale, scale), None);
    }

    let x = frame.max.x + 14.0;
    c.text(pos2(x, card.min.y + 42.0), &text.title, 17.0, true, p.ink);
    c.text(pos2(x, card.min.y + 66.0), &text.note, 14.0, false, p.muted);

    for (action, r) in popup_buttons(text.actions) {
        let hot = hover == Some(action);
        let (label, icon) = action.look();
        if action == PopupAction::Dismiss {
            if hot {
                c.fill(r, 17.0, p.soft);
            }
            c.icon(r.center(), 18.0, icon, p.muted);
            continue;
        }
        let (fill, ink) = if action == text.actions[0] { (p.primary, p.on_primary) } else { (p.soft, p.ink) };
        c.fill(r, 22.0, if hot { theme::mix(fill, ink, 0.16) } else { fill });
        let text_w = text_width(label, 14.0);
        let left = r.center().x - (18.0 + 8.0 + text_w) * 0.5;
        c.icon(pos2(left + 9.0, r.center().y), 18.0, icon, ink);
        c.text(pos2(left + 26.0, r.center().y), label, 14.0, true, ink);
    }
    Some(c.map)
}

/// Buttons on the bar shown while something is being captured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudAction {
    Stop,
    Discard,
}

const BAR_HEIGHT: f32 = 56.0;

/// The bar's picture and where its buttons are, in unscaled coordinates.
fn draw_bar(
    text: &str,
    live: bool,
    buttons: &[(HudAction, &'static str)],
    hover: Option<HudAction>,
    p: &Palette,
    scale: f32,
) -> Option<(Pixmap, Vec<(HudAction, Rect)>)> {
    let pad = 10.0;
    let mut x = pad + 20.0 + if live { 22.0 } else { 0.0 };
    let text_x = x;
    // Digits differ in width; round up so that the bar does not twitch.
    x += (text_width(text, 15.0) / 8.0).ceil() * 8.0 + 16.0;
    let mut spots = Vec::new();
    for (action, label) in buttons {
        let w = text_width(label, 14.0) + 32.0;
        spots.push((*action, Rect::from_min_size(pos2(x, pad + 9.0), vec2(w, BAR_HEIGHT - 18.0))));
        x += w + 8.0;
    }
    let size = vec2(x + if buttons.is_empty() { 4.0 } else { 1.0 } + pad, BAR_HEIGHT + 2.0 * pad) * scale;
    let mut c = Canvas { map: Pixmap::new(size.x.ceil() as u32, size.y.ceil() as u32)?, scale };
    let card = Rect::from_min_max(pos2(pad, pad), pos2(size.x / scale - pad, pad + BAR_HEIGHT));
    for i in 0..5 {
        c.fill(card.expand(i as f32 * 1.8), 28.0 + i as f32 * 1.8, Color32::from_black_alpha(12));
    }
    c.fill(card, 28.0, p.panel);
    let mid = card.center().y;
    if live {
        // Red means recording everywhere, so it is not one of the palette's greys.
        c.fill(Rect::from_center_size(pos2(pad + 26.0, mid), vec2(12.0, 12.0)), 6.0, theme::RECORDING);
    }
    c.text(pos2(text_x, mid), text, 15.0, true, p.ink);
    for ((action, r), (_, label)) in spots.iter().zip(buttons) {
        let (fill, ink) = if *action == HudAction::Stop { (p.primary, p.on_primary) } else { (p.soft, p.ink) };
        c.fill(*r, r.height() / 2.0, if hover == Some(*action) { theme::mix(fill, ink, 0.16) } else { fill });
        c.text(pos2(r.min.x + 16.0, mid), label, 14.0, true, ink);
    }
    Some((c.map, spots))
}

/// An outline just outside a `w` x `h` area, with a number in the middle if given.
fn draw_frame(w: u32, h: u32, number: Option<u32>, p: &Palette, scale: f32) -> Option<Pixmap> {
    let e = FRAME as u32;
    let mut map = Pixmap::new(w + 2 * e, h + 2 * e)?;
    let edge = |map: &mut Pixmap, inset: f32, thick: f32, c: Color32| {
        let (w, h) = (map.width() as f32 - 2.0 * inset, map.height() as f32 - 2.0 * inset);
        for (x, y, w, h) in [
            (0.0, 0.0, w, thick),
            (0.0, h - thick, w, thick),
            (0.0, 0.0, thick, h),
            (w - thick, 0.0, thick, h),
        ] {
            if let Some(r) = tiny_skia::Rect::from_xywh(inset + x, inset + y, w, h) {
                map.fill_rect(r, &paint(c), Transform::identity(), None);
            }
        }
    };
    edge(&mut map, 0.0, 1.0, theme::OUTLINE_DARK);
    edge(&mut map, 1.0, FRAME as f32 - 1.0, theme::OUTLINE_LIGHT);
    if let Some(n) = number {
        let center = pos2(map.width() as f32, map.height() as f32) * 0.5 / scale;
        let mut c = Canvas { map, scale };
        c.fill(Rect::from_center_size(center, vec2(96.0, 96.0)), 48.0, p.panel);
        let label = n.to_string();
        c.text(center - vec2(text_width(&label, 44.0) * 0.5, 0.0), &label, 44.0, true, p.ink);
        map = c.map;
    }
    Some(map)
}

const FRAME: i32 = 3;

/// Close the popup if it is showing (so it is never part of the next snip).
pub fn close_popup() {
    #[cfg(windows)]
    win::close_popup();
}

#[cfg(windows)]
pub use win::{pin, run_popup, Hud};

#[cfg(not(windows))]
pub fn run_popup(_: &RgbaImage, _: &PopupText, _: bool) -> PopupAction {
    PopupAction::Dismiss
}
#[cfg(not(windows))]
pub fn pin(_: RgbaImage, _: Option<(i32, i32)>) {}

#[cfg(windows)]
mod win {
    use super::*;
    use std::cell::RefCell;
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::Once;
    use std::time::{Duration, Instant};

    use crate::capture::IRect;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetMonitorInfoW, MonitorFromPoint,
        ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
        DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetFocus, VK_ESCAPE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PeekMessageW, SetWindowDisplayAffinity, PM_REMOVE, WDA_EXCLUDEFROMCAPTURE, WS_EX_TRANSPARENT,
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
        GetCursorPos, GetMessageW, GetWindowRect, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
        SendMessageW, SetForegroundWindow, SetTimer, ShowWindow, TrackPopupMenu, TranslateMessage,
        UpdateLayeredWindow, CS_DBLCLKS, HTCAPTION, IDC_ARROW, MF_SEPARATOR, MF_STRING, MSG, SW_SHOWNOACTIVATE,
        TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA, WM_CLOSE, WM_DESTROY, WM_KEYDOWN,
        WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN,
        WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_POPUP,
    };

    const POPUP_TIME: Duration = Duration::from_secs(7);
    static POPUP_WINDOW: AtomicIsize = AtomicIsize::new(0);

    struct Popup {
        snip: RgbaImage,
        text: PopupText,
        dark: bool,
        scale: f32,
        hover: Option<PopupAction>,
        last_touched: Instant,
        result: Option<PopupAction>,
    }

    struct Pinned {
        snip: RgbaImage,
        zoom: f32,
    }

    thread_local! {
        static POPUP_STATE: RefCell<Option<Popup>> = const { RefCell::new(None) };
        static PIN_STATE: RefCell<Option<Pinned>> = const { RefCell::new(None) };
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn register(name: &str, proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) {
        let name = wide(name);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: name.as_ptr(),
            ..zeroed()
        };
        RegisterClassExW(&wc);
    }

    unsafe fn create(class: &str, title: &str, extra: u32) -> HWND {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | extra,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    }

    /// Put `map` on screen as the window's whole content, at `pos`.
    unsafe fn present(hwnd: HWND, map: &Pixmap, pos: (i32, i32)) {
        let (w, h) = (map.width() as i32, map.height() as i32);
        let screen = GetDC(null_mut());
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, map.data().len());
            for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(map.data().as_chunks::<4>().0) {
                *d = [s[2], s[1], s[0], s[3]]; // both are premultiplied
            }
            let dc = CreateCompatibleDC(screen);
            let old = SelectObject(dc, bmp);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                screen,
                &POINT { x: pos.0, y: pos.1 },
                &SIZE { cx: w, cy: h },
                dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            );
            SelectObject(dc, old);
            DeleteDC(dc);
            DeleteObject(bmp);
        }
        ReleaseDC(null_mut(), screen);
    }

    /// Usable area (without the taskbar) of the monitor at a point, or under the mouse.
    unsafe fn work_area(at: Option<(i32, i32)>) -> RECT {
        let mut pt = POINT { x: 0, y: 0 };
        match at {
            Some((x, y)) => pt = POINT { x, y },
            None => {
                GetCursorPos(&mut pt);
            }
        }
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    }

    unsafe fn position(hwnd: HWND) -> (i32, i32) {
        let mut r: RECT = zeroed();
        GetWindowRect(hwnd, &mut r);
        (r.left, r.top)
    }

    unsafe fn message_loop() {
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    fn point(lparam: LPARAM) -> (f32, f32) {
        ((lparam & 0xFFFF) as u16 as i16 as f32, ((lparam >> 16) & 0xFFFF) as u16 as i16 as f32)
    }

    // ------------------------------------------------------------ popup

    pub fn close_popup() {
        let h = POPUP_WINDOW.load(Ordering::SeqCst);
        if h != 0 {
            unsafe { PostMessageW(h as HWND, WM_CLOSE, 0, 0) };
        }
    }

    fn redraw_popup() -> Option<Pixmap> {
        POPUP_STATE.with(|s| {
            let s = s.borrow();
            let s = s.as_ref()?;
            draw_popup(&s.snip, &s.text, theme::palette(s.dark), s.hover, s.scale)
        })
    }

    unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let hit = |s: &Popup| {
            let (x, y) = point(lparam);
            let p = pos2(x / s.scale, y / s.scale);
            popup_buttons(s.text.actions).into_iter().find(|(_, r)| r.contains(p)).map(|(a, _)| a)
        };
        match msg {
            WM_MOUSEMOVE => {
                let changed = POPUP_STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let Some(s) = s.as_mut() else { return false };
                    s.last_touched = Instant::now();
                    let now = hit(s);
                    std::mem::replace(&mut s.hover, now) != now
                });
                if changed {
                    if let Some(map) = redraw_popup() {
                        present(hwnd, &map, position(hwnd));
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                let chosen = POPUP_STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let s = s.as_mut()?;
                    s.result = hit(s);
                    s.result
                });
                if chosen.is_some() {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_TIMER => {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                let mut r: RECT = zeroed();
                GetWindowRect(hwnd, &mut r);
                let inside = pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom;
                let (expired, unhover) = POPUP_STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let Some(s) = s.as_mut() else { return (true, false) };
                    if inside {
                        s.last_touched = Instant::now();
                        return (false, false);
                    }
                    (s.last_touched.elapsed() > POPUP_TIME, s.hover.take().is_some())
                });
                if expired {
                    DestroyWindow(hwnd);
                } else if unhover {
                    if let Some(map) = redraw_popup() {
                        present(hwnd, &map, position(hwnd));
                    }
                }
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    /// Show the popup in the corner of the screen and block this thread until the user
    /// picks something, closes it, or ignores it for a few seconds.
    pub fn run_popup(snip: &RgbaImage, text: &PopupText, dark: bool) -> PopupAction {
        const CLASS: &str = "SnipiPopupWindow";
        static ONCE: Once = Once::new();
        unsafe {
            ONCE.call_once(|| register(CLASS, popup_proc));
            let hwnd = create(CLASS, &text.title, WS_EX_NOACTIVATE);
            if hwnd.is_null() {
                return PopupAction::Dismiss;
            }
            let area = work_area(None);
            // Move onto the right monitor first, so its DPI is the one we read.
            if let Some(dot) = Pixmap::new(1, 1) {
                present(hwnd, &dot, (area.right - 2, area.bottom - 2));
            }
            let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            POPUP_STATE.with(|s| {
                *s.borrow_mut() = Some(Popup {
                    snip: snip.clone(),
                    text: text.clone(),
                    dark,
                    scale,
                    hover: None,
                    last_touched: Instant::now(),
                    result: None,
                })
            });
            if let Some(map) = redraw_popup() {
                let (w, h) = (map.width() as i32, map.height() as i32);
                present(hwnd, &map, (area.right - w, area.bottom - h));
            }
            POPUP_WINDOW.store(hwnd as isize, Ordering::SeqCst);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(hwnd, 1, 200, None);
            message_loop();
            let _ = POPUP_WINDOW.compare_exchange(hwnd as isize, 0, Ordering::SeqCst, Ordering::SeqCst);
            POPUP_STATE.with(|s| s.borrow_mut().take()).and_then(|s| s.result).unwrap_or(PopupAction::Dismiss)
        }
    }

    // ------------------------------------------------------------ capture bar

    struct Bar {
        text: String,
        live: bool,
        buttons: Vec<(HudAction, &'static str)>,
        spots: Vec<(HudAction, Rect)>,
        hover: Option<HudAction>,
        chosen: Option<HudAction>,
        dark: bool,
        scale: f32,
    }

    thread_local! {
        static BAR_STATE: RefCell<Option<Bar>> = const { RefCell::new(None) };
    }

    fn redraw_bar() -> Option<Pixmap> {
        BAR_STATE.with(|s| {
            let mut s = s.borrow_mut();
            let s = s.as_mut()?;
            let (map, spots) = draw_bar(&s.text, s.live, &s.buttons, s.hover, theme::palette(s.dark), s.scale)?;
            s.spots = spots;
            Some(map)
        })
    }

    unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                let changed = BAR_STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let Some(s) = s.as_mut() else { return false };
                    let (x, y) = point(lparam);
                    let p = pos2(x / s.scale, y / s.scale);
                    let hit = s.spots.iter().find(|(_, r)| r.contains(p)).map(|(a, _)| *a);
                    if msg == WM_LBUTTONUP {
                        s.chosen = hit.or(s.chosen);
                    }
                    std::mem::replace(&mut s.hover, hit) != hit
                });
                if changed {
                    if let Some(map) = redraw_bar() {
                        present(hwnd, &map, position(hwnd));
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    /// An outline around the area being captured and a bar with what is happening. Neither
    /// shows up in the capture. Lives on the capturing thread, which must call `pump`.
    pub struct Hud {
        area: IRect,
        dark: bool,
        frame: HWND,
        bar: HWND,
    }

    impl Hud {
        pub fn new(area: IRect, dark: bool) -> Hud {
            const BAR: &str = "SnipiBarWindow";
            const EDGE: &str = "SnipiFrameWindow";
            static ONCE: Once = Once::new();
            unsafe {
                ONCE.call_once(|| {
                    register(BAR, bar_proc);
                    register(EDGE, DefWindowProcW);
                });
                let hud = Hud {
                    area,
                    dark,
                    frame: create(EDGE, "Snipi capture area", WS_EX_NOACTIVATE | WS_EX_TRANSPARENT),
                    bar: create(BAR, "Snipi capture", WS_EX_NOACTIVATE),
                };
                for w in [hud.frame, hud.bar] {
                    // Needs Windows 10 2004. Before that, the bar shows in captures of a full screen.
                    SetWindowDisplayAffinity(w, WDA_EXCLUDEFROMCAPTURE);
                }
                if let Some(dot) = Pixmap::new(1, 1) {
                    present(hud.bar, &dot, (area.left, area.top));
                }
                let scale = GetDpiForWindow(hud.bar).max(96) as f32 / 96.0;
                BAR_STATE.with(|s| {
                    *s.borrow_mut() = Some(Bar {
                        text: String::new(),
                        live: false,
                        buttons: Vec::new(),
                        spots: Vec::new(),
                        hover: None,
                        chosen: None,
                        dark,
                        scale,
                    })
                });
                hud.countdown(None);
                ShowWindow(hud.frame, SW_SHOWNOACTIVATE);
                hud
            }
        }

        pub fn countdown(&self, number: Option<u32>) {
            let scale = BAR_STATE.with(|s| s.borrow().as_ref().map_or(1.0, |s| s.scale));
            let (w, h) = (self.area.width() as u32, self.area.height() as u32);
            if let Some(map) = draw_frame(w, h, number, theme::palette(self.dark), scale) {
                unsafe { present(self.frame, &map, (self.area.left - FRAME, self.area.top - FRAME)) };
            }
        }

        pub fn show(&mut self, text: &str, live: bool, buttons: &[(HudAction, &'static str)]) {
            BAR_STATE.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.text = text.to_owned();
                    s.live = live;
                    s.buttons = buttons.to_vec();
                }
            });
            let Some(map) = redraw_bar() else { return };
            let (w, h) = (map.width() as i32, map.height() as i32);
            let a = self.area;
            unsafe {
                let screen = work_area(Some(((a.left + a.right) / 2, (a.top + a.bottom) / 2)));
                // Below the area, else above it, else inside its lower edge.
                let y = if a.bottom + h <= screen.bottom {
                    a.bottom
                } else if a.top - h >= screen.top {
                    a.top - h
                } else {
                    a.bottom.min(screen.bottom) - h
                };
                let x = ((a.left + a.right - w) / 2).min(screen.right - w).max(screen.left);
                present(self.bar, &map, (x, y));
                ShowWindow(self.bar, SW_SHOWNOACTIVATE);
            }
        }

        /// Keep the bar alive, and find out whether one of its buttons was clicked.
        pub fn pump(&mut self) -> Option<HudAction> {
            unsafe {
                let mut msg: MSG = zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            BAR_STATE.with(|s| s.borrow_mut().as_mut().and_then(|s| s.chosen.take()))
        }
    }

    impl Drop for Hud {
        fn drop(&mut self) {
            unsafe {
                DestroyWindow(self.frame);
                DestroyWindow(self.bar);
            }
            BAR_STATE.with(|s| s.borrow_mut().take());
        }
    }

    // ------------------------------------------------------------ pinned snips

    fn draw_pin(s: &Pinned) -> Option<Pixmap> {
        let w = ((s.snip.width() as f32 * s.zoom) as u32).max(24);
        let h = ((s.snip.height() as f32 * s.zoom) as u32).max(24);
        let img = if (w, h) == s.snip.dimensions() {
            s.snip.clone()
        } else {
            image::imageops::resize(&s.snip, w, h, image::imageops::FilterType::Triangle)
        };
        // A thin two-tone frame, visible on any background.
        let mut map = Pixmap::new(w + 4, h + 4)?;
        let c = |c: Color32| tiny_skia::Color::from_rgba8(c.r(), c.g(), c.b(), 255);
        map.fill(c(theme::OUTLINE_DARK));
        let inner = tiny_skia::Rect::from_xywh(1.0, 1.0, w as f32 + 2.0, h as f32 + 2.0)?;
        map.fill_rect(inner, &paint(theme::OUTLINE_LIGHT), Transform::identity(), None);
        map.draw_pixmap(2, 2, rgba_to_pixmap(&img)?.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        Some(map)
    }

    unsafe fn redraw_pin(hwnd: HWND) {
        let map = PIN_STATE.with(|s| s.borrow().as_ref().and_then(draw_pin));
        if let Some(map) = map {
            present(hwnd, &map, position(hwnd));
        }
    }

    unsafe fn pin_menu(hwnd: HWND) {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, 1, wide("Copy").as_ptr());
        AppendMenuW(menu, MF_STRING, 2, wide("Actual size").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, 3, wide("Unpin\tEsc").as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null());
        DestroyMenu(menu);
        match cmd {
            1 => PIN_STATE.with(|s| {
                if let Some(s) = s.borrow().as_ref() {
                    let _ = crate::snip::copy_to_clipboard(&s.snip);
                }
            }),
            2 => {
                PIN_STATE.with(|s| {
                    if let Some(s) = s.borrow_mut().as_mut() {
                        s.zoom = 1.0;
                    }
                });
                redraw_pin(hwnd);
            }
            3 => {
                DestroyWindow(hwnd);
            }
            _ => {}
        }
    }

    unsafe extern "system" fn pin_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_LBUTTONDOWN => {
                SetForegroundWindow(hwnd);
                SetFocus(hwnd);
                // Let Windows move the window, as if by its title bar.
                ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
                0
            }
            WM_LBUTTONDBLCLK => {
                DestroyWindow(hwnd);
                0
            }
            WM_RBUTTONUP => {
                pin_menu(hwnd);
                0
            }
            WM_KEYDOWN if wparam as u16 == VK_ESCAPE => {
                DestroyWindow(hwnd);
                0
            }
            WM_MOUSEWHEEL => {
                let up = ((wparam >> 16) & 0xFFFF) as u16 as i16 > 0;
                PIN_STATE.with(|s| {
                    if let Some(s) = s.borrow_mut().as_mut() {
                        let long = s.snip.width().max(s.snip.height()) as f32;
                        s.zoom = (s.zoom * if up { 1.1 } else { 1.0 / 1.1 }).clamp(0.1, (6000.0 / long).clamp(1.0, 4.0));
                        if (s.zoom - 1.0).abs() < 0.04 {
                            s.zoom = 1.0;
                        }
                    }
                });
                redraw_pin(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    /// Keep a snip on top of everything, where it was taken if `at` is known. Drag to
    /// move, scroll to resize, double-click or Esc to close.
    pub fn pin(snip: RgbaImage, at: Option<(i32, i32)>) {
        const CLASS: &str = "SnipiPinnedWindow";
        static ONCE: Once = Once::new();
        let _ = std::thread::Builder::new().name("snipi-pin".into()).spawn(move || unsafe {
            ONCE.call_once(|| register(CLASS, pin_proc));
            let hwnd = create(CLASS, "Pinned snip", 0);
            if hwnd.is_null() {
                return;
            }
            let area = work_area(at);
            let (aw, ah) = ((area.right - area.left) as f32, (area.bottom - area.top) as f32);
            let (w, h) = (snip.width() as f32, snip.height() as f32);
            let fits = w <= aw * 0.8 && h <= ah * 0.8;
            let zoom = if fits { 1.0 } else { (aw * 0.6 / w).min(ah * 0.6 / h) };
            let pos = match at.filter(|_| fits) {
                Some((x, y)) => (x - 2, y - 2),
                None => (
                    area.left + ((aw - w * zoom) * 0.5) as i32,
                    area.top + ((ah - h * zoom) * 0.5) as i32,
                ),
            };
            let state = Pinned { snip, zoom };
            if let Some(map) = draw_pin(&state) {
                present(hwnd, &map, pos);
            }
            PIN_STATE.with(|s| *s.borrow_mut() = Some(state));
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            message_loop();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_draws_at_any_scale() {
        let snip = RgbaImage::from_fn(300, 90, |x, _| image::Rgba([x as u8, 90, 160, 255]));
        let text = PopupText {
            title: "Snip copied".into(),
            note: "Ready to paste anywhere.".into(),
            actions: PopupAction::SNIP,
        };
        for (scale, dark) in [(1.0, true), (1.5, false), (2.0, true)] {
            let p = theme::palette(dark);
            let map = draw_popup(&snip, &text, p, Some(PopupAction::Save), scale).unwrap();
            if let Some(dir) = std::env::var_os("SNIPI_TEST_IMAGES") {
                let out = std::path::Path::new(&dir).join(format!("popup-{scale}-{dark}.png"));
                crate::export::pixmap_to_rgba(&map).save(out).unwrap();
            }
            assert_eq!(map.pixel(0, 0).unwrap().alpha(), 0);
            // Card colour just inside its left edge.
            let at = |x: f32, y: f32| map.pixel((x * scale) as u32, (y * scale) as u32).unwrap().demultiply();
            let c = at(MARGIN + 6.0, MARGIN + 80.0);
            assert_eq!([c.red(), c.green(), c.blue()], [p.panel.r(), p.panel.g(), p.panel.b()]);
            // The picture shows its own top-left pixel, not a shifted one.
            let c = at(MARGIN + 20.0, MARGIN + 50.0);
            assert!(c.red() < 12 && c.green() == 90, "{c:?}");
        }
    }

    #[test]
    fn bar_and_frame_draw() {
        let buttons = [(HudAction::Stop, "Stop"), (HudAction::Discard, "Discard")];
        for (scale, dark) in [(1.0, true), (1.5, false)] {
            let p = theme::palette(dark);
            let (bar, spots) = draw_bar("0:07", true, &buttons, None, p, scale).unwrap();
            assert!(spots[1].1.max.x * scale < bar.width() as f32 && spots[0].1.max.x < spots[1].1.min.x);
            // Clear inside, so that clicks and captures go through it.
            let frame = draw_frame(300, 200, None, p, scale).unwrap();
            assert_eq!((frame.width(), frame.height()), (306, 206));
            assert_eq!(frame.pixel(3, 3).unwrap().alpha(), 0);
            assert_eq!(frame.pixel(2, 2).unwrap().alpha(), 255);
            let count = draw_frame(300, 200, Some(3), p, scale).unwrap();
            if let Some(dir) = std::env::var_os("SNIPI_TEST_IMAGES") {
                let dir = std::path::Path::new(&dir);
                crate::export::pixmap_to_rgba(&bar).save(dir.join(format!("bar-{dark}.png"))).unwrap();
                crate::export::pixmap_to_rgba(&count).save(dir.join(format!("frame-{dark}.png"))).unwrap();
            }
        }
    }
}
