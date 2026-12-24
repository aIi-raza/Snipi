//! System-tray icon, so Snipi can keep running in the background (and keep the
//! Print Screen hotkey alive) while its window is closed.
//!
//! A hidden native window on its own thread owns the tray icon and its menu. The
//! same window is how a second `snipi.exe` launch hands over to the running copy
//! (single instance): it finds this window and forwards "show" or files to open.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use crate::snip::SnipLauncher;

/// Requests from the tray (handled on the UI thread).
pub enum TrayCommand {
    Exit,
    OpenFiles(Vec<PathBuf>),
}

#[cfg(windows)]
pub use win::{forward_to_running_instance, Tray};

#[cfg(not(windows))]
pub struct Tray;
#[cfg(not(windows))]
impl Tray {
    pub fn spawn(
        _: Option<isize>,
        _: egui::Context,
        _: SnipLauncher,
        _: Sender<TrayCommand>,
        _: Arc<AtomicBool>,
    ) -> Option<Tray> {
        None
    }
    pub fn notify(&self, _: &str, _: &str) {}
}
#[cfg(not(windows))]
pub fn forward_to_running_instance(_: &[PathBuf], _: bool) -> bool {
    false
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::cell::RefCell;
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
        DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetSystemMetrics, IsIconic, PostMessageW,
        RegisterClassExW, RegisterWindowMessageW, SendMessageW, SetForegroundWindow, SetMenuDefaultItem,
        ShowWindow, TrackPopupMenu, TranslateMessage, HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR, MF_STRING,
        MSG, SM_CXSMICON, SW_RESTORE, SW_SHOW, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
        WM_COPYDATA, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
    };

    const CLASS_NAME: &str = if cfg!(debug_assertions) { "SnipiDevTrayWindow" } else { "SnipiTrayWindow" };
    const WM_TRAY: u32 = WM_APP + 1;
    /// Sent by a second instance: "bring the window up".
    const WM_SHOW_MAIN: u32 = WM_APP + 2;
    const ICON_ID: u32 = 1;
    const COPYDATA_FILES: usize = 0x534E_4950; // "SNIP"

    use crate::overlay::Purpose;

    const CMD_OPEN: usize = 1;
    const CMD_SNIP: usize = 2;
    const CMD_AUTOSTART: usize = 3;
    const CMD_EXIT: usize = 4;
    const CMD_SCROLL: usize = 5;
    const CMD_CLIP: usize = 6;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn copy_wide(dst: &mut [u16], s: &str) {
        let src: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
        dst[..src.len()].copy_from_slice(&src);
        dst[src.len()] = 0;
    }

    /// Handle to the running tray icon. Dropping it removes the icon.
    pub struct Tray {
        hwnd: isize,
    }

    struct Context {
        main: Option<isize>,
        ctx: egui::Context,
        launcher: SnipLauncher,
        tx: Sender<TrayCommand>,
        /// Mirrors "the canvas has unsaved changes" (kept current by the UI thread).
        dirty: Arc<AtomicBool>,
        icon: HICON,
        taskbar_created: u32,
    }

    thread_local! {
        static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) };
    }

    fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = ICON_ID;
        nid
    }

    unsafe fn add_icon(hwnd: HWND, icon: HICON) {
        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon;
        copy_wide(&mut nid.szTip, crate::APP);
        Shell_NotifyIconW(NIM_ADD, &nid);
    }

    /// Build an HICON from the app's RGBA icon artwork.
    unsafe fn create_icon() -> HICON {
        let size = GetSystemMetrics(SM_CXSMICON).max(16) as u32;
        let art = crate::icons::app_icon(size);
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let screen = GetDC(null_mut());
        let mut bits: *mut core::ffi::c_void = null_mut();
        let color = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        ReleaseDC(null_mut(), screen);
        if color.is_null() || bits.is_null() {
            return null_mut();
        }
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
        for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(art.rgba.as_chunks::<4>().0) {
            // Premultiplied BGRA.
            let a = s[3] as u16;
            let pm = |c: u8| ((c as u16 * a) / 255) as u8;
            *d = [pm(s[2]), pm(s[1]), pm(s[0]), s[3]];
        }
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, null());
        let ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&ii);
        DeleteObject(mask);
        DeleteObject(color);
        icon
    }

    fn show_main(c: &Context) {
        if let Some(h) = c.main {
            let h = h as HWND;
            unsafe {
                ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
                SetForegroundWindow(h);
            }
        }
        c.ctx.request_repaint();
    }

    unsafe fn show_menu(hwnd: HWND) {
        let menu = CreatePopupMenu();
        let label = |s: &str| wide(s);
        let open = label("Open Snipi");
        let keys = CONTEXT.with(|c| {
            let c = c.borrow();
            c.as_ref().map(|c| {
                let s = crate::settings::lock(&c.launcher.settings);
                if s.print_screen { "PrtScn".to_owned() } else { s.hotkey.label() }
            })
        });
        let snip = label(&format!("New snip\t{}", keys.unwrap_or_default()));
        let auto = label("Start with Windows");
        let exit = label("Exit");
        AppendMenuW(menu, MF_STRING, CMD_OPEN, open.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_SNIP, snip.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_SCROLL, label("Scrolling snip").as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_CLIP, label("Screen clip").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let checked = if crate::autostart::is_enabled() { MF_CHECKED } else { 0 };
        AppendMenuW(menu, MF_STRING | checked, CMD_AUTOSTART, auto.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, CMD_EXIT, exit.as_ptr());
        SetMenuDefaultItem(menu, CMD_OPEN as u32, 0);

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // Required so the menu closes when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);

        CONTEXT.with(|c| {
            let Ok(c) = c.try_borrow() else { return };
            let Some(c) = c.as_ref() else { return };
            match cmd as usize {
                CMD_OPEN => show_main(c),
                CMD_SNIP => {
                    c.launcher.launch();
                }
                CMD_SCROLL => {
                    c.launcher.launch_for(Purpose::Scroll);
                }
                CMD_CLIP => {
                    c.launcher.launch_for(Purpose::Clip);
                }
                CMD_AUTOSTART => {
                    let _ = crate::autostart::set_enabled(!crate::autostart::is_enabled());
                    c.ctx.request_repaint();
                }
                CMD_EXIT => {
                    if c.dirty.load(Ordering::SeqCst) {
                        // Bring the window up so the UI can ask "Save changes?".
                        show_main(c);
                        let _ = c.tx.send(TrayCommand::Exit);
                        c.ctx.request_repaint();
                    } else {
                        // Nothing to lose: quit right away (the UI may be asleep while hidden).
                        let nid = icon_data(hwnd);
                        Shell_NotifyIconW(NIM_DELETE, &nid);
                        std::process::exit(0);
                    }
                }
                _ => {}
            }
        });
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_TRAY => {
                match lparam as u32 {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        CONTEXT.with(|c| {
                            if let Some(c) = c.borrow().as_ref() {
                                show_main(c);
                            }
                        });
                    }
                    WM_RBUTTONUP => show_menu(hwnd),
                    _ => {}
                }
                0
            }
            WM_SHOW_MAIN => {
                CONTEXT.with(|c| {
                    if let Some(c) = c.borrow().as_ref() {
                        show_main(c);
                    }
                });
                0
            }
            WM_COPYDATA => {
                let cds = &*(lparam as *const COPYDATASTRUCT);
                if cds.dwData == COPYDATA_FILES && !cds.lpData.is_null() {
                    let units = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                    let text = String::from_utf16_lossy(units);
                    let files: Vec<PathBuf> = text.split('\n').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
                    CONTEXT.with(|c| {
                        if let Some(c) = c.borrow().as_ref() {
                            let _ = c.tx.send(TrayCommand::OpenFiles(files));
                            show_main(c);
                        }
                    });
                }
                1
            }
            _ => {
                // Explorer restarted: the tray is empty again, re-add our icon.
                let readd = CONTEXT.with(|c| {
                    c.borrow().as_ref().filter(|c| c.taskbar_created != 0 && msg == c.taskbar_created).map(|c| c.icon)
                });
                if let Some(icon) = readd {
                    add_icon(hwnd, icon);
                    return 0;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }

    impl Tray {
        /// Create the tray icon. `main` is the main window handle.
        pub fn spawn(
            main: Option<isize>,
            ctx: egui::Context,
            launcher: SnipLauncher,
            tx: Sender<TrayCommand>,
            dirty: Arc<AtomicBool>,
        ) -> Option<Tray> {
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<isize>();
            std::thread::Builder::new()
                .name("snipi-tray".into())
                .spawn(move || unsafe {
                    let class = wide(CLASS_NAME);
                    let wc = WNDCLASSEXW {
                        cbSize: size_of::<WNDCLASSEXW>() as u32,
                        lpfnWndProc: Some(wndproc),
                        hInstance: GetModuleHandleW(null()),
                        lpszClassName: class.as_ptr(),
                        ..zeroed()
                    };
                    RegisterClassExW(&wc);
                    let title = wide("Snipi tray");
                    let hwnd = CreateWindowExW(
                        0,
                        class.as_ptr(),
                        title.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        null_mut(),
                        null_mut(),
                        GetModuleHandleW(null()),
                        null(),
                    );
                    if hwnd.is_null() {
                        let _ = ready_tx.send(0);
                        return;
                    }
                    let icon = create_icon();
                    let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
                    CONTEXT.with(|c| {
                        *c.borrow_mut() = Some(Context { main, ctx, launcher, tx, dirty, icon, taskbar_created })
                    });
                    add_icon(hwnd, icon);
                    let _ = ready_tx.send(hwnd as isize);
                    let mut msg: MSG = zeroed();
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                })
                .ok()?;
            match ready_rx.recv() {
                Ok(h) if h != 0 => Some(Tray { hwnd: h }),
                _ => None,
            }
        }

        /// Show a balloon notification from the tray icon.
        pub fn notify(&self, title: &str, text: &str) {
            let mut nid = icon_data(self.hwnd as HWND);
            nid.uFlags = NIF_INFO;
            nid.dwInfoFlags = NIIF_INFO;
            copy_wide(&mut nid.szInfoTitle, title);
            copy_wide(&mut nid.szInfo, text);
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            let nid = icon_data(self.hwnd as HWND);
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &nid);
                PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
            }
        }
    }

    /// Single instance: if Snipi is already running, hand `files` (or just "show
    /// yourself") to it and return true; the caller should then exit.
    pub fn forward_to_running_instance(files: &[PathBuf], show: bool) -> bool {
        unsafe {
            let name = wide(&format!("Local\\{}.SingleInstance", crate::APP));
            let mutex = CreateMutexW(null(), 0, name.as_ptr());
            if mutex.is_null() || GetLastError() != ERROR_ALREADY_EXISTS {
                // We are the first instance; keep the mutex for the process lifetime.
                return false;
            }
            let class = wide(CLASS_NAME);
            // The first instance may still be starting up.
            let mut target: HWND = null_mut();
            for _ in 0..20 {
                target = FindWindowW(class.as_ptr(), null());
                if !target.is_null() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            if target.is_null() {
                return false;
            }
            if files.is_empty() {
                if show {
                    PostMessageW(target, WM_SHOW_MAIN, 0, 0);
                }
            } else {
                let joined: String = files.iter().map(|p| p.to_string_lossy() + "\n").collect();
                let mut units: Vec<u16> = joined.encode_utf16().collect();
                let cds = COPYDATASTRUCT {
                    dwData: COPYDATA_FILES,
                    cbData: (units.len() * 2) as u32,
                    lpData: units.as_mut_ptr() as *mut _,
                };
                SendMessageW(target, WM_COPYDATA, 0, &cds as *const _ as LPARAM);
            }
            true
        }
    }
}
