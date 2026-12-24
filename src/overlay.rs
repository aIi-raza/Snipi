//! The full-screen snipping overlay, written directly against Win32/GDI.
//!
//! It shows the frozen screenshot dimmed across every monitor; the user drags a
//! rectangle (or clicks a window) and the chosen region is shown at full brightness,
//! just like the Windows Snipping Tool. It runs its own message loop on the calling
//! (background) thread, so the egui UI thread is never blocked.
//!
//! Working in physical pixels with native GDI keeps multi-monitor, mixed-DPI set-ups
//! exact: one overlay pixel is one screen pixel.

use crate::capture::{IRect, Screenshot, WindowInfo};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayMode {
    Rectangle,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayResult {
    /// Region in virtual-screen coordinates.
    Region(IRect),
    FullScreen,
    Cancelled,
}

#[cfg(windows)]
pub use win::select_region;

#[cfg(windows)]
mod win {
    use super::*;
    use std::cell::RefCell;
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};
    use std::sync::Once;

    use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
        DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GetDC, GetDeviceCaps,
        InvalidateRect, ReleaseDC, SelectObject, SetBkMode, SetTextColor, UnionRect, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT,
        DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, FW_SEMIBOLD, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ,
        LOGPIXELSY, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_RETURN,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetSystemMetrics, LoadCursorW, RegisterClassExW, SetForegroundWindow, TranslateMessage,
        IDC_CROSS, MSG, SM_CXSCREEN, SM_CYSCREEN, WM_CAPTURECHANGED, WM_ERASEBKGND, WM_KEYDOWN,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WNDCLASSEXW,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    };

    const CLASS_NAME: &str = "SnipiOverlayWindow";
    /// Windows 11 accent blue (#0078D4) as a COLORREF (0x00BBGGRR).
    const ACCENT: COLORREF = 0x00D4_7800;
    const WHITE: COLORREF = 0x00FF_FFFF;
    const PANEL: COLORREF = 0x0020_2020;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A memory DC with a top-down 32-bit DIB selected into it.
    struct Surface {
        dc: HDC,
        bmp: HBITMAP,
        old: HGDIOBJ,
    }

    impl Surface {
        unsafe fn new(screen: HDC, w: i32, h: i32, fill: impl FnOnce(&mut [u8])) -> Option<Self> {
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
            if bmp.is_null() || bits.is_null() {
                return None;
            }
            fill(std::slice::from_raw_parts_mut(bits as *mut u8, (w as usize) * (h as usize) * 4));
            let dc = CreateCompatibleDC(screen);
            let old = SelectObject(dc, bmp);
            Some(Self { dc, bmp, old })
        }
    }

    impl Drop for Surface {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
                DeleteDC(self.dc);
            }
        }
    }

    struct State {
        w: i32,
        h: i32,
        origin: (i32, i32),
        bright: Surface,
        dim: Surface,
        back: Surface,
        font: HFONT,
        accent: HBRUSH,
        white: HBRUSH,
        panel: HBRUSH,
        mode: OverlayMode,
        /// Window rectangles in client coordinates, front-most first.
        windows: Vec<IRect>,
        cursor: (i32, i32),
        drag_start: Option<(i32, i32)>,
        last_dirty: Option<RECT>,
        /// Primary monitor in client coordinates (for the hint bar).
        primary: IRect,
        result: Option<OverlayResult>,
    }

    impl Drop for State {
        fn drop(&mut self) {
            unsafe {
                DeleteObject(self.font);
                DeleteObject(self.accent);
                DeleteObject(self.white);
                DeleteObject(self.panel);
            }
        }
    }

    impl State {
        fn client_bounds(&self) -> IRect {
            IRect { left: 0, top: 0, right: self.w, bottom: self.h }
        }

        fn hovered_window(&self) -> Option<IRect> {
            let (x, y) = self.cursor;
            self.windows
                .iter()
                .find(|r| r.contains(x, y))
                .map(|r| r.intersect(&self.client_bounds()))
                .filter(|r| !r.is_empty())
        }

        /// What is currently highlighted, in client coordinates.
        fn selection(&self) -> Option<IRect> {
            match (self.mode, self.drag_start) {
                (OverlayMode::Rectangle, Some((x0, y0))) => {
                    let r = IRect::from_points(x0, y0, self.cursor.0, self.cursor.1)
                        .intersect(&self.client_bounds());
                    (!r.is_empty()).then_some(r)
                }
                (OverlayMode::Window, _) => self.hovered_window(),
                _ => None,
            }
        }

        fn to_screen(&self, r: IRect) -> IRect {
            IRect {
                left: r.left + self.origin.0,
                top: r.top + self.origin.1,
                right: r.right + self.origin.0,
                bottom: r.bottom + self.origin.1,
            }
        }

        fn hint_text(&self) -> &'static str {
            match self.mode {
                OverlayMode::Rectangle => {
                    "Drag to snip a region    W  window mode    F  full screen    Esc  cancel"
                }
                OverlayMode::Window => {
                    "Click a window to snip it    R  rectangle mode    F  full screen    Esc  cancel"
                }
            }
        }

        /// Area that needs repainting for the current selection + its size label.
        fn dirty_rect(&self) -> Option<RECT> {
            self.selection().map(|r| RECT {
                left: r.left - 4,
                top: r.top - 44,
                right: r.right + 220,
                bottom: r.bottom + 44,
            })
        }

        unsafe fn paint(&self, target: HDC, clip: &RECT) {
            let back = self.back.dc;
            let (cx, cy, cw, ch) = (clip.left, clip.top, clip.right - clip.left, clip.bottom - clip.top);
            BitBlt(back, cx, cy, cw, ch, self.dim.dc, cx, cy, SRCCOPY);
            SetBkMode(back, TRANSPARENT as i32);
            let old_font = SelectObject(back, self.font);

            if let Some(r) = self.selection() {
                BitBlt(back, r.left, r.top, r.width(), r.height(), self.bright.dc, r.left, r.top, SRCCOPY);
                let mut frame = RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 };
                FrameRect(back, &frame, self.accent);
                frame = RECT { left: r.left - 2, top: r.top - 2, right: r.right + 2, bottom: r.bottom + 2 };
                FrameRect(back, &frame, self.accent);
                let label = format!("{} × {}", r.width(), r.height());
                let y = if r.top >= 36 { r.top - 34 } else { r.top + 6 };
                self.draw_label(back, &label, r.left, y, self.panel);
            }

            // Mode hint centred near the top of the primary monitor.
            let text = self.hint_text();
            let size = self.measure(back, text);
            let x = self.primary.left + (self.primary.width() - size.0) / 2 - 14;
            self.draw_label(back, text, x, self.primary.top + 24, self.panel);

            SelectObject(back, old_font);
            BitBlt(target, cx, cy, cw, ch, back, cx, cy, SRCCOPY);
        }

        unsafe fn measure(&self, dc: HDC, text: &str) -> (i32, i32) {
            let w = wide(text);
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            DrawTextW(dc, w.as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            (r.right - r.left, r.bottom - r.top)
        }

        unsafe fn draw_label(&self, dc: HDC, text: &str, x: i32, y: i32, bg: HBRUSH) {
            let (tw, th) = self.measure(dc, text);
            let pad_x = 14;
            let pad_y = 7;
            let boxr = RECT { left: x, top: y, right: x + tw + pad_x * 2, bottom: y + th + pad_y * 2 };
            FillRect(dc, &boxr, bg);
            SetTextColor(dc, WHITE);
            let mut tr = RECT { left: x + pad_x, top: y + pad_y, right: boxr.right, bottom: boxr.bottom };
            let w = wide(text);
            DrawTextW(dc, w.as_ptr(), -1, &mut tr, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);
        }
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
        STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
    }

    fn mouse_pos(lparam: LPARAM) -> (i32, i32) {
        ((lparam & 0xFFFF) as u16 as i16 as i32, ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32)
    }

    unsafe fn invalidate_selection(hwnd: HWND) {
        let dirty = with_state(|s| {
            let new = s.dirty_rect();
            let old = std::mem::replace(&mut s.last_dirty, new);
            match (old, new) {
                (Some(a), Some(b)) => {
                    let mut u = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                    UnionRect(&mut u, &a, &b);
                    Some(u)
                }
                (a, b) => a.or(b),
            }
        })
        .flatten();
        if let Some(r) = dirty {
            InvalidateRect(hwnd, &r, 0);
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                with_state(|s| s.paint(hdc, &ps.rcPaint));
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEMOVE => {
                with_state(|s| s.cursor = mouse_pos(lparam));
                invalidate_selection(hwnd);
                0
            }
            WM_LBUTTONDOWN => {
                let p = mouse_pos(lparam);
                let start = with_state(|s| {
                    s.cursor = p;
                    if s.mode == OverlayMode::Rectangle {
                        s.drag_start = Some(p);
                        true
                    } else {
                        false
                    }
                });
                if start == Some(true) {
                    SetCapture(hwnd);
                }
                0
            }
            WM_LBUTTONUP => {
                let p = mouse_pos(lparam);
                with_state(|s| {
                    s.cursor = p;
                    let chosen = match s.mode {
                        OverlayMode::Rectangle => {
                            let sel = s.selection().filter(|r| r.width() >= 3 && r.height() >= 3);
                            // A plain click (no drag) in rectangle mode snips the window under it.
                            sel.or_else(|| if s.drag_start.is_some() { s.hovered_window() } else { None })
                        }
                        OverlayMode::Window => s.hovered_window(),
                    };
                    s.drag_start = None;
                    if let Some(r) = chosen {
                        s.result = Some(OverlayResult::Region(s.to_screen(r)));
                    }
                });
                ReleaseCapture();
                invalidate_selection(hwnd);
                0
            }
            WM_RBUTTONUP => {
                with_state(|s| {
                    if s.drag_start.is_some() {
                        s.drag_start = None;
                    } else {
                        s.result = Some(OverlayResult::Cancelled);
                    }
                });
                ReleaseCapture();
                invalidate_selection(hwnd);
                0
            }
            WM_KEYDOWN => {
                let key = wparam as u16;
                let full_repaint = with_state(|s| {
                    match key {
                        k if k == VK_ESCAPE => s.result = Some(OverlayResult::Cancelled),
                        k if k == VK_RETURN => {
                            if let Some(r) = s.selection() {
                                s.result = Some(OverlayResult::Region(s.to_screen(r)));
                            }
                        }
                        k if k == b'F' as u16 => s.result = Some(OverlayResult::FullScreen),
                        k if k == b'W' as u16 => {
                            s.mode = OverlayMode::Window;
                            s.drag_start = None;
                            return true;
                        }
                        k if k == b'R' as u16 => {
                            s.mode = OverlayMode::Rectangle;
                            return true;
                        }
                        _ => {}
                    }
                    false
                });
                if full_repaint == Some(true) {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_CAPTURECHANGED => 0,
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn register_class() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            let name = wide(CLASS_NAME);
            // The class keeps a pointer to the name; leak it (registered once per process).
            let name: &'static [u16] = Box::leak(name.into_boxed_slice());
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: GetModuleHandleW(null()),
                hCursor: LoadCursorW(null_mut(), IDC_CROSS),
                lpszClassName: name.as_ptr(),
                ..zeroed()
            };
            RegisterClassExW(&wc);
        });
    }

    /// Show the overlay over `shot` and block (this thread) until the user picks a
    /// region, chooses full screen, or cancels.
    pub fn select_region(shot: &Screenshot, windows: &[WindowInfo], mode: OverlayMode) -> OverlayResult {
        unsafe {
            register_class();
            let w = shot.image.width() as i32;
            let h = shot.image.height() as i32;
            let screen = GetDC(null_mut());
            let src = shot.image.as_raw();
            let bright = Surface::new(screen, w, h, |dst| {
                for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                    *d = [s[2], s[1], s[0], 255];
                }
            });
            let dim = Surface::new(screen, w, h, |dst| {
                // Darken to ~55% like the Snipping Tool's overlay.
                for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                    let f = |c: u8| ((c as u16 * 140) >> 8) as u8;
                    *d = [f(s[2]), f(s[1]), f(s[0]), 255];
                }
            });
            let back = Surface::new(screen, w, h, |_| {});
            let dpi = GetDeviceCaps(screen, LOGPIXELSY as _).max(96);
            ReleaseDC(null_mut(), screen);
            let (Some(bright), Some(dim), Some(back)) = (bright, dim, back) else {
                return OverlayResult::FullScreen; // out of memory for the overlay: fall back
            };

            let face = wide("Segoe UI");
            let font = CreateFontW(
                -(15 * dpi / 96),
                0,
                0,
                0,
                FW_SEMIBOLD as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                face.as_ptr(),
            );
            let origin = shot.origin;
            let to_client = |r: &IRect| IRect {
                left: r.left - origin.0,
                top: r.top - origin.1,
                right: r.right - origin.0,
                bottom: r.bottom - origin.1,
            };
            let primary = IRect {
                left: -origin.0,
                top: -origin.1,
                right: -origin.0 + GetSystemMetrics(SM_CXSCREEN),
                bottom: -origin.1 + GetSystemMetrics(SM_CYSCREEN),
            };
            let state = State {
                w,
                h,
                origin,
                bright,
                dim,
                back,
                font,
                accent: CreateSolidBrush(ACCENT),
                white: CreateSolidBrush(WHITE),
                panel: CreateSolidBrush(PANEL),
                mode,
                windows: windows.iter().map(|wi| to_client(&wi.rect)).collect(),
                cursor: (-1, -1),
                drag_start: None,
                last_dirty: None,
                primary,
                result: None,
            };
            STATE.with(|s| *s.borrow_mut() = Some(state));

            let class = wide(CLASS_NAME);
            let title = wide("Snipi - select a region");
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                origin.0,
                origin.1,
                w,
                h,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                STATE.with(|s| *s.borrow_mut() = None);
                return OverlayResult::FullScreen;
            }
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);

            let mut msg: MSG = zeroed();
            loop {
                if with_state(|s| s.result.is_some()).unwrap_or(true) {
                    break;
                }
                if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            DestroyWindow(hwnd);
            let result = STATE
                .with(|s| s.borrow_mut().take())
                .and_then(|s| s.result)
                .unwrap_or(OverlayResult::Cancelled);
            result
        }
    }
}
