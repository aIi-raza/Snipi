//! Application shell: state, commands (snip, open, save, export, clipboard, undo) and
//! keyboard shortcuts. The floating interface is in `chrome.rs`, dialogs in `dialogs.rs`,
//! canvas drawing and mouse interaction in `canvas.rs`.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use egui::{vec2, Color32, Key, KeyboardShortcut, Modifiers, Pos2, Rect, Ui, Vec2};
use image::RgbaImage;

use crate::canvas::{Interaction, TextureCache, View};
use crate::dialogs::{OcrState, RecentState};
use crate::export::{self, ExportOptions};
use crate::history::History;
use crate::hotkey::{self, Hotkeys};
use crate::model::{
    Document, ImageLayer, LayerId, LayerKind, RedactLayer, ShapeKind, ShapeLayer, StepLayer, StitchDirection,
    StrokeLayer, TextLayer,
};
use crate::project;
use crate::settings::{self, Settings};
use crate::snip::{self, SnipLauncher, SnipOutcome};
use crate::text_render;
use crate::theme;
use crate::tools::Tool;
use crate::tray::{Tray, TrayCommand};

#[derive(Clone, Debug)]
pub(crate) enum PendingAction {
    NewCanvas,
    Open(PathBuf),
    Exit,
}

pub(crate) enum Dialog {
    Settings { recording: bool, clearing: bool },
    Recent(RecentState),
    Ocr(OcrState),
    Help,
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
    /// The UI's copy; other threads read `snip.settings`, refreshed by `sync_settings`.
    pub(crate) settings: Settings,
    settings_saved: Settings,
    pub(crate) view: View,
    pub(crate) canvas_rect: Rect,
    pub(crate) interaction: Interaction,
    pub(crate) editing: Option<TextEditState>,
    pub(crate) crop_target: Option<LayerId>,
    pub(crate) textures: TextureCache,
    pub(crate) snap_guides: Vec<[Pos2; 2]>,
    /// Where the options bar is, so that using it does not end text editing.
    pub(crate) options_rect: Rect,
    pub(crate) pending_reveal: Option<Rect>,

    pub(crate) snip: SnipLauncher,
    snip_rx: Receiver<SnipOutcome>,
    pub(crate) hotkeys: Hotkeys,

    saved_doc: Document,
    project_path: Option<PathBuf>,
    window_title: String,
    pub(crate) status: Option<(String, f64)>,
    pub(crate) pending_panel_snapshot: Option<Document>,
    pub(crate) confirm: Option<PendingAction>,
    pub(crate) dialog: Option<Dialog>,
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
        theme::install(&ctx);
        let settings = settings::load();
        ctx.set_theme(settings.theme.preference());

        let hwnd = main_window_handle(cc);
        let (tx, rx) = channel();
        let shared = Arc::new(std::sync::Mutex::new(settings.clone()));
        let snip = SnipLauncher::new(hwnd, ctx.clone(), tx, shared);
        let hotkeys = hotkey::spawn(snip.clone());
        let (tray_tx, tray_rx) = channel();
        let dirty_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tray = Tray::spawn(hwnd, ctx.clone(), snip.clone(), tray_tx, dirty_flag.clone());

        Self {
            doc: Document::default(),
            history: History::default(),
            selection: Vec::new(),
            tool: Tool::Select,
            settings_saved: settings.clone(),
            settings,
            view: View::default(),
            canvas_rect: Rect::NOTHING,
            interaction: Interaction::None,
            editing: None,
            crop_target: None,
            textures: TextureCache::default(),
            snap_guides: Vec::new(),
            options_rect: Rect::NOTHING,
            pending_reveal: None,
            snip,
            snip_rx: rx,
            hotkeys,
            saved_doc: Document::default(),
            project_path: None,
            window_title: String::new(),
            status: None,
            pending_panel_snapshot: None,
            confirm: None,
            dialog: None,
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

    pub(crate) fn is_dirty(&self) -> bool {
        self.doc != self.saved_doc
    }

    pub(crate) fn project_name(&self) -> String {
        let name = self.project_path.as_ref().and_then(|p| p.file_stem());
        name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled".to_owned())
    }

    /// The key to press for a snip, as shown in hints.
    pub(crate) fn hotkey_label(&self) -> String {
        if self.settings.print_screen && self.hotkeys.print_screen_ok() != Some(false) {
            "Print Screen".to_owned()
        } else {
            self.settings.hotkey.label()
        }
    }

    /// Hand changed settings to the other threads straight away; write them to disk once
    /// the user lets go of whatever they are dragging.
    fn sync_settings(&mut self, ctx: &egui::Context, busy: bool) {
        let previous = {
            let mut shared = settings::lock(&self.snip.settings);
            if *shared == self.settings {
                None
            } else {
                Some(std::mem::replace(&mut *shared, self.settings.clone()))
            }
        };
        if let Some(old) = previous {
            if old.theme != self.settings.theme {
                ctx.set_theme(self.settings.theme.preference());
            }
            if old.hotkey != self.settings.hotkey || old.print_screen != self.settings.print_screen {
                self.hotkeys.reload();
            }
        }
        if !busy && self.settings != self.settings_saved {
            self.settings_saved = self.settings.clone();
            if let Err(e) = settings::save(&self.settings) {
                self.set_status(ctx, e);
            }
        }
    }

    // ---------------------------------------------------------------- snipping

    pub(crate) fn start_snip(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        *settings::lock(&self.snip.settings) = self.settings.clone();
        if !self.snip.launch() {
            self.set_status(ctx, "A snip is already in progress.");
        }
    }

    /// A scrolling snip or a clip.
    pub(crate) fn start_special(&mut self, purpose: crate::overlay::Purpose) {
        self.finish_text_edit();
        *settings::lock(&self.snip.settings) = self.settings.clone();
        self.snip.launch_for(purpose);
    }

    fn poll_snips(&mut self, ctx: &egui::Context) {
        while let Ok(outcome) = self.snip_rx.try_recv() {
            match outcome {
                SnipOutcome::Captured { image, copied } => {
                    self.dialog = None;
                    self.add_image(image, None);
                    let msg = if copied { "Snip copied, ready to paste. Changes you make here need copying again." } else { "Snip added." };
                    self.set_status(ctx, msg);
                }
                SnipOutcome::Note(note) => self.set_status(ctx, note),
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
        if let Some(mut b) = self.doc.get(id).map(|l| l.bounds()) {
            // All of a long scrolling snip would be too small to read: start at its top.
            b.max.y = b.max.y.min(b.min.y + b.width() * 1.5);
            self.pending_reveal = Some(b);
        }
        // Ready to move it, and the options bar shows what else it can do.
        self.tool = Tool::Select;
        self.crop_target = None;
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
        let t = &self.settings.tools;
        TextLayer {
            pos,
            text: String::new(),
            size: t.text_size,
            color: t.text_color,
            background: t.text_background,
            bold: t.text_bold,
            font: t.text_font,
        }
    }

    /// What `tool` draws between `a` and `b` with its current settings.
    pub(crate) fn new_layer(&self, tool: Tool, a: Pos2, b: Pos2) -> Option<LayerKind> {
        let t = &self.settings.tools;
        let stroke = |color, width, highlighter| {
            LayerKind::Stroke(StrokeLayer { points: vec![a], color, width, highlighter })
        };
        let shape = |kind| LayerKind::Shape(ShapeLayer { kind, a, b, color: t.shape_color, width: t.shape_width });
        Some(match tool {
            Tool::Select | Tool::Crop => return None,
            Tool::Text => LayerKind::Text(self.new_text_layer(a)),
            Tool::Pen => stroke(t.pen_color, t.pen_width, false),
            Tool::Highlighter => stroke(t.highlighter_color, t.highlighter_width, true),
            Tool::Rectangle => shape(ShapeKind::Rectangle),
            Tool::Ellipse => shape(ShapeKind::Ellipse),
            Tool::Arrow => shape(ShapeKind::Arrow),
            Tool::Step => LayerKind::Step(StepLayer {
                center: a,
                number: self.doc.next_step_number(),
                size: t.step_size,
                color: t.step_color,
            }),
            Tool::Redact => LayerKind::Redact(RedactLayer { a, b, mode: t.redact_mode, strength: t.redact_strength }),
        })
    }

    pub(crate) fn tool_style(&self) -> Option<LayerKind> {
        self.new_layer(self.tool, Pos2::ZERO, Pos2::ZERO)
    }

    /// Draw the next one of these the same way.
    pub(crate) fn remember_style(&mut self, kind: &LayerKind) {
        let t = &mut self.settings.tools;
        match kind {
            LayerKind::Image(_) => {}
            LayerKind::Text(l) => {
                t.text_size = l.size;
                t.text_color = l.color;
                t.text_background = l.background;
                t.text_bold = l.bold;
                t.text_font = l.font;
            }
            LayerKind::Stroke(l) if l.highlighter => {
                t.highlighter_color = l.color;
                t.highlighter_width = l.width;
            }
            LayerKind::Stroke(l) => {
                t.pen_color = l.color;
                t.pen_width = l.width;
            }
            LayerKind::Shape(l) => {
                t.shape_color = l.color;
                t.shape_width = l.width;
            }
            LayerKind::Step(l) => {
                t.step_color = l.color;
                t.step_size = l.size;
            }
            LayerKind::Redact(l) => {
                t.redact_mode = l.mode;
                t.redact_strength = l.strength;
            }
        }
    }

    pub(crate) fn toggle_selected(&mut self, id: LayerId) {
        if let Some(i) = self.selection.iter().position(|s| *s == id) {
            self.selection.remove(i);
        } else {
            self.selection.push(id);
        }
    }

    pub(crate) fn set_tool(&mut self, tool: Tool) {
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
        } else if tool != Tool::Select {
            // The options bar now belongs to the tool.
            self.selection.clear();
        }
    }

    pub(crate) fn select_all(&mut self) {
        self.finish_text_edit();
        self.selection = self.doc.layers.iter().filter(|l| l.visible).map(|l| l.id).collect();
    }

    pub(crate) fn delete_selection(&mut self) {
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

    pub(crate) fn duplicate_selection(&mut self) {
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

    pub(crate) fn undo(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        self.flush_panel_changes();
        if self.history.undo(&mut self.doc) {
            self.after_history_change();
        } else {
            self.set_status(ctx, "Nothing to undo.");
        }
    }

    pub(crate) fn redo(&mut self, ctx: &egui::Context) {
        self.finish_text_edit();
        self.flush_panel_changes();
        if self.history.redo(&mut self.doc) {
            self.after_history_change();
        } else {
            self.set_status(ctx, "Nothing to redo.");
        }
    }

    /// Record what was changed through the bars and menus as one undo step.
    fn flush_panel_changes(&mut self) {
        if let Some(snap) = self.pending_panel_snapshot.take() {
            if snap != self.doc {
                self.history.push(snap);
            }
        }
    }

    /// Abandon a drag in progress, putting everything back where it was.
    pub(crate) fn cancel_interaction(&mut self) {
        let changes_doc = matches!(
            self.interaction,
            Interaction::Moving { .. }
                | Interaction::ResizeImage { .. }
                | Interaction::ResizeText { .. }
                | Interaction::ShapeHandle { .. }
                | Interaction::CropDrag { .. }
        );
        if changes_doc {
            self.history.revert(&mut self.doc);
        }
        self.interaction = Interaction::None;
        self.snap_guides.clear();
    }

    fn after_history_change(&mut self) {
        self.selection.retain(|id| self.doc.contains(*id));
        if self.crop_target.is_some_and(|id| !self.doc.contains(id)) {
            self.crop_target = None;
        }
        self.interaction = Interaction::None;
    }

    pub(crate) fn stitch(&mut self, ctx: &egui::Context, dir: StitchDirection) {
        self.finish_text_edit();
        let before = self.doc.clone();
        if self.doc.stitch(&self.selection, dir, self.settings.stitch_gap) {
            self.history.push(before);
            if let Some(b) = self.doc.content_bounds() {
                self.pending_reveal = Some(b);
            }
            self.set_status(ctx, "Snips stitched. Drawings on each snip moved with it.");
        } else {
            self.set_status(ctx, "Stitching needs at least two snips on the canvas.");
        }
    }

    // ---------------------------------------------------------------- clipboard / export

    fn export_options(&self) -> ExportOptions {
        ExportOptions {
            background: (!self.settings.export_transparent).then_some(Color32::WHITE),
            padding: 0,
        }
    }

    /// What to flatten: the selection if there is one, otherwise everything.
    fn export_scope(&self) -> Option<Vec<LayerId>> {
        (!self.selection.is_empty()).then(|| self.selection.clone())
    }

    /// The picture that Copy, Export, Pin and text recognition work on.
    fn flatten(&mut self) -> Result<RgbaImage, String> {
        self.finish_text_edit();
        let scope = self.export_scope();
        export::render(&self.doc, scope.as_deref(), self.export_options())
    }

    pub(crate) fn copy_image(&mut self, ctx: &egui::Context) {
        let what = if self.selection.is_empty() { "Copied, ready to paste." } else { "Selection copied, ready to paste." };
        match self.flatten().and_then(|img| snip::copy_to_clipboard(&img)) {
            Ok(()) => self.set_status(ctx, what),
            Err(e) => self.set_status(ctx, e),
        }
    }

    pub(crate) fn export_image(&mut self, ctx: &egui::Context) {
        let img = match self.flatten() {
            Ok(img) => img,
            Err(e) => return self.set_status(ctx, e),
        };
        let name = match &self.project_path {
            Some(_) => self.project_name(),
            None => format!("Snip {}", crate::recent::timestamp(false)),
        };
        match snip::save_with_dialog(&img, &name) {
            Some(Ok(path)) => self.set_status(ctx, format!("Exported {}", file_name(&path))),
            Some(Err(e)) => self.set_status(ctx, e),
            None => {}
        }
    }

    pub(crate) fn pin_selection(&mut self, ctx: &egui::Context) {
        match self.flatten() {
            Ok(img) => {
                crate::float::pin(img, None);
                self.set_status(ctx, "Pinned. Drag to move, scroll to resize, double-click to close.");
            }
            Err(e) => self.set_status(ctx, e),
        }
    }

    pub(crate) fn read_text(&mut self, ctx: &egui::Context) {
        let img = match self.flatten() {
            Ok(img) => img,
            Err(e) => return self.set_status(ctx, e),
        };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::ocr::read_text(&img));
            ctx.request_repaint();
        });
        self.dialog = Some(Dialog::Ocr(OcrState::Working(rx)));
    }

    pub(crate) fn open_recent(&mut self) {
        self.dialog = Some(Dialog::Recent(RecentState::load()));
    }

    // ---------------------------------------------------------------- projects & files

    pub(crate) fn save_project(&mut self, ctx: &egui::Context, save_as: bool) -> bool {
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
                self.set_status(ctx, format!("Saved {}", file_name(&path)));
                self.project_path = Some(path);
                true
            }
            Err(e) => {
                self.set_status(ctx, e);
                false
            }
        }
    }

    pub(crate) fn open_dialog(&mut self, ctx: &egui::Context) {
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
                self.set_status(ctx, format!("Opened {}", file_name(path)));
            }
            Err(e) => self.set_status(ctx, e),
        }
    }

    fn import_image(&mut self, ctx: &egui::Context, path: &Path) {
        match image::open(path) {
            Ok(img) => {
                self.add_image(img.to_rgba8(), None);
                self.set_status(ctx, format!("Added {}", file_name(path)));
            }
            Err(e) => self.set_status(ctx, format!("Could not open {}: {e}", path.display())),
        }
    }

    pub(crate) fn new_canvas(&mut self) {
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
    pub(crate) fn request_exit(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn run_pending(&mut self, ctx: &egui::Context, action: PendingAction) {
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
        if pressed(cmd(Key::R)) {
            self.open_recent();
        }
        if pressed(cmd(Key::T)) {
            self.read_text(ctx);
        }
        if pressed(cmd(Key::Comma)) {
            self.dialog = Some(Dialog::Settings { recording: false, clearing: false });
        }
        if pressed(KeyboardShortcut::new(Modifiers::NONE, Key::F1)) {
            self.dialog = Some(Dialog::Help);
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
            if !matches!(self.interaction, Interaction::None) {
                self.cancel_interaction();
            } else if self.crop_target.is_some() {
                self.crop_target = None;
                self.tool = Tool::Select;
            } else if self.selection.is_empty() {
                self.tool = Tool::Select;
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

    fn update_title(&mut self, ctx: &egui::Context) {
        let title = format!("{}{} - Snipi", if self.is_dirty() { "● " } else { "" }, self.project_name());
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
                        let text = format!("Press {} to snip. Right-click the tray icon to exit.", self.hotkey_label());
                        t.notify("Snipi is still running", &text);
                    }
                }
            } else if self.is_dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some(PendingAction::Exit);
            }
        }

        // Menus and dialogs get the keyboard to themselves.
        if self.confirm.is_none() && self.dialog.is_none() && !egui::Popup::is_any_open(&ctx) {
            self.handle_shortcuts(&ctx);
        }

        egui::CentralPanel::no_frame().show(ui, |ui| self.canvas_ui(ui));

        // Changes made through the bars are coalesced into one undo step per gesture.
        // Commands that already recorded (or rewound) history are left alone.
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if !busy {
            self.flush_panel_changes();
        }
        let before = self.doc.clone();
        let revision = self.history.revision();
        self.chrome(&ctx);
        self.dialogs(&ctx);
        if self.doc != before && self.history.revision() == revision && self.pending_panel_snapshot.is_none() {
            self.pending_panel_snapshot = Some(before);
            ctx.request_repaint();
        }

        self.sync_settings(&ctx, busy);
        self.update_title(&ctx);
        self.dirty_flag.store(self.is_dirty(), Ordering::SeqCst);
    }
}

// -------------------------------------------------------------------- helpers

pub(crate) fn with_alpha(c: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(project::EXTENSION))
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
