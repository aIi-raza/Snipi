//! Screen capture with GDI.
//!
//! The process is per-monitor DPI aware (winit sets that up at start-up), so every
//! coordinate here is in physical pixels of the *virtual screen* (all monitors).

use image::RgbaImage;

/// Integer rectangle in virtual-screen physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl IRect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    pub fn intersect(&self, o: &IRect) -> IRect {
        IRect {
            left: self.left.max(o.left),
            top: self.top.max(o.top),
            right: self.right.min(o.right),
            bottom: self.bottom.min(o.bottom),
        }
    }
    pub fn from_points(x0: i32, y0: i32, x1: i32, y1: i32) -> IRect {
        IRect { left: x0.min(x1), top: y0.min(y1), right: x0.max(x1), bottom: y0.max(y1) }
    }
}

/// A frozen picture of the whole virtual screen.
pub struct Screenshot {
    /// RGBA, opaque.
    pub image: RgbaImage,
    /// Virtual-screen coordinates of the image's top-left pixel (can be negative).
    pub origin: (i32, i32),
}

impl Screenshot {
    pub fn bounds(&self) -> IRect {
        IRect {
            left: self.origin.0,
            top: self.origin.1,
            right: self.origin.0 + self.image.width() as i32,
            bottom: self.origin.1 + self.image.height() as i32,
        }
    }

    /// Copy out a region given in virtual-screen coordinates.
    pub fn crop(&self, r: IRect) -> Option<RgbaImage> {
        let r = r.intersect(&self.bounds());
        if r.is_empty() {
            return None;
        }
        let x = (r.left - self.origin.0) as u32;
        let y = (r.top - self.origin.1) as u32;
        Some(image::imageops::crop_imm(&self.image, x, y, r.width() as u32, r.height() as u32).to_image())
    }
}

/// A top-level window that can be picked in window-snip mode.
#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub rect: IRect,
}

#[cfg(windows)]
pub use win::{capture_virtual_screen, monitor_under_cursor, visible_windows, Grabber};

#[cfg(windows)]
mod win {
    use super::*;
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, GetMonitorInfoW,
        MonitorFromPoint, ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        SRCCOPY,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DrawIconEx, EnumWindows, GetCursorInfo, GetCursorPos, GetIconInfo, GetSystemMetrics, GetWindowLongW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, GWL_EXSTYLE,
        ICONINFO, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WS_EX_TOOLWINDOW,
    };

    /// Copies one part of the screen again and again into the same bitmap.
    pub struct Grabber {
        screen: HDC,
        mem: HDC,
        dib: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u8,
        area: IRect,
        w: i32,
        h: i32,
    }

    impl Grabber {
        pub fn new(area: IRect) -> Result<Self, String> {
            Self::scaled(area, area.width(), area.height())
        }

        /// Shrinks what it copies to `w` x `h`.
        pub fn scaled(area: IRect, w: i32, h: i32) -> Result<Self, String> {
            if area.is_empty() || w <= 0 || h <= 0 {
                return Err("There is nothing to capture there.".into());
            }
            unsafe {
                let screen = GetDC(null_mut());
                if screen.is_null() {
                    return Err("Could not access the screen.".into());
                }
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down rows
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..zeroed()
                };
                let mut bits: *mut core::ffi::c_void = null_mut();
                let dib = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if dib.is_null() || bits.is_null() {
                    ReleaseDC(null_mut(), screen);
                    return Err("Could not allocate the capture bitmap.".into());
                }
                let mem = CreateCompatibleDC(screen);
                let old = SelectObject(mem, dib);
                SetStretchBltMode(mem, HALFTONE as _);
                Ok(Self { screen, mem, dib, old, bits: bits as *mut u8, area, w, h })
            }
        }

        /// The pixels right now, as rows of BGRX.
        pub fn grab(&mut self, with_cursor: bool) -> Result<&[u8], String> {
            let (a, w, h) = (self.area, self.w, self.h);
            unsafe {
                let ok = if (w, h) == (a.width(), a.height()) {
                    BitBlt(self.mem, 0, 0, w, h, self.screen, a.left, a.top, SRCCOPY | CAPTUREBLT)
                } else {
                    let (sw, sh) = (a.width(), a.height());
                    StretchBlt(self.mem, 0, 0, w, h, self.screen, a.left, a.top, sw, sh, SRCCOPY | CAPTUREBLT)
                };
                if ok == 0 {
                    return Err("The screen could not be captured.".into());
                }
                if with_cursor {
                    self.draw_cursor();
                }
                GdiFlush();
                Ok(std::slice::from_raw_parts(self.bits, w as usize * h as usize * 4))
            }
        }

        pub fn grab_image(&mut self) -> Result<RgbaImage, String> {
            let (w, h) = (self.w as u32, self.h as u32);
            let bgrx = self.grab(false)?;
            let mut rgba = Vec::with_capacity(bgrx.len());
            for px in bgrx.as_chunks::<4>().0 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
            RgbaImage::from_raw(w, h, rgba).ok_or_else(|| "Capture buffer size mismatch.".into())
        }

        /// The mouse pointer is not part of what the screen hands out.
        unsafe fn draw_cursor(&self) {
            let mut ci: CURSORINFO = zeroed();
            ci.cbSize = size_of::<CURSORINFO>() as u32;
            if GetCursorInfo(&mut ci) == 0 || ci.flags & CURSOR_SHOWING == 0 {
                return;
            }
            let mut info: ICONINFO = zeroed();
            if GetIconInfo(ci.hCursor, &mut info) == 0 {
                return;
            }
            let k = self.w as f32 / self.area.width() as f32;
            let x = (ci.ptScreenPos.x - self.area.left) as f32 * k - info.xHotspot as f32;
            let y = (ci.ptScreenPos.y - self.area.top) as f32 * k - info.yHotspot as f32;
            DrawIconEx(self.mem, x as i32, y as i32, ci.hCursor, 0, 0, 0, null_mut(), DI_NORMAL);
            DeleteObject(info.hbmMask);
            DeleteObject(info.hbmColor);
        }
    }

    impl Drop for Grabber {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.mem, self.old);
                DeleteObject(self.dib);
                DeleteDC(self.mem);
                ReleaseDC(null_mut(), self.screen);
            }
        }
    }

    /// Grab every monitor at once.
    pub fn capture_virtual_screen() -> Result<Screenshot, String> {
        let (x, y, w, h) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let image = Grabber::new(IRect { left: x, top: y, right: x + w, bottom: y + h })?.grab_image()?;
        Ok(Screenshot { image, origin: (x, y) })
    }

    /// The whole monitor the mouse is on.
    pub fn monitor_under_cursor() -> IRect {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi);
            let r = mi.rcMonitor;
            IRect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
        }
    }

    struct EnumState {
        own_pid: u32,
        out: Vec<WindowInfo>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        let state = &mut *(lparam as *mut EnumState);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == state.own_pid {
            return 1;
        }
        if (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32) & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        // Skip windows that are "visible" but cloaked (other virtual desktops, UWP ghosts).
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut _,
            size_of::<u32>() as u32,
        ) == 0
            && cloaked != 0
        {
            return 1;
        }
        let mut r: RECT = zeroed();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut r as *mut RECT as *mut _,
            size_of::<RECT>() as u32,
        ) != 0
        {
            return 1;
        }
        let rect = IRect { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        if rect.width() > 8 && rect.height() > 8 {
            state.out.push(WindowInfo { rect });
        }
        1
    }

    /// Visible top-level windows of other processes, front-most first.
    pub fn visible_windows() -> Vec<WindowInfo> {
        unsafe {
            let mut state = EnumState { own_pid: GetCurrentProcessId(), out: Vec::new() };
            EnumWindows(Some(enum_proc), &mut state as *mut EnumState as LPARAM);
            state.out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn irect_ops() {
        let a = IRect::from_points(10, 10, 0, 0);
        assert_eq!(a, IRect { left: 0, top: 0, right: 10, bottom: 10 });
        let b = IRect { left: 5, top: -5, right: 20, bottom: 5 };
        assert_eq!(a.intersect(&b), IRect { left: 5, top: 0, right: 10, bottom: 5 });
        assert!(a.contains(0, 0) && !a.contains(10, 10));
    }

    #[test]
    fn screenshot_crop_handles_negative_origin() {
        let mut image = RgbaImage::new(4, 4);
        image.put_pixel(1, 1, image::Rgba([9, 9, 9, 255]));
        let shot = Screenshot { image, origin: (-2, -2) };
        let c = shot.crop(IRect { left: -1, top: -1, right: 10, bottom: 10 }).unwrap();
        assert_eq!((c.width(), c.height()), (3, 3));
        assert_eq!(c.get_pixel(0, 0).0, [9, 9, 9, 255]);
        assert!(shot.crop(IRect { left: 50, top: 50, right: 60, bottom: 60 }).is_none());
    }

    /// Real GDI capture of the desktop (needs an interactive session).
    #[cfg(windows)]
    #[test]
    fn captures_the_real_screen() {
        let shot = capture_virtual_screen().expect("capture");
        assert!(shot.image.width() >= 320 && shot.image.height() >= 200);
        assert!(shot.image.pixels().all(|p| p[3] == 255));
    }
}
