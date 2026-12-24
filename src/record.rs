//! Screen clips: a short, silent video of part of the screen, made to be sent straight
//! away. Encoded as H.264 in an MP4 by Windows' own Media Foundation.

use std::path::PathBuf;
use std::time::Duration;

use image::RgbaImage;

/// So that a forgotten clip does not fill the disk.
pub const LONGEST: Duration = Duration::from_secs(5 * 60);
/// Clips are for chats: no wider or taller than this.
const MAX_SIDE: i32 = 1920;
/// Encoders refuse very small pictures.
const MIN_SIDE: i32 = 128;

pub struct Clip {
    pub path: PathBuf,
    pub first: RgbaImage,
    pub length: Duration,
    pub bytes: u64,
}

impl Clip {
    /// For example "0:12, 1.4 MB".
    pub fn summary(&self) -> String {
        let mb = self.bytes as f64 / 1_048_576.0;
        format!("{}, {:.*} MB", clock(self.length), if mb < 10.0 { 1 } else { 0 }, mb.max(0.1))
    }
}

pub fn clock(d: Duration) -> String {
    format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60)
}

/// Video size for a source size: within the limit, and even, as H.264 needs.
fn video_size(w: i32, h: i32) -> (i32, i32) {
    let k = (MAX_SIDE as f32 / w.max(h) as f32).min(1.0);
    let even = |v: i32| (((v as f32 * k).round() as i32) & !1).max(2);
    (even(w), even(h))
}

#[cfg(windows)]
pub use win::record;

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::time::Instant;

    use windows::core::{Interface, GUID, HRESULT, PCWSTR};
    use windows::Win32::Media::MediaFoundation as mf;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    use crate::capture::{Grabber, IRect};
    use crate::float::{Hud, HudAction};

    const FPS: u32 = 30;
    /// Media Foundation counts in 100 ns units.
    const TICKS: u64 = 10_000_000;

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Media Foundation, loaded when first needed: the "N" editions of Windows come
    /// without it, and Snipi must still start there.
    struct Api {
        create_attributes: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT,
        create_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
        create_buffer: unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT,
        create_sample: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
        create_writer: unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT,
    }

    unsafe fn made<T: Interface>(f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> windows::core::Result<T> {
        let mut p = std::ptr::null_mut();
        f(&mut p).ok()?;
        Ok(T::from_raw(p))
    }

    impl Api {
        fn load() -> Result<Api, String> {
            let missing = || "This Windows has no video encoder. Install the Media Feature Pack from Settings > Apps > Optional features.".to_owned();
            unsafe {
                // The encoder is a COM object. Already initialised is fine too.
                use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
                CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32);
                let find = |dll: &str, name: &[u8]| {
                    let lib = LoadLibraryW(wide(dll.as_ref()).as_ptr());
                    if lib.is_null() { None } else { GetProcAddress(lib, name.as_ptr()) }
                };
                macro_rules! get {
                    ($dll:literal, $name:literal) => {
                        std::mem::transmute(find($dll, $name).ok_or_else(missing)?)
                    };
                }
                let startup: unsafe extern "system" fn(u32, u32) -> HRESULT = get!("mfplat.dll", b"MFStartup\0");
                startup(mf::MF_VERSION, 0).ok().map_err(|e| e.message())?;
                Ok(Api {
                    create_attributes: get!("mfplat.dll", b"MFCreateAttributes\0"),
                    create_type: get!("mfplat.dll", b"MFCreateMediaType\0"),
                    create_buffer: get!("mfplat.dll", b"MFCreateMemoryBuffer\0"),
                    create_sample: get!("mfplat.dll", b"MFCreateSample\0"),
                    create_writer: get!("mfreadwrite.dll", b"MFCreateSinkWriterFromURL\0"),
                })
            }
        }

        fn attributes(&self) -> windows::core::Result<mf::IMFAttributes> {
            unsafe { made(|p| (self.create_attributes)(p, 4)) }
        }
    }

    pub(super) struct Encoder {
        api: Api,
        writer: mf::IMFSinkWriter,
        stream: u32,
    }

    impl Encoder {
        pub(super) fn new(path: &std::path::Path, w: u32, h: u32) -> Result<Encoder, String> {
            let api = Api::load()?;
            Self::open(api, path, w, h).map_err(|e| format!("Could not start the video: {}", e.message()))
        }

        fn open(api: Api, path: &std::path::Path, w: u32, h: u32) -> windows::core::Result<Encoder> {
            let pair = |a: u32, b: u32| (a as u64) << 32 | b as u64;
            let video = |subtype: &GUID| -> windows::core::Result<mf::IMFMediaType> {
                unsafe {
                    let t: mf::IMFMediaType = made(|p| (api.create_type)(p))?;
                    t.SetGUID(&mf::MF_MT_MAJOR_TYPE, &mf::MFMediaType_Video)?;
                    t.SetGUID(&mf::MF_MT_SUBTYPE, subtype)?;
                    t.SetUINT32(&mf::MF_MT_INTERLACE_MODE, mf::MFVideoInterlace_Progressive.0 as u32)?;
                    t.SetUINT64(&mf::MF_MT_FRAME_SIZE, pair(w, h))?;
                    t.SetUINT64(&mf::MF_MT_FRAME_RATE, pair(FPS, 1))?;
                    t.SetUINT64(&mf::MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                    Ok(t)
                }
            };
            unsafe {
                let name = wide(path.as_os_str());
                let writer: mf::IMFSinkWriter = made(|p| {
                    (api.create_writer)(PCWSTR(name.as_ptr()), std::ptr::null_mut(), std::ptr::null_mut(), p)
                })?;
                let out = video(&mf::MFVideoFormat_H264)?;
                out.SetUINT32(&mf::MF_MT_AVG_BITRATE, (w * h * 5).clamp(1_000_000, 12_000_000))?;
                out.SetUINT32(&mf::MF_MT_MPEG2_PROFILE, mf::eAVEncH264VProfile_High.0 as u32)?;
                let stream = writer.AddStream(&out)?;
                let input = video(&mf::MFVideoFormat_RGB32)?;
                input.SetUINT32(&mf::MF_MT_DEFAULT_STRIDE, w * 4)?; // top row first
                // Aim for steady quality, so a still screen takes next to no space.
                let quality = api.attributes()?;
                quality.SetUINT32(&mf::CODECAPI_AVEncCommonRateControlMode, mf::eAVEncCommonRateControlMode_Quality.0 as u32)?;
                quality.SetUINT32(&mf::CODECAPI_AVEncCommonQuality, 75)?;
                if writer.SetInputMediaType(stream, &input, &quality).is_err() {
                    writer.SetInputMediaType(stream, &input, None)?;
                }
                writer.BeginWriting()?;
                Ok(Encoder { api, writer, stream })
            }
        }

        pub(super) fn frame(&self, bgrx: &[u8], at: Duration) -> Result<(), String> {
            let ticks = |d: Duration| (d.as_nanos() / 100) as i64;
            let write = || -> windows::core::Result<()> {
                unsafe {
                    let len = bgrx.len() as u32;
                    let buffer: mf::IMFMediaBuffer = made(|p| (self.api.create_buffer)(len, p))?;
                    let mut data = std::ptr::null_mut();
                    buffer.Lock(&mut data, None, None)?;
                    std::ptr::copy_nonoverlapping(bgrx.as_ptr(), data, bgrx.len());
                    buffer.Unlock()?;
                    buffer.SetCurrentLength(len)?;
                    let sample: mf::IMFSample = made(|p| (self.api.create_sample)(p))?;
                    sample.AddBuffer(&buffer)?;
                    sample.SetSampleTime(ticks(at))?;
                    sample.SetSampleDuration((TICKS / FPS as u64) as i64)?;
                    self.writer.WriteSample(self.stream, &sample)
                }
            };
            write().map_err(|e| format!("The video could not be written: {}", e.message()))
        }

        pub(super) fn finish(self) -> Result<(), String> {
            unsafe { self.writer.Finalize() }.map_err(|e| format!("The video could not be saved: {}", e.message()))
        }
    }

    /// `Videos\Snipi`, wherever the user keeps their videos.
    fn folder() -> Result<PathBuf, String> {
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_Videos, SHGetKnownFolderPath};
        let videos = unsafe {
            let mut p = std::ptr::null_mut();
            let ok = SHGetKnownFolderPath(&FOLDERID_Videos, 0, std::ptr::null_mut(), &mut p) == 0 && !p.is_null();
            let path = ok.then(|| {
                let len = (0..).take_while(|&i| *p.add(i) != 0).count();
                PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)))
            });
            CoTaskMemFree(p as *const c_void);
            path
        };
        let dir = videos.ok_or("Windows has no Videos folder.")?.join(crate::APP);
        std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        Ok(dir)
    }

    /// Grow a tiny area to what the encoder accepts, without leaving `screen`.
    fn grown(area: IRect, screen: IRect) -> IRect {
        let grow = |from: i32, to: i32, min: i32, max: i32| {
            let size = (to - from).max(MIN_SIDE).min(max - min);
            let from = from.min(max - size).max(min);
            (from, from + size)
        };
        let (left, right) = grow(area.left, area.right, screen.left, screen.right);
        let (top, bottom) = grow(area.top, area.bottom, screen.top, screen.bottom);
        IRect { left, top, right, bottom }
    }

    /// Record `area` until the user stops it. `None` if they threw it away.
    pub fn record(area: IRect, screen: IRect, dark: bool, stop: impl Fn() -> bool) -> Result<Option<Clip>, String> {
        let area = grown(area, screen);
        let (w, h) = video_size(area.width(), area.height());
        // Leave out an odd last row or column rather than squeeze the picture.
        let area = if (area.width() - w).max(area.height() - h) <= 1 {
            IRect { right: area.left + w, bottom: area.top + h, ..area }
        } else {
            area
        };
        let mut hud = Hud::new(area, dark);
        let start = Instant::now();
        let mut shown = 0;
        // Time to get the mouse in place.
        while start.elapsed() < Duration::from_secs(3) && !stop() {
            let left = 3 - start.elapsed().as_secs() as u32;
            if left != shown {
                shown = left;
                hud.countdown(Some(left));
                hud.show("Starting. Click Cancel to stop.", false, &[(HudAction::Discard, "Cancel")]);
            }
            if hud.pump() == Some(HudAction::Discard) {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        if stop() {
            return Ok(None);
        }
        hud.countdown(None);
        std::thread::sleep(Duration::from_millis(60));

        let path = folder()?.join(format!("Clip {}.mp4", crate::recent::timestamp(false)));
        let result = film(&path, area, (w, h), &mut hud, stop);
        if !matches!(result, Ok(Some(_))) {
            let _ = std::fs::remove_file(&path);
        }
        result
    }

    fn film(
        path: &std::path::Path,
        area: IRect,
        (w, h): (i32, i32),
        hud: &mut Hud,
        stop: impl Fn() -> bool,
    ) -> Result<Option<Clip>, String> {
        let mut grab = Grabber::scaled(area, w, h)?;
        let encoder = Encoder::new(path, w as u32, h as u32)?;
        let first = grab.grab_image()?;
        let start = Instant::now();
        let mut shown = None;
        for n in 1u32.. {
            let now = start.elapsed();
            encoder.frame(grab.grab(true)?, now)?;
            if shown != Some(now.as_secs()) {
                shown = Some(now.as_secs());
                hud.show(&clock(now), true, &[(HudAction::Stop, "Stop"), (HudAction::Discard, "Discard")]);
            }
            match hud.pump() {
                Some(HudAction::Stop) => break,
                Some(HudAction::Discard) => {
                    drop(encoder);
                    return Ok(None);
                }
                None => {}
            }
            if stop() || now >= LONGEST {
                break;
            }
            // Keep to the clock; after a slow frame, carry on from where we are.
            let next = Duration::from_secs(1) * n / FPS;
            if let Some(wait) = next.checked_sub(start.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        let length = start.elapsed();
        hud.show("Saving…", false, &[]);
        encoder.finish()?;
        let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Ok(Some(Clip { path: path.to_owned(), first, length, bytes }))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn tiny_areas_grow_inside_the_screen() {
            let screen = IRect { left: 0, top: 0, right: 1000, bottom: 800 };
            let r = grown(IRect { left: 990, top: 5, right: 998, bottom: 300 }, screen);
            assert_eq!(r, IRect { left: 872, top: 5, right: 1000, bottom: 300 });
        }

        /// Writes a real video with Windows' encoder (skipped where there is none).
        #[test]
        fn writes_an_mp4() {
            let path = std::env::temp_dir().join(format!("snipi-clip-{}.mp4", std::process::id()));
            let Ok(e) = Encoder::new(&path, 320, 240) else { return };
            for i in 0..30u32 {
                let frame: Vec<u8> = (0..320 * 240u32).flat_map(|p| [(p % 320 + i * 4) as u8, 80, 160, 255]).collect();
                e.frame(&frame, Duration::from_millis(i as u64 * 33)).unwrap();
            }
            e.finish().unwrap();
            let bytes = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).ok();
            assert!(bytes.len() > 1000 && &bytes[4..8] == b"ftyp");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_times() {
        assert_eq!(video_size(801, 601), (800, 600));
        assert_eq!(video_size(3840, 2160), (1920, 1080));
        assert_eq!(clock(Duration::from_secs(75)), "1:15");
    }
}
