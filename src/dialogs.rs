//! Dialogs: settings, recent snips, recognised text, help and "save changes?".

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use egui::{vec2, Color32, CornerRadius, DragValue, Frame, Id, Margin, Modal, RichText, ScrollArea, Sense, Ui};

use crate::app::{Dialog, PendingAction, SnipiApp};
use crate::chrome::{bold, icon_button, pill, Look};
use crate::hotkey::Combo;
use crate::icons::Icon;
use crate::recent::{self, Entry};
use crate::theme::{self, ThemeChoice};
use crate::tools::Tool;

pub enum OcrState {
    Working(Receiver<Result<String, String>>),
    Done(String),
    Failed(String),
}

pub struct RecentState {
    entries: Vec<Entry>,
    thumbs: HashMap<PathBuf, Option<egui::TextureHandle>>,
    deleting: Option<PathBuf>,
}

impl RecentState {
    pub fn load() -> Self {
        Self { entries: recent::list(), thumbs: HashMap::new(), deleting: None }
    }
}

fn dialog<R>(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let p = theme::current(ctx);
    let frame = Frame::new()
        .fill(p.panel)
        .corner_radius(CornerRadius::same(22))
        .inner_margin(Margin::same(24))
        .shadow(ctx.global_style().visuals.window_shadow);
    let r = Modal::new(Id::unique(id)).frame(frame).backdrop_color(Color32::from_black_alpha(110)).show(ctx, |ui| {
        ui.set_width(width.min(ctx.viewport_rect().width() - 80.0));
        add(ui)
    });
    let close = r.should_close();
    (r.inner, close)
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(bold(20.0)));
    ui.add_space(6.0);
}

fn section(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).font(bold(14.0)));
}

fn note(ui: &mut Ui, text: impl Into<String>) {
    let muted = theme::current(ui.ctx()).muted;
    ui.label(RichText::new(text).size(13.0).color(muted));
}

impl SnipiApp {
    pub(crate) fn dialogs(&mut self, ctx: &egui::Context) {
        if self.confirm.is_some() {
            return self.confirm_dialog(ctx);
        }
        let Some(mut d) = self.dialog.take() else { return };
        let keep = match &mut d {
            Dialog::Settings { recording, clearing } => self.settings_dialog(ctx, recording, clearing),
            Dialog::Recent(state) => self.recent_dialog(ctx, state),
            Dialog::Ocr(state) => self.ocr_dialog(ctx, state),
            Dialog::Help => self.help_dialog(ctx),
        };
        if keep && self.dialog.is_none() {
            self.dialog = Some(d);
        }
    }

    fn settings_dialog(&mut self, ctx: &egui::Context, recording: &mut bool, clearing: &mut bool) -> bool {
        if *recording {
            let press = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            match press {
                Some((egui::Key::Escape, _)) => *recording = false,
                Some((key, m)) => {
                    if let Some(c) = Combo::from_press(key, m) {
                        self.settings.hotkey = c;
                        *recording = false;
                    }
                }
                None => {}
            }
        }
        let was_recording = *recording;
        let height = (ctx.viewport_rect().height() - 190.0).max(260.0);
        let (done, close) = dialog(ctx, "settings", 460.0, |ui| {
            heading(ui, "Settings");
            ScrollArea::vertical().max_height(height).show(ui, |ui| {
                ui.set_width(ui.available_width() - 12.0);
                section(ui, "Theme");
                ui.horizontal(|ui| {
                    for t in ThemeChoice::ALL {
                        let look = if self.settings.theme == t { Look::Active } else { Look::Soft };
                        if pill(ui, t.label(), None, look, 36.0).clicked() {
                            self.settings.theme = t;
                        }
                    }
                });

                section(ui, "After a snip");
                ui.checkbox(&mut self.settings.auto_copy, "Copy it, ready to paste");
                ui.checkbox(&mut self.settings.popup, "Show a small popup when Snipi is in the tray");
                note(ui, "With the popup off, every snip opens the editor.");

                section(ui, "Snipping keys");
                ui.checkbox(&mut self.settings.print_screen, "Print Screen");
                if self.settings.print_screen && self.hotkeys.print_screen_ok() == Some(false) {
                    note(ui, "Windows is using this key. Turn off “Use the Print screen key to open screen capture” in Windows Settings, Keyboard, then switch this off and on.");
                }
                ui.horizontal(|ui| {
                    let label = if *recording { "Press the new keys…".to_owned() } else { self.settings.hotkey.label() };
                    let look = if *recording { Look::Active } else { Look::Soft };
                    if pill(ui, &label, None, look, 36.0).on_hover_text("Click, then press the keys you want").clicked() {
                        *recording = !*recording;
                    }
                    if !*recording && self.settings.hotkey != Combo::default() && pill(ui, "Reset", None, Look::Plain, 36.0).clicked() {
                        self.settings.hotkey = Combo::default();
                    }
                });
                if *recording {
                    note(ui, "Use Ctrl or Alt with a letter or number, or a function key. Esc cancels.");
                } else if self.hotkeys.combo_ok() == Some(false) {
                    note(ui, "Another app is already using these keys. Choose different ones.");
                }

                section(ui, "Recent snips");
                ui.checkbox(&mut self.settings.keep_recent, "Keep recent snips on this computer");
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(self.settings.keep_recent, |ui| {
                        ui.label("Keep the last");
                        ui.add(DragValue::new(&mut self.settings.recent_limit).range(5..=500));
                    });
                    let label = if *clearing { "Delete them all for good?" } else { "Delete all" };
                    if pill(ui, label, None, if *clearing { Look::Active } else { Look::Soft }, 36.0).clicked() {
                        if *clearing {
                            match recent::clear() {
                                Ok(()) => self.set_status(ctx, "Recent snips deleted."),
                                Err(e) => self.set_status(ctx, e),
                            }
                        }
                        *clearing = !*clearing;
                    }
                });

                section(ui, "Copying and exporting");
                ui.checkbox(&mut self.settings.export_transparent, "Keep empty areas transparent");
                note(ui, "Otherwise they are white. JPEG and BMP files are always white.");

                section(ui, "Windows");
                let mut autostart = crate::autostart::is_enabled();
                if ui.checkbox(&mut autostart, "Start with Windows, in the tray").changed() {
                    if let Err(e) = crate::autostart::set_enabled(autostart) {
                        self.set_status(ctx, e);
                    }
                }
            });
            ui.add_space(14.0);
            pill(ui, "Done", None, Look::Primary, 40.0).clicked()
        });
        // Esc while recording only stops the recording.
        !(done || close && !was_recording)
    }

    fn recent_dialog(&mut self, ctx: &egui::Context, state: &mut RecentState) -> bool {
        let p = theme::current(ctx);
        let mut add: Option<Entry> = None;
        let height = (ctx.viewport_rect().height() - 220.0).max(240.0);
        let (done, close) = dialog(ctx, "recent", 720.0, |ui| {
            heading(ui, "Recent snips");
            if state.entries.is_empty() {
                note(ui, if self.settings.keep_recent {
                    "Snips you take will show up here."
                } else {
                    "Turn on “Keep recent snips” in Settings to see them here."
                });
            } else {
                note(ui, "Click a snip to add it to the canvas.");
            }
            ui.add_space(8.0);
            let mut loaded = 0;
            let mut removed: Option<PathBuf> = None;
            ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                    for e in &state.entries {
                        ui.vertical(|ui| {
                            ui.set_width(160.0);
                            ui.spacing_mut().item_spacing = vec2(2.0, 4.0);
                            let (rect, r) = ui.allocate_exact_size(vec2(160.0, 104.0), Sense::click());
                            r.widget_info(|| {
                                let label = format!("Add snip from {}", e.name);
                                egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, label)
                            });
                            if !ui.is_rect_visible(rect) {
                                ui.allocate_space(vec2(160.0, 60.0));
                                return;
                            }
                            // A few per frame, so opening stays instant.
                            if !state.thumbs.contains_key(&e.path) && loaded < 3 {
                                loaded += 1;
                                let tex = e.thumbnail().map(|t| {
                                    let size = [t.width() as usize, t.height() as usize];
                                    let img = egui::ColorImage::from_rgba_unmultiplied(size, t.as_raw());
                                    ctx.load_texture(&e.name, img, egui::TextureOptions::LINEAR)
                                });
                                state.thumbs.insert(e.path.clone(), tex);
                            }
                            let fill = if r.hovered() { theme::mix(p.soft, p.ink, 0.14) } else { p.soft };
                            ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
                            match state.thumbs.get(&e.path) {
                                Some(Some(tex)) => {
                                    let s = tex.resolution_vec2();
                                    let k = (148.0 / s.x).min(92.0 / s.y).min(1.0);
                                    egui::Image::new(tex)
                                        .corner_radius(CornerRadius::same(6))
                                        .paint_at(ui, egui::Rect::from_center_size(rect.center(), s * k));
                                }
                                Some(None) => {}
                                None => ctx.request_repaint(),
                            }
                            if r.has_focus() {
                                let s = egui::Stroke::new(2.0, p.ink);
                                ui.painter().rect_stroke(rect, CornerRadius::same(12), s, egui::StrokeKind::Outside);
                            }
                            if r.clicked() {
                                add = Some(e.clone());
                            }
                            note(ui, e.name.replace('.', ":"));
                            ui.horizontal(|ui| {
                                if state.deleting.as_ref() == Some(&e.path) {
                                    if pill(ui, "Delete", None, Look::Active, 32.0).clicked() {
                                        removed = Some(e.path.clone());
                                    }
                                    if pill(ui, "Keep", None, Look::Plain, 32.0).clicked() {
                                        state.deleting = None;
                                    }
                                    return;
                                }
                                if icon_button(ui, Icon::Copy, 32.0, false, "Copy").clicked() {
                                    match e.load().and_then(|i| crate::snip::copy_to_clipboard(&i)) {
                                        Ok(()) => self.set_status(ctx, "Snip copied."),
                                        Err(m) => self.set_status(ctx, m),
                                    }
                                }
                                if icon_button(ui, Icon::Pin, 32.0, false, "Pin on top of other windows").clicked() {
                                    match e.load() {
                                        Ok(i) => crate::float::pin(i, None),
                                        Err(m) => self.set_status(ctx, m),
                                    }
                                }
                                if icon_button(ui, Icon::Trash, 32.0, false, "Delete").clicked() {
                                    state.deleting = Some(e.path.clone());
                                }
                            });
                        });
                    }
                });
            });
            if let Some(path) = removed {
                if let Some(e) = state.entries.iter().find(|e| e.path == path) {
                    if let Err(m) = e.delete() {
                        self.set_status(ctx, m);
                    }
                }
                state.entries.retain(|e| e.path != path);
                state.deleting = None;
            }
            ui.add_space(10.0);
            pill(ui, "Close", None, Look::Primary, 40.0).clicked()
        });
        if let Some(e) = add {
            match e.load() {
                Ok(img) => {
                    self.add_image(img, None);
                    return false;
                }
                Err(m) => self.set_status(ctx, m),
            }
        }
        !(done || close)
    }

    fn ocr_dialog(&mut self, ctx: &egui::Context, state: &mut OcrState) -> bool {
        if let OcrState::Working(rx) = state {
            match rx.try_recv() {
                Ok(Ok(t)) => *state = OcrState::Done(t),
                Ok(Err(e)) => *state = OcrState::Failed(e),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => *state = OcrState::Failed("Text recognition stopped unexpectedly.".into()),
            }
        }
        let height = (ctx.viewport_rect().height() - 260.0).clamp(120.0, 360.0);
        let (done, close) = dialog(ctx, "ocr", 480.0, |ui| {
            heading(ui, "Text in the image");
            let mut done = false;
            match state {
                OcrState::Working(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Reading…");
                    });
                }
                OcrState::Failed(e) => {
                    ui.label(e.as_str());
                }
                OcrState::Done(t) if t.trim().is_empty() => {
                    ui.label("No text found.");
                }
                OcrState::Done(t) => {
                    ScrollArea::vertical().max_height(height).show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(t).desired_width(f32::INFINITY).margin(Margin::same(12)));
                    });
                    note(ui, "Check it before using it: small text can be misread.");
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if let OcrState::Done(t) = state {
                    if !t.trim().is_empty() && pill(ui, "Copy text", Some(Icon::Copy), Look::Primary, 40.0).clicked() {
                        ctx.copy_text(t.clone());
                        self.set_status(ctx, "Text copied.");
                        done = true;
                    }
                }
                done |= pill(ui, "Close", None, Look::Soft, 40.0).clicked();
            });
            done
        });
        !(done || close)
    }

    fn help_dialog(&mut self, ctx: &egui::Context) -> bool {
        let hot = self.hotkey_label();
        let height = (ctx.viewport_rect().height() - 190.0).max(260.0);
        let (done, close) = dialog(ctx, "help", 480.0, |ui| {
            heading(ui, "Shortcuts and tips");
            ScrollArea::vertical().max_height(height).show(ui, |ui| {
                let mut rows: Vec<(String, String)> = vec![
                    (hot, "Take a snip from anywhere".into()),
                    ("Ctrl+N".into(), "Take a snip".into()),
                    ("S while snipping".into(), "Scrolling snip: scrolls for you and joins it into one picture".into()),
                    ("C while snipping".into(), "Screen clip: a short silent video, copied when you stop. The snip shortcut also stops it".into()),
                    ("Ctrl+C, Ctrl+E".into(), "Copy or export the selection, or everything".into()),
                    ("Ctrl+T".into(), "Copy the text in the image".into()),
                    ("Ctrl+R".into(), "Recent snips".into()),
                    ("Ctrl+Z, Ctrl+Y".into(), "Undo, redo".into()),
                    ("Ctrl+scroll".into(), "Zoom".into()),
                    ("Space+drag".into(), "Move around".into()),
                    ("Arrow keys".into(), "Nudge the selection (Shift for bigger steps)".into()),
                    ("Esc".into(), "Cancel a drag, a crop or the current tool".into()),
                ];
                rows.extend(Tool::ALL.map(|t| (t.key().name().to_owned(), format!("{}. {}", t.label(), t.hint()))));
                for (keys, what) in rows {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().interact_size.y = 0.0;
                        let top = egui::Layout::top_down(egui::Align::Min);
                        ui.allocate_ui_with_layout(vec2(120.0, 0.0), top, |ui| {
                            ui.set_min_width(120.0);
                            ui.label(RichText::new(keys).font(bold(14.0)));
                        });
                        ui.allocate_ui_with_layout(vec2(300.0, 0.0), top, |ui| ui.add(egui::Label::new(what).wrap()));
                    });
                    ui.add_space(4.0);
                }
            });
            ui.add_space(14.0);
            pill(ui, "Close", None, Look::Primary, 40.0).clicked()
        });
        !(done || close)
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm.clone() else { return };
        let what = match &action {
            PendingAction::NewCanvas => "start a new canvas",
            PendingAction::Open(_) => "open another project",
            PendingAction::Exit => "close Snipi",
        };
        #[derive(PartialEq)]
        enum Choice {
            Save,
            Discard,
            Cancel,
            None,
        }
        let (choice, close) = dialog(ctx, "confirm-unsaved", 380.0, |ui| {
            heading(ui, "Save your canvas?");
            ui.label(format!("It has unsaved changes. They will be lost if you {what} without saving."));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if pill(ui, "Save", None, Look::Primary, 40.0).clicked() {
                    return Choice::Save;
                }
                if pill(ui, "Don't save", None, Look::Soft, 40.0).clicked() {
                    return Choice::Discard;
                }
                if pill(ui, "Cancel", None, Look::Plain, 40.0).clicked() {
                    return Choice::Cancel;
                }
                Choice::None
            })
            .inner
        });
        match choice {
            Choice::Save => {
                self.confirm = None;
                if self.save_project(ctx, false) {
                    self.run_pending(ctx, action);
                }
            }
            Choice::Discard => {
                self.confirm = None;
                self.run_pending(ctx, action);
            }
            Choice::Cancel => self.confirm = None,
            Choice::None if close => self.confirm = None,
            Choice::None => {}
        }
    }
}
