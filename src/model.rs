//! Document model: an ordered stack of layers living on an unbounded canvas.
//!
//! Canvas units are "canvas pixels": an image layer at scale 1.0 maps one source
//! pixel to one canvas pixel, and export renders one canvas pixel per output pixel.
//! Every edit is non-destructive — snips keep their full source image (crop is just
//! a rectangle), text keeps its string, strokes keep their points — so everything
//! stays editable until export.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use egui::{pos2, vec2, Color32, Pos2, Rect, Vec2};
use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::geom;

pub type LayerId = u64;

static NEXT_IMAGE_UID: AtomicU64 = AtomicU64::new(1);

/// A process-unique id for a piece of pixel content (used as a texture cache key).
pub fn new_image_uid() -> u64 {
    NEXT_IMAGE_UID.fetch_add(1, Ordering::Relaxed)
}

/// Non-destructive crop, in source-image pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl CropRect {
    pub fn full(width: u32, height: u32) -> Self {
        Self { x: 0, y: 0, w: width.max(1), h: height.max(1) }
    }

    /// Clamp so the rectangle lies inside a `width` x `height` image and is at least 1x1.
    pub fn clamped(self, width: u32, height: u32) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        let x = self.x.min(width - 1);
        let y = self.y.min(height - 1);
        let w = self.w.clamp(1, width - x);
        let h = self.h.clamp(1, height - y);
        Self { x, y, w, h }
    }

    pub fn is_full(&self, width: u32, height: u32) -> bool {
        self.x == 0 && self.y == 0 && self.w == width && self.h == height
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageLayer {
    /// Identifies the pixel content; layers sharing an image share a uid.
    pub uid: u64,
    #[serde(with = "crate::project::png_base64")]
    pub image: Arc<RgbaImage>,
    /// Canvas position of the top-left corner of the *visible* (cropped) region.
    pub pos: Pos2,
    pub scale: f32,
    pub crop: CropRect,
}

impl PartialEq for ImageLayer {
    fn eq(&self, other: &Self) -> bool {
        // Pixel content is identified by uid; comparing pixels would be far too slow.
        self.uid == other.uid
            && self.pos == other.pos
            && self.scale == other.scale
            && self.crop == other.crop
    }
}

impl ImageLayer {
    pub fn new(image: Arc<RgbaImage>, pos: Pos2) -> Self {
        let crop = CropRect::full(image.width(), image.height());
        Self { uid: new_image_uid(), image, pos, scale: 1.0, crop }
    }

    pub fn size(&self) -> Vec2 {
        vec2(self.crop.w as f32, self.crop.h as f32) * self.scale
    }

    pub fn bounds(&self) -> Rect {
        Rect::from_min_size(self.pos, self.size())
    }

    /// Where the whole (uncropped) source image sits on the canvas.
    pub fn full_bounds(&self) -> Rect {
        let min = self.pos - vec2(self.crop.x as f32, self.crop.y as f32) * self.scale;
        Rect::from_min_size(
            min,
            vec2(self.image.width() as f32, self.image.height() as f32) * self.scale,
        )
    }

    /// Set a new crop while keeping the image content fixed on the canvas.
    pub fn set_crop_keep_content(&mut self, crop: CropRect) {
        let full_min = self.full_bounds().min;
        self.crop = crop.clamped(self.image.width(), self.image.height());
        self.pos = full_min + vec2(self.crop.x as f32, self.crop.y as f32) * self.scale;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FontChoice {
    #[default]
    SegoeUi,
    Arial,
    TimesNewRoman,
    Consolas,
    ComicSans,
}

impl FontChoice {
    pub const ALL: [FontChoice; 5] = [
        FontChoice::SegoeUi,
        FontChoice::Arial,
        FontChoice::TimesNewRoman,
        FontChoice::Consolas,
        FontChoice::ComicSans,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FontChoice::SegoeUi => "Segoe UI",
            FontChoice::Arial => "Arial",
            FontChoice::TimesNewRoman => "Times New Roman",
            FontChoice::Consolas => "Consolas",
            FontChoice::ComicSans => "Comic Sans MS",
        }
    }

    /// (regular, bold) file names inside `%WINDIR%\Fonts`.
    pub fn files(self) -> (&'static str, &'static str) {
        match self {
            FontChoice::SegoeUi => ("segoeui.ttf", "segoeuib.ttf"),
            FontChoice::Arial => ("arial.ttf", "arialbd.ttf"),
            FontChoice::TimesNewRoman => ("times.ttf", "timesbd.ttf"),
            FontChoice::Consolas => ("consola.ttf", "consolab.ttf"),
            FontChoice::ComicSans => ("comic.ttf", "comicbd.ttf"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextLayer {
    /// Top-left of the text box (including padding).
    pub pos: Pos2,
    pub text: String,
    /// Font size in canvas pixels per em.
    pub size: f32,
    pub color: Color32,
    /// Box fill; fully transparent means "no background".
    pub background: Color32,
    pub bold: bool,
    pub font: FontChoice,
}

impl TextLayer {
    pub fn padding(&self) -> f32 {
        (self.size * 0.25).round().max(2.0)
    }

    pub fn bounds(&self) -> Rect {
        Rect::from_min_size(self.pos, crate::text_render::measure(self))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrokeLayer {
    pub points: Vec<Pos2>,
    pub color: Color32,
    pub width: f32,
    pub highlighter: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
    Arrow,
}

impl ShapeKind {
    pub fn label(self) -> &'static str {
        match self {
            ShapeKind::Rectangle => "Rectangle",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::Arrow => "Arrow",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeLayer {
    pub kind: ShapeKind,
    /// For arrows `a` is the tail and `b` the tip; otherwise two opposite corners.
    pub a: Pos2,
    pub b: Pos2,
    pub color: Color32,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RedactMode {
    #[default]
    Pixelate,
    Blur,
    /// Cover completely; nothing of the original shows through.
    Solid,
}

impl RedactMode {
    pub const ALL: [RedactMode; 3] = [RedactMode::Pixelate, RedactMode::Blur, RedactMode::Solid];

    pub fn label(self) -> &'static str {
        match self {
            RedactMode::Pixelate => "Pixelate",
            RedactMode::Blur => "Blur",
            RedactMode::Solid => "Cover",
        }
    }
}

/// Hides whatever lies below it. The pixels underneath stay in the document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RedactLayer {
    pub a: Pos2,
    pub b: Pos2,
    pub mode: RedactMode,
    /// Block size or blur radius, in canvas pixels.
    pub strength: f32,
}

impl RedactLayer {
    /// Whole pixels, so the canvas preview and the export hide exactly the same area.
    pub fn bounds(&self) -> Rect {
        let r = Rect::from_two_pos(self.a, self.b);
        Rect::from_min_max(r.min.floor(), r.max.ceil())
    }
}

/// A numbered marker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepLayer {
    pub center: Pos2,
    pub number: u32,
    /// Diameter in canvas pixels.
    pub size: f32,
    pub color: Color32,
}

impl StepLayer {
    pub fn text_color(&self) -> Color32 {
        let c = self.color;
        let light = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
        if light > 150.0 { Color32::from_rgb(20, 33, 40) } else { Color32::WHITE }
    }

    /// The number, as a text box centred on the marker.
    pub fn label(&self) -> TextLayer {
        let digits = self.number.to_string();
        let mut t = TextLayer {
            pos: self.center,
            size: self.size * if digits.len() > 2 { 0.42 } else { 0.56 },
            text: digits,
            color: self.text_color(),
            background: Color32::TRANSPARENT,
            bold: true,
            font: FontChoice::SegoeUi,
        };
        t.pos = self.center - crate::text_render::measure(&t) * 0.5;
        t
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LayerKind {
    Image(ImageLayer),
    Text(TextLayer),
    Stroke(StrokeLayer),
    Shape(ShapeLayer),
    Redact(RedactLayer),
    Step(StepLayer),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub visible: bool,
    pub kind: LayerKind,
}

impl Layer {
    pub fn bounds(&self) -> Rect {
        match &self.kind {
            LayerKind::Image(i) => i.bounds(),
            LayerKind::Text(t) => t.bounds(),
            LayerKind::Stroke(s) => {
                let r = Rect::from_points(&s.points);
                if r.any_nan() || s.points.is_empty() {
                    Rect::NOTHING
                } else {
                    r.expand(s.width * 0.5)
                }
            }
            LayerKind::Shape(s) => match s.kind {
                ShapeKind::Arrow => {
                    // Exact: the tail cap plus the head triangle.
                    let (_, head) = geom::arrow_geometry(s.a, s.b, s.width);
                    Rect::from_center_size(s.a, Vec2::splat(s.width))
                        .union(Rect::from_points(&head))
                }
                _ => Rect::from_two_pos(s.a, s.b).expand(s.width * 0.5),
            },
            LayerKind::Redact(r) => r.bounds(),
            LayerKind::Step(s) => Rect::from_center_size(s.center, Vec2::splat(s.size)),
        }
    }

    pub fn translate(&mut self, d: Vec2) {
        match &mut self.kind {
            LayerKind::Image(i) => i.pos += d,
            LayerKind::Text(t) => t.pos += d,
            LayerKind::Stroke(s) => s.points.iter_mut().for_each(|p| *p += d),
            LayerKind::Shape(s) => {
                s.a += d;
                s.b += d;
            }
            LayerKind::Redact(r) => {
                r.a += d;
                r.b += d;
            }
            LayerKind::Step(s) => s.center += d,
        }
    }

    /// Does canvas point `p` touch this layer? `tol` is a slop distance in canvas units.
    pub fn hit(&self, p: Pos2, tol: f32) -> bool {
        match &self.kind {
            LayerKind::Image(_) | LayerKind::Text(_) | LayerKind::Redact(_) => self.bounds().contains(p),
            LayerKind::Step(s) => s.center.distance(p) <= s.size * 0.5 + tol,
            LayerKind::Stroke(s) => {
                let reach = s.width * 0.5 + tol;
                if s.points.len() == 1 {
                    return s.points[0].distance(p) <= reach;
                }
                s.points
                    .windows(2)
                    .any(|w| geom::dist_to_segment(p, w[0], w[1]) <= reach)
            }
            LayerKind::Shape(s) => {
                let reach = s.width * 0.5 + tol;
                match s.kind {
                    ShapeKind::Rectangle => {
                        geom::dist_to_rect_outline(p, Rect::from_two_pos(s.a, s.b)) <= reach
                    }
                    ShapeKind::Ellipse => {
                        let pts = geom::ellipse_points(Rect::from_two_pos(s.a, s.b), 72);
                        (0..pts.len()).any(|i| {
                            geom::dist_to_segment(p, pts[i], pts[(i + 1) % pts.len()]) <= reach
                        })
                    }
                    ShapeKind::Arrow => {
                        let (shaft_end, head) = geom::arrow_geometry(s.a, s.b, s.width);
                        geom::dist_to_segment(p, s.a, shaft_end) <= reach
                            || geom::point_in_triangle(p, head)
                            || geom::dist_to_segment(p, head[1], head[2]) <= tol
                    }
                }
            }
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match &self.kind {
            LayerKind::Image(_) => "Snip",
            LayerKind::Text(_) => "Text",
            LayerKind::Stroke(s) if s.highlighter => "Highlight",
            LayerKind::Stroke(_) => "Pen",
            LayerKind::Shape(s) => s.kind.label(),
            LayerKind::Redact(_) => "Blur",
            LayerKind::Step(_) => "Step",
        }
    }

    pub fn as_image(&self) -> Option<&ImageLayer> {
        match &self.kind {
            LayerKind::Image(i) => Some(i),
            _ => None,
        }
    }

    pub fn is_image(&self) -> bool {
        matches!(self.kind, LayerKind::Image(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StitchDirection {
    Vertical,
    Horizontal,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Document {
    /// Bottom-most first.
    pub layers: Vec<Layer>,
    pub next_id: LayerId,
}

impl Document {
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Append a layer on top and return its id.
    pub fn add(&mut self, kind: LayerKind) -> LayerId {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        let mut layer = Layer { id, name: String::new(), visible: true, kind };
        let label = layer.kind_label();
        let n = self.layers.iter().filter(|l| l.kind_label() == label).count() + 1;
        layer.name = format!("{label} {n}");
        self.layers.push(layer);
        id
    }

    pub fn index_of(&self, id: LayerId) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    pub fn get(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn get_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    pub fn contains(&self, id: LayerId) -> bool {
        self.index_of(id).is_some()
    }

    pub fn remove(&mut self, ids: &[LayerId]) -> usize {
        let before = self.layers.len();
        self.layers.retain(|l| !ids.contains(&l.id));
        before - self.layers.len()
    }

    /// Topmost visible layer under `p`.
    pub fn hit_test(&self, p: Pos2, tol: f32) -> Option<LayerId> {
        self.layers.iter().rev().find(|l| l.visible && l.hit(p, tol)).map(|l| l.id)
    }

    /// Union of the bounds of the given layers (visible or not).
    pub fn bounds_of(&self, ids: &[LayerId]) -> Option<Rect> {
        union(self.layers.iter().filter(|l| ids.contains(&l.id)).map(Layer::bounds))
    }

    /// Union of the bounds of every visible layer: the area that export renders.
    pub fn content_bounds(&self) -> Option<Rect> {
        union(self.layers.iter().filter(|l| l.visible).map(Layer::bounds))
    }

    /// Visible layers whose bounds intersect `r` (marquee selection).
    pub fn ids_in_rect(&self, r: Rect) -> Vec<LayerId> {
        self.layers
            .iter()
            .filter(|l| l.visible && l.bounds().intersects(r))
            .map(|l| l.id)
            .collect()
    }

    /// The number the next step marker gets.
    pub fn next_step_number(&self) -> u32 {
        let used = self.layers.iter().filter_map(|l| match &l.kind {
            LayerKind::Step(s) => Some(s.number),
            _ => None,
        });
        used.max().unwrap_or(0).saturating_add(1)
    }

    /// Where the next captured snip goes: below everything else, left-aligned.
    pub fn next_snip_position(&self) -> Pos2 {
        match self.content_bounds() {
            Some(b) => pos2(b.min.x.round(), (b.max.y + 24.0).round()),
            None => Pos2::ZERO,
        }
    }

    /// Move each layer in `ids` one step up (towards the front).
    pub fn raise(&mut self, ids: &[LayerId]) {
        for i in (0..self.layers.len().saturating_sub(1)).rev() {
            if ids.contains(&self.layers[i].id) && !ids.contains(&self.layers[i + 1].id) {
                self.layers.swap(i, i + 1);
            }
        }
    }

    /// Move each layer in `ids` one step down (towards the back).
    pub fn lower(&mut self, ids: &[LayerId]) {
        for i in 1..self.layers.len() {
            if ids.contains(&self.layers[i].id) && !ids.contains(&self.layers[i - 1].id) {
                self.layers.swap(i, i - 1);
            }
        }
    }

    pub fn bring_to_front(&mut self, ids: &[LayerId]) {
        let (sel, rest): (Vec<Layer>, Vec<Layer>) =
            self.layers.drain(..).partition(|l| ids.contains(&l.id));
        self.layers = rest;
        self.layers.extend(sel);
    }

    pub fn send_to_back(&mut self, ids: &[LayerId]) {
        let (mut sel, rest): (Vec<Layer>, Vec<Layer>) =
            self.layers.drain(..).partition(|l| ids.contains(&l.id));
        sel.extend(rest);
        self.layers = sel;
    }

    /// Copy the given layers (keeping relative z-order), offset by `offset`. Returns new ids.
    pub fn duplicate(&mut self, ids: &[LayerId], offset: Vec2) -> Vec<LayerId> {
        let copies: Vec<Layer> =
            self.layers.iter().filter(|l| ids.contains(&l.id)).cloned().collect();
        let mut new_ids = Vec::new();
        for mut layer in copies {
            layer.translate(offset);
            self.next_id = self.next_id.max(1);
            layer.id = self.next_id;
            self.next_id += 1;
            layer.name = format!("{} copy", layer.name);
            new_ids.push(layer.id);
            self.layers.push(layer);
        }
        new_ids
    }

    /// Lay snips edge-to-edge. Uses the image layers among `ids`, or every image layer
    /// if fewer than two are selected. Order follows current position (top-to-bottom or
    /// left-to-right); the first snip stays put. Annotations sitting on a snip (their
    /// centre is inside it) travel with it, so text and arrows stay where they belong.
    /// Returns false if there was nothing to stitch.
    pub fn stitch(&mut self, ids: &[LayerId], dir: StitchDirection, gap: f32) -> bool {
        let mut images: Vec<(LayerId, Rect, usize)> = self
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| l.is_image() && ids.contains(&l.id))
            .map(|(z, l)| (l.id, l.bounds(), z))
            .collect();
        if images.len() < 2 {
            images = self
                .layers
                .iter()
                .enumerate()
                .filter(|(_, l)| l.is_image() && l.visible)
                .map(|(z, l)| (l.id, l.bounds(), z))
                .collect();
        }
        if images.len() < 2 {
            return false;
        }
        let key = |r: &Rect| match dir {
            StitchDirection::Vertical => (r.min.y, r.min.x),
            StitchDirection::Horizontal => (r.min.x, r.min.y),
        };
        images.sort_by(|a, b| key(&a.1).partial_cmp(&key(&b.1)).unwrap_or(std::cmp::Ordering::Equal));

        // Attach annotations to the topmost participating snip under their centre.
        let mut attached: Vec<(LayerId, LayerId)> = Vec::new(); // (annotation, image)
        for l in self.layers.iter().filter(|l| !l.is_image()) {
            let c = l.bounds().center();
            if let Some(img) = images
                .iter()
                .filter(|(_, r, _)| r.contains(c))
                .max_by_key(|(_, _, z)| *z)
            {
                attached.push((l.id, img.0));
            }
        }

        let anchor = images[0].1.min;
        let mut cursor = anchor;
        for (id, r, _) in &images {
            let target = match dir {
                StitchDirection::Vertical => pos2(anchor.x, cursor.y),
                StitchDirection::Horizontal => pos2(cursor.x, anchor.y),
            };
            let delta = target - r.min;
            if let Some(l) = self.get_mut(*id) {
                l.translate(delta);
            }
            for (ann, _) in attached.iter().filter(|(_, img)| img == id) {
                if let Some(l) = self.get_mut(*ann) {
                    l.translate(delta);
                }
            }
            match dir {
                StitchDirection::Vertical => cursor.y += r.height() + gap,
                StitchDirection::Horizontal => cursor.x += r.width() + gap,
            }
        }
        true
    }

    /// Give every image a fresh process-unique uid (after loading from disk), keeping
    /// layers that shared content sharing it.
    pub fn refresh_image_uids(&mut self) {
        let mut remap = std::collections::HashMap::new();
        for l in &mut self.layers {
            if let LayerKind::Image(i) = &mut l.kind {
                i.uid = *remap.entry(i.uid).or_insert_with(new_image_uid);
            }
        }
        self.next_id = self.layers.iter().map(|l| l.id + 1).max().unwrap_or(1).max(self.next_id);
    }
}

fn union(rects: impl Iterator<Item = Rect>) -> Option<Rect> {
    rects
        .filter(|r| !r.any_nan() && r.width() >= 0.0 && r.height() >= 0.0)
        .reduce(|a, b| a.union(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32) -> Arc<RgbaImage> {
        Arc::new(RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255])))
    }

    fn shape(kind: ShapeKind, a: Pos2, b: Pos2) -> LayerKind {
        LayerKind::Shape(ShapeLayer { kind, a, b, color: Color32::RED, width: 4.0 })
    }

    #[test]
    fn add_assigns_unique_ids_and_names() {
        let mut d = Document::default();
        let a = d.add(LayerKind::Image(ImageLayer::new(img(10, 10), Pos2::ZERO)));
        let b = d.add(LayerKind::Image(ImageLayer::new(img(10, 10), Pos2::ZERO)));
        assert_ne!(a, b);
        assert_eq!(d.get(a).unwrap().name, "Snip 1");
        assert_eq!(d.get(b).unwrap().name, "Snip 2");
    }

    #[test]
    fn crop_keeps_content_in_place() {
        let mut l = ImageLayer::new(img(100, 80), pos2(50.0, 50.0));
        l.scale = 2.0;
        let full_before = l.full_bounds();
        l.set_crop_keep_content(CropRect { x: 10, y: 20, w: 30, h: 40 });
        assert_eq!(l.full_bounds(), full_before);
        assert_eq!(l.pos, pos2(70.0, 90.0));
        assert_eq!(l.size(), vec2(60.0, 80.0));
    }

    #[test]
    fn crop_is_clamped() {
        let c = CropRect { x: 95, y: 0, w: 50, h: 500 }.clamped(100, 80);
        assert_eq!(c, CropRect { x: 95, y: 0, w: 5, h: 80 });
        let c = CropRect { x: 500, y: 500, w: 0, h: 0 }.clamped(100, 80);
        assert_eq!(c, CropRect { x: 99, y: 79, w: 1, h: 1 });
    }

    #[test]
    fn hit_test_prefers_topmost_and_skips_hidden() {
        let mut d = Document::default();
        let bottom = d.add(LayerKind::Image(ImageLayer::new(img(100, 100), Pos2::ZERO)));
        let top = d.add(LayerKind::Image(ImageLayer::new(img(50, 50), pos2(25.0, 25.0))));
        assert_eq!(d.hit_test(pos2(30.0, 30.0), 0.0), Some(top));
        assert_eq!(d.hit_test(pos2(5.0, 5.0), 0.0), Some(bottom));
        d.get_mut(top).unwrap().visible = false;
        assert_eq!(d.hit_test(pos2(30.0, 30.0), 0.0), Some(bottom));
        assert_eq!(d.hit_test(pos2(500.0, 5.0), 0.0), None);
    }

    #[test]
    fn rectangle_hits_only_near_outline() {
        let l = Layer {
            id: 1,
            name: String::new(),
            visible: true,
            kind: shape(ShapeKind::Rectangle, Pos2::ZERO, pos2(100.0, 100.0)),
        };
        assert!(l.hit(pos2(0.0, 50.0), 2.0));
        assert!(l.hit(pos2(103.0, 50.0), 2.0));
        assert!(!l.hit(pos2(50.0, 50.0), 2.0));
    }

    #[test]
    fn stroke_hit_uses_distance_to_polyline() {
        let l = Layer {
            id: 1,
            name: String::new(),
            visible: true,
            kind: LayerKind::Stroke(StrokeLayer {
                points: vec![Pos2::ZERO, pos2(100.0, 0.0)],
                color: Color32::RED,
                width: 4.0,
                highlighter: false,
            }),
        };
        assert!(l.hit(pos2(50.0, 3.0), 2.0));
        assert!(!l.hit(pos2(50.0, 10.0), 2.0));
    }

    #[test]
    fn z_order_operations() {
        let mut d = Document::default();
        let a = d.add(shape(ShapeKind::Arrow, Pos2::ZERO, pos2(1.0, 1.0)));
        let b = d.add(shape(ShapeKind::Arrow, Pos2::ZERO, pos2(1.0, 1.0)));
        let c = d.add(shape(ShapeKind::Arrow, Pos2::ZERO, pos2(1.0, 1.0)));
        let order = |d: &Document| d.layers.iter().map(|l| l.id).collect::<Vec<_>>();
        d.raise(&[a]);
        assert_eq!(order(&d), vec![b, a, c]);
        d.lower(&[c]);
        assert_eq!(order(&d), vec![b, c, a]);
        d.bring_to_front(&[b]);
        assert_eq!(order(&d), vec![c, a, b]);
        d.send_to_back(&[b]);
        assert_eq!(order(&d), vec![b, c, a]);
        // Raising the top layer is a no-op.
        d.raise(&[a]);
        assert_eq!(order(&d), vec![b, c, a]);
    }

    #[test]
    fn stitch_vertical_stacks_and_carries_annotations() {
        let mut d = Document::default();
        let s1 = d.add(LayerKind::Image(ImageLayer::new(img(100, 50), pos2(10.0, 10.0))));
        let s2 = d.add(LayerKind::Image(ImageLayer::new(img(80, 40), pos2(300.0, 200.0))));
        // An arrow drawn on the second snip.
        let arrow = d.add(shape(ShapeKind::Arrow, pos2(310.0, 210.0), pos2(330.0, 220.0)));
        assert!(d.stitch(&[], StitchDirection::Vertical, 0.0));
        assert_eq!(d.get(s1).unwrap().bounds().min, pos2(10.0, 10.0));
        assert_eq!(d.get(s2).unwrap().bounds().min, pos2(10.0, 60.0));
        match &d.get(arrow).unwrap().kind {
            LayerKind::Shape(s) => assert_eq!(s.a, pos2(20.0, 70.0)),
            _ => unreachable!(),
        }
    }

    #[test]
    fn stitch_horizontal_with_gap() {
        let mut d = Document::default();
        let s1 = d.add(LayerKind::Image(ImageLayer::new(img(100, 50), pos2(500.0, 0.0))));
        let s2 = d.add(LayerKind::Image(ImageLayer::new(img(80, 40), pos2(0.0, 100.0))));
        assert!(d.stitch(&[s1, s2], StitchDirection::Horizontal, 8.0));
        // s2 is left-most so it anchors.
        assert_eq!(d.get(s2).unwrap().bounds().min, pos2(0.0, 100.0));
        assert_eq!(d.get(s1).unwrap().bounds().min, pos2(88.0, 100.0));
    }

    #[test]
    fn stitch_needs_two_images() {
        let mut d = Document::default();
        d.add(LayerKind::Image(ImageLayer::new(img(10, 10), Pos2::ZERO)));
        assert!(!d.stitch(&[], StitchDirection::Vertical, 0.0));
    }

    #[test]
    fn duplicate_offsets_and_renumbers() {
        let mut d = Document::default();
        let a = d.add(shape(ShapeKind::Rectangle, Pos2::ZERO, pos2(10.0, 10.0)));
        let new = d.duplicate(&[a], vec2(5.0, 5.0));
        assert_eq!(new.len(), 1);
        assert_ne!(new[0], a);
        assert_eq!(d.get(new[0]).unwrap().bounds().min, d.get(a).unwrap().bounds().min + vec2(5.0, 5.0));
    }

    #[test]
    fn next_snip_goes_below_content() {
        let mut d = Document::default();
        assert_eq!(d.next_snip_position(), Pos2::ZERO);
        d.add(LayerKind::Image(ImageLayer::new(img(100, 50), pos2(10.0, 10.0))));
        assert_eq!(d.next_snip_position(), pos2(10.0, 84.0));
    }
}
