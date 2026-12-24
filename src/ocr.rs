//! Read the text in a snip with Windows' own recogniser. Works offline.

use image::RgbaImage;

#[cfg(windows)]
pub fn read_text(img: &RgbaImage) -> Result<String, String> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "Windows has no text recognition for your languages. Add one in Settings > Time & Language.")?;
    let max = OcrEngine::MaxImageDimension().unwrap_or(2600);
    // Screen text is small; the recogniser does much better at twice the size.
    let long = img.width().max(img.height()).max(1);
    let k = (max as f32 / long as f32).min(2.0);
    let (w, h) = (((img.width() as f32 * k) as u32).max(1), ((img.height() as f32 * k) as u32).max(1));
    let scaled = image::imageops::resize(img, w, h, image::imageops::FilterType::CatmullRom);
    let mut bgra = scaled.into_raw();
    for px in bgra.as_chunks_mut::<4>().0 {
        // Flatten onto white and swap to BGRA.
        let a = px[3] as u32;
        let f = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        *px = [f(px[2]), f(px[1]), f(px[0]), 255];
    }
    let run = || -> windows::core::Result<String> {
        let writer = DataWriter::new()?;
        writer.WriteBytes(&bgra)?;
        let buffer = writer.DetachBuffer()?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
        let result = engine.RecognizeAsync(&bitmap)?.join()?;
        let mut lines = Vec::new();
        for line in result.Lines()? {
            lines.push(line.Text()?.to_string_lossy());
        }
        Ok(lines.join("\n"))
    };
    run().map_err(|e| format!("Text recognition failed: {}", e.message()))
}

#[cfg(not(windows))]
pub fn read_text(_: &RgbaImage) -> Result<String, String> {
    Err("Text recognition is only available on Windows.".into())
}

#[cfg(all(test, windows))]
mod tests {
    use crate::model::{FontChoice, TextLayer};
    use egui::{pos2, Color32};

    #[test]
    fn reads_rendered_text() {
        let img = crate::text_render::rasterize(
            &TextLayer {
                pos: pos2(0.0, 0.0),
                text: "Hello from Snipi\nSecond line".into(),
                size: 24.0,
                color: Color32::BLACK,
                background: Color32::WHITE,
                bold: false,
                font: FontChoice::SegoeUi,
            },
            1.0,
        );
        match super::read_text(&img) {
            Ok(t) => assert!(t.contains("Hello") && t.contains("Second line"), "{t:?}"),
            Err(e) => assert!(e.contains("no text recognition"), "{e}"), // no language pack
        }
    }
}
