//! The canvas workspace: view transform (pan/zoom), mouse interaction for every
//! tool, snapping, selection handles, non-destructive crop, in-place text editing
//! and drawing of all layers.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use egui::{
    pos2, vec2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Id, Margin, PointerButton,
    Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureId,
    TextureOptions, Ui, Vec2,
};

use crate::app::{ExportBackground, SnipiApp, Tool, ACCENT};
use crate::geom;
use crate::model::{
    CropRect, ImageLayer, Layer, LayerId, LayerKind, ShapeKind, ShapeLayer, StrokeLayer, TextLayer,
};
use crate::text_render;

const HANDLE_SIZE: f32 = 9.0;
const HANDLE_REACH: f32 = 8.0;
const SNAP_PX: f32 = 8.0;
const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 16.0;

/// Maps canvas coordinates to screen points: `screen = rect.min + offset + canvas * zoom`.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub offset: Vec2,
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        Self { offset: vec2(40.0, 40.0), zoom: 1.0 }
    }
}

pub enum Interaction {
    None,
    Panning,
    Moving { start: Pos2, applied: Vec2, orig_bounds: Rect },
    Marquee { start: Pos2, current: Pos2, additive: bool },
    Drawing { points: Vec<Pos2> },
    Shaping { a: Pos2, b: Pos2 },
    ResizeImage { id: LayerId, anchor: Pos2, dir: Vec2, before: Layer },
    ResizeText { id: LayerId, anchor: Pos2, start_size: f32, start_diag: f32, before: Layer },
    ShapeHandle { id: LayerId, is_a: bool, before: Layer },
    CropDrag { id: LayerId, edges: [bool; 4], before: Layer },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    ImageCorner(usize),
    TextSize,
    ShapeA,
    ShapeB,
}

/// GPU textures for snips and rasterised text, keyed so they are rebuilt only when
/// their content changes.
#[derive(Default)]
pub struct TextureCache {
    images: HashMap<u64, TextureHandle>,
    texts: HashMap<LayerId, (u64, TextureHandle)>,
    checker: Option<TextureHandle>,
}

impl TextureCache {
    fn image(&mut self, ctx: &egui::Context, img: &ImageLayer) -> TextureId {
        self.images
            .entry(img.uid)
            .or_insert_with(|| {
                let max_side = ctx.input(|i| i.max_texture_side).max(1024) as u32;
                let (w, h) = img.image.dimensions();
                let pixels = if w > max_side || h > max_side {
                    // Display copy only; export always uses the full-resolution pixels.
                    let s = max_side as f32 / w.max(h) as f32;
                    image::imageops::resize(
                        img.image.as_ref(),
                        ((w as f32 * s) as u32).max(1),
                        ((h as f32 * s) as u32).max(1),
                        image::imageops::FilterType::Triangle,
                    )
                } else {
                    (*img.image).clone()
                };
                let color = ColorImage::from_rgba_unmultiplied(
                    [pixels.width() as usize, pixels.height() as usize],
                    pixels.as_raw(),
                );
                ctx.load_texture(format!("snip-{}", img.uid), color, TextureOptions::LINEAR)
            })
            .id()
    }

    fn text(&mut self, ctx: &egui::Context, id: LayerId, t: &TextLayer, scale: f32) -> TextureId {
        let key = text_key(t, scale);
        if let Some((k, tex)) = self.texts.get(&id) {
            if *k == key {
                return tex.id();
            }
        }
        let raster = text_render::rasterize(t, scale);
        let color = ColorImage::from_rgba_unmultiplied(
            [raster.width() as usize, raster.height() as usize],
            raster.as_raw(),
        );
        let tex = ctx.load_texture(format!("text-{id}"), color, TextureOptions::LINEAR);
        let tid = tex.id();
        self.texts.insert(id, (key, tex));
        tid
    }

    fn checker(&mut self, ctx: &egui::Context) -> TextureId {
        self.checker
            .get_or_insert_with(|| {
                let mut img = ColorImage::new([16, 16], vec![Color32::WHITE; 256]);
                for y in 0..16 {
                    for x in 0..16 {
                        if (x / 8 + y / 8) % 2 == 1 {
                            img.pixels_mut()[y * 16 + x] = Color32::from_gray(222);
                        }
                    }
                }
                let opts = TextureOptions { wrap_mode: egui::TextureWrapMode::Repeat, ..TextureOptions::NEAREST };
                ctx.load_texture("checker", img, opts)
            })
            .id()
    }

    /// Drop textures whose layers no longer exist.
    fn retain(&mut self, layers: &[Layer]) {
        let uids: std::collections::HashSet<u64> = layers
            .iter()
            .filter_map(|l| l.as_image().map(|i| i.uid))
            .collect();
        self.images.retain(|k, _| uids.contains(k));
        self.texts.retain(|k, _| layers.iter().any(|l| l.id == *k));
    }
}

fn text_key(t: &TextLayer, scale: f32) -> u64 {
    let mut h = DefaultHasher::new();
    t.text.hash(&mut h);
    t.size.to_bits().hash(&mut h);
    t.color.to_array().hash(&mut h);
    t.background.to_array().hash(&mut h);
    t.bold.hash(&mut h);
    t.font.hash(&mut h);
    scale.to_bits().hash(&mut h);
    h.finish()
}

impl SnipiApp {
    // ------------------------------------------------------------ coordinates

    fn to_screen(&self, p: Pos2) -> Pos2 {
        self.canvas_rect.min + self.view.offset + p.to_vec2() * self.view.zoom
    }

    fn to_canvas(&self, p: Pos2) -> Pos2 {
        ((p - self.canvas_rect.min - self.view.offset) / self.view.zoom).to_pos2()
    }

    fn rect_to_screen(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.to_screen(r.min), self.to_screen(r.max))
    }

    pub(crate) fn view_center_canvas(&self) -> Pos2 {
        if self.canvas_rect.is_positive() {
            self.to_canvas(self.canvas_rect.center())
        } else {
            Pos2::ZERO
        }
    }

    // ------------------------------------------------------------ zoom

    fn zoom_about(&mut self, screen_p: Pos2, new_zoom: f32) {
        let c = self.to_canvas(screen_p);
        self.view.zoom = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.view.offset = screen_p - self.canvas_rect.min - c.to_vec2() * self.view.zoom;
    }

    pub(crate) fn zoom_step(&mut self, factor: f32) {
        if self.canvas_rect.is_positive() {
            self.zoom_about(self.canvas_rect.center(), self.view.zoom * factor);
        }
    }

    pub(crate) fn zoom_percent(&self, ctx: &egui::Context) -> f32 {
        // 100% = one snip pixel per physical screen pixel.
        self.view.zoom * ctx.pixels_per_point() * 100.0
    }

    pub(crate) fn zoom_actual_pixels(&mut self, ctx: &egui::Context) {
        let z = 1.0 / ctx.pixels_per_point();
        if self.canvas_rect.is_positive() {
            self.zoom_about(self.canvas_rect.center(), z);
        }
    }

    pub(crate) fn zoom_to_fit_content(&mut self) {
        if let Some(b) = self.doc.content_bounds() {
            self.fit_rect(b, f32::INFINITY);
        }
    }

    fn fit_rect(&mut self, b: Rect, max_zoom: f32) {
        let r = self.canvas_rect;
        if !r.is_positive() || b.width() <= 0.0 || b.height() <= 0.0 {
            return;
        }
        let margin = 40.0;
        let z = ((r.width() - 2.0 * margin) / b.width())
            .min((r.height() - 2.0 * margin) / b.height())
            .min(max_zoom)
            .clamp(MIN_ZOOM, MAX_ZOOM);
        self.view.zoom = z;
        self.center_on(b.center());
    }

    fn center_on(&mut self, c: Pos2) {
        self.view.offset = self.canvas_rect.size() * 0.5 - c.to_vec2() * self.view.zoom;
    }

    /// Make sure `b` is on screen, preferring not to change the zoom.
    fn reveal(&mut self, ctx: &egui::Context, b: Rect) {
        let actual = 1.0 / ctx.pixels_per_point();
        let visible = Rect::from_min_max(self.to_canvas(self.canvas_rect.min), self.to_canvas(self.canvas_rect.max));
        if self.doc.layers.len() <= 1 {
            self.fit_rect(b, actual);
            return;
        }
        if visible.contains_rect(b) {
            return;
        }
        let fits = b.width() * self.view.zoom <= self.canvas_rect.width() - 40.0
            && b.height() * self.view.zoom <= self.canvas_rect.height() - 40.0;
        if fits {
            self.center_on(b.center());
        } else {
            self.fit_rect(b, actual.max(self.view.zoom));
        }
    }

    // ------------------------------------------------------------ main entry

    pub(crate) fn canvas_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        self.canvas_rect = rect;

        if let Some(b) = self.pending_reveal.take() {
            self.reveal(&ctx, b);
        }

        self.handle_view_input(ui, &response);
        self.handle_tool_input(ui, &response);
        self.textures.retain(&self.doc.layers);

        let painter = ui.painter_at(rect);
        self.paint(&ctx, &painter);
        self.text_editor_ui(ui);
    }

    // ------------------------------------------------------------ input

    fn space_held(&self, ctx: &egui::Context) -> bool {
        !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_down(egui::Key::Space))
    }

    fn handle_view_input(&mut self, ui: &Ui, resp: &Response) {
        let ctx = ui.ctx();
        self.hover_canvas_pos = resp.hover_pos().map(|p| self.to_canvas(p));
        if resp.hovered() || resp.dragged() {
            let (zoom, scroll, hover) = ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.pointer.hover_pos()));
            if zoom != 1.0 {
                if let Some(p) = hover {
                    self.zoom_about(p, self.view.zoom * zoom);
                }
            } else if scroll != Vec2::ZERO {
                self.view.offset += scroll;
            }
        }
        let space = self.space_held(ctx);
        if resp.dragged_by(PointerButton::Middle) || (space && resp.dragged_by(PointerButton::Primary)) {
            self.view.offset += resp.drag_delta();
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            if resp.dragged_by(PointerButton::Primary) {
                self.interaction = Interaction::Panning;
            }
        } else if space && resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::Grab);
        }
    }

    fn handle_tool_input(&mut self, ui: &Ui, resp: &Response) {
        let ctx = ui.ctx().clone();
        let mods = ctx.input(|i| i.modifiers);
        let panning = matches!(self.interaction, Interaction::Panning);

        if resp.drag_started_by(PointerButton::Primary) && !self.space_held(&ctx) && !panning {
            if let Some(origin) = ctx.input(|i| i.pointer.press_origin()) {
                self.begin_drag(self.to_canvas(origin), mods);
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.update_drag(self.to_canvas(p), mods);
            }
        }
        if resp.drag_stopped_by(PointerButton::Primary) {
            self.end_drag();
        }
        if resp.clicked_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.click(self.to_canvas(p), mods);
            }
        }
        if resp.double_clicked() && self.tool == Tool::Select {
            if let Some(p) = resp.interact_pointer_pos() {
                let c = self.to_canvas(p);
                if let Some(id) = self.doc.hit_test(c, self.tolerance()) {
                    match self.doc.get(id).map(|l| &l.kind) {
                        Some(LayerKind::Text(_)) => self.start_text_edit(id, false),
                        Some(LayerKind::Image(_)) => {
                            self.tool = Tool::Crop;
                            self.crop_target = Some(id);
                            self.selection = vec![id];
                        }
                        _ => {}
                    }
                }
            }
        }

        if resp.hovered() && !self.space_held(&ctx) {
            if let Some(p) = resp.hover_pos() {
                if let Some(icon) = self.cursor_for(self.to_canvas(p)) {
                    ctx.set_cursor_icon(icon);
                }
            }
        }
    }

    fn tolerance(&self) -> f32 {
        6.0 / self.view.zoom
    }

    fn cursor_for(&self, p: Pos2) -> Option<CursorIcon> {
        match &self.interaction {
            Interaction::Moving { .. } => return Some(CursorIcon::Grabbing),
            Interaction::None => {}
            _ => return None,
        }
        match self.tool {
            Tool::Select | Tool::Text => {
                if let Some((h, _)) = self.handle_at(p) {
                    return Some(match h {
                        Handle::ImageCorner(0 | 2) | Handle::TextSize => CursorIcon::ResizeNwSe,
                        Handle::ImageCorner(_) => CursorIcon::ResizeNeSw,
                        Handle::ShapeA | Handle::ShapeB => CursorIcon::Crosshair,
                    });
                }
                match self.doc.hit_test(p, self.tolerance()) {
                    Some(id) if self.tool == Tool::Text
                        && matches!(self.doc.get(id).map(|l| &l.kind), Some(LayerKind::Text(_))) =>
                    {
                        Some(CursorIcon::Text)
                    }
                    Some(_) => Some(CursorIcon::Move),
                    None if self.tool == Tool::Text => Some(CursorIcon::Text),
                    None => None,
                }
            }
            Tool::Pen | Tool::Highlighter | Tool::Rectangle | Tool::Ellipse | Tool::Arrow => {
                Some(CursorIcon::Crosshair)
            }
            Tool::Crop => {
                if let Some(edges) = self.crop_handle_at(p) {
                    return Some(match edges {
                        [true, true, false, false] | [false, false, true, true] => CursorIcon::ResizeNwSe,
                        [false, true, true, false] | [true, false, false, true] => CursorIcon::ResizeNeSw,
                        [true, false, false, false] | [false, false, true, false] => CursorIcon::ResizeHorizontal,
                        _ => CursorIcon::ResizeVertical,
                    });
                }
                Some(CursorIcon::Default)
            }
        }
    }

    // ------------------------------------------------------------ handles

    fn handles(&self, layer: &Layer) -> Vec<(Handle, Pos2)> {
        match &layer.kind {
            LayerKind::Image(_) => {
                let b = layer.bounds();
                vec![
                    (Handle::ImageCorner(0), b.left_top()),
                    (Handle::ImageCorner(1), b.right_top()),
                    (Handle::ImageCorner(2), b.right_bottom()),
                    (Handle::ImageCorner(3), b.left_bottom()),
                ]
            }
            LayerKind::Text(_) => vec![(Handle::TextSize, layer.bounds().right_bottom())],
            LayerKind::Shape(s) => vec![(Handle::ShapeA, s.a), (Handle::ShapeB, s.b)],
            LayerKind::Stroke(_) => vec![],
        }
    }

    fn handle_at(&self, p: Pos2) -> Option<(Handle, LayerId)> {
        let [id] = self.selection[..] else { return None };
        if self.editing.is_some() {
            return None;
        }
        let layer = self.doc.get(id)?;
        let reach = HANDLE_REACH / self.view.zoom;
        self.handles(layer)
            .into_iter()
            .find(|(_, hp)| hp.distance(p) <= reach)
            .map(|(h, _)| (h, id))
    }

    /// Crop handles: (edge flags [left, top, right, bottom], canvas position).
    fn crop_handles(img: &ImageLayer) -> Vec<([bool; 4], Pos2)> {
        let b = img.bounds();
        let c = b.center();
        vec![
            ([true, true, false, false], b.left_top()),
            ([false, true, false, false], pos2(c.x, b.top())),
            ([false, true, true, false], b.right_top()),
            ([false, false, true, false], pos2(b.right(), c.y)),
            ([false, false, true, true], b.right_bottom()),
            ([false, false, false, true], pos2(c.x, b.bottom())),
            ([true, false, false, true], b.left_bottom()),
            ([true, false, false, false], pos2(b.left(), c.y)),
        ]
    }

    fn crop_handle_at(&self, p: Pos2) -> Option<[bool; 4]> {
        let id = self.crop_target?;
        let img = self.doc.get(id)?.as_image()?;
        let reach = (HANDLE_REACH + 2.0) / self.view.zoom;
        Self::crop_handles(img).into_iter().find(|(_, hp)| hp.distance(p) <= reach).map(|(e, _)| e)
    }

    // ------------------------------------------------------------ gestures

    fn begin_drag(&mut self, p: Pos2, mods: egui::Modifiers) {
        self.snap_guides.clear();
        match self.tool {
            Tool::Select | Tool::Text => {
                if let Some((handle, id)) = self.handle_at(p) {
                    self.begin_handle_drag(handle, id);
                    return;
                }
                match self.doc.hit_test(p, self.tolerance()) {
                    Some(id) => {
                        if self.editing.as_ref().is_some_and(|e| e.id == id) {
                            return; // dragging inside the text being edited selects text instead
                        }
                        self.finish_text_edit();
                        if !self.selection.contains(&id) {
                            if mods.command || mods.shift {
                                self.selection.push(id);
                            } else {
                                self.selection = vec![id];
                            }
                        }
                        let orig_bounds = self.doc.bounds_of(&self.selection).unwrap_or(Rect::NOTHING);
                        self.history.checkpoint(&self.doc);
                        self.interaction = Interaction::Moving { start: p, applied: Vec2::ZERO, orig_bounds };
                    }
                    None => {
                        self.finish_text_edit();
                        let additive = mods.command || mods.shift;
                        if !additive {
                            self.selection.clear();
                        }
                        self.interaction = Interaction::Marquee { start: p, current: p, additive };
                    }
                }
            }
            Tool::Pen | Tool::Highlighter => {
                self.finish_text_edit();
                self.interaction = Interaction::Drawing { points: vec![p] };
            }
            Tool::Rectangle | Tool::Ellipse | Tool::Arrow => {
                self.finish_text_edit();
                self.interaction = Interaction::Shaping { a: p, b: p };
            }
            Tool::Crop => {
                if let (Some(edges), Some(id)) = (self.crop_handle_at(p), self.crop_target) {
                    if let Some(before) = self.doc.get(id).cloned() {
                        self.history.checkpoint(&self.doc);
                        self.interaction = Interaction::CropDrag { id, edges, before };
                    }
                }
            }
        }
    }

    fn begin_handle_drag(&mut self, handle: Handle, id: LayerId) {
        let Some(layer) = self.doc.get(id).cloned() else { return };
        self.history.checkpoint(&self.doc);
        let b = layer.bounds();
        self.interaction = match handle {
            Handle::ImageCorner(i) => {
                let corners = [b.left_top(), b.right_top(), b.right_bottom(), b.left_bottom()];
                let anchor = corners[(i + 2) % 4];
                let dir = vec2((corners[i].x - anchor.x).signum(), (corners[i].y - anchor.y).signum());
                Interaction::ResizeImage { id, anchor, dir, before: layer }
            }
            Handle::TextSize => {
                let LayerKind::Text(t) = &layer.kind else { return };
                Interaction::ResizeText {
                    id,
                    anchor: b.min,
                    start_size: t.size,
                    start_diag: b.size().length().max(1.0),
                    before: layer,
                }
            }
            Handle::ShapeA => Interaction::ShapeHandle { id, is_a: true, before: layer },
            Handle::ShapeB => Interaction::ShapeHandle { id, is_a: false, before: layer },
        };
    }

    fn update_drag(&mut self, p: Pos2, mods: egui::Modifiers) {
        let zoom = self.view.zoom;
        match &mut self.interaction {
            Interaction::Moving { start, applied, orig_bounds } => {
                let raw = p - *start;
                let (snapped, guides) = if mods.alt {
                    (raw, Vec::new())
                } else {
                    snap_move(&self.doc.layers, &self.selection, *orig_bounds, raw, SNAP_PX / zoom)
                };
                let delta = snapped - *applied;
                *applied = snapped;
                self.snap_guides = guides;
                for id in self.selection.clone() {
                    if let Some(l) = self.doc.get_mut(id) {
                        l.translate(delta);
                    }
                }
            }
            Interaction::Marquee { current, .. } => *current = p,
            Interaction::Drawing { points } => {
                if points.last().is_none_or(|last| last.distance(p) * zoom >= 1.5) {
                    points.push(p);
                }
            }
            Interaction::Shaping { a, b } => {
                *b = if mods.shift { constrain(self.tool, *a, p) } else { p };
            }
            Interaction::ResizeImage { id, anchor, dir, .. } => {
                let (id, anchor, dir) = (*id, *anchor, *dir);
                if let Some(LayerKind::Image(img)) = self.doc.get_mut(id).map(|l| &mut l.kind) {
                    let base = vec2(img.crop.w as f32, img.crop.h as f32);
                    let d = (p - anchor) * dir;
                    let scale = (d.x / base.x).max(d.y / base.y).clamp(0.02, 20.0);
                    let size = base * scale;
                    let min = pos2(
                        if dir.x < 0.0 { anchor.x - size.x } else { anchor.x },
                        if dir.y < 0.0 { anchor.y - size.y } else { anchor.y },
                    );
                    img.scale = scale;
                    img.pos = min;
                }
            }
            Interaction::ResizeText { id, anchor, start_size, start_diag, .. } => {
                let (id, anchor, start_size, start_diag) = (*id, *anchor, *start_size, *start_diag);
                if let Some(LayerKind::Text(t)) = self.doc.get_mut(id).map(|l| &mut l.kind) {
                    let diag = (p - anchor).length();
                    t.size = (start_size * diag / start_diag).clamp(6.0, 400.0).round();
                }
            }
            Interaction::ShapeHandle { id, is_a, .. } => {
                let (id, is_a) = (*id, *is_a);
                if let Some(LayerKind::Shape(s)) = self.doc.get_mut(id).map(|l| &mut l.kind) {
                    let tool = match s.kind {
                        ShapeKind::Arrow => Tool::Arrow,
                        ShapeKind::Ellipse => Tool::Ellipse,
                        ShapeKind::Rectangle => Tool::Rectangle,
                    };
                    if is_a {
                        s.a = if mods.shift { constrain(tool, s.b, p) } else { p };
                    } else {
                        s.b = if mods.shift { constrain(tool, s.a, p) } else { p };
                    }
                }
            }
            Interaction::CropDrag { id, edges, .. } => {
                let (id, edges) = (*id, *edges);
                if let Some(LayerKind::Image(img)) = self.doc.get_mut(id).map(|l| &mut l.kind) {
                    let full = img.full_bounds();
                    let (w, h) = (img.image.width() as i64, img.image.height() as i64);
                    let sx = (((p.x - full.min.x) / img.scale).round() as i64).clamp(0, w);
                    let sy = (((p.y - full.min.y) / img.scale).round() as i64).clamp(0, h);
                    let c = img.crop;
                    let (mut l, mut t, mut r, mut b) =
                        (c.x as i64, c.y as i64, (c.x + c.w) as i64, (c.y + c.h) as i64);
                    const MIN: i64 = 4;
                    if edges[0] { l = sx.min(r - MIN).max(0); }
                    if edges[1] { t = sy.min(b - MIN).max(0); }
                    if edges[2] { r = sx.max(l + MIN).min(w); }
                    if edges[3] { b = sy.max(t + MIN).min(h); }
                    img.set_crop_keep_content(CropRect {
                        x: l as u32,
                        y: t as u32,
                        w: (r - l).max(1) as u32,
                        h: (b - t).max(1) as u32,
                    });
                }
            }
            Interaction::None | Interaction::Panning => {}
        }
    }

    fn end_drag(&mut self) {
        self.snap_guides.clear();
        let interaction = std::mem::replace(&mut self.interaction, Interaction::None);
        match interaction {
            Interaction::Moving { applied, .. } => {
                if applied == Vec2::ZERO {
                    self.history.discard_last();
                }
            }
            Interaction::Marquee { start, current, additive } => {
                let ids = self.doc.ids_in_rect(Rect::from_two_pos(start, current));
                if additive {
                    for id in ids {
                        if !self.selection.contains(&id) {
                            self.selection.push(id);
                        }
                    }
                } else {
                    self.selection = ids;
                }
            }
            Interaction::Drawing { points } => self.commit_stroke(points),
            Interaction::Shaping { a, b } => {
                if a.distance(b) * self.view.zoom >= 3.0 {
                    let kind = match self.tool {
                        Tool::Ellipse => ShapeKind::Ellipse,
                        Tool::Arrow => ShapeKind::Arrow,
                        _ => ShapeKind::Rectangle,
                    };
                    self.history.checkpoint(&self.doc);
                    self.doc.add(LayerKind::Shape(ShapeLayer {
                        kind,
                        a,
                        b,
                        color: self.settings.shape_color,
                        width: self.settings.shape_width,
                    }));
                }
            }
            Interaction::ResizeImage { id, before, .. }
            | Interaction::ResizeText { id, before, .. }
            | Interaction::ShapeHandle { id, before, .. }
            | Interaction::CropDrag { id, before, .. } => {
                if self.doc.get(id) == Some(&before) {
                    self.history.discard_last();
                }
            }
            Interaction::None | Interaction::Panning => {}
        }
    }

    fn commit_stroke(&mut self, points: Vec<Pos2>) {
        if points.is_empty() {
            return;
        }
        let highlighter = self.tool == Tool::Highlighter;
        let (color, width) = if highlighter {
            (self.settings.highlighter_color, self.settings.highlighter_width)
        } else {
            (self.settings.pen_color, self.settings.pen_width)
        };
        self.history.checkpoint(&self.doc);
        self.doc.add(LayerKind::Stroke(StrokeLayer { points, color, width, highlighter }));
    }

    fn click(&mut self, p: Pos2, mods: egui::Modifiers) {
        let hit = self.doc.hit_test(p, self.tolerance());
        match self.tool {
            Tool::Select => {
                if self.editing.as_ref().is_some_and(|e| Some(e.id) == hit) {
                    return;
                }
                self.finish_text_edit();
                match hit {
                    Some(id) if mods.command || mods.shift => {
                        if let Some(i) = self.selection.iter().position(|s| *s == id) {
                            self.selection.remove(i);
                        } else {
                            self.selection.push(id);
                        }
                    }
                    Some(id) => self.selection = vec![id],
                    None => self.selection.clear(),
                }
            }
            Tool::Text => {
                let hit_text = hit.filter(|id| matches!(self.doc.get(*id).map(|l| &l.kind), Some(LayerKind::Text(_))));
                match hit_text {
                    Some(id) => self.start_text_edit(id, false),
                    None => {
                        if self.editing.is_some() {
                            // First click outside just finishes the current text box.
                            self.finish_text_edit();
                            return;
                        }
                        let mut t = self.new_text_layer(Pos2::ZERO);
                        let pad = t.padding();
                        t.pos = p - vec2(pad, pad + t.size * 0.65);
                        self.history.checkpoint(&self.doc);
                        let id = self.doc.add(LayerKind::Text(t));
                        self.start_text_edit(id, true);
                    }
                }
            }
            Tool::Pen | Tool::Highlighter => self.commit_stroke(vec![p]),
            Tool::Crop => match hit.filter(|id| self.doc.get(*id).is_some_and(|l| l.is_image())) {
                Some(id) => {
                    self.crop_target = Some(id);
                    self.selection = vec![id];
                }
                None => {
                    if self.crop_handle_at(p).is_none() {
                        self.crop_target = None;
                    }
                }
            },
            Tool::Rectangle | Tool::Ellipse | Tool::Arrow => {}
        }
    }

    // ------------------------------------------------------------ painting

    fn paint(&mut self, ctx: &egui::Context, painter: &egui::Painter) {
        let rect = self.canvas_rect;
        let dark = ctx.global_style().visuals.dark_mode;
        painter.rect_filled(rect, CornerRadius::ZERO, if dark { Color32::from_gray(30) } else { Color32::from_gray(228) });

        // The export area ("paper"): what Copy/Export will produce.
        if let Some(b) = self.doc.content_bounds() {
            // Inset slightly so the anti-aliased edge never peeks out from under a snip.
            let sb = self.rect_to_screen(b).shrink(0.75);
            painter.rect_filled(sb.translate(vec2(2.0, 3.0)).expand(1.0), CornerRadius::same(2), Color32::from_black_alpha(40));
            match self.export_background {
                ExportBackground::White => {
                    painter.rect_filled(sb, CornerRadius::ZERO, Color32::WHITE);
                }
                ExportBackground::Transparent => {
                    let tex = self.textures.checker(ctx);
                    let uv = Rect::from_min_max(Pos2::ZERO, pos2(sb.width() / 16.0, sb.height() / 16.0));
                    painter.image(tex, sb, uv, Color32::WHITE);
                }
            }
        }

        let editing_id = self.editing.as_ref().map(|e| e.id);
        let raster_scale = text_raster_scale(self.view.zoom * ctx.pixels_per_point());
        for layer in &self.doc.layers {
            if !layer.visible {
                continue;
            }
            match &layer.kind {
                LayerKind::Image(img) => {
                    let tex = self.textures.image(ctx, img);
                    if self.crop_target == Some(layer.id) {
                        // Show the whole source dimmed, the kept region bright.
                        let full = self.rect_to_screen(img.full_bounds());
                        painter.image(tex, full, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::from_gray(90));
                    }
                    let (w, h) = (img.image.width() as f32, img.image.height() as f32);
                    let c = img.crop;
                    let uv = Rect::from_min_max(
                        pos2(c.x as f32 / w, c.y as f32 / h),
                        pos2((c.x + c.w) as f32 / w, (c.y + c.h) as f32 / h),
                    );
                    painter.image(tex, self.rect_to_screen(img.bounds()), uv, Color32::WHITE);
                }
                LayerKind::Text(t) => {
                    let sb = self.rect_to_screen(layer.bounds());
                    if editing_id == Some(layer.id) {
                        if t.background.a() > 0 {
                            painter.rect_filled(sb, CornerRadius::ZERO, t.background);
                        }
                    } else {
                        let tex = self.textures.text(ctx, layer.id, t, raster_scale);
                        painter.image(tex, sb, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                    }
                }
                LayerKind::Stroke(s) => self.paint_stroke(painter, s),
                LayerKind::Shape(s) => self.paint_shape(painter, s),
            }
        }

        self.paint_overlays(painter);

        if self.doc.is_empty() {
            let c = rect.center();
            let color = if dark { Color32::from_gray(160) } else { Color32::from_gray(90) };
            painter.text(c - vec2(0.0, 18.0), egui::Align2::CENTER_CENTER, "Your canvas is empty", FontId::proportional(22.0), color);
            painter.text(
                c + vec2(0.0, 14.0),
                egui::Align2::CENTER_CENTER,
                format!("Click \"New snip\" (Ctrl+N, or {} anywhere), paste with Ctrl+V, or drop images here.", crate::hotkey::HOTKEY_LABEL),
                FontId::proportional(14.0),
                color,
            );
        }
    }

    fn paint_stroke(&self, painter: &egui::Painter, s: &StrokeLayer) {
        let w = s.width * self.view.zoom;
        let pts: Vec<Pos2> = s.points.iter().map(|p| self.to_screen(*p)).collect();
        if pts.len() == 1 {
            painter.circle_filled(pts[0], w * 0.5, s.color);
            return;
        }
        painter.add(Shape::line(pts.clone(), Stroke::new(w, s.color)));
        if !s.highlighter {
            // Round caps, matching the exported rendering.
            painter.circle_filled(pts[0], w * 0.5, s.color);
            painter.circle_filled(*pts.last().unwrap(), w * 0.5, s.color);
        }
    }

    fn paint_shape(&self, painter: &egui::Painter, s: &ShapeLayer) {
        let stroke = Stroke::new(s.width * self.view.zoom, s.color);
        let r = self.rect_to_screen(Rect::from_two_pos(s.a, s.b));
        match s.kind {
            ShapeKind::Rectangle => {
                painter.rect_stroke(r, CornerRadius::ZERO, stroke, StrokeKind::Middle);
            }
            ShapeKind::Ellipse => {
                let pts = geom::ellipse_points(r, 96);
                painter.add(Shape::closed_line(pts, stroke));
            }
            ShapeKind::Arrow => {
                let (shaft_end, head) = geom::arrow_geometry(s.a, s.b, s.width);
                let (a, e) = (self.to_screen(s.a), self.to_screen(shaft_end));
                painter.line_segment([a, e], stroke);
                painter.circle_filled(a, stroke.width * 0.5, s.color);
                painter.add(Shape::convex_polygon(
                    head.iter().map(|p| self.to_screen(*p)).collect(),
                    s.color,
                    Stroke::NONE,
                ));
            }
        }
    }

    fn paint_overlays(&self, painter: &egui::Painter) {
        let outline = Stroke::new(1.5, ACCENT);

        // Selection boxes and handles.
        for id in &self.selection {
            let Some(layer) = self.doc.get(*id) else { continue };
            if self.crop_target == Some(*id) || self.editing.as_ref().is_some_and(|e| e.id == *id) {
                continue;
            }
            let sb = self.rect_to_screen(layer.bounds()).expand(1.0);
            painter.rect_stroke(sb, CornerRadius::ZERO, outline, StrokeKind::Outside);
            if self.selection.len() == 1 {
                for (_, hp) in self.handles(layer) {
                    draw_handle(painter, self.to_screen(hp));
                }
            }
        }

        // Crop mode.
        if let Some(img) = self.crop_target.and_then(|id| self.doc.get(id)).and_then(|l| l.as_image()) {
            let sb = self.rect_to_screen(img.bounds());
            painter.rect_stroke(sb, CornerRadius::ZERO, Stroke::new(2.0, Color32::WHITE), StrokeKind::Outside);
            painter.rect_stroke(sb.expand(2.0), CornerRadius::ZERO, Stroke::new(1.0, ACCENT), StrokeKind::Outside);
            // Rule-of-thirds guides.
            let thin = Stroke::new(1.0, Color32::from_white_alpha(90));
            for i in 1..3 {
                let f = i as f32 / 3.0;
                painter.vline(sb.left() + sb.width() * f, sb.y_range(), thin);
                painter.hline(sb.x_range(), sb.top() + sb.height() * f, thin);
            }
            for (_, hp) in Self::crop_handles(img) {
                draw_handle(painter, self.to_screen(hp));
            }
        }

        // In-progress gestures.
        match &self.interaction {
            Interaction::Marquee { start, current, .. } => {
                let r = self.rect_to_screen(Rect::from_two_pos(*start, *current));
                painter.rect_filled(r, CornerRadius::ZERO, ACCENT.gamma_multiply(0.15));
                painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
            }
            Interaction::Drawing { points } => {
                let highlighter = self.tool == Tool::Highlighter;
                let s = StrokeLayer {
                    points: points.clone(),
                    color: if highlighter { self.settings.highlighter_color } else { self.settings.pen_color },
                    width: if highlighter { self.settings.highlighter_width } else { self.settings.pen_width },
                    highlighter,
                };
                self.paint_stroke(painter, &s);
            }
            Interaction::Shaping { a, b } => {
                let kind = match self.tool {
                    Tool::Ellipse => ShapeKind::Ellipse,
                    Tool::Arrow => ShapeKind::Arrow,
                    _ => ShapeKind::Rectangle,
                };
                let s = ShapeLayer { kind, a: *a, b: *b, color: self.settings.shape_color, width: self.settings.shape_width };
                self.paint_shape(painter, &s);
            }
            _ => {}
        }

        // Snap guides.
        let guide = Stroke::new(1.0, Color32::from_rgb(255, 0, 170));
        for [a, b] in &self.snap_guides {
            painter.line_segment([self.to_screen(*a), self.to_screen(*b)], guide);
        }
    }

    // ------------------------------------------------------------ text editing

    fn text_editor_ui(&mut self, ui: &mut Ui) {
        let Some(edit) = &self.editing else { return };
        let id = edit.id;
        let request_focus = edit.request_focus;
        let zoom = self.view.zoom;
        let origin = self.canvas_rect.min + self.view.offset;
        let Some(layer) = self.doc.get_mut(id) else {
            self.editing = None;
            return;
        };
        let LayerKind::Text(t) = &mut layer.kind else {
            self.editing = None;
            return;
        };
        let bounds = t.bounds();
        let screen_bounds = Rect::from_min_max(origin + bounds.min.to_vec2() * zoom, origin + bounds.max.to_vec2() * zoom);
        ui.painter().rect_stroke(
            screen_bounds.expand(2.0),
            CornerRadius::same(2),
            Stroke::new(1.0, ACCENT),
            StrokeKind::Outside,
        );

        let pad = t.padding() * zoom;
        let family = text_render::library().egui_family(t.font, t.bold);
        let font = FontId::new((t.size * zoom).max(1.0), family);
        let width = (screen_bounds.width() - 2.0 * pad) + t.size * zoom;
        let height = (screen_bounds.height() - 2.0 * pad).max(t.size * zoom);
        let editor_rect = Rect::from_min_size(screen_bounds.min + vec2(pad, pad), vec2(width, height));
        let text_color = if t.color.a() == 0 { Color32::BLACK } else { t.color };
        let te = egui::TextEdit::multiline(&mut t.text)
            .id(Id::unique(("snipi-text-edit", id)))
            .font(font)
            .text_color(text_color)
            .frame(egui::Frame::NONE)
            .margin(Margin::ZERO)
            .desired_width(width)
            .desired_rows(1)
            .lock_focus(true);
        let response = ui.put(editor_rect, te);
        if request_focus {
            response.request_focus();
            if let Some(e) = self.editing.as_mut() {
                e.request_focus = false;
            }
        } else if response.lost_focus() || !response.has_focus() {
            self.finish_text_edit();
        }
    }
}

fn draw_handle(painter: &egui::Painter, p: Pos2) {
    let r = Rect::from_center_size(p, Vec2::splat(HANDLE_SIZE));
    painter.rect_filled(r, CornerRadius::same(2), Color32::WHITE);
    painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.5, ACCENT), StrokeKind::Inside);
}

/// Text is rasterised at roughly the on-screen pixel density, in quarter steps.
fn text_raster_scale(pixels_per_canvas_px: f32) -> f32 {
    ((pixels_per_canvas_px * 4.0).ceil() / 4.0).clamp(0.5, 6.0)
}

/// Shift-constrained end point: squares/circles for boxes, 45° steps for arrows.
fn constrain(tool: Tool, a: Pos2, p: Pos2) -> Pos2 {
    let d = p - a;
    match tool {
        Tool::Arrow => {
            let len = d.length();
            let angle = d.y.atan2(d.x);
            let step = std::f32::consts::FRAC_PI_4;
            let snapped = (angle / step).round() * step;
            a + vec2(snapped.cos(), snapped.sin()) * len
        }
        _ => {
            let m = d.x.abs().max(d.y.abs());
            a + vec2(m * d.x.signum(), m * d.y.signum())
        }
    }
}

/// Snap a moving selection's edges to the edges of the other visible layers.
/// Returns the adjusted offset and guide lines to draw (canvas coordinates).
fn snap_move(layers: &[Layer], selection: &[LayerId], orig: Rect, raw: Vec2, threshold: f32) -> (Vec2, Vec<[Pos2; 2]>) {
    if !orig.is_finite() {
        return (raw, Vec::new());
    }
    let moved = orig.translate(raw);
    let others: Vec<Rect> = layers
        .iter()
        .filter(|l| l.visible && !selection.contains(&l.id))
        .map(|l| l.bounds())
        .filter(|r| r.is_finite())
        .collect();
    let mut best_x: Option<(f32, f32, Rect)> = None; // (delta, line x, other)
    let mut best_y: Option<(f32, f32, Rect)> = None;
    for o in &others {
        for edge in [moved.min.x, moved.max.x] {
            for target in [o.min.x, o.max.x] {
                let d = target - edge;
                if d.abs() <= threshold && best_x.is_none_or(|b| d.abs() < b.0.abs()) {
                    best_x = Some((d, target, *o));
                }
            }
        }
        for edge in [moved.min.y, moved.max.y] {
            for target in [o.min.y, o.max.y] {
                let d = target - edge;
                if d.abs() <= threshold && best_y.is_none_or(|b| d.abs() < b.0.abs()) {
                    best_y = Some((d, target, *o));
                }
            }
        }
    }
    let mut out = raw;
    let mut guides = Vec::new();
    if let Some((d, _, _)) = best_x {
        out.x += d;
    }
    if let Some((d, _, _)) = best_y {
        out.y += d;
    }
    let final_rect = orig.translate(out);
    if let Some((_, x, o)) = best_x {
        let y0 = final_rect.min.y.min(o.min.y);
        let y1 = final_rect.max.y.max(o.max.y);
        guides.push([pos2(x, y0), pos2(x, y1)]);
    }
    if let Some((_, y, o)) = best_y {
        let x0 = final_rect.min.x.min(o.min.x);
        let x1 = final_rect.max.x.max(o.max.x);
        guides.push([pos2(x0, y), pos2(x1, y)]);
    }
    (out, guides)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, ImageLayer};
    use std::sync::Arc;

    #[test]
    fn snapping_aligns_edges_within_threshold() {
        let mut d = Document::default();
        let img = Arc::new(image::RgbaImage::new(100, 50));
        let a = d.add(LayerKind::Image(ImageLayer::new(img.clone(), pos2(0.0, 0.0))));
        let b = d.add(LayerKind::Image(ImageLayer::new(img, pos2(300.0, 300.0))));
        let orig = d.get(b).unwrap().bounds();
        // Drag b so its top lands 3px below a's bottom and its left 2px right of a's left.
        let raw = pos2(2.0, 53.0) - orig.min;
        let (snapped, guides) = snap_move(&d.layers, &[b], orig, raw, 8.0);
        assert_eq!(orig.translate(snapped).min, pos2(0.0, 50.0));
        assert_eq!(guides.len(), 2);
        // Far away: no snap.
        let raw = pos2(500.0, 500.0) - orig.min;
        let (snapped, guides) = snap_move(&d.layers, &[b], orig, raw, 8.0);
        assert_eq!(snapped, raw);
        assert!(guides.is_empty());
        let _ = a;
    }

    #[test]
    fn shift_constraints() {
        let a = pos2(0.0, 0.0);
        assert_eq!(constrain(Tool::Rectangle, a, pos2(10.0, -4.0)), pos2(10.0, -10.0));
        let p = constrain(Tool::Arrow, a, pos2(10.0, 1.0));
        assert!((p.y).abs() < 1e-3 && (p.x - 10.05).abs() < 0.1);
    }

    #[test]
    fn raster_scale_buckets() {
        assert_eq!(text_raster_scale(1.0), 1.0);
        assert_eq!(text_raster_scale(1.1), 1.25);
        assert_eq!(text_raster_scale(100.0), 6.0);
        assert_eq!(text_raster_scale(0.1), 0.5);
    }
}
