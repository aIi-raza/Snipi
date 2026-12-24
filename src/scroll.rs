//! Scrolling snips: scroll whatever is under the chosen area, a bit at a time, and join
//! what appears into one tall picture.

use image::RgbaImage;

use crate::capture::IRect;

/// Tall enough for long pages, short enough for every graphics card to show it.
pub const MAX_HEIGHT: usize = 16_000;

/// Columns each row is summarised into.
const BLOCKS: usize = 32;
/// Smaller differences than this (in 1/16 grey levels) are rendering noise.
const NOISE: u16 = 24;

#[derive(Debug, PartialEq)]
pub enum Shift {
    Same,
    By(usize),
    /// The two pictures have nothing in common.
    Lost,
}

struct Rows(Vec<[u16; BLOCKS]>);

impl Rows {
    fn of(img: &RgbaImage) -> Rows {
        let w = img.width() as usize;
        // Leave out the edge where the scroll bar is.
        let used = w - (w / 30).max(20).min(w / 4);
        let rows = img.as_raw().chunks_exact(w * 4).map(|row| {
            std::array::from_fn(|b| {
                let (from, to) = (b * used / BLOCKS, ((b + 1) * used / BLOCKS).max(b * used / BLOCKS + 1).min(w));
                let sum: u32 = row[from * 4..to * 4]
                    .chunks_exact(4)
                    .map(|p| (p[0] as u32 * 5 + p[1] as u32 * 9 + p[2] as u32 * 2) / 16)
                    .sum();
                (sum * 16 / (to - from) as u32) as u16
            })
        });
        Rows(rows.collect())
    }
}

/// How far the content moved up between two pictures of the same place. `expected` settles
/// it when the content repeats, like the rows of a table.
fn find_shift(a: &Rows, b: &Rows, expected: Option<usize>) -> (Shift, usize) {
    let h = a.0.len();
    let differs = |y: usize, c: usize| a.0[y][c].abs_diff(b.0[y][c]) > NOISE;
    let changed: usize = (0..h).map(|y| (0..BLOCKS).filter(|&c| differs(y, c)).count()).sum();
    if changed * 300 < h * BLOCKS {
        return (Shift::Same, 0);
    }
    // Rows that stay put at the top and bottom (toolbars, sticky headers) take no part, and
    // neither do columns that never move (side menus).
    let moved = |y: &usize| (0..BLOCKS).any(|c| differs(*y, c));
    let top = (0..h).find(moved).unwrap_or(0);
    let bottom = (0..h).rev().find(moved).map_or(h, |y| y + 1);
    let cols: Vec<usize> = (0..BLOCKS).filter(|&c| (top..bottom).any(|y| differs(y, c))).collect();
    let height = bottom - top;
    let footer = h - bottom;
    let least = (height / 8).max(24);
    if height <= least {
        return (Shift::Lost, footer);
    }
    let activity = |rows: &Rows, y: usize| -> u64 {
        cols.iter().map(|&c| rows.0[y][c].abs_diff(rows.0[y + 1][c]) as u64).sum()
    };
    let total: u64 = (top..bottom - 1).map(|y| activity(b, y)).sum();
    let mut scores: Vec<(usize, f64)> = Vec::new();
    for dy in 1..=height - least {
        let overlap = top..bottom - dy;
        let act: u64 = overlap.clone().take(height - dy - 1).map(|y| activity(b, y)).sum();
        // An almost empty overlap matches anything.
        if act * 12 < total {
            continue;
        }
        let cost: u64 = overlap
            .map(|y| {
                let d = cols.iter().map(|&c| a.0[y + dy][c].abs_diff(b.0[y][c]));
                d.map(|d| if d > NOISE { d.min(640) as u64 } else { 0 }).sum::<u64>()
            })
            .sum();
        scores.push((dy, cost as f64 / (act + 1) as f64));
    }
    let best = scores.iter().map(|s| s.1).fold(f64::MAX, f64::min);
    if best > 0.35 {
        return (Shift::Lost, footer);
    }
    let near = |dy: usize| expected.map_or(dy, |e| dy.abs_diff(e));
    let dy = scores.iter().filter(|s| s.1 <= best + 0.01).map(|s| s.0).min_by_key(|&dy| near(dy));
    (dy.map_or(Shift::Lost, Shift::By), footer)
}

/// The tall picture so far.
pub struct Stitcher {
    w: usize,
    h: usize,
    pixels: Vec<u8>,
    last: Rows,
}

impl Stitcher {
    pub fn new(first: &RgbaImage) -> Self {
        let (w, h) = (first.width() as usize, first.height() as usize);
        Self { w, h, pixels: first.as_raw().clone(), last: Rows::of(first) }
    }

    pub fn height(&self) -> usize {
        self.pixels.len() / (self.w * 4)
    }

    /// Add what `next` shows that is new.
    pub fn push(&mut self, next: &RgbaImage, expected: Option<usize>) -> Shift {
        let rows = Rows::of(next);
        let (shift, footer) = find_shift(&self.last, &rows, expected);
        if let Shift::By(dy) = shift {
            // What stays at the bottom moves to the new end.
            let row = self.w * 4;
            self.pixels.truncate(self.pixels.len() - footer * row);
            self.pixels.extend_from_slice(&next.as_raw()[(self.h - footer - dy) * row..]);
            self.last = rows;
        }
        shift
    }

    pub fn finish(mut self) -> RgbaImage {
        self.pixels.truncate(MAX_HEIGHT.max(self.h) * self.w * 4);
        let h = self.height();
        RgbaImage::from_raw(self.w as u32, h as u32, self.pixels).expect("whole rows")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// Reached the end, or the user had enough.
    Done,
    NothingScrolled,
    TooTall,
    /// Something changed too much to join on.
    LostTrack,
}

#[cfg(windows)]
pub use win::capture;

#[cfg(windows)]
mod win {
    use super::*;
    use std::mem::{size_of, zeroed};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_MOUSE, MOUSEEVENTF_WHEEL, VK_ESCAPE, VK_RETURN,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetCursorPos, SetCursorPos, SetForegroundWindow, WindowFromPoint, GA_ROOT,
    };

    use crate::capture::Grabber;
    use crate::float::{Hud, HudAction};

    fn wheel(notches: i32) {
        unsafe {
            let mut input: INPUT = zeroed();
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi.dwFlags = MOUSEEVENTF_WHEEL;
            input.Anonymous.mi.mouseData = (-120 * notches) as _;
            SendInput(1, &input, size_of::<INPUT>() as i32);
        }
    }

    fn cursor() -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    fn pressed(key: u16) -> bool {
        unsafe { GetAsyncKeyState(key as i32) as u16 & 0x8000 != 0 }
    }

    /// A picture once smooth scrolling has come to rest.
    fn settled(grab: &mut Grabber, hud: &mut Hud) -> Result<RgbaImage, String> {
        let start = Instant::now();
        std::thread::sleep(Duration::from_millis(90));
        let mut last = grab.grab_image()?;
        while start.elapsed() < Duration::from_millis(1100) {
            hud.pump();
            std::thread::sleep(Duration::from_millis(45));
            let now = grab.grab_image()?;
            if now == last {
                break;
            }
            last = now;
        }
        Ok(last)
    }

    /// Scroll `area` to its end and return it as one picture. `None` if cancelled.
    pub fn capture(area: IRect, dark: bool, stop: impl Fn() -> bool) -> Result<Option<(RgbaImage, Ending)>, String> {
        let mut hud = Hud::new(area, dark);
        hud.show("Scrolling. Move the mouse to finish.", false, &[(HudAction::Discard, "Cancel")]);
        let before = cursor();
        let spot = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
        unsafe {
            SetCursorPos(spot.0, spot.1);
            let under = WindowFromPoint(POINT { x: spot.0, y: spot.1 });
            if !under.is_null() {
                SetForegroundWindow(GetAncestor(under, GA_ROOT));
            }
        }
        let mut grab = Grabber::new(area)?;
        let mut tall = Stitcher::new(&settled(&mut grab, &mut hud)?);
        let (mut notches, mut per_notch, mut still) = (1i32, None::<usize>, 0);
        let mut moved = false;
        let ending = loop {
            if hud.pump() == Some(HudAction::Discard) || pressed(VK_ESCAPE) {
                return Ok(None);
            }
            let at = cursor();
            moved |= (at.0 - spot.0).abs() + (at.1 - spot.1).abs() > 40;
            if moved || stop() || pressed(VK_RETURN) {
                break Ending::Done;
            }
            if tall.height() >= MAX_HEIGHT {
                break Ending::TooTall;
            }
            wheel(notches);
            let expected = per_notch.map(|p| p * notches as usize);
            match tall.push(&settled(&mut grab, &mut hud)?, expected) {
                Shift::By(dy) => {
                    still = 0;
                    let p = (dy / notches as usize).max(1);
                    // The last step before the end is shorter, so keep the largest.
                    per_notch = Some(per_notch.map_or(p, |old| old.max(p)));
                    notches = ((area.height() as usize * 6 / 10 / p) as i32).clamp(1, 8);
                    hud.show(
                        &format!("{} pixels tall. Move the mouse to finish.", tall.height()),
                        false,
                        &[(HudAction::Discard, "Cancel")],
                    );
                }
                Shift::Same if still < 1 => still += 1,
                Shift::Same if tall.height() == area.height() as usize => break Ending::NothingScrolled,
                Shift::Same => break Ending::Done,
                Shift::Lost => break Ending::LostTrack,
            }
        };
        if !moved {
            unsafe { SetCursorPos(before.0, before.1) };
        }
        Ok(Some((tall.finish(), ending)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{imageops, Rgba};

    const W: u32 = 400;

    fn noise(x: u32, y: u32) -> u8 {
        let n = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263));
        ((n ^ (n >> 13)).wrapping_mul(1_274_126_177) >> 24) as u8
    }

    /// Lines of "text" with gaps, like a page.
    fn page(h: u32) -> RgbaImage {
        RgbaImage::from_fn(W, h, |x, y| {
            let words = (x / 9 + y / 24 * 7) % 5 != 0 && x < 100 + noise(1, y / 24) as u32;
            let ink = y % 24 < 12 && words && noise(x / 2, y) > 120;
            if ink { Rgba([30, 30, 30, 255]) } else { Rgba([250, 250, 250, 255]) }
        })
    }

    fn view(page: &RgbaImage, at: u32, h: u32) -> RgbaImage {
        imageops::crop_imm(page, 0, at, W, h).to_image()
    }

    /// The same, inside a window with a header, a footer, a side menu and a scroll bar.
    fn window(page: &RgbaImage, at: u32) -> RgbaImage {
        let mut img = view(page, at, 300);
        for (x, y, p) in img.enumerate_pixels_mut() {
            if y < 40 || y >= 280 || x < 60 {
                *p = Rgba([noise(x / 3, y / 3), 90, 90, 255]);
            } else if x >= W - 12 {
                *p = Rgba([if (40 + at / 5..80 + at / 5).contains(&y) { 90 } else { 200 }, 0, 0, 255]);
            }
        }
        img
    }

    #[test]
    fn joins_a_page_exactly() {
        let page = page(1500);
        let mut s = Stitcher::new(&view(&page, 0, 300));
        for at in [100, 280, 460, 640, 820, 1000, 1180, 1200] {
            assert_ne!(s.push(&view(&page, at, 300), Some(180)), Shift::Lost, "at {at}");
        }
        assert_eq!(s.push(&view(&page, 1200, 300), Some(180)), Shift::Same);
        assert!(s.finish() == page);
    }

    #[test]
    fn keeps_one_header_and_one_footer() {
        let page = page(1000);
        let mut s = Stitcher::new(&window(&page, 0));
        for (at, dy) in [(90, 90), (210, 120), (330, 120)] {
            assert_eq!(s.push(&window(&page, at), None), Shift::By(dy));
        }
        let out = s.finish();
        assert_eq!(out.height(), 300 + 330);
        let part = |img: &RgbaImage, y, h| imageops::crop_imm(img, 60, y, W - 72, h).to_image();
        assert!(part(&out, 40, 570) == part(&page, 40, 570), "content");
        assert!(part(&out, 610, 20) == part(&window(&page, 0), 280, 20), "footer");
    }

    #[test]
    fn gives_up_on_unrelated_pictures() {
        let a = page(300);
        let b = RgbaImage::from_fn(W, 300, |x, y| Rgba([noise(x / 5, y / 7 + 900), 0, noise(x / 9, y), 255]));
        assert_eq!(Stitcher::new(&a).push(&b, None), Shift::Lost);
    }
}
