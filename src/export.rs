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
use crate::model::{Document, ImageLayer, LayerId, LayerKind, ShapeKind, ShapeLayer, StrokeLayer};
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
pub fn render(doc: &Document, only: Option<&[LayerId]>, opts: ExportOptions) -> Result<RgbaImage, String> {
    let layers: Vec<_> = doc
        .layers
        .iter()
        .filter(|l| l.visible && only.is_none_or(|ids| ids.contains(&l.id)))
        .collect();
    let bounds = layers
        .iter()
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
    let off = Transform::from_translate(-min.x, -min.y);

    for layer in layers {
        match &layer.kind {
            LayerKind::Image(img) => draw_image(&mut pixmap, img, min),
            LayerKind::Text(t) => {
                let raster = text_render::rasterize(t, 1.0);
                if let Some(src) = rgba_to_pixmap(&raster) {
                    let x = (t.pos.x - min.x).round() as i32;
                    let y = (t.pos.y - min.y).round() as i32;
                    pixmap.draw_pixmap(x, y, src.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
            }
            LayerKind::Stroke(s) => draw_stroke(&mut pixmap, s, off),
            LayerKind::Shape(s) => draw_shape(&mut pixmap, s, off),
        }
    }
    Ok(pixmap_to_rgba(&pixmap))
}

fn draw_image(pixmap: &mut Pixmap, img: &ImageLayer, origin: Pos2) {
    let c = img.crop.clamped(img.image.width(), img.image.height());
    let sub = image::imageops::crop_imm(img.image.as_ref(), c.x, c.y, c.w, c.h).to_image();
    let Some(src) = rgba_to_pixmap(&sub) else { return };
    let tx = img.pos.x - origin.x;
    let ty = img.pos.y - origin.y;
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
            line_cap: LineCap::Round,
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
    use crate::model::{CropRect, FontChoice, TextLayer};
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
