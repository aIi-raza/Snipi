//! Recent snips: every capture is kept as a PNG in `%LOCALAPPDATA%\Snipi\recent` (newest
//! first, up to a limit) so it can be found again. Stays on this computer.

use std::path::{Path, PathBuf};

use image::RgbaImage;

const THUMB: u32 = 240;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// "2026-12-24 22.33.05"
    pub name: String,
}

impl Entry {
    /// A small preview, falling back to shrinking the snip itself.
    pub fn thumbnail(&self) -> Option<RgbaImage> {
        let img = image::open(thumb_path(&self.path)).or_else(|_| image::open(&self.path)).ok()?;
        Some(img.thumbnail(THUMB, THUMB).to_rgba8())
    }

    pub fn load(&self) -> Result<RgbaImage, String> {
        image::open(&self.path).map(|i| i.to_rgba8()).map_err(|e| format!("Could not open that snip: {e}"))
    }

    pub fn delete(&self) -> Result<(), String> {
        let _ = std::fs::remove_file(thumb_path(&self.path));
        std::fs::remove_file(&self.path).map_err(|e| format!("Could not delete that snip: {e}"))
    }
}

fn thumb_path(snip: &Path) -> PathBuf {
    snip.parent().unwrap_or(Path::new("")).join("thumbs").join(snip.file_name().unwrap_or_default())
}

pub fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(crate::APP).join("recent"))
}

pub fn list() -> Vec<Entry> {
    folder().map(|d| list_in(&d)).unwrap_or_default()
}

fn list_in(dir: &Path) -> Vec<Entry> {
    let Ok(files) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Entry> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "png"))
        .map(|path| {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            Entry { name: stem.chars().take(19).collect(), path: path.clone() }
        })
        .collect();
    out.sort_by(|a, b| b.path.cmp(&a.path));
    out
}

/// Keep a snip and drop the oldest ones beyond `limit`.
pub fn add(img: &RgbaImage, limit: usize) -> Result<(), String> {
    add_in(&folder().ok_or("No folder for recent snips.")?, &timestamp(true), img, limit)
}

fn add_in(dir: &Path, name: &str, img: &RgbaImage, limit: usize) -> Result<(), String> {
    let err = |e: &dyn std::fmt::Display| format!("Could not keep the snip in Recent: {e}");
    let path = dir.join(format!("{name}.png"));
    let thumb = thumb_path(&path);
    std::fs::create_dir_all(thumb.parent().expect("has a parent")).map_err(|e| err(&e))?;
    img.save(&path).map_err(|e| err(&e))?;
    let k = (THUMB as f32 / img.width().max(img.height()) as f32).min(1.0);
    let small = image::imageops::thumbnail(
        img,
        ((img.width() as f32 * k) as u32).max(1),
        ((img.height() as f32 * k) as u32).max(1),
    );
    let _ = small.save(thumb);
    for old in list_in(dir).iter().skip(limit) {
        let _ = old.delete();
    }
    Ok(())
}

pub fn clear() -> Result<(), String> {
    list().iter().try_for_each(Entry::delete)
}

/// Local date and time, safe for file names.
pub fn timestamp(millis: bool) -> String {
    #[cfg(windows)]
    {
        let mut t = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
        let base = format!(
            "{:04}-{:02}-{:02} {:02}.{:02}.{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
        if millis { format!("{base}.{:03}", t.wMilliseconds) } else { base }
    }
    #[cfg(not(windows))]
    {
        let _ = millis;
        "snip".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_up_to_the_limit() {
        let dir = std::env::temp_dir().join(format!("snipi-recent-{}", std::process::id()));
        let img = RgbaImage::from_pixel(600, 300, image::Rgba([1, 2, 3, 255]));
        for i in 0..4 {
            add_in(&dir, &format!("2026-01-0{} 10.00.00.000", i + 1), &img, 3).unwrap();
        }
        let list = list_in(&dir);
        let names: Vec<_> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["2026-01-04 10.00.00", "2026-01-03 10.00.00", "2026-01-02 10.00.00"]);
        assert_eq!(list[0].thumbnail().unwrap().dimensions(), (240, 120));
        assert_eq!(list[0].load().unwrap().dimensions(), (600, 300));
        assert_eq!(std::fs::read_dir(dir.join("thumbs")).unwrap().count(), 3);
        std::fs::remove_dir_all(&dir).ok();
    }
}
