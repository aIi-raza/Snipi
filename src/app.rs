//! Application shell: state, commands (snip, open, save, export, clipboard, undo),
//! menus, toolbar, the properties/layers side panel and keyboard shortcuts.
//! Canvas drawing and mouse interaction live in `canvas.rs`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use egui::{
    vec2, Align, Button, Color32, ComboBox, CornerRadius, DragValue, Frame, Key, KeyboardShortcut,
    Layout, Margin, Modifiers, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Slider, Stroke, Ui,
    Vec2,
};
use image::RgbaImage;

use crate::canvas::{Interaction, TextureCache, View};
use crate::export::{self, ExportOptions};
use crate::history::History;
use crate::hotkey;
use crate::icons::{self, Icon};
use crate::model::{
    Document, FontChoice, ImageLayer, LayerId, LayerKind, StitchDirection, TextLayer,
};
use crate::project;
use crate::snip::{SnipLauncher, SnipMode, SnipOutcome, SnipSettings};
use crate::text_render;
use crate::tray::{Tray, TrayCommand};

pub const ACCENT: Color32 = Color32::from_rgb(0, 103, 192);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Text,
    Pen,
    Highlighter,
    Rectangle,
    Ellipse,
    Arrow,
    Crop,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::Select,
        Tool::Text,
        Tool::Pen,
        Tool::Highlighter,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Arrow,
        Tool::Crop,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select & move",
            Tool::Text => "Text",
            Tool::Pen => "Pen",
            Tool::Highlighter => "Highlighter",
            Tool::Rectangle => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Arrow => "Arrow",
            Tool::Crop => "Crop snip",
        }
    }

    pub fn key(self) -> Key {
        match self {
            Tool::Select => Key::V,
            Tool::Text => Key::T,
            Tool::Pen => Key::P,
            Tool::Highlighter => Key::H,
            Tool::Rectangle => Key::R,
            Tool::Ellipse => Key::E,
            Tool::Arrow => Key::A,
            Tool::Crop => Key::C,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Tool::Select => Icon::Select,
            Tool::Text => Icon::Text,
            Tool::Pen => Icon::Pen,
            Tool::Highlighter => Icon::Highlighter,
            Tool::Rectangle => Icon::Rectangle,
            Tool::Ellipse => Icon::Ellipse,
            Tool::Arrow => Icon::Arrow,
            Tool::Crop => Icon::Crop,
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Tool::Select => "Click to select, drag to move (snaps to other snips; hold Alt to disable). Ctrl+click adds to the selection; drag on empty canvas to box-select. Double-click text to edit it.",
            Tool::Text => "Click to place a text box, or click existing text to edit it. Press Esc or click outside to finish.",
            Tool::Pen => "Drag to draw.",
            Tool::Highlighter => "Drag to highlight.",
            Tool::Rectangle | Tool::Ellipse => "Drag to draw. Hold Shift for a square / circle.",
            Tool::Arrow => "Drag from tail to tip. Hold Shift to snap to 45°.",
            Tool::Crop => "Click a snip, then drag its handles to crop. Cropping never deletes pixels. Enter or Esc to finish.",
        }
    }
}

pub struct ToolSettings {
    pub pen_color: Color32,
    pub pen_width: f32,
    pub highlighter_color: Color32,
    pub highlighter_width: f32,
    pub shape_color: Color32,
    pub shape_width: f32,
    pub text_color: Color32,
    pub text_size: f32,
    pub text_background: Color32,
    pub text_bold: bool,
    pub text_font: FontChoice,
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            pen_color: Color32::from_rgb(232, 17, 35),
            pen_width: 4.0,
            highlighter_color: Color32::from_rgba_unmultiplied(255, 230, 0, 110),
            highlighter_width: 18.0,
            shape_color: Color32::from_rgb(232, 17, 35),
            shape_width: 4.0,
            text_color: Color32::from_rgb(232, 17, 35),
            text_size: 28.0,
            text_background: Color32::TRANSPARENT,
            text_bold: true,
            text_font: FontChoice::SegoeUi,
        }
    }
}

pub const PALETTE: [Color32; 9] = [
    Color32::from_rgb(232, 17, 35),
    Color32::from_rgb(255, 140, 0),
    Color32::from_rgb(255, 230, 0),
    Color32::from_rgb(16, 137, 62),
    Color32::from_rgb(0, 120, 212),
    Color32::from_rgb(136, 23, 152),
    Color32::from_rgb(0, 0, 0),
    Color32::from_rgb(128, 128, 128),
    Color32::from_rgb(255, 255, 255),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportBackground {
    White,
    Transparent,
}

#[derive(Clone, Debug)]
enum PendingAction {
    NewCanvas,
    Open(PathBuf),
    Exit,
}

pub struct TextEditState {
    pub id: LayerId,
    pub original: String,
    pub was_new: bool,
    pub request_focus: bool,
}

pub struct SnipiApp {
    pub(crate) doc: Document,
    pub(crate) history: History,
    pub(crate) selection: Vec<LayerId>,
    pub(crate) tool: Tool,
    pub(crate) settings: ToolSettings,
    pub(crate) view: View,
    pub(crate) canvas_rect: Rect,
    pub(crate) interaction: Interaction,
    pub(crate) editing: Option<TextEditState>,
    pub(crate) crop_target: Option<LayerId>,
    pub(crate) textures: TextureCache,
    pub(crate) snap_guides: Vec<[Pos2; 2]>,
    pub(crate) hover_canvas_pos: Option<Pos2>,
    pub(crate) export_background: ExportBackground,
    pub(crate) pending_reveal: Option<Rect>,

    snip: SnipLauncher,
    snip_rx: Receiver<SnipOutcome>,
    snip_settings: SnipSettings,
    hotkey_status: Arc<AtomicU8>,

    saved_doc: Document,
    project_path: Option<PathBuf>,
    window_title: String,
    status: Option<(String, f64)>,
    stitch_gap: f32,
    pending_panel_snapshot: Option<Document>,
    confirm: Option<PendingAction>,
    allow_close: bool,
    startup_files: Vec<PathBuf>,

    /// Main window handle (for hiding to / restoring from the tray).
    hwnd: Option<isize>,
    tray: Option<Tray>,
    tray_rx: Receiver<TrayCommand>,
    /// Shared with the tray thread so its Exit knows whether to ask about saving.
    dirty_flag: Arc<std::sync::atomic::AtomicBool>,
    /// Started with `--background`: hide the window as soon as eframe has shown it.
    start_hidden: bool,
    tray_hint_shown: bool,
}

impl SnipiApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_files: Vec<PathBuf>, start_hidden: bool) -> Self {
        let ctx = cc.egui_ctx.clone();
        text_render::library().install(&ctx);
        apply_style(&ctx);

        let hwnd = main_window_handle(cc);
        let (tx, rx) = channel();
        let snip_settings = SnipSettings { mode: SnipMode::Rectangle, delay_secs: 0 };
        let snip = SnipLauncher::new(hwnd, ctx.clone(), tx, snip_settings);
        let hotkey_status = hotkey::spawn(snip.clone());
        let (tray_tx, tray_rx) = channel();
        let dirty_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tray = Tray::spawn(hwnd, ctx.clone(), snip.clone(), tray_tx, dirty_flag.clone());

        Self {
            doc: Document::default(),
            history: History::default(),
            selection: Vec::new(),
            tool: Tool::Select,
            settings: ToolSettings::default(),
            view: View::default(),
            canvas_rect: Rect::NOTHING,
            interaction: Interaction::None,
            editing: None,
            crop_target: None,
            textures: TextureCache::default(),
            snap_guides: Vec::new(),
            hover_canvas_pos: None,
            export_background: ExportBackground::White,
            pending_reveal: None,
            snip,
            snip_rx: rx,
            snip_settings,
            hotkey_status,
            saved_doc: Document::default(),
            project_path: None,
            window_title: String::new(),
            status: None,
            stitch_gap: 0.0,
            pending_panel_snapshot: None,
            confirm: None,
            allow_close: false,
            startup_files,
            hwnd,
            start_hidden: start_hidden && tray.is_some(),
            tray,
            tray_rx,
            dirty_flag,
            tray_hint_shown: start_hidden,
        }
    }

    // ---------------------------------------------------------------- status

    pub(crate) fn set_status(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        let now = ctx.input(|i| i.time);
        self.status = Some((msg.into(), now));
    }

    fn is_dirty(&self) -> bool {
        self.doc != self.saved_doc
    }

    // ---------------------------------------------------------------- snipping

    fn start_snip(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        *self.snip.settings.lock().unwrap_or_else(|e| e.into_inner()) = self.snip_settings;
        if !self.snip.launch() {
            self.set_status(ctx, "A snip is already in progress.");
        }
    }

    fn poll_snips(&mut self, ctx: &egui::Context) {
        while let Ok(outcome) = self.snip_rx.try_recv() {
            match outcome {
                SnipOutcome::Captured(img) => {
                    let (w, h) = img.dimensions();
                    self.add_image(img, None);
                    self.set_status(ctx, format!("Snip added ({w} × {h} px). Arrange it on the canvas, annotate, then copy or export."));
                }
                SnipOutcome::Cancelled => self.set_status(ctx, "Snip cancelled."),
                SnipOutcome::Failed(e) => self.set_status(ctx, format!("Snip failed: {e}")),
            }
        }
    }

    /// Add a picture as a new snip layer (below existing content unless `at` is given).
    pub(crate) fn add_image(&mut self, img: RgbaImage, at: Option<Pos2>) -> LayerId {
        self.finish_text_edit();
        self.history.checkpoint(&self.doc);
        let pos = at.unwrap_or_else(|| self.doc.next_snip_position());
        let id = self.doc.add(LayerKind::Image(ImageLayer::new(Arc::new(img), pos)));
        self.selection = vec![id];
        if let Some(b) = self.doc.get(id).map(|l| l.bounds()) {
            self.pending_reveal = Some(b);
        }
        if matches!(self.tool, Tool::Crop) {
            self.tool = Tool::Select;
        }
        id
    }

    // ---------------------------------------------------------------- editing helpers

    pub(crate) fn start_text_edit(&mut self, id: LayerId, was_new: bool) {
        if self.editing.as_ref().is_some_and(|e| e.id == id) {
            return;
        }
        self.finish_text_edit();
        let Some(LayerKind::Text(t)) = self.doc.get(id).map(|l| &l.kind) else { return };
        let original = t.text.clone();
        if !was_new {
            self.history.checkpoint(&self.doc);
        }
        self.editing = Some(TextEditState { id, original, was_new, request_focus: true });
        self.selection = vec![id];
    }

    pub(crate) fn finish_text_edit(&mut self) {
        let Some(edit) = self.editing.take() else { return };
        let text = match self.doc.get(edit.id).map(|l| &l.kind) {
            Some(LayerKind::Text(t)) => t.text.clone(),
            _ => return,
        };
        if text.trim().is_empty() {
            self.doc.remove(&[edit.id]);
            self.selection.retain(|s| *s != edit.id);
            if edit.was_new {
                self.history.discard_last();
            }
        } else if !edit.was_new && text == edit.original {
            self.history.discard_last();
        }
    }

    pub(crate) fn new_text_layer(&self, pos: Pos2) -> TextLayer {
        TextLayer {
            pos,
            text: String::new(),
            size: self.settings.text_size,
            color: self.settings.text_color,
            background: self.settings.text_background,
            bold: self.settings.text_bold,
            font: self.settings.text_font,
        }
    }

    fn set_tool(&mut self, tool: Tool) {
        if tool == self.tool {
            return;
        }
        self.finish_text_edit();
        self.crop_target = None;
        self.tool = tool;
        if tool == Tool::Crop {
            // Crop the selected snip straight away, if there is exactly one.
            let images: Vec<_> = self
                .selection
                .iter()
                .copied()
                .filter(|id| self.doc.get(*id).is_some_and(|l| l.is_image()))
                .collect();
            if images.len() == 1 {
                self.crop_target = Some(images[0]);
            }
        }
    }

    fn select_all(&mut self) {
        self.finish_text_edit();
        self.selection = self.doc.layers.iter().filter(|l| l.visible).map(|l| l.id).collect();
    }

    fn delete_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.finish_text_edit();
        self.history.checkpoint(&self.doc);
        let ids = std::mem::take(&mut self.selection);
        self.doc.remove(&ids);
        if self.crop_target.is_some_and(|c| ids.contains(&c)) {
            self.crop_target = None;
        }
    }

    fn duplicate_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.finish_text_edit();
        self.history.checkpoint(&self.doc);
        self.selection = self.doc.duplicate(&self.selection, vec2(20.0, 20.0));
    }

    fn nudge(&mut self, d: Vec2) {
        if self.selection.is_empty() {
            return;
        }
        self.history.checkpoint(&self.doc);
        for id in self.selection.clone() {
            if let Some(l) = self.doc.get_mut(id) {
                l.translate(d);
            }
        }
    }

    fn undo(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        if self.history.undo(&mut self.doc) {
            self.after_history_change();
        } else {
            self.set_status(ctx, "Nothing to undo.");
        }
    }

    fn redo(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        if self.history.redo(&mut self.doc) {
            self.after_history_change();
        } else {
            self.set_status(ctx, "Nothing to redo.");
        }
    }

    fn after_history_change(&mut self) {
        self.selection.retain(|id| self.doc.contains(*id));
        if self.crop_target.is_some_and(|id| !self.doc.contains(id)) {
            self.crop_target = None;
        }
        self.interaction = Interaction::None;
    }

    fn stitch(&mut self, ctx: &egui::Context, dir: StitchDirection) {
        self.finish_text_edit();
        let before = self.doc.clone();
        if self.doc.stitch(&self.selection, dir, self.stitch_gap) {
            self.history.push(before);
            if let Some(b) = self.doc.content_bounds() {
                self.pending_reveal = Some(b);
            }
            self.set_status(ctx, "Snips stitched. Annotations on each snip moved with it.");
        } else {
            self.set_status(ctx, "Stitching needs at least two snips on the canvas.");
        }
    }

    pub(crate) fn apply_color_to_selection(&mut self, color: Color32) {
        let mut changed = false;
        for id in self.selection.clone() {
            if let Some(l) = self.doc.get_mut(id) {
                match &mut l.kind {
                    LayerKind::Text(t) => t.color = color,
                    LayerKind::Stroke(s) => {
                        s.color = if s.highlighter { with_alpha(color, s.color.a()) } else { color }
                    }
                    LayerKind::Shape(s) => s.color = color,
                    LayerKind::Image(_) => continue,
                }
                changed = true;
            }
        }
        let _ = changed;
    }

    // ---------------------------------------------------------------- clipboard / export

    fn export_options(&self) -> ExportOptions {
        ExportOptions {
            background: match self.export_background {
                ExportBackground::White => Some(Color32::WHITE),
                ExportBackground::Transparent => None,
            },
            padding: 0,
        }
    }

    /// What to flatten: the selection if there is one, otherwise everything.
    fn export_scope(&self) -> Option<Vec<LayerId>> {
        (!self.selection.is_empty()).then(|| self.selection.clone())
    }

    fn copy_image(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        let scope = self.export_scope();
        match export::render(&self.doc, scope.as_deref(), self.export_options()) {
            Ok(img) => {
                let (w, h) = img.dimensions();
                ctx.copy_image(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw()));
                let what = if scope.is_some() { "Selection" } else { "Canvas" };
                self.set_status(ctx, format!("{what} copied to the clipboard ({w} × {h} px)."));
            }
            Err(e) => self.set_status(ctx, e),
        }
    }

    fn export_image(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        let scope = self.export_scope();
        let img = match export::render(&self.doc, scope.as_deref(), self.export_options()) {
            Ok(img) => img,
            Err(e) => return self.set_status(ctx, e),
        };
        let stem = self
            .project_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Snipi export".to_owned());
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export image")
            .set_file_name(format!("{stem}.png"))
            .add_filter("PNG image", &["png"])
            .add_filter("JPEG image", &["jpg", "jpeg"])
            .add_filter("Bitmap image", &["bmp"])
            .save_file()
        else {
            return;
        };
        match save_image(&path, img) {
            Ok(()) => self.set_status(ctx, format!("Exported {}", path.display())),
            Err(e) => self.set_status(ctx, e),
        }
    }

    // ---------------------------------------------------------------- projects & files

    fn save_project(&mut self, ctx: &egui::Context, save_as: bool) -> bool {
        self.finish_text_edit();
        let path = match (&self.project_path, save_as) {
            (Some(p), false) => p.clone(),
            _ => {
                let Some(p) = rfd::FileDialog::new()
                    .set_title("Save Snipi project")
                    .set_file_name("Untitled.snipi")
                    .add_filter("Snipi project", &[project::EXTENSION])
                    .save_file()
                else {
                    return false;
                };
                p
            }
        };
        match project::save(&path, &self.doc) {
            Ok(()) => {
                self.saved_doc = self.doc.clone();
                self.set_status(ctx, format!("Saved {}", path.display()));
                self.project_path = Some(path);
                true
            }
            Err(e) => {
                self.set_status(ctx, e);
                false
            }
        }
    }

    fn open_dialog(&mut self, ctx: &egui::Context) {
        let Some(paths) = rfd::FileDialog::new()
            .set_title("Open project or images")
            .add_filter("Snipi projects and images", &["snipi", "png", "jpg", "jpeg", "bmp", "gif", "webp"])
            .add_filter("Snipi project", &["snipi"])
            .add_filter("Images", &["png", "jpg", "jpeg", "bmp", "gif", "webp"])
            .pick_files()
        else {
            return;
        };
        for p in paths {
            self.request_open(ctx, p);
        }
    }

    /// Open a project (replacing the canvas, after confirmation if unsaved) or add an image.
    fn request_open(&mut self, ctx: &egui::Context, path: PathBuf) {
        if is_project(&path) {
            if self.is_dirty() {
                self.confirm = Some(PendingAction::Open(path));
            } else {
                self.open_project(ctx, &path);
            }
        } else {
            self.import_image(ctx, &path);
        }
    }

    fn open_project(&mut self, ctx: &egui::Context, path: &Path) {
        match project::load(path) {
            Ok(doc) => {
                self.finish_text_edit();
                self.doc = doc;
                self.saved_doc = self.doc.clone();
                self.history.clear();
                self.selection.clear();
                self.crop_target = None;
                self.project_path = Some(path.to_path_buf());
                self.pending_reveal = self.doc.content_bounds();
                self.set_status(ctx, format!("Opened {}", path.display()));
            }
            Err(e) => self.set_status(ctx, e),
        }
    }

    fn import_image(&mut self, ctx: &egui::Context, path: &Path) {
        match image::open(path) {
            Ok(img) => {
                self.add_image(img.to_rgba8(), None);
                self.set_status(ctx, format!("Added {}", path.display()));
            }
            Err(e) => self.set_status(ctx, format!("Could not open {}: {e}", path.display())),
        }
    }

    fn new_canvas(&mut self) {
        self.finish_text_edit();
        self.doc = Document::default();
        self.saved_doc = Document::default();
        self.history.clear();
        self.selection.clear();
        self.crop_target = None;
        self.project_path = None;
        self.view = View::default();
    }

    /// Quit for real (File > Exit, tray > Exit), offering to save first.
    fn request_exit(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        if self.is_dirty() {
            self.show_window(ctx);
            self.confirm = Some(PendingAction::Exit);
        } else {
            self.quit(ctx);
        }
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.allow_close = true;
        self.tray = None; // removes the tray icon
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        // A hidden window may not process the close command; make sure we really exit.
        if self.hwnd.is_some_and(|h| !window_visible(h)) {
            std::process::exit(0);
        }
    }

    fn hide_window(&self) {
        #[cfg(windows)]
        if let Some(h) = self.hwnd {
            use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
            unsafe { ShowWindow(h as _, SW_HIDE) };
        }
    }

    fn show_window(&self, ctx: &egui::Context) {
        #[cfg(windows)]
        if let Some(h) = self.hwnd {
            use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW};
            unsafe {
                ShowWindow(h as _, if IsIconic(h as _) != 0 { SW_RESTORE } else { SW_SHOW });
                SetForegroundWindow(h as _);
            }
        }
        ctx.request_repaint();
    }

    fn run_pending(&mut self, ctx: &egui::Context, action: PendingAction) {
        match action {
            PendingAction::NewCanvas => self.new_canvas(),
            PendingAction::Open(p) => self.open_project(ctx, &p),
            PendingAction::Exit => self.quit(ctx),
        }
    }

    // ---------------------------------------------------------------- input

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = |k| KeyboardShortcut::new(Modifiers::COMMAND, k);
        let cmd_shift = |k| KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, k);
        let pressed = |s: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&s));

        // These work even while typing in a text box.
        if pressed(cmd(Key::N)) {
            self.start_snip(ctx);
        }
        if pressed(cmd_shift(Key::S)) {
            self.save_project(ctx, true);
        }
        if pressed(cmd(Key::S)) {
            self.save_project(ctx, false);
        }
        if pressed(cmd(Key::O)) {
            self.open_dialog(ctx);
        }
        if pressed(cmd(Key::E)) {
            self.export_image(ctx);
        }

        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if pressed(cmd_shift(Key::Z)) || pressed(cmd(Key::Y)) {
            self.redo(ctx);
        }
        if pressed(cmd(Key::Z)) {
            self.undo(ctx);
        }
        if pressed(cmd(Key::A)) {
            self.select_all();
        }
        if pressed(cmd(Key::D)) {
            self.duplicate_selection();
        }
        if pressed(cmd(Key::Num0)) {
            self.zoom_to_fit_content();
        }
        if pressed(cmd(Key::Num1)) {
            self.zoom_actual_pixels(ctx);
        }
        if pressed(cmd(Key::Plus)) || pressed(cmd(Key::Equals)) {
            self.zoom_step(1.25);
        }
        if pressed(cmd(Key::Minus)) {
            self.zoom_step(0.8);
        }

        let events = ctx.input(|i| i.events.clone());
        for e in events {
            match e {
                egui::Event::Copy => self.copy_image(ctx),
                egui::Event::Cut => {
                    if !self.selection.is_empty() {
                        self.copy_image(ctx);
                        self.delete_selection();
                    }
                }
                egui::Event::PasteImage(img) => {
                    let [w, h] = img.resolution();
                    let raw: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                    if let Some(rgba) = RgbaImage::from_raw(w as u32, h as u32, raw) {
                        self.add_image(rgba, None);
                        self.set_status(ctx, format!("Pasted image ({w} × {h} px)."));
                    }
                }
                egui::Event::Paste(text) => {
                    let pos = self.view_center_canvas();
                    self.history.checkpoint(&self.doc);
                    let mut t = self.new_text_layer(pos);
                    t.text = text;
                    let id = self.doc.add(LayerKind::Text(t));
                    self.selection = vec![id];
                }
                _ => {}
            }
        }

        let (delete, escape, enter) = ctx.input(|i| {
            (
                i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Enter),
            )
        });
        if delete {
            self.delete_selection();
        }
        if escape {
            if self.crop_target.is_some() {
                self.crop_target = None;
                self.tool = Tool::Select;
            } else if !matches!(self.interaction, Interaction::None) {
                self.interaction = Interaction::None;
            } else {
                self.selection.clear();
            }
        }
        if enter {
            if self.crop_target.is_some() {
                self.crop_target = None;
                self.tool = Tool::Select;
            } else if let [id] = self.selection[..] {
                if matches!(self.doc.get(id).map(|l| &l.kind), Some(LayerKind::Text(_))) {
                    self.start_text_edit(id, false);
                }
            }
        }

        let modifiers = ctx.input(|i| i.modifiers);
        if modifiers.is_none() || modifiers.shift_only() {
            let step = if modifiers.shift { 10.0 } else { 1.0 };
            let nudge = ctx.input(|i| {
                let mut d = Vec2::ZERO;
                if i.key_pressed(Key::ArrowLeft) { d.x -= step; }
                if i.key_pressed(Key::ArrowRight) { d.x += step; }
                if i.key_pressed(Key::ArrowUp) { d.y -= step; }
                if i.key_pressed(Key::ArrowDown) { d.y += step; }
                d
            });
            if nudge != Vec2::ZERO {
                self.nudge(nudge);
            }
        }
        if modifiers.is_none() && !ctx.input(|i| i.key_down(Key::Space)) {
            for tool in Tool::ALL {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, tool.key())) {
                    self.set_tool(tool);
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for f in dropped {
            let path = f.path().to_path_buf();
            if !path.as_os_str().is_empty() {
                self.request_open(ctx, path);
            } else if let Ok(bytes) = f.bytes() {
                if let Ok(img) = image::load_from_memory(&bytes) {
                    self.add_image(img.to_rgba8(), None);
                }
            }
        }
    }

    // ---------------------------------------------------------------- UI: menus & toolbar

    fn menu_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if menu_item(ui, "New snip", "Ctrl+N") {
                    self.start_snip(&ctx);
                }
                if menu_item(ui, "New canvas", "") {
                    if self.is_dirty() {
                        self.confirm = Some(PendingAction::NewCanvas);
                    } else {
                        self.new_canvas();
                    }
                }
                ui.separator();
                if menu_item(ui, "Open project or images…", "Ctrl+O") {
                    self.open_dialog(&ctx);
                }
                if menu_item(ui, "Save project", "Ctrl+S") {
                    self.save_project(&ctx, false);
                }
                if menu_item(ui, "Save project as…", "Ctrl+Shift+S") {
                    self.save_project(&ctx, true);
                }
                ui.separator();
                if menu_item(ui, "Export image…", "Ctrl+E") {
                    self.export_image(&ctx);
                }
                if menu_item(ui, "Copy image", "Ctrl+C") {
                    self.copy_image(&ctx);
                }
                ui.menu_button("Export background", |ui| {
                    ui.radio_value(&mut self.export_background, ExportBackground::White, "White");
                    ui.radio_value(&mut self.export_background, ExportBackground::Transparent, "Transparent (PNG)");
                });
                ui.separator();
                let mut autostart = crate::autostart::is_enabled();
                if ui
                    .checkbox(&mut autostart, "Start with Windows (in the tray)")
                    .on_hover_text("Run Snipi in the background at sign-in so Print Screen always works")
                    .changed()
                {
                    match crate::autostart::set_enabled(autostart) {
                        Ok(()) if autostart => self.set_status(&ctx, "Snipi will start with Windows, in the tray."),
                        Ok(()) => self.set_status(&ctx, "Snipi will no longer start with Windows."),
                        Err(e) => self.set_status(&ctx, e),
                    }
                }
                ui.separator();
                if menu_item(ui, "Exit", "") {
                    self.request_exit(&ctx);
                }
            });
            ui.menu_button("Edit", |ui| {
                if menu_item_enabled(ui, self.history.can_undo(), "Undo", "Ctrl+Z") {
                    self.undo(&ctx);
                }
                if menu_item_enabled(ui, self.history.can_redo(), "Redo", "Ctrl+Y") {
                    self.redo(&ctx);
                }
                ui.separator();
                if menu_item(ui, "Paste", "Ctrl+V") {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                }
                let has_sel = !self.selection.is_empty();
                if menu_item_enabled(ui, has_sel, "Duplicate", "Ctrl+D") {
                    self.duplicate_selection();
                }
                if menu_item_enabled(ui, has_sel, "Delete", "Del") {
                    self.delete_selection();
                }
                ui.separator();
                if menu_item(ui, "Select all", "Ctrl+A") {
                    self.select_all();
                }
            });
            ui.menu_button("Arrange", |ui| {
                if menu_item(ui, "Stitch snips vertically", "") {
                    self.stitch(&ctx, StitchDirection::Vertical);
                }
                if menu_item(ui, "Stitch snips horizontally", "") {
                    self.stitch(&ctx, StitchDirection::Horizontal);
                }
                ui.horizontal(|ui| {
                    ui.label("Gap");
                    ui.add(DragValue::new(&mut self.stitch_gap).range(0.0..=200.0).suffix(" px"));
                });
                ui.separator();
                let has_sel = !self.selection.is_empty();
                let sel = self.selection.clone();
                if menu_item_enabled(ui, has_sel, "Bring to front", "") {
                    self.history.checkpoint(&self.doc);
                    self.doc.bring_to_front(&sel);
                }
                if menu_item_enabled(ui, has_sel, "Bring forward", "") {
                    self.history.checkpoint(&self.doc);
                    self.doc.raise(&sel);
                }
                if menu_item_enabled(ui, has_sel, "Send backward", "") {
                    self.history.checkpoint(&self.doc);
                    self.doc.lower(&sel);
                }
                if menu_item_enabled(ui, has_sel, "Send to back", "") {
                    self.history.checkpoint(&self.doc);
                    self.doc.send_to_back(&sel);
                }
            });
            ui.menu_button("View", |ui| {
                if menu_item(ui, "Zoom to fit", "Ctrl+0") {
                    self.zoom_to_fit_content();
                }
                if menu_item(ui, "Actual pixels", "Ctrl+1") {
                    self.zoom_actual_pixels(&ctx);
                }
                if menu_item(ui, "Zoom in", "Ctrl++") {
                    self.zoom_step(1.25);
                }
                if menu_item(ui, "Zoom out", "Ctrl+-") {
                    self.zoom_step(0.8);
                }
            });
            ui.menu_button("Help", |ui| {
                ui.label(RichText::new("Snipi").strong());
                ui.label("Snip, annotate and stitch screenshots.");
                ui.separator();
                ui.label(RichText::new("Global hotkeys (work while Snipi is open)").strong());
                let status = self.hotkey_status.load(Ordering::SeqCst);
                for line in hotkey::describe(status) {
                    ui.label(line);
                }
                if status & hotkey::DONE != 0 && status & hotkey::PRINT_SCREEN_OK == 0 {
                    ui.label(
                        RichText::new(
                            "To use Print Screen: Windows Settings > Accessibility > Keyboard >\n\"Use the Print screen key to open screen capture\" = Off,\nthen restart Snipi.",
                        )
                        .weak(),
                    );
                }
                ui.separator();
                ui.label("Pan: Space+drag, middle-drag or scroll.");
                ui.label("Zoom: Ctrl+scroll.");
                ui.label("Tools: V T P H R E A C.");
            });
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let busy = self.snip.is_busy();
            let new_btn = ui
                .add_enabled(
                    !busy,
                    Button::new(RichText::new("+  New snip").color(Color32::WHITE).strong())
                        .fill(ACCENT)
                        .min_size(vec2(108.0, 32.0))
                        .corner_radius(CornerRadius::same(6)),
                )
                .on_hover_text(format!("Take a new snip (Ctrl+N, or {} from anywhere)", hotkey::HOTKEY_LABEL));
            if new_btn.clicked() {
                self.start_snip(&ctx);
            }
            ComboBox::from_id_salt("snip-mode")
                .width(110.0)
                .selected_text(self.snip_settings.mode.label())
                .show_ui(ui, |ui| {
                    for m in SnipMode::ALL {
                        ui.selectable_value(&mut self.snip_settings.mode, m, m.label());
                    }
                })
                .response
                .on_hover_text("Snipping mode");
            ComboBox::from_id_salt("snip-delay")
                .width(90.0)
                .selected_text(match self.snip_settings.delay_secs {
                    0 => "No delay".to_owned(),
                    s => format!("{s} s delay"),
                })
                .show_ui(ui, |ui| {
                    for d in [0u32, 3, 5, 10] {
                        let label = if d == 0 { "No delay".to_owned() } else { format!("{d} seconds") };
                        ui.selectable_value(&mut self.snip_settings.delay_secs, d, label);
                    }
                })
                .response
                .on_hover_text("Wait before snipping (to open menus or tooltips first)");
            *self.snip.settings.lock().unwrap_or_else(|e| e.into_inner()) = self.snip_settings;

            ui.separator();
            for tool in Tool::ALL {
                let tip = format!("{} ({})", tool.label(), tool.key().name());
                if icons::icon_button(ui, tool.icon(), self.tool == tool, &tip).clicked() {
                    self.set_tool(tool);
                }
            }
            ui.separator();

            // Colour for the active tool; also recolours selected annotations.
            let current = self.current_color();
            for c in PALETTE {
                let selected = same_rgb(current, c);
                if icons::swatch(ui, c, selected).clicked() {
                    self.pick_color(c);
                }
            }
            let mut custom = current;
            if ui.color_edit_button_srgba(&mut custom).on_hover_text("Custom colour").changed() {
                self.pick_color(custom);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Export…").on_hover_text("Save as PNG / JPEG / BMP (Ctrl+E)").clicked() {
                    self.export_image(&ctx);
                }
                if ui.button("Copy").on_hover_text("Copy the selection, or the whole canvas, as an image (Ctrl+C)").clicked() {
                    self.copy_image(&ctx);
                }
                ui.separator();
                if ui.button("Fit").on_hover_text("Zoom to fit (Ctrl+0)").clicked() {
                    self.zoom_to_fit_content();
                }
                ui.label(format!("{:.0}%", self.zoom_percent(&ctx)));
                if icons::icon_button(ui, Icon::Redo, false, "Redo (Ctrl+Y)").clicked() {
                    self.redo(&ctx);
                }
                if icons::icon_button(ui, Icon::Undo, false, "Undo (Ctrl+Z)").clicked() {
                    self.undo(&ctx);
                }
            });
        });
    }

    fn current_color(&self) -> Color32 {
        let s = &self.settings;
        match self.tool {
            Tool::Pen => s.pen_color,
            Tool::Highlighter => with_alpha(s.highlighter_color, 255),
            Tool::Text => s.text_color,
            Tool::Rectangle | Tool::Ellipse | Tool::Arrow => s.shape_color,
            Tool::Select | Tool::Crop => {
                // Show the colour of the selected annotation, if any.
                self.selection
                    .first()
                    .and_then(|id| self.doc.get(*id))
                    .and_then(|l| match &l.kind {
                        LayerKind::Text(t) => Some(t.color),
                        LayerKind::Stroke(st) => Some(with_alpha(st.color, 255)),
                        LayerKind::Shape(sh) => Some(sh.color),
                        LayerKind::Image(_) => None,
                    })
                    .unwrap_or(s.pen_color)
            }
        }
    }

    fn pick_color(&mut self, c: Color32) {
        let s = &mut self.settings;
        match self.tool {
            Tool::Pen => s.pen_color = c,
            Tool::Highlighter => s.highlighter_color = with_alpha(c, s.highlighter_color.a()),
            Tool::Text => s.text_color = c,
            Tool::Rectangle | Tool::Ellipse | Tool::Arrow => s.shape_color = c,
            Tool::Select | Tool::Crop => {
                s.pen_color = c;
                s.shape_color = c;
                s.text_color = c;
            }
        }
        self.apply_color_to_selection(c);
    }

    // ---------------------------------------------------------------- UI: side panel

    fn side_panel(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(6.0);
            self.properties_ui(ui);
            ui.add_space(10.0);
            ui.separator();
            self.layers_ui(ui);
        });
    }

    fn properties_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let single = match self.selection[..] {
            [id] => Some(id),
            _ => None,
        };
        if self.selection.len() > 1 {
            ui.heading(format!("{} layers selected", self.selection.len()));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Stitch ↓").on_hover_text("Stack the selected snips vertically").clicked() {
                    self.stitch(&ctx, StitchDirection::Vertical);
                }
                if ui.button("Stitch →").on_hover_text("Line the selected snips up horizontally").clicked() {
                    self.stitch(&ctx, StitchDirection::Horizontal);
                }
                if ui.button("Duplicate").clicked() {
                    self.duplicate_selection();
                }
                if ui.button("Delete").clicked() {
                    self.delete_selection();
                }
            });
            return;
        }
        let Some(id) = single else {
            self.tool_settings_ui(ui);
            return;
        };
        let editing_this = self.editing.as_ref().is_some_and(|e| e.id == id);
        let mut start_crop = false;
        let mut start_edit = false;
        let Some(layer) = self.doc.get_mut(id) else { return };
        ui.horizontal(|ui| {
            ui.heading(layer.kind_label());
            ui.add(egui::TextEdit::singleline(&mut layer.name).desired_width(f32::INFINITY));
        });
        ui.checkbox(&mut layer.visible, "Visible");
        ui.add_space(4.0);
        egui::Grid::new("props").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            match &mut layer.kind {
                LayerKind::Image(img) => {
                    ui.label("Position");
                    ui.horizontal(|ui| {
                        ui.add(DragValue::new(&mut img.pos.x).prefix("x ").speed(1.0));
                        ui.add(DragValue::new(&mut img.pos.y).prefix("y ").speed(1.0));
                    });
                    ui.end_row();
                    ui.label("Scale");
                    let mut pct = img.scale * 100.0;
                    if ui.add(Slider::new(&mut pct, 5.0..=400.0).suffix("%").logarithmic(true)).changed() {
                        img.scale = (pct / 100.0).max(0.01);
                    }
                    ui.end_row();
                    ui.label("Source");
                    ui.label(format!("{} × {} px", img.image.width(), img.image.height()));
                    ui.end_row();
                    ui.label("Visible area");
                    ui.label(format!("{} × {} px", img.crop.w, img.crop.h));
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        if ui.button("Crop…").clicked() {
                            start_crop = true;
                        }
                        let full = img.crop.is_full(img.image.width(), img.image.height());
                        if ui.add_enabled(!full, Button::new("Reset crop")).clicked() {
                            let (w, h) = img.image.dimensions();
                            img.set_crop_keep_content(crate::model::CropRect::full(w, h));
                        }
                        if ui.add_enabled(img.scale != 1.0, Button::new("100%")).clicked() {
                            img.scale = 1.0;
                        }
                    });
                    ui.end_row();
                }
                LayerKind::Text(t) => {
                    ui.label("Text");
                    if editing_this {
                        ui.label(RichText::new("Editing on canvas…").italics());
                    } else {
                        ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(2).desired_width(f32::INFINITY));
                    }
                    ui.end_row();
                    ui.label("Font");
                    font_combo(ui, &mut t.font);
                    ui.end_row();
                    ui.label("Size");
                    ui.add(DragValue::new(&mut t.size).range(6.0..=400.0).speed(0.5).suffix(" px"));
                    ui.end_row();
                    ui.label("Bold");
                    ui.checkbox(&mut t.bold, "");
                    ui.end_row();
                    ui.label("Colour");
                    ui.color_edit_button_srgba(&mut t.color);
                    ui.end_row();
                    ui.label("Background");
                    background_editor(ui, &mut t.background);
                    ui.end_row();
                    ui.label("");
                    if !editing_this && ui.button("Edit on canvas").clicked() {
                        start_edit = true;
                    }
                    ui.end_row();
                }
                LayerKind::Stroke(s) => {
                    ui.label("Colour");
                    ui.color_edit_button_srgba(&mut s.color);
                    ui.end_row();
                    ui.label("Width");
                    ui.add(Slider::new(&mut s.width, 1.0..=60.0).suffix(" px"));
                    ui.end_row();
                }
                LayerKind::Shape(s) => {
                    ui.label("Shape");
                    ComboBox::from_id_salt("shape-kind").selected_text(s.kind.label()).show_ui(ui, |ui| {
                        for k in [crate::model::ShapeKind::Rectangle, crate::model::ShapeKind::Ellipse, crate::model::ShapeKind::Arrow] {
                            ui.selectable_value(&mut s.kind, k, k.label());
                        }
                    });
                    ui.end_row();
                    ui.label("Colour");
                    ui.color_edit_button_srgba(&mut s.color);
                    ui.end_row();
                    ui.label("Width");
                    ui.add(Slider::new(&mut s.width, 1.0..=40.0).suffix(" px"));
                    ui.end_row();
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Duplicate").clicked() {
                self.duplicate_selection();
            }
            if ui.button("Delete").clicked() {
                self.delete_selection();
            }
        });
        if start_crop {
            self.set_tool(Tool::Crop);
            self.crop_target = Some(id);
        }
        if start_edit {
            self.start_text_edit(id, false);
        }
    }

    fn tool_settings_ui(&mut self, ui: &mut Ui) {
        ui.heading(self.tool.label());
        ui.add_space(2.0);
        ui.label(RichText::new(self.tool.hint()).weak());
        ui.add_space(6.0);
        let s = &mut self.settings;
        egui::Grid::new("tool-settings").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| match self.tool {
            Tool::Pen => {
                ui.label("Colour");
                ui.color_edit_button_srgba(&mut s.pen_color);
                ui.end_row();
                ui.label("Width");
                ui.add(Slider::new(&mut s.pen_width, 1.0..=40.0).suffix(" px"));
                ui.end_row();
            }
            Tool::Highlighter => {
                ui.label("Colour");
                ui.color_edit_button_srgba(&mut s.highlighter_color);
                ui.end_row();
                ui.label("Width");
                ui.add(Slider::new(&mut s.highlighter_width, 4.0..=60.0).suffix(" px"));
                ui.end_row();
            }
            Tool::Rectangle | Tool::Ellipse | Tool::Arrow => {
                ui.label("Colour");
                ui.color_edit_button_srgba(&mut s.shape_color);
                ui.end_row();
                ui.label("Width");
                ui.add(Slider::new(&mut s.shape_width, 1.0..=30.0).suffix(" px"));
                ui.end_row();
            }
            Tool::Text => {
                ui.label("Font");
                font_combo(ui, &mut s.text_font);
                ui.end_row();
                ui.label("Size");
                ui.add(DragValue::new(&mut s.text_size).range(6.0..=400.0).speed(0.5).suffix(" px"));
                ui.end_row();
                ui.label("Bold");
                ui.checkbox(&mut s.text_bold, "");
                ui.end_row();
                ui.label("Colour");
                ui.color_edit_button_srgba(&mut s.text_color);
                ui.end_row();
                ui.label("Background");
                background_editor(ui, &mut s.text_background);
                ui.end_row();
            }
            Tool::Select | Tool::Crop => {
                ui.label("Canvas");
                match self.doc.content_bounds() {
                    Some(b) => ui.label(format!("{:.0} × {:.0} px", b.width(), b.height())),
                    None => ui.label("empty"),
                };
                ui.end_row();
                ui.label("Export background");
                ComboBox::from_id_salt("export-bg")
                    .selected_text(match self.export_background {
                        ExportBackground::White => "White",
                        ExportBackground::Transparent => "Transparent",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.export_background, ExportBackground::White, "White");
                        ui.selectable_value(&mut self.export_background, ExportBackground::Transparent, "Transparent");
                    });
                ui.end_row();
                ui.label("Stitch gap");
                ui.add(DragValue::new(&mut self.stitch_gap).range(0.0..=200.0).suffix(" px"));
                ui.end_row();
            }
        });
        if matches!(self.tool, Tool::Select | Tool::Crop) && self.doc.layers.iter().filter(|l| l.is_image()).count() >= 2 {
            let ctx = ui.ctx().clone();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Stitch all ↓").clicked() {
                    self.stitch(&ctx, StitchDirection::Vertical);
                }
                if ui.button("Stitch all →").clicked() {
                    self.stitch(&ctx, StitchDirection::Horizontal);
                }
            });
        }
    }

    fn layers_ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading("Layers");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let has_sel = !self.selection.is_empty();
                let sel = self.selection.clone();
                if ui.add_enabled(has_sel, Button::new("▼")).on_hover_text("Send backward").clicked() {
                    self.history.checkpoint(&self.doc);
                    self.doc.lower(&sel);
                }
                if ui.add_enabled(has_sel, Button::new("▲")).on_hover_text("Bring forward").clicked() {
                    self.history.checkpoint(&self.doc);
                    self.doc.raise(&sel);
                }
            });
        });
        if self.doc.is_empty() {
            ui.label(RichText::new("No layers yet. Take a snip, paste or drop an image.").weak());
            return;
        }
        let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.shift);
        let mut clicked: Option<LayerId> = None;
        let mut double_clicked: Option<LayerId> = None;
        for layer in self.doc.layers.iter_mut().rev() {
            let selected = self.selection.contains(&layer.id);
            ui.horizontal(|ui| {
                ui.checkbox(&mut layer.visible, "").on_hover_text("Show / hide");
                let (tag, name) = (layer.kind_label(), layer.name.clone());
                let text = RichText::new(name).color(if layer.visible {
                    ui.visuals().text_color()
                } else {
                    ui.visuals().weak_text_color()
                });
                let r = ui.add(
                    Button::selectable(selected, text)
                        .right_text(RichText::new(tag).small().weak())
                        .min_size(vec2(ui.available_width(), 22.0)),
                );
                if r.clicked() {
                    clicked = Some(layer.id);
                }
                if r.double_clicked() {
                    double_clicked = Some(layer.id);
                }
            });
        }
        if let Some(id) = clicked {
            self.finish_text_edit();
            if ctrl {
                if let Some(i) = self.selection.iter().position(|s| *s == id) {
                    self.selection.remove(i);
                } else {
                    self.selection.push(id);
                }
            } else {
                self.selection = vec![id];
            }
        }
        if let Some(id) = double_clicked {
            if let Some(b) = self.doc.get(id).map(|l| l.bounds()) {
                self.pending_reveal = Some(b);
            }
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        ui.horizontal(|ui| {
            let msg = match &self.status {
                Some((m, t)) if now - t < 6.0 => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(500));
                    RichText::new(m.clone())
                }
                _ => RichText::new(self.tool.hint()).weak(),
            };
            ui.add(egui::Label::new(msg).truncate());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(p) = self.hover_canvas_pos {
                    ui.label(RichText::new(format!("{:.0}, {:.0}", p.x, p.y)).monospace().weak());
                }
                if let Some(b) = self.doc.content_bounds() {
                    ui.label(RichText::new(format!("Canvas {:.0} × {:.0}", b.width(), b.height())).weak());
                }
                if self.is_dirty() {
                    ui.label(RichText::new("● unsaved").weak());
                }
            });
        });
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm.clone() else { return };
        let what = match &action {
            PendingAction::NewCanvas => "starting a new canvas",
            PendingAction::Open(_) => "opening another project",
            PendingAction::Exit => "closing Snipi",
        };
        let mut choice: Option<u8> = None;
        egui::Modal::new(egui::Id::unique("confirm-unsaved")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading("Save changes?");
            ui.add_space(6.0);
            ui.label(format!("Your canvas has unsaved changes. Save them as a Snipi project before {what}?"));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(Button::new(RichText::new("Save").color(Color32::WHITE)).fill(ACCENT)).clicked() {
                    choice = Some(0);
                }
                if ui.button("Don't save").clicked() {
                    choice = Some(1);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(2);
                }
            });
        });
        match choice {
            Some(0) => {
                self.confirm = None;
                if self.save_project(ctx, false) {
                    self.run_pending(ctx, action);
                }
            }
            Some(1) => {
                self.confirm = None;
                self.run_pending(ctx, action);
            }
            Some(2) => self.confirm = None,
            _ => {}
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = self
            .project_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_owned());
        let title = format!("{}{name} - Snipi", if self.is_dirty() { "● " } else { "" });
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }
}

impl eframe::App for SnipiApp {
    /// Runs every pass, including while the window is hidden in the tray.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(cmd) = self.tray_rx.try_recv() {
            match cmd {
                TrayCommand::Exit => self.request_exit(ctx),
                TrayCommand::OpenFiles(files) => self.startup_files.extend(files),
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        for path in std::mem::take(&mut self.startup_files) {
            self.request_open(&ctx, path);
        }
        self.poll_snips(&ctx);
        self.handle_dropped_files(&ctx);

        if self.start_hidden {
            // eframe shows the window after its first frame (which may run several
            // passes), so hide it from the second real frame on.
            if ctx.cumulative_frame_nr() >= 1 {
                self.start_hidden = false;
                self.hide_window();
            } else {
                ctx.request_repaint();
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.tray.is_some() {
                // The close button hides to the tray, so the hotkeys keep working.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.finish_text_edit();
                self.hide_window();
                if !self.tray_hint_shown {
                    self.tray_hint_shown = true;
                    if let Some(t) = &self.tray {
                        t.notify("Snipi is still running", "Press PrtScn to snip. Right-click the tray icon to exit.");
                    }
                }
            } else if self.is_dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some(PendingAction::Exit);
            }
        }

        if self.confirm.is_none() {
            self.handle_shortcuts(&ctx);
        }

        // Changes made through panels/toolbar are coalesced into one undo step per gesture.
        let before = self.doc.clone();

        let bar_frame = Frame::new().fill(ui.visuals().panel_fill).inner_margin(Margin::symmetric(8, 4));
        Panel::top("menu").frame(bar_frame).show(ui, |ui| self.menu_bar(ui));
        Panel::top("toolbar")
            .frame(Frame::new().fill(ui.visuals().panel_fill).inner_margin(Margin::symmetric(10, 6)))
            .show(ui, |ui| self.toolbar(ui));
        Panel::bottom("status")
            .frame(Frame::new().fill(ui.visuals().panel_fill).inner_margin(Margin::symmetric(10, 4)))
            .show(ui, |ui| self.status_bar(ui));
        Panel::right("side")
            .resizable(true)
            .default_size(280.0)
            .size_range(220.0..=480.0)
            .frame(Frame::new().fill(ui.visuals().panel_fill).inner_margin(Margin::symmetric(12, 6)))
            .show(ui, |ui| self.side_panel(ui));

        if self.doc != before && self.pending_panel_snapshot.is_none() {
            self.pending_panel_snapshot = Some(before);
        }
        let gesture_active = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if !gesture_active {
            if let Some(snap) = self.pending_panel_snapshot.take() {
                if snap != self.doc {
                    self.history.push(snap);
                }
            }
        }

        egui::CentralPanel::no_frame().show(ui, |ui| self.canvas_ui(ui));

        self.confirm_dialog(&ctx);
        self.update_title(&ctx);
        self.dirty_flag.store(self.is_dirty(), Ordering::SeqCst);
    }
}

// -------------------------------------------------------------------- helpers

fn menu_item(ui: &mut Ui, label: &str, shortcut: &str) -> bool {
    menu_item_enabled(ui, true, label, shortcut)
}

fn menu_item_enabled(ui: &mut Ui, enabled: bool, label: &str, shortcut: &str) -> bool {
    let mut b = Button::new(label);
    if !shortcut.is_empty() {
        b = b.shortcut_text(shortcut);
    }
    let clicked = ui.add_enabled(enabled, b).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

fn font_combo(ui: &mut Ui, font: &mut FontChoice) {
    let lib = text_render::library();
    ComboBox::from_id_salt(ui.next_auto_id())
        .selected_text(font.label())
        .show_ui(ui, |ui| {
            for f in FontChoice::ALL {
                if lib.is_available(f) {
                    let text = RichText::new(f.label()).family(lib.egui_family(f, false));
                    ui.selectable_value(font, f, text);
                }
            }
        });
}

fn background_editor(ui: &mut Ui, bg: &mut Color32) {
    ui.horizontal(|ui| {
        let mut on = bg.a() > 0;
        if ui.checkbox(&mut on, "").changed() {
            *bg = if on { Color32::WHITE } else { Color32::TRANSPARENT };
        }
        if on {
            ui.color_edit_button_srgba(bg);
        } else {
            ui.label(RichText::new("none").weak());
        }
    });
}

fn with_alpha(c: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn same_rgb(a: Color32, b: Color32) -> bool {
    let a = a.to_srgba_unmultiplied();
    let b = b.to_srgba_unmultiplied();
    a[..3] == b[..3]
}

fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(project::EXTENSION))
}

fn save_image(path: &Path, img: RgbaImage) -> Result<(), String> {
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

fn window_visible(hwnd: isize) -> bool {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd as _) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        true
    }
}

fn main_window_handle(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

fn apply_style(ctx: &egui::Context) {
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            style.spacing.button_padding = vec2(10.0, 5.0);
            style.spacing.item_spacing = vec2(8.0, 6.0);
            style.spacing.interact_size.y = 26.0;
            let v = &mut style.visuals;
            v.selection.bg_fill = ACCENT;
            v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
            v.hyperlink_color = ACCENT;
            let r = CornerRadius::same(6);
            v.widgets.noninteractive.corner_radius = r;
            v.widgets.inactive.corner_radius = r;
            v.widgets.hovered.corner_radius = r;
            v.widgets.active.corner_radius = r;
            v.widgets.open.corner_radius = r;
            v.window_corner_radius = CornerRadius::same(8);
            v.menu_corner_radius = CornerRadius::same(8);
        });
    }
    let _ = Sense::hover();
}
