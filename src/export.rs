//! Flatten a document (or some of its layers) into a single RGBA image.
//!
//! Uses tiny-skia for anti-aliased vector drawing and image transforms, and the
//! shared text rasteriser for text, so the export matches the canvas.

use egui::{Color32, Pos2, Rect};
use image::RgbaImage;
use tiny_skia::{
    FillRule, FilterQuality, IntSize, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint,
    Stroke, Transform,
};

use crate::geom;
use crate::model::{CropRect, Document, ImageLayer, Layer, LayerId, LayerKind, RedactLayer, RedactMode, ShapeKind, ShapeLayer, StrokeLayer, TextLayer};
use crate::text_render;

/// Largest export side we attempt (keeps memory use sane).
pub const MAX_EXPORT_SIDE: u32 = 30_000;

#[derive(Clone, Copy, Debug, Default)]
pub struct ExportOptions {
    /// `None` = transparent.
    pub background: Option<Color32>,
    /// Extra margin around the content, in pixels.
    pub padding: u32,
}

/// Render all visible layers (or only `only`, if given) at 1 canvas px = 1 image px.
/// The output covers exactly the union of the rendered layers' bounds.
///
/// With `only`, blur layers lying over a chosen layer are applied too: copying just a
/// snip must never reveal something the user has hidden.
pub fn render(doc: &Document, only: Option<&[LayerId]>, opts: ExportOptions) -> Result<RgbaImage, String> {
    let chosen = |l: &Layer| l.visible && only.is_none_or(|ids| ids.contains(&l.id));
    let layers: Vec<&Layer> = doc
        .layers
        .iter()
        .enumerate()
        .filter(|(i, l)| {
            chosen(l)
                || l.visible
                    && matches!(l.kind, LayerKind::Redact(_))
                    && doc.layers[..*i].iter().any(|below| chosen(below) && below.bounds().intersects(l.bounds()))
        })
        .map(|(_, l)| l)
        .collect();
    let bounds = layers
        .iter()
        .filter(|l| chosen(l))
        .map(|l| l.bounds())
        .filter(|r| !r.any_nan() && r.width() >= 0.0 && r.height() >= 0.0)
        .reduce(|a, b| a.union(b))
        .ok_or("There is nothing to export yet.")?;

    let pad = opts.padding as f32;
    let min = Pos2::new(bounds.min.x.floor() - pad, bounds.min.y.floor() - pad);
    let max = Pos2::new(bounds.max.x.ceil() + pad, bounds.max.y.ceil() + pad);
    let (w, h) = ((max.x - min.x).max(1.0) as u32, (max.y - min.y).max(1.0) as u32);
    if w > MAX_EXPORT_SIDE || h > MAX_EXPORT_SIDE {
        return Err(format!(
            "The canvas content is too large to export ({w} x {h} px; limit {MAX_EXPORT_SIDE} px per side)."
        ));
    }
    let mut pixmap = Pixmap::new(w, h).ok_or("Could not allocate the export image.")?;
    if let Some(bg) = opts.background {
        let [r, g, b, a] = bg.to_srgba_unmultiplied();
        pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, a));
    }
    draw_layers(&mut pixmap, layers.into_iter(), min);
    Ok(pixmap_to_rgba(&pixmap))
}

/// Render `layers` into just `region` (whole canvas pixels) on a transparent ground.
/// The canvas uses this to show blur exactly as it will be exported.
pub fn render_region<'a>(layers: impl Iterator<Item = &'a Layer>, region: Rect) -> Option<RgbaImage> {
    let (w, h) = (region.width().round() as u32, region.height().round() as u32);
    if w > MAX_EXPORT_SIDE || h > MAX_EXPORT_SIDE {
        return None;
    }
    let mut pixmap = Pixmap::new(w, h)?;
    draw_layers(&mut pixmap, layers, region.min);
    Some(pixmap_to_rgba(&pixmap))
}

fn draw_layers<'a>(pixmap: &mut Pixmap, layers: impl Iterator<Item = &'a Layer>, min: Pos2) {
    let off = Transform::from_translate(-min.x, -min.y);
    for layer in layers {
        match &layer.kind {
            LayerKind::Image(img) => draw_image(pixmap, img, min),
            LayerKind::Text(t) => draw_text(pixmap, t, min),
            LayerKind::Stroke(s) => draw_stroke(pixmap, s, off),
            LayerKind::Shape(s) => draw_shape(pixmap, s, off),
            LayerKind::Redact(r) => redact(pixmap, r, min),
            LayerKind::Step(s) => {
                if let Some(path) = PathBuilder::from_circle(s.center.x, s.center.y, s.size * 0.5) {
                    pixmap.fill_path(&path, &solid(s.color), FillRule::Winding, off, None);
                }
                draw_text(pixmap, &s.label(), min);
            }
        }
    }
}

fn draw_text(pixmap: &mut Pixmap, t: &TextLayer, min: Pos2) {
    let raster = text_render::rasterize(t, 1.0);
    if let Some(src) = rgba_to_pixmap(&raster) {
        let x = (t.pos.x - min.x).round() as i32;
        let y = (t.pos.y - min.y).round() as i32;
        pixmap.draw_pixmap(x, y, src.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
}

/// Hide what has been drawn so far inside the layer's rectangle.
fn redact(pixmap: &mut Pixmap, r: &RedactLayer, min: Pos2) {
    let b = r.bounds().translate(-min.to_vec2());
    let (pw, ph) = (pixmap.width() as i64, pixmap.height() as i64);
    let (full_x0, full_y0) = (b.min.x.round() as i64, b.min.y.round() as i64);
    let (x0, y0) = (full_x0.clamp(0, pw), full_y0.clamp(0, ph));
    let (x1, y1) = ((b.max.x.round() as i64).clamp(0, pw), (b.max.y.round() as i64).clamp(0, ph));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let stride = pw as usize * 4;
    let at = |x: usize, y: usize| (y0 as usize + y) * stride + (x0 as usize + x) * 4;
    let data = pixmap.data_mut();
    match r.mode {
        RedactMode::Solid => {
            for y in 0..h {
                for px in data[at(0, y)..at(0, y) + w * 4].as_chunks_mut::<4>().0 {
                    *px = [0x14, 0x21, 0x28, 255];
                }
            }
        }
        RedactMode::Pixelate => {
            // Blocks count from the layer's own corner, wherever the image is cut off.
            let size = (r.strength.round() as i64).max(2);
            let mut top = y0;
            while top < y1 {
                let bottom = (full_y0 + ((top - full_y0) / size + 1) * size).min(y1);
                let mut left = x0;
                while left < x1 {
                    let right = (full_x0 + ((left - full_x0) / size + 1) * size).min(x1);
                    let cells = || {
                        (top..bottom).flat_map(move |y| (left..right).map(move |x| y as usize * stride + x as usize * 4))
                    };
                    let mut sum = [0u64; 4];
                    for i in cells() {
                        for c in 0..4 {
                            sum[c] += data[i + c] as u64;
                        }
                    }
                    let n = ((bottom - top) * (right - left)) as u64;
                    let mean = sum.map(|s| (s / n) as u8);
                    for i in cells() {
                        data[i..i + 4].copy_from_slice(&mean);
                    }
                    left = right;
                }
                top = bottom;
            }
        }
        RedactMode::Blur => {
            // Three box blurs approximate a Gaussian. Only pixels inside the box are used.
            let radius = (r.strength.round() as usize).max(2);
            for _ in 0..3 {
                for y in 0..h {
                    box_blur(data, at(0, y), 4, w, radius);
                }
                for x in 0..w {
                    box_blur(data, at(x, 0), stride, h, radius);
                }
            }
        }
    }
}

/// Blur one row or column of `len` RGBA pixels in place, repeating the end pixels.
fn box_blur(data: &mut [u8], start: usize, step: usize, len: usize, radius: usize) {
    let line: Vec<[u8; 4]> = (0..len)
        .map(|i| {
            let o = start + i * step;
            [data[o], data[o + 1], data[o + 2], data[o + 3]]
        })
        .collect();
    let get = |i: i64| line[i.clamp(0, len as i64 - 1) as usize];
    let r = radius as i64;
    let mut sum = [0u32; 4];
    for i in -r..=r {
        for c in 0..4 {
            sum[c] += get(i)[c] as u32;
        }
    }
    let n = (2 * radius + 1) as u32;
    for i in 0..len {
        let o = start + i * step;
        let (gone, next) = (get(i as i64 - r), get(i as i64 + r + 1));
        for c in 0..4 {
            data[o + c] = (sum[c] / n) as u8;
            sum[c] = sum[c] + next[c] as u32 - gone[c] as u32;
        }
    }
}

fn draw_image(pixmap: &mut Pixmap, img: &ImageLayer, origin: Pos2) {
    let full = img.crop.clamped(img.image.width(), img.image.height());
    // Only touch the source pixels that can reach the output (plus a filter margin).
    let span = |pos: f32, origin: f32, out: u32, start: u32, len: u32| {
        let lo = (((origin - pos) / img.scale).floor() - 3.0).clamp(0.0, len as f32) as u32;
        let hi = (((origin + out as f32 - pos) / img.scale).ceil() + 3.0).clamp(0.0, len as f32) as u32;
        (start + lo, hi.saturating_sub(lo))
    };
    let (x, w) = span(img.pos.x, origin.x, pixmap.width(), full.x, full.w);
    let (y, h) = span(img.pos.y, origin.y, pixmap.height(), full.y, full.h);
    if w == 0 || h == 0 {
        return;
    }
    let c = CropRect { x, y, w, h };
    let sub = image::imageops::crop_imm(img.image.as_ref(), c.x, c.y, c.w, c.h).to_image();
    let Some(src) = rgba_to_pixmap(&sub) else { return };
    let tx = img.pos.x - origin.x + (c.x - full.x) as f32 * img.scale;
    let ty = img.pos.y - origin.y + (c.y - full.y) as f32 * img.scale;
    let pixel_exact = img.scale == 1.0 && tx.fract() == 0.0 && ty.fract() == 0.0;
    let paint = PixmapPaint {
        quality: if pixel_exact { FilterQuality::Nearest } else { FilterQuality::Bicubic },
        ..PixmapPaint::default()
    };
    let transform = Transform::from_row(img.scale, 0.0, 0.0, img.scale, tx, ty);
    pixmap.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
}

fn solid(color: Color32) -> Paint<'static> {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint.anti_alias = true;
    paint
}

fn draw_stroke(pixmap: &mut Pixmap, s: &StrokeLayer, t: Transform) {
    let paint = solid(s.color);
    if s.points.len() == 1 {
        let p = s.points[0];
        if let Some(path) = PathBuilder::from_circle(p.x, p.y, s.width * 0.5) {
            pixmap.fill_path(&path, &paint, FillRule::Winding, t, None);
        }
        return;
    }
    let mut pb = PathBuilder::new();
    for (i, p) in s.points.iter().enumerate() {
        if i == 0 {
            pb.move_to(p.x, p.y);
        } else {
            pb.line_to(p.x, p.y);
        }
    }
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width: s.width,
            // Highlighter ends are flat, as on the canvas.
            line_cap: if s.highlighter { LineCap::Butt } else { LineCap::Round },
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, t, None);
    }
}

fn draw_shape(pixmap: &mut Pixmap, s: &ShapeLayer, t: Transform) {
    let paint = solid(s.color);
    let r = Rect::from_two_pos(s.a, s.b);
    match s.kind {
        ShapeKind::Rectangle => {
            let stroke = Stroke { width: s.width, line_join: LineJoin::Miter, ..Stroke::default() };
            if let Some(path) = tiny_skia::Rect::from_ltrb(r.min.x, r.min.y, r.max.x, r.max.y)
                .map(PathBuilder::from_rect)
            {
                pixmap.stroke_path(&path, &paint, &stroke, t, None);
            }
        }
        ShapeKind::Ellipse => {
            let stroke = Stroke { width: s.width, ..Stroke::default() };
            if let Some(path) = tiny_skia::Rect::from_ltrb(r.min.x, r.min.y, r.max.x, r.max.y)
                .and_then(PathBuilder::from_oval)
            {
                pixmap.stroke_path(&path, &paint, &stroke, t, None);
            }
        }
        ShapeKind::Arrow => {
            let (shaft_end, head) = geom::arrow_geometry(s.a, s.b, s.width);
            let mut pb = PathBuilder::new();
            pb.move_to(s.a.x, s.a.y);
            pb.line_to(shaft_end.x, shaft_end.y);
            if let Some(path) = pb.finish() {
                let stroke = Stroke { width: s.width, line_cap: LineCap::Round, ..Stroke::default() };
                pixmap.stroke_path(&path, &paint, &stroke, t, None);
            }
            let mut pb = PathBuilder::new();
            pb.move_to(head[0].x, head[0].y);
            pb.line_to(head[1].x, head[1].y);
            pb.line_to(head[2].x, head[2].y);
            pb.close();
            if let Some(path) = pb.finish() {
                pixmap.fill_path(&path, &paint, FillRule::Winding, t, None);
            }
        }
    }
}

/// Write PNG, JPEG or BMP, chosen by the file extension.
pub fn save_image(path: &std::path::Path, img: RgbaImage) -> Result<(), String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let result = match ext.as_str() {
        "jpg" | "jpeg" | "bmp" => {
            // No alpha in these formats: flatten onto white.
            let mut rgb = image::RgbImage::new(img.width(), img.height());
            for (d, s) in rgb.pixels_mut().zip(img.pixels()) {
                let a = s[3] as u32;
                for i in 0..3 {
                    d[i] = ((s[i] as u32 * a + 255 * (255 - a)) / 255) as u8;
                }
            }
            if ext == "bmp" {
                rgb.save_with_format(path, image::ImageFormat::Bmp)
            } else {
                let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
                let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 92);
                enc.encode_image(&rgb)
            }
        }
        _ => img.save_with_format(path, image::ImageFormat::Png),
    };
    result.map_err(|e| format!("Could not save {}: {e}", path.display()))
}

/// Un-premultiplied RGBA image -> premultiplied tiny-skia pixmap.
pub fn rgba_to_pixmap(img: &RgbaImage) -> Option<Pixmap> {
    let mut data = img.as_raw().clone();
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as u16;
        if a != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u16 * a + 127) / 255) as u8;
            }
        }
    }
    Pixmap::from_vec(data, IntSize::from_wh(img.width(), img.height())?)
}

/// Premultiplied tiny-skia pixmap -> un-premultiplied RGBA image.
pub fn pixmap_to_rgba(pixmap: &Pixmap) -> RgbaImage {
    let mut out = Vec::with_capacity(pixmap.data().len());
    for px in pixmap.pixels() {
        let c = px.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    RgbaImage::from_raw(pixmap.width(), pixmap.height(), out).expect("buffer size matches")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FontChoice, StepLayer};
    use egui::pos2;
    use std::sync::Arc;

    fn solid_image(w: u32, h: u32, rgba: [u8; 4]) -> Arc<RgbaImage> {
        Arc::new(RgbaImage::from_pixel(w, h, image::Rgba(rgba)))
    }

    #[test]
    fn empty_document_is_an_error() {
        assert!(render(&Document::default(), None, ExportOptions::default()).is_err());
    }

    #[test]
    fn stitched_snips_render_pixel_exact() {
        let mut d = Document::default();
        d.add(LayerKind::Image(ImageLayer::new(solid_image(10, 10, [255, 0, 0, 255]), pos2(5.0, 5.0))));
        d.add(LayerKind::Image(ImageLayer::new(solid_image(10, 6, [0, 255, 0, 255]), pos2(15.0, 5.0))));
        let out = render(&d, None, ExportOptions::default()).unwrap();
        assert_eq!((out.width(), out.height()), (20, 10));
        assert_eq!(out.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(out.get_pixel(9, 9).0, [255, 0, 0, 255]);
        assert_eq!(out.get_pixel(10, 0).0, [0, 255, 0, 255]);
        // Below the shorter green snip: transparent.
        assert_eq!(out.get_pixel(15, 8)[3], 0);
    }

    #[test]
    fn background_and_padding() {
        let mut d = Document::default();
        d.add(LayerKind::Image(ImageLayer::new(solid_image(4, 4, [0, 0, 0, 255]), pos2(0.0, 0.0))));
        let opts = ExportOptions { background: Some(Color32::WHITE), padding: 3 };
        let out = render(&d, None, opts).unwrap();
        assert_eq!((out.width(), out.height()), (10, 10));
        assert_eq!(out.get_pixel(0, 0).0, [255, 255, 255, 255]);
        assert_eq!(out.get_pixel(5, 5).0, [0, 0, 0, 255]);
    }

    #[test]
    fn crop_and_scale_are_respected() {
        let mut src = RgbaImage::from_pixel(20, 20, image::Rgba([0, 0, 255, 255]));
        for y in 0..10 {
            for x in 0..10 {
                src.put_pixel(x, y, image::Rgba([255, 255, 0, 255]));
            }
        }
        let mut layer = ImageLayer::new(Arc::new(src), pos2(0.0, 0.0));
        layer.crop = CropRect { x: 5, y: 5, w: 10, h: 10 };
        layer.scale = 2.0;
        let mut d = Document::default();
        d.add(LayerKind::Image(layer));
        let out = render(&d, None, ExportOptions::default()).unwrap();
        assert_eq!((out.width(), out.height()), (20, 20));
        assert_eq!(out.get_pixel(2, 2).0, [255, 255, 0, 255]); // yellow quadrant
        assert_eq!(out.get_pixel(17, 17).0, [0, 0, 255, 255]); // blue
    }

    #[test]
    fn only_selected_layers() {
        let mut d = Document::default();
        d.add(LayerKind::Image(ImageLayer::new(solid_image(10, 10, [255, 0, 0, 255]), pos2(0.0, 0.0))));
        let b = d.add(LayerKind::Image(ImageLayer::new(solid_image(3, 3, [0, 255, 0, 255]), pos2(50.0, 50.0))));
        let out = render(&d, Some(&[b]), ExportOptions::default()).unwrap();
        assert_eq!((out.width(), out.height()), (3, 3));
    }

    /// A 40x40 black/white checkerboard snip with a redaction over its left half.
    fn redacted(mode: RedactMode) -> (Document, LayerId) {
        let img = RgbaImage::from_fn(40, 40, |x, y| {
            image::Rgba(if (x + y) % 2 == 0 { [0, 0, 0, 255] } else { [255, 255, 255, 255] })
        });
        let mut d = Document::default();
        let snip = d.add(LayerKind::Image(ImageLayer::new(Arc::new(img), pos2(0.0, 0.0))));
        d.add(LayerKind::Redact(RedactLayer { a: pos2(20.0, 40.0), b: pos2(0.0, 0.0), mode, strength: 8.0 }));
        (d, snip)
    }

    #[test]
    fn redaction_hides_detail_only_inside_its_box() {
        for mode in RedactMode::ALL {
            let (d, _) = redacted(mode);
            let out = render(&d, None, ExportOptions::default()).unwrap();
            for y in 0..40 {
                for x in 0..20 {
                    let v = out.get_pixel(x, y)[0];
                    assert!(v > 5 && v < 250, "{mode:?} leaks at {x},{y}: {v}");
                }
                assert!(matches!(out.get_pixel(30, y)[0], 0 | 255), "{mode:?} touched the outside");
            }
        }
    }

    #[test]
    fn copying_only_the_snip_keeps_it_redacted() {
        let (d, snip) = redacted(RedactMode::Pixelate);
        let all = render(&d, None, ExportOptions::default()).unwrap();
        let only = render(&d, Some(&[snip]), ExportOptions::default()).unwrap();
        assert_eq!(all.as_raw(), only.as_raw());
    }

    #[test]
    fn region_preview_matches_the_export() {
        for mode in RedactMode::ALL {
            let (d, _) = redacted(mode);
            let all = render(&d, None, ExportOptions::default()).unwrap();
            let part = render_region(d.layers.iter(), d.layers[1].bounds()).unwrap();
            let expected = image::imageops::crop_imm(&all, 0, 0, 20, 40).to_image();
            assert_eq!(part.as_raw(), expected.as_raw(), "{mode:?}");
        }
    }

    #[test]
    fn step_marker_draws_a_disc_with_a_number() {
        let mut d = Document::default();
        assert_eq!(d.next_step_number(), 1);
        d.add(LayerKind::Step(StepLayer { center: pos2(20.0, 20.0), number: 7, size: 40.0, color: Color32::RED }));
        assert_eq!(d.next_step_number(), 8);
        let out = render(&d, None, ExportOptions::default()).unwrap();
        assert_eq!((out.width(), out.height()), (40, 40));
        assert_eq!(out.get_pixel(0, 0)[3], 0);
        assert_eq!(out.get_pixel(5, 20).0, [255, 0, 0, 255]);
        assert!(out.pixels().filter(|p| p[1] > 200 && p[2] > 200).count() > 20);
    }

    #[test]
    fn highlighter_ends_are_flat() {
        let mut d = Document::default();
        d.add(LayerKind::Stroke(StrokeLayer {
            points: vec![pos2(20.0, 20.0), pos2(60.0, 20.0)],
            color: Color32::YELLOW,
            width: 20.0,
            highlighter: true,
        }));
        let out = render(&d, None, ExportOptions::default()).unwrap();
        // The box reaches 10 px past each end; a flat end leaves that empty.
        assert_eq!(out.get_pixel(5, 10)[3], 0);
        assert_eq!(out.get_pixel(12, 10)[3], 255);
    }

    #[test]
    fn hidden_layers_are_skipped() {
        let mut d = Document::default();
        d.add(LayerKind::Image(ImageLayer::new(solid_image(10, 10, [255, 0, 0, 255]), pos2(0.0, 0.0))));
        let b = d.add(LayerKind::Image(ImageLayer::new(solid_image(3, 3, [0, 255, 0, 255]), pos2(50.0, 50.0))));
        d.get_mut(b).unwrap().visible = false;
        let out = render(&d, None, ExportOptions::default()).unwrap();
        assert_eq!((out.width(), out.height()), (10, 10));
    }

    #[test]
    fn annotations_render_over_snip() {
        let mut d = Document::default();
        d.add(LayerKind::Image(ImageLayer::new(solid_image(200, 100, [255, 255, 255, 255]), pos2(0.0, 0.0))));
        d.add(LayerKind::Text(TextLayer {
            pos: pos2(10.0, 10.0),
            text: "Hello".into(),
            size: 30.0,
            color: Color32::BLACK,
            background: Color32::TRANSPARENT,
            bold: true,
            font: FontChoice::SegoeUi,
        }));
        d.add(LayerKind::Shape(ShapeLayer {
            kind: ShapeKind::Arrow,
            a: pos2(150.0, 90.0),
            b: pos2(190.0, 50.0),
            color: Color32::RED,
            width: 4.0,
        }));
        let out = render(&d, None, ExportOptions::default()).unwrap();
        assert_eq!((out.width(), out.height()), (200, 100));
        let dark = out.pixels().filter(|p| p[0] < 60 && p[1] < 60 && p[2] < 60).count();
        let red = out.pixels().filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count();
        assert!(dark > 50, "text pixels: {dark}");
        assert!(red > 50, "arrow pixels: {red}");
    }

    #[test]
    fn pixmap_roundtrip_preserves_alpha() {
        let img = RgbaImage::from_pixel(2, 2, image::Rgba([200, 100, 50, 128]));
        let back = pixmap_to_rgba(&rgba_to_pixmap(&img).unwrap());
        let p = back.get_pixel(0, 0).0;
        assert_eq!(p[3], 128);
        assert!((p[0] as i32 - 200).abs() <= 2 && (p[1] as i32 - 100).abs() <= 2);
    }
}
