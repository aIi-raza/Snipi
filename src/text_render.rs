//! Text layout and rasterisation for text layers.
//!
//! On-canvas text and exported text are produced by the *same* code (this module),
//! so what you see is exactly what you export. The fonts are also registered with
//! egui so the in-place editor shows the same typeface while typing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use ab_glyph::{point, Font, FontArc, Glyph, PxScale, ScaleFont};
use egui::{vec2, FontFamily, Vec2};
use image::{Rgba, RgbaImage};

use crate::model::{FontChoice, TextLayer};

pub struct Face {
    pub font: FontArc,
    bytes: Vec<u8>,
    /// Family name this face is registered under in egui.
    pub egui_name: String,
}

pub struct FontLibrary {
    faces: HashMap<(FontChoice, bool), Arc<Face>>,
    fallback: Arc<Face>,
}

static LIBRARY: OnceLock<FontLibrary> = OnceLock::new();

pub fn library() -> &'static FontLibrary {
    LIBRARY.get_or_init(FontLibrary::load)
}

fn fonts_dir() -> PathBuf {
    let root = std::env::var_os("WINDIR")
        .or_else(|| std::env::var_os("SystemRoot"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("Fonts")
}

impl FontLibrary {
    fn load() -> Self {
        let dir = fonts_dir();
        let mut faces = HashMap::new();
        for choice in FontChoice::ALL {
            let (regular, bold) = choice.files();
            for (is_bold, file) in [(false, regular), (true, bold)] {
                let Ok(bytes) = std::fs::read(dir.join(file)) else { continue };
                let Ok(font) = FontArc::try_from_vec(bytes.clone()) else { continue };
                let egui_name =
                    format!("snipi-{choice:?}-{}", if is_bold { "bold" } else { "regular" });
                faces.insert((choice, is_bold), Arc::new(Face { font, bytes, egui_name }));
            }
        }
        let fallback_bytes = epaint_default_fonts::UBUNTU_LIGHT.to_vec();
        let fallback = Arc::new(Face {
            font: FontArc::try_from_vec(fallback_bytes.clone()).expect("bundled font is valid"),
            bytes: fallback_bytes,
            egui_name: "snipi-fallback".to_owned(),
        });
        Self { faces, fallback }
    }

    /// The face for a font choice, falling back to the other weight, then Segoe UI,
    /// then a bundled font, so text always renders.
    pub fn face(&self, choice: FontChoice, bold: bool) -> &Face {
        self.faces
            .get(&(choice, bold))
            .or_else(|| self.faces.get(&(choice, !bold)))
            .or_else(|| self.faces.get(&(FontChoice::SegoeUi, bold)))
            .or_else(|| self.faces.get(&(FontChoice::SegoeUi, false)))
            .unwrap_or(&self.fallback)
    }

    pub fn is_available(&self, choice: FontChoice) -> bool {
        self.faces.contains_key(&(choice, false)) || self.faces.contains_key(&(choice, true))
    }

    pub fn egui_family(&self, choice: FontChoice, bold: bool) -> FontFamily {
        FontFamily::Name(self.face(choice, bold).egui_name.clone().into())
    }

    /// Register every face with egui (one family each) and use Segoe UI for the UI.
    pub fn install(&self, ctx: &egui::Context) {
        let mut defs = egui::FontDefinitions::default();
        let fallbacks = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        for face in self.faces.values().chain(std::iter::once(&self.fallback)) {
            defs.font_data.insert(
                face.egui_name.clone(),
                Arc::new(egui::FontData::from_owned(face.bytes.clone())),
            );
            let mut family = vec![face.egui_name.clone()];
            family.extend(fallbacks.iter().cloned());
            defs.families.insert(FontFamily::Name(face.egui_name.clone().into()), family);
        }
        if let Some(segoe) = self.faces.get(&(FontChoice::SegoeUi, false)) {
            if let Some(prop) = defs.families.get_mut(&FontFamily::Proportional) {
                prop.insert(0, segoe.egui_name.clone());
            }
        }
        ctx.set_fonts(defs);
    }
}

/// ab_glyph scales by line height; egui (and the rest of the world) by em size.
fn px_scale(font: &FontArc, em: f32) -> PxScale {
    let upem = font.units_per_em().unwrap_or(1000.0);
    PxScale::from(em * font.height_unscaled() / upem)
}

pub struct Layout {
    pub glyphs: Vec<Glyph>,
    /// Size of the text itself, without padding.
    pub size: Vec2,
}

/// Lay out `text` (explicit `\n` line breaks, no wrapping) at `em` pixels per em.
pub fn layout(face: &Face, em: f32, text: &str) -> Layout {
    let font = &face.font;
    let sf = font.as_scaled(px_scale(font, em));
    let line_h = sf.height() + sf.line_gap();
    let ascent = sf.ascent();
    let space_adv = sf.h_advance(sf.glyph_id(' '));
    let mut glyphs = Vec::new();
    let mut max_w: f32 = 0.0;
    let mut lines = 0;
    for (li, line) in text.split('\n').enumerate() {
        lines += 1;
        let baseline = ascent + li as f32 * line_h;
        let mut x = 0.0;
        let mut prev = None;
        for ch in line.chars() {
            match ch {
                '\r' => continue,
                '\t' => {
                    x += space_adv * 4.0;
                    prev = None;
                    continue;
                }
                _ => {}
            }
            let id = sf.glyph_id(ch);
            if let Some(p) = prev {
                x += sf.kern(p, id);
            }
            glyphs.push(id.with_scale_and_position(sf.scale(), point(x, baseline)));
            x += sf.h_advance(id);
            prev = Some(id);
        }
        max_w = max_w.max(x);
    }
    Layout { glyphs, size: vec2(max_w, lines as f32 * line_h) }
}

/// Size of a text layer's box in canvas units (text + padding on all sides).
pub fn measure(t: &TextLayer) -> Vec2 {
    let face = library().face(t.font, t.bold);
    let l = layout(face, t.size, &t.text);
    let pad = t.padding();
    vec2(l.size.x.max(t.size * 0.3), l.size.y) + Vec2::splat(pad * 2.0)
}

/// Render a text layer (background box + glyphs) to an un-premultiplied RGBA image,
/// `scale` output pixels per canvas pixel.
pub fn rasterize(t: &TextLayer, scale: f32) -> RgbaImage {
    let size = measure(t) * scale;
    let (w, h) = (size.x.ceil().max(1.0) as u32, size.y.ceil().max(1.0) as u32);
    let bg = t.background.to_srgba_unmultiplied();
    let mut img = RgbaImage::from_pixel(w, h, Rgba(if bg[3] == 0 { [0; 4] } else { bg }));

    let face = library().face(t.font, t.bold);
    let pad = t.padding() * scale;
    let l = layout(face, t.size * scale, &t.text);
    let [r, g, b, a] = t.color.to_srgba_unmultiplied();
    let alpha = a as f32 / 255.0;
    for mut glyph in l.glyphs {
        glyph.position = point(glyph.position.x + pad, glyph.position.y + pad);
        let Some(outline) = face.font.outline_glyph(glyph) else { continue };
        let bb = outline.px_bounds();
        outline.draw(|x, y, coverage| {
            let px = bb.min.x as i32 + x as i32;
            let py = bb.min.y as i32 + y as i32;
            if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                blend_over(img.get_pixel_mut(px as u32, py as u32), [r, g, b], alpha * coverage);
            }
        });
    }
    img
}

/// Source-over blend of an un-premultiplied colour onto an un-premultiplied pixel.
fn blend_over(dst: &mut Rgba<u8>, src: [u8; 3], sa: f32) {
    let sa = sa.clamp(0.0, 1.0);
    if sa <= 0.0 {
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    for i in 0..3 {
        let c = (src[i] as f32 * sa + dst[i] as f32 * da * (1.0 - sa)) / out_a;
        dst[i] = c.round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Color32};

    fn text(s: &str) -> TextLayer {
        TextLayer {
            pos: pos2(0.0, 0.0),
            text: s.to_owned(),
            size: 24.0,
            color: Color32::from_rgb(255, 0, 0),
            background: Color32::TRANSPARENT,
            bold: false,
            font: FontChoice::SegoeUi,
        }
    }

    #[test]
    fn measure_grows_with_content() {
        let short = measure(&text("Hi"));
        let long = measure(&text("Hello, world"));
        let two_lines = measure(&text("Hi\nthere"));
        assert!(long.x > short.x);
        assert!(two_lines.y > short.y * 1.5);
        // Empty text still has a usable box (for the caret).
        let empty = measure(&text(""));
        assert!(empty.x > 0.0 && empty.y > 0.0);
    }

    #[test]
    fn em_size_matches_font_metrics() {
        // A 100px-em line should be roughly 100–150px tall for any normal font.
        let mut t = text("Ag");
        t.size = 100.0;
        let h = measure(&t).y - 2.0 * t.padding();
        assert!((100.0..160.0).contains(&h), "line height {h}");
    }

    #[test]
    fn rasterize_draws_coloured_glyphs_on_background() {
        let mut t = text("Snipi");
        t.background = Color32::from_rgb(0, 0, 255);
        let img = rasterize(&t, 1.0);
        let size = measure(&t);
        assert_eq!(img.width(), size.x.ceil() as u32);
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 255, 255]);
        let reddish = img.pixels().filter(|p| p[0] > 200 && p[2] < 60).count();
        assert!(reddish > 20, "expected solid red glyph pixels, got {reddish}");
    }

    #[test]
    fn rasterize_scales() {
        let t = text("Scale");
        let a = rasterize(&t, 1.0);
        let b = rasterize(&t, 2.0);
        assert!((b.width() as i32 - 2 * a.width() as i32).abs() <= 2);
    }

    #[test]
    fn transparent_background_stays_transparent() {
        let img = rasterize(&text("x"), 1.0);
        assert_eq!(img.get_pixel(0, 0)[3], 0);
    }
}
