//! Build a sample `.snipi` project from image files: each image becomes a snip,
//! they are stitched vertically, and a few annotations are added. Also writes the
//! flattened export next to it, for comparing canvas vs. export.
//!
//! cargo run --example demo_project -- out.snipi shot1.png [shot2.png ...]

use std::path::PathBuf;
use std::sync::Arc;

use egui::{pos2, vec2, Color32};
use snipi::export::{self, ExportOptions};
use snipi::model::{
    CropRect, Document, FontChoice, ImageLayer, LayerKind, ShapeKind, ShapeLayer, StitchDirection,
    StrokeLayer, TextLayer,
};

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let out = args.next().ok_or("usage: demo_project <out.snipi> <image>...")?;
    let images: Vec<PathBuf> = args.collect();
    if images.is_empty() {
        return Err("give at least one image".into());
    }

    let mut doc = Document::default();
    for (i, path) in images.iter().enumerate() {
        let img = image::open(path).map_err(|e| format!("{}: {e}", path.display()))?.to_rgba8();
        let mut layer = ImageLayer::new(Arc::new(img), pos2(i as f32 * 900.0, i as f32 * 40.0));
        if i == 1 {
            // Second snip: crop to its top-left area (non-destructively).
            let (w, h) = layer.image.dimensions();
            layer.set_crop_keep_content(CropRect { x: 0, y: 0, w: w * 2 / 3, h: h / 3 });
        }
        doc.add(LayerKind::Image(layer));
    }
    doc.stitch(&[], StitchDirection::Vertical, 0.0);

    let first = doc.layers[0].bounds();
    doc.add(LayerKind::Text(TextLayer {
        pos: first.min + vec2(420.0, 300.0),
        text: "Editable text box\nsecond line".into(),
        size: 30.0,
        color: Color32::from_rgb(232, 17, 35),
        background: Color32::from_rgba_unmultiplied(255, 255, 255, 230),
        bold: true,
        font: FontChoice::SegoeUi,
    }));
    doc.add(LayerKind::Shape(ShapeLayer {
        kind: ShapeKind::Arrow,
        a: first.min + vec2(400.0, 380.0),
        b: first.min + vec2(130.0, 95.0),
        color: Color32::from_rgb(232, 17, 35),
        width: 5.0,
    }));
    doc.add(LayerKind::Shape(ShapeLayer {
        kind: ShapeKind::Rectangle,
        a: first.min + vec2(14.0, 70.0),
        b: first.min + vec2(126.0, 108.0),
        color: Color32::from_rgb(0, 120, 212),
        width: 3.0,
    }));
    doc.add(LayerKind::Stroke(StrokeLayer {
        points: (0..40).map(|i| first.min + vec2(360.0 + i as f32 * 8.0, 112.0 + (i as f32 * 0.4).sin() * 3.0)).collect(),
        color: Color32::from_rgba_unmultiplied(255, 230, 0, 110),
        width: 18.0,
        highlighter: true,
    }));

    snipi::project::save(&out, &doc)?;
    let flat = export::render(&doc, None, ExportOptions { background: Some(Color32::WHITE), padding: 0 })?;
    let png = out.with_extension("png");
    flat.save(&png).map_err(|e| e.to_string())?;
    println!("wrote {} ({} layers) and {} ({}x{})", out.display(), doc.layers.len(), png.display(), flat.width(), flat.height());
    Ok(())
}
