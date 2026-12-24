//! The floating interface around the canvas: title strip, bottom bars, the options bar
//! beside the selection, layer tiles and the shared button widgets.

use egui::accesskit::Role;
use egui::{
    pos2, vec2, Align, Align2, Area, Color32, CornerRadius, DragValue, FontId, Frame, Id, Layout, Margin, Popup,
    PopupCloseBehavior, Pos2, Rect, RectAlign, Response, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, ViewportCommand, WidgetInfo,
};

use crate::app::{with_alpha, Dialog, PendingAction, SnipiApp};
use crate::canvas::Interaction;
use crate::icons::{self, Icon};
use crate::model::{FontChoice, LayerId, LayerKind, RedactMode, StitchDirection};
use crate::overlay::Purpose;
use crate::snip::SnipMode;
use crate::text_render;
use crate::theme::{self, Palette};
use crate::tools::{Tool, DRAWING_COLORS};

pub const TITLE_HEIGHT: f32 = 52.0;

// -------------------------------------------------------------------- widgets

pub fn bold(size: f32) -> FontId {
    FontId::new(size, text_render::library().egui_family(FontChoice::SegoeUi, true))
}

fn focus_ring(ui: &Ui, r: &Response, rect: Rect, radius: f32) {
    if r.has_focus() {
        let ink = theme::current(ui.ctx()).ink;
        ui.painter().rect_stroke(rect, CornerRadius::same(radius as u8), Stroke::new(2.0, ink), StrokeKind::Outside);
    }
}

/// A round icon button. `label` is what screen readers say and what the tooltip shows.
pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, active: bool, label: &str) -> Response {
    let p = theme::current(ui.ctx());
    let enabled = ui.is_enabled();
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    r.widget_info(|| {
        if active {
            WidgetInfo::selected(Role::Button, enabled, true, label)
        } else {
            WidgetInfo::labeled(Role::Button, enabled, label)
        }
    });
    let c = rect.center();
    let radius = size * 0.5 - 1.0;
    let ink = if active { p.on_active } else { p.ink };
    if active {
        ui.painter().circle_filled(c, radius, p.active);
    } else if r.hovered() && enabled {
        ui.painter().circle_filled(c, radius, theme::mix(p.panel, p.ink, 0.12));
    }
    icons::paint(ui.painter(), c, 20.0, icon, if enabled { ink } else { ink.gamma_multiply(0.4) });
    focus_ring(ui, &r, rect, size * 0.5);
    r.on_hover_text(label)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Primary,
    Active,
    Soft,
    /// No fill until hovered.
    Plain,
}

/// Where to put a line of text so its capitals are centred on `y`. Centring the line box
/// instead leaves text low, because the box has more room above the letters than below.
fn text_top(ui: &Ui, font: FontId, y: f32) -> f32 {
    y - ui.painter().layout_no_wrap("H".to_owned(), font, Color32::WHITE).mesh_bounds.center().y
}

/// A pill-shaped text button.
pub fn pill(ui: &mut Ui, label: &str, icon: Option<Icon>, look: Look, height: f32) -> Response {
    let p = theme::current(ui.ctx());
    let enabled = ui.is_enabled();
    let (fill, ink) = match look {
        Look::Primary => (p.primary, p.on_primary),
        Look::Active => (p.active, p.on_active),
        Look::Soft => (p.soft, p.ink),
        Look::Plain => (p.panel, p.ink),
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), bold(14.0), ink);
    let icon_w = if icon.is_some() { 26.0 } else { 0.0 };
    let pad = if look == Look::Plain { 14.0 } else { 18.0 };
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + icon_w + pad * 2.0, height), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    let fill = match (enabled, r.is_pointer_button_down_on(), r.hovered()) {
        (false, ..) => fill.gamma_multiply(0.5),
        (_, true, _) => theme::mix(fill, ink, 0.22),
        (_, _, true) => theme::mix(fill, ink, 0.12),
        _ => fill,
    };
    ui.painter().rect_filled(rect, CornerRadius::same((height * 0.5) as u8), fill);
    let x = rect.min.x + pad;
    if let Some(i) = icon {
        icons::paint(ui.painter(), pos2(x + 9.0, rect.center().y), 18.0, i, ink);
    }
    let top = text_top(ui, bold(14.0), rect.center().y);
    ui.painter().galley(pos2(x + icon_w, top), galley, ink);
    focus_ring(ui, &r, rect, height * 0.5);
    r
}

/// A quiet button showing a value and a chevron, for menus.
fn drop_button(ui: &mut Ui, text: &str, label: &str) -> Response {
    let p = theme::current(ui.ctx());
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(14.0), p.ink);
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 40.0, 36.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{label}: {text}")));
    if r.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(18), theme::mix(p.panel, p.ink, 0.12));
    }
    let top = text_top(ui, FontId::proportional(14.0), rect.center().y);
    ui.painter().galley(pos2(rect.min.x + 12.0, top), galley, p.ink);
    icons::paint(ui.painter(), pos2(rect.max.x - 16.0, rect.center().y), 14.0, Icon::Down, p.ink);
    focus_ring(ui, &r, rect, 18.0);
    r.on_hover_text(label)
}

/// Says how many layers are out of sight in one direction; clicking shows them.
fn more_layers(ui: &mut Ui, count: usize, icon: Icon, place: &str) -> bool {
    let p = theme::current(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(vec2(76.0, 26.0), Sense::click());
    if count == 0 {
        return false; // the space stays, so the tiles don't jump while scrolling
    }
    let label = format!("{count} more {place}");
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let fill = if r.hovered() { theme::mix(p.panel, p.ink, 0.12) } else { p.panel };
    ui.painter().rect_filled(rect, CornerRadius::same(13), fill);
    icons::paint(ui.painter(), pos2(rect.min.x + 14.0, rect.center().y), 14.0, icon, p.ink);
    let top = text_top(ui, bold(13.0), rect.center().y);
    let galley = ui.painter().layout_no_wrap(format!("{count} more"), bold(13.0), p.ink);
    ui.painter().galley(pos2(rect.min.x + 24.0, top), galley, p.ink);
    focus_ring(ui, &r, rect, 13.0);
    r.on_hover_text(label).clicked()
}

fn swatch(ui: &mut Ui, color: Color32, name: &str, selected: bool) -> Response {
    let p = theme::current(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, name));
    let radius = if r.hovered() { 12.0 } else { 11.0 };
    ui.painter().circle(rect.center(), radius, color, Stroke::new(1.0, p.line));
    if selected || r.has_focus() {
        ui.painter().circle_stroke(rect.center(), 14.5, Stroke::new(2.0, p.ink));
    }
    r.on_hover_text(name)
}

fn same_rgb(a: Color32, b: Color32) -> bool {
    with_alpha(a, 255) == with_alpha(b, 255)
}

/// One dot showing the current colour; clicking it opens the rest. Keeps the alpha.
fn color_button(ui: &mut Ui, color: &mut Color32) {
    let p = theme::current(ui.ctx());
    let shown = with_alpha(*color, 255);
    let (rect, r) = ui.allocate_exact_size(vec2(52.0, 36.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Colour"));
    if r.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(18), theme::mix(p.panel, p.ink, 0.12));
    }
    let c = pos2(rect.min.x + 18.0, rect.center().y);
    ui.painter().circle(c, 9.0, shown, Stroke::new(1.0, p.line));
    ui.painter().circle_stroke(c, 12.0, Stroke::new(1.5, p.ink));
    icons::paint(ui.painter(), pos2(rect.max.x - 12.0, c.y), 14.0, Icon::Down, p.ink);
    focus_ring(ui, &r, rect, 18.0);
    let r = r.on_hover_text("Colour");
    Popup::menu(&r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (c, name) in DRAWING_COLORS {
                if swatch(ui, c, name, same_rgb(c, *color)).clicked() {
                    *color = with_alpha(c, color.a());
                }
            }
        });
        ui.add_space(4.0);
        let mut custom = shown;
        ui.spacing_mut().slider_width = 256.0;
        if egui::color_picker::color_picker_color32(ui, &mut custom, egui::color_picker::Alpha::Opaque) {
            *color = with_alpha(custom, color.a());
        }
    });
}

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 28.0), Sense::hover());
    let line = theme::current(ui.ctx()).line.gamma_multiply(0.5);
    ui.painter().vline(rect.center().x, rect.y_range(), Stroke::new(1.0, line));
}

fn bar(p: &Palette, radius: u8) -> Frame {
    Frame::new()
        .fill(p.panel)
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(Margin::same(6))
        .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(60) })
}

pub fn menu_item(ui: &mut Ui, enabled: bool, label: &str, shortcut: &str) -> bool {
    let mut b = egui::Button::new(label).frame_when_inactive(false).min_size(vec2(210.0, 32.0));
    if !shortcut.is_empty() {
        b = b.shortcut_text(shortcut);
    }
    let clicked = ui.add_enabled(enabled, b).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// Which window edge the pointer is on, for resizing the borderless window.
fn resize_edge(ctx: &egui::Context, p: Pos2) -> Option<egui::ResizeDirection> {
    use egui::ResizeDirection as D;
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return None;
    }
    let r = ctx.viewport_rect();
    let e = 5.0;
    let (l, t) = (p.x <= r.min.x + e, p.y <= r.min.y + e);
    let (rt, b) = (p.x >= r.max.x - e, p.y >= r.max.y - e);
    Some(match (l, t, rt, b) {
        (true, true, ..) => D::NorthWest,
        (_, true, true, _) => D::NorthEast,
        (true, _, _, true) => D::SouthWest,
        (_, _, true, true) => D::SouthEast,
        (true, ..) => D::West,
        (_, true, ..) => D::North,
        (_, _, true, _) => D::East,
        (.., true) => D::South,
        _ => return None,
    })
}

// -------------------------------------------------------------------- the bars

impl SnipiApp {
    pub(crate) fn chrome(&mut self, ctx: &egui::Context) {
        self.title_strip(ctx);
        self.bottom_bars(ctx);
        self.zoom_button(ctx);
        if self.settings.show_layers {
            self.layer_tiles(ctx);
        }
        self.options_bar(ctx);
        self.window_edges(ctx);
    }

    fn window_edges(&self, ctx: &egui::Context) {
        use egui::{CursorIcon as C, ResizeDirection as D};
        let p = theme::current(ctx);
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("window-border"))).rect_stroke(
            ctx.viewport_rect(),
            CornerRadius::ZERO,
            Stroke::new(1.0, p.line.gamma_multiply(0.6)),
            StrokeKind::Inside,
        );
        if !matches!(self.interaction, Interaction::None) {
            return;
        }
        let Some(dir) = ctx.input(|i| i.pointer.hover_pos()).and_then(|pos| resize_edge(ctx, pos)) else { return };
        ctx.set_cursor_icon(match dir {
            D::North | D::South => C::ResizeVertical,
            D::East | D::West => C::ResizeHorizontal,
            D::NorthWest | D::SouthEast => C::ResizeNwSe,
            D::NorthEast | D::SouthWest => C::ResizeNeSw,
        });
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }

    fn title_strip(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let full = ctx.viewport_rect();
        Area::new(Id::unique("title")).fixed_pos(full.min).constrain(false).show(ctx, |ui| {
            let (strip, drag) = ui.allocate_exact_size(vec2(full.width(), TITLE_HEIGHT), Sense::click_and_drag());
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            let at_edge = ctx.input(|i| i.pointer.press_origin()).is_some_and(|o| resize_edge(ctx, o).is_some());
            if drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started() && !at_edge {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }

            let left = Rect::from_min_max(strip.min + vec2(12.0, 8.0), pos2(strip.center().x - 200.0, strip.max.y - 4.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(left).layout(Layout::left_to_right(Align::Center)), |ui| {
                let name = self.project_name();
                let galley = ui.painter().layout(name.clone(), bold(14.0), p.ink, (left.width() - 170.0).max(60.0));
                let galley = if galley.rows.len() > 1 {
                    ui.painter().layout_no_wrap(format!("{}…", name.chars().take(18).collect::<String>()), bold(14.0), p.ink)
                } else {
                    galley
                };
                let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 78.0, 40.0), Sense::click());
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Menu, {name}")));
                if r.hovered() || Popup::is_id_open(ctx, Popup::default_response_id(&r)) {
                    ui.painter().rect_filled(rect, CornerRadius::same(12), theme::mix(p.ground, p.ink, 0.12));
                }
                let logo = Rect::from_center_size(pos2(rect.min.x + 20.0, rect.center().y), Vec2::splat(28.0));
                ui.painter().rect_filled(logo, CornerRadius::same(8), p.primary);
                icons::paint(ui.painter(), logo.center(), 17.0, Icon::Crop, p.on_primary);
                ui.painter().galley(pos2(logo.max.x + 10.0, rect.center().y - galley.size().y * 0.5), galley, p.ink);
                icons::paint(ui.painter(), pos2(rect.max.x - 14.0, rect.center().y), 14.0, Icon::Down, p.ink);
                focus_ring(ui, &r, rect, 12.0);
                Popup::menu(&r).show(|ui| self.main_menu(ui));
                if self.is_dirty() {
                    ui.label(RichText::new("Unsaved").size(13.0).color(p.muted));
                }
            });

            let right = Rect::from_min_max(pos2(strip.max.x - 160.0, strip.min.y + 6.0), strip.max - vec2(10.0, 6.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(right).layout(Layout::right_to_left(Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if icon_button(ui, Icon::Close, 40.0, false, "Close").clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                let (icon, label) =
                    if maximized { (Icon::Restore, "Restore") } else { (Icon::Maximize, "Maximize") };
                if icon_button(ui, icon, 40.0, false, label).clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                }
                if icon_button(ui, Icon::Minimize, 40.0, false, "Minimize").clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            });

            // Messages.
            let now = ctx.input(|i| i.time);
            if let Some((msg, _)) = self.status.as_ref().filter(|(_, t)| now - t < 6.0) {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
                let width = (strip.width() - 640.0).clamp(240.0, 560.0);
                let mut job = egui::text::LayoutJob::simple(msg.clone(), FontId::proportional(14.0), p.ink, width);
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
                let galley = ui.painter().layout_job(job);
                let r = Rect::from_center_size(strip.center() + vec2(0.0, 2.0), galley.size() + vec2(32.0, 16.0));
                ui.painter().rect_filled(r, CornerRadius::same(18), p.panel);
                let id = ui.scope_id().with("message");
                let resp = ui.interact(r, id, Sense::hover()).on_hover_text(msg.as_str());
                resp.widget_info(|| WidgetInfo::labeled(Role::Status, true, msg));
                ui.painter().galley(r.min + vec2(16.0, 8.0), galley, p.ink);
            }
        });
    }

    fn main_menu(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if menu_item(ui, true, "New canvas", "") {
            if self.is_dirty() {
                self.confirm = Some(PendingAction::NewCanvas);
            } else {
                self.new_canvas();
            }
        }
        if menu_item(ui, true, "Open…", "Ctrl+O") {
            self.open_dialog(&ctx);
        }
        if menu_item(ui, true, "Recent snips", "Ctrl+R") {
            self.open_recent();
        }
        ui.separator();
        if menu_item(ui, true, "Save project", "Ctrl+S") {
            self.save_project(&ctx, false);
        }
        if menu_item(ui, true, "Save project as…", "Ctrl+Shift+S") {
            self.save_project(&ctx, true);
        }
        ui.separator();
        if menu_item(ui, true, "Paste", "Ctrl+V") {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
        }
        if menu_item(ui, !self.doc.is_empty(), "Select all", "Ctrl+A") {
            self.select_all();
        }
        if menu_item(ui, !self.doc.is_empty(), "Copy text from image", "Ctrl+T") {
            self.read_text(&ctx);
        }
        let label = if self.settings.show_layers { "Hide layers" } else { "Show layers" };
        if menu_item(ui, true, label, "") {
            self.settings.show_layers = !self.settings.show_layers;
        }
        ui.separator();
        if menu_item(ui, true, "Settings", "Ctrl+,") {
            self.dialog = Some(Dialog::Settings { recording: false, clearing: false });
        }
        if menu_item(ui, true, "Shortcuts and tips", "F1") {
            self.dialog = Some(Dialog::Help);
        }
        if menu_item(ui, true, "Exit", "") {
            self.request_exit(&ctx);
        }
    }

    fn bottom_bars(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let size = ((ctx.viewport_rect().width() - 430.0) / 12.4).clamp(34.0, 44.0);
        Area::new(Id::unique("bottom")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                bar(p, 28).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let r = ui.add_enabled_ui(!self.snip.is_busy(), |ui| {
                        pill(ui, "New snip", Some(Icon::Plus), Look::Primary, 44.0)
                    });
                    let tip = format!("Take a snip (Ctrl+N, or {} from anywhere)", self.hotkey_label());
                    if r.inner.on_hover_text(tip).clicked() {
                        self.start_snip(ctx);
                    }
                    let more = icon_button(ui, Icon::Down, 36.0, false, "Snip options");
                    Popup::menu(&more).align(RectAlign::TOP_START).gap(12.0).show(|ui| self.snip_menu(ui));
                });
                bar(p, 28).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for tool in Tool::ALL {
                        let label = format!("{} ({})", tool.label(), tool.key().name());
                        let r = icon_button(ui, tool.icon(), size, self.tool == tool, &label);
                        if r.on_hover_text(RichText::new(tool.hint()).color(p.muted)).clicked() {
                            self.set_tool(tool);
                        }
                    }
                    divider(ui);
                    let (undo, redo) = (self.history.can_undo(), self.history.can_redo());
                    let mut enabled = |on, icon, label| {
                        ui.add_enabled_ui(on, |ui| icon_button(ui, icon, size, false, label)).inner.clicked()
                    };
                    let undo = enabled(undo, Icon::Undo, "Undo (Ctrl+Z)");
                    let redo = enabled(redo, Icon::Redo, "Redo (Ctrl+Y)");
                    if undo {
                        self.undo(ctx);
                    }
                    if redo {
                        self.redo(ctx);
                    }
                });
                bar(p, 28).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let what = if self.selection.is_empty() { "everything" } else { "the selection" };
                    let any = !self.doc.is_empty();
                    let copy = ui.add_enabled_ui(any, |ui| pill(ui, "Copy", None, Look::Active, 44.0)).inner;
                    if copy.on_hover_text(format!("Copy {what} as an image (Ctrl+C)")).clicked() {
                        self.copy_image(ctx);
                    }
                    let export = ui.add_enabled_ui(any, |ui| pill(ui, "Export", None, Look::Plain, 44.0)).inner;
                    if export.on_hover_text(format!("Save {what} as PNG, JPEG or BMP (Ctrl+E)")).clicked() {
                        self.export_image(ctx);
                    }
                });
            });
        });
    }

    fn snip_menu(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        ui.label(RichText::new("What to snip").size(13.0).color(p.muted));
        for m in SnipMode::ALL {
            ui.radio_value(&mut self.settings.snip_mode, m, m.label());
        }
        ui.separator();
        ui.label(RichText::new("Wait first").size(13.0).color(p.muted));
        for d in [0u32, 3, 5, 10] {
            let label = if d == 0 { "No delay".to_owned() } else { format!("{d} seconds") };
            ui.radio_value(&mut self.settings.delay_secs, d, label);
        }
        ui.separator();
        if menu_item(ui, true, "Scrolling snip", "") {
            self.start_special(Purpose::Scroll);
        }
        if menu_item(ui, true, "Screen clip", "") {
            self.start_special(Purpose::Clip);
        }
        ui.separator();
        if menu_item(ui, true, "Recent snips", "Ctrl+R") {
            self.open_recent();
        }
    }

    fn zoom_button(&mut self, ctx: &egui::Context) {
        if self.doc.is_empty() {
            return;
        }
        let p = theme::current(ctx);
        // Clear of the bottom bars when the window is narrow.
        let lift = if ctx.viewport_rect().width() < 1240.0 { -100.0 } else { -36.0 };
        Area::new(Id::unique("zoom")).anchor(Align2::LEFT_BOTTOM, vec2(14.0, lift)).show(ctx, |ui| {
            let text = format!("{:.0}%", self.zoom_percent(ctx));
            let galley = ui.painter().layout_no_wrap(text.clone(), FontId::proportional(14.0), p.muted);
            let (rect, r) = ui.allocate_exact_size(galley.size() + vec2(20.0, 14.0), Sense::click());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Zoom, {text}")));
            if r.hovered() {
                ui.painter().rect_filled(rect, CornerRadius::same(12), theme::mix(p.ground, p.ink, 0.12));
            }
            ui.painter().galley(rect.center() - galley.size() * 0.5, galley, p.muted);
            focus_ring(ui, &r, rect, 12.0);
            let r = r.on_hover_text("Zoom");
            Popup::menu(&r).align(RectAlign::TOP_START).show(|ui| {
                if menu_item(ui, true, "Fit to window", "Ctrl+0") {
                    self.zoom_to_fit_content();
                }
                if menu_item(ui, true, "Actual size", "Ctrl+1") {
                    self.zoom_actual_pixels(ctx);
                }
                if menu_item(ui, true, "Zoom in", "Ctrl++") {
                    self.zoom_step(1.25);
                }
                if menu_item(ui, true, "Zoom out", "Ctrl+-") {
                    self.zoom_step(0.8);
                }
            });
        });
    }

    // ---------------------------------------------------------------- options bar

    /// Beside the selection, or above the tools while a drawing tool is in use.
    fn options_bar(&mut self, ctx: &egui::Context) {
        self.options_rect = Rect::NOTHING;
        if !matches!(self.interaction, Interaction::None) || self.crop_target.is_some() {
            return;
        }
        let p = theme::current(ctx);
        let bounds = self.canvas_rect;
        let area = if let Some(b) = self.doc.bounds_of(&self.selection) {
            let s = self.rect_to_screen(b);
            let below = s.min.y < TITLE_HEIGHT + 70.0 && s.max.y + 70.0 < bounds.max.y - 90.0;
            let (y, pivot) = if below { (s.max.y + 14.0, Align2::CENTER_TOP) } else { (s.min.y - 14.0, Align2::CENTER_BOTTOM) };
            Area::new(Id::unique("options")).fixed_pos(pos2(s.center().x, y)).pivot(pivot)
        } else if self.tool_style().is_some() {
            Area::new(Id::unique("options")).fixed_pos(pos2(bounds.center().x, bounds.max.y - 92.0)).pivot(Align2::CENTER_BOTTOM)
        } else {
            return;
        };
        let room = Rect::from_min_max(
            bounds.min + vec2(10.0, TITLE_HEIGHT + 2.0),
            bounds.max - vec2(if self.settings.show_layers { 104.0 } else { 10.0 }, 90.0),
        );
        let r = area.constrain_to(room).show(ctx, |ui| {
            bar(p, 24).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    self.options_content(ui);
                })
            })
        });
        self.options_rect = r.response.rect;
    }

    fn options_content(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.selection.is_empty() {
            // Settings for the next thing drawn with this tool.
            if let Some(mut kind) = self.tool_style() {
                style_controls(ui, &mut kind, false);
                self.remember_style(&kind);
            }
            return;
        }
        if let [id] = self.selection[..] {
            let Some(layer) = self.doc.get_mut(id) else { return };
            if layer.is_image() {
                if icon_button(ui, Icon::Crop, 36.0, false, "Crop (C)").clicked() {
                    self.set_tool(Tool::Crop);
                }
                if icon_button(ui, Icon::Text, 36.0, false, "Copy text from this snip (Ctrl+T)").clicked() {
                    self.read_text(&ctx);
                }
                if icon_button(ui, Icon::Pin, 36.0, false, "Pin on top of other windows").clicked() {
                    self.pin_selection(&ctx);
                }
            } else {
                let mut kind = layer.kind.clone();
                style_controls(ui, &mut kind, true);
                if kind != layer.kind {
                    layer.kind = kind.clone();
                    self.remember_style(&kind);
                }
            }
        } else {
            let p = theme::current(&ctx);
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{} selected", self.selection.len())).color(p.muted));
            if self.selected_images() >= 2 {
                let r = drop_button(ui, "Stitch", "Join the selected snips");
                Popup::menu(&r).show(|ui| self.stitch_menu(ui));
            }
        }
        divider(ui);
        if icon_button(ui, Icon::Copy, 36.0, false, "Duplicate (Ctrl+D)").clicked() {
            self.duplicate_selection();
        }
        if icon_button(ui, Icon::Trash, 36.0, false, "Delete (Del)").clicked() {
            self.delete_selection();
        }
        let more = icon_button(ui, Icon::More, 36.0, false, "More");
        Popup::menu(&more)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.selection_menu(ui));
    }

    /// Everything that can be done to the selected layers.
    pub(crate) fn selection_menu(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let sel = self.selection.clone();
        if sel.is_empty() {
            if menu_item(ui, true, "Paste", "Ctrl+V") {
                ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
            }
            if menu_item(ui, !self.doc.is_empty(), "Select all", "Ctrl+A") {
                self.select_all();
            }
            if menu_item(ui, !self.doc.is_empty(), "Fit to window", "Ctrl+0") {
                self.zoom_to_fit_content();
            }
            return;
        }
        if let [id] = sel[..] {
            if let Some(layer) = self.doc.get_mut(id) {
                let name = ui.label(RichText::new("Name").size(13.0));
                ui.add(egui::TextEdit::singleline(&mut layer.name).desired_width(210.0).margin(Margin::symmetric(10, 6)))
                    .labelled_by(name.id);
                if let LayerKind::Image(img) = &mut layer.kind {
                    let mut pct = img.scale * 100.0;
                    ui.horizontal(|ui| {
                        ui.label("Size");
                        if ui.add(DragValue::new(&mut pct).range(2.0..=2000.0).speed(0.5).max_decimals(0).suffix("%")).changed() {
                            img.scale = pct / 100.0;
                        }
                    });
                    let (w, h) = img.image.dimensions();
                    if menu_item(ui, !img.crop.is_full(w, h), "Undo crop", "") {
                        img.set_crop_keep_content(crate::model::CropRect::full(w, h));
                    }
                }
                ui.separator();
            }
        }
        if menu_item(ui, true, "Copy as image", "Ctrl+C") {
            self.copy_image(&ctx);
        }
        if menu_item(ui, true, "Copy text", "Ctrl+T") {
            self.read_text(&ctx);
        }
        if menu_item(ui, true, "Pin on top of other windows", "") {
            self.pin_selection(&ctx);
        }
        ui.separator();
        type Arrange = fn(&mut crate::model::Document, &[LayerId]);
        let arrange: [(&str, Arrange); 4] = [
            ("Bring to front", |d, s| d.bring_to_front(s)),
            ("Bring forward", |d, s| d.raise(s)),
            ("Send backward", |d, s| d.lower(s)),
            ("Send to back", |d, s| d.send_to_back(s)),
        ];
        for (label, f) in arrange {
            if menu_item(ui, true, label, "") {
                self.history.checkpoint(&self.doc);
                f(&mut self.doc, &sel);
            }
        }
        let shown = sel.iter().any(|id| self.doc.get(*id).is_some_and(|l| l.visible));
        if menu_item(ui, true, if shown { "Hide" } else { "Show" }, "") {
            self.history.checkpoint(&self.doc);
            for id in &sel {
                if let Some(l) = self.doc.get_mut(*id) {
                    l.visible = !shown;
                }
            }
        }
        ui.separator();
        if menu_item(ui, true, "Duplicate", "Ctrl+D") {
            self.duplicate_selection();
        }
        if menu_item(ui, true, "Delete", "Del") {
            self.delete_selection();
        }
    }

    fn selected_images(&self) -> usize {
        self.doc.layers.iter().filter(|l| l.is_image() && self.selection.contains(&l.id)).count()
    }

    fn stitch_menu(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if menu_item(ui, true, "Top to bottom", "") {
            self.stitch(&ctx, StitchDirection::Vertical);
        }
        if menu_item(ui, true, "Side by side", "") {
            self.stitch(&ctx, StitchDirection::Horizontal);
        }
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.label("Gap");
            ui.add(DragValue::new(&mut self.settings.stitch_gap).range(0.0..=200.0).suffix(" px"));
        });
    }

    // ---------------------------------------------------------------- layers

    fn layer_tiles(&mut self, ctx: &egui::Context) {
        if self.doc.is_empty() {
            return;
        }
        let p = theme::current(ctx);
        let tile = vec2(64.0, 48.0);
        let max_height = (ctx.viewport_rect().height() - 300.0).max(120.0);
        let mut clicked = None;
        let mut reveal = None;
        Area::new(Id::unique("layers")).anchor(Align2::RIGHT_CENTER, vec2(-18.0, -16.0)).show(ctx, |ui| {
            ui.set_width(tile.x + 12.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            let pitch = tile.y + 10.0;
            let count = self.doc.layers.len();
            let crowded = count as f32 * pitch + 20.0 > max_height;
            let list_height = if crowded { max_height - 72.0 } else { max_height };
            let scroll_id = Id::unique("layer scroll");
            let mut offset = ctx.data(|d| d.get_temp::<f32>(scroll_id)).unwrap_or(0.0);
            // Layers whose tile is mostly out of sight, at the last scroll position.
            let above = ((offset / pitch).round() as usize).min(count);
            let shown = (list_height / pitch).round() as usize;
            let page = (shown.max(2) - 1) as f32 * pitch;
            let mut jump = None;
            if crowded && more_layers(ui, above, Icon::Up, "above") {
                jump = Some((offset - page).max(0.0));
            }
            // An `Area` offers only the height it had before, so ask for the full height:
            // otherwise the list stays one tile tall after the first snip.
            let mut area = ScrollArea::vertical().max_height(list_height).min_scrolled_height(list_height);
            if let Some(to) = ctx.data_mut(|d| d.remove_temp::<f32>(scroll_id.with("jump"))) {
                area = area.vertical_scroll_offset(to);
            }
            let out = area.show(ui, |ui| {
                ui.add_space(6.0);
                let layers = self.doc.layers.clone(); // cheap: pixels are shared
                for layer in layers.iter().rev() {
                    let selected = self.selection.contains(&layer.id);
                    let (outer, r) = ui.allocate_exact_size(vec2(tile.x + 12.0, tile.y), Sense::click());
                    let rect = Rect::from_center_size(outer.center(), tile);
                    let state = if layer.visible { "" } else { " (hidden)" };
                    let label = format!("{}{state}", layer.name);
                    r.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, selected, &label));
                    let radius = CornerRadius::same(10);
                    let painter = ui.painter();
                    let fill = if r.hovered() { theme::mix(p.panel, p.ink, 0.12) } else { p.panel };
                    painter.rect_filled(rect, radius, fill);
                    if let LayerKind::Image(img) = &layer.kind {
                        let tex = self.textures.image(ctx, img);
                        let (w, h) = (img.image.width() as f32, img.image.height() as f32);
                        let c = img.crop;
                        // Fill the tile from the top-left of the visible part.
                        let k = (tile.x / c.w as f32).max(tile.y / c.h as f32);
                        let part = vec2(tile.x / k, tile.y / k);
                        let min = pos2(c.x as f32 / w, c.y as f32 / h);
                        let uv = Rect::from_min_size(min, vec2(part.x / w, part.y / h));
                        let tint = if layer.visible { Color32::WHITE } else { Color32::from_white_alpha(70) };
                        painter.add(egui::epaint::RectShape::filled(rect, radius, tint).with_texture(tex, uv));
                    } else {
                        let ink = if layer.visible { p.ink } else { p.ink.gamma_multiply(0.45) };
                        match &layer.kind {
                            LayerKind::Step(s) => {
                                painter.text(rect.center(), Align2::CENTER_CENTER, s.number, bold(17.0), ink);
                            }
                            kind => icons::paint(painter, rect.center(), 18.0, kind_icon(kind), ink),
                        }
                    }
                    if !layer.visible {
                        let d = vec2(18.0, 12.0);
                        painter.add(Shape::line_segment([rect.center() - d, rect.center() + d], Stroke::new(2.0, p.ink)));
                    }
                    if selected || r.has_focus() {
                        let ring = Stroke::new(if selected { 2.5 } else { 1.5 }, p.ink);
                        painter.rect_stroke(rect.expand(2.0), CornerRadius::same(12), ring, StrokeKind::Outside);
                    }
                    if r.clicked() {
                        clicked = Some(layer.id);
                    }
                    if r.double_clicked() {
                        reveal = Some(layer.bounds());
                    }
                    if r.secondary_clicked() && !selected {
                        self.finish_text_edit();
                        self.selection = vec![layer.id];
                    }
                    Popup::context_menu(&r)
                        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| self.selection_menu(ui));
                    r.on_hover_text(label);
                }
                ui.add_space(4.0);
            });
            offset = out.state.clamped_offset().y;
            ctx.data_mut(|d| d.insert_temp(scroll_id, offset));
            if crowded && more_layers(ui, count.saturating_sub(above + shown), Icon::Down, "below") {
                jump = Some(offset + page);
            }
            if let Some(to) = jump {
                ctx.data_mut(|d| d.insert_temp(scroll_id.with("jump"), to));
                ctx.request_repaint();
            }
            if self.doc.layers.iter().filter(|l| l.is_image() && l.visible).count() >= 2 {
                ui.vertical_centered(|ui| {
                    let text = egui::Button::new(RichText::new("Stitch").font(bold(13.0))).frame(false);
                    let r = ui.add(text).on_hover_text("Join your snips into one picture");
                    Popup::menu(&r).align(RectAlign::LEFT).show(|ui| self.stitch_menu(ui));
                });
            }
        });
        if let Some(id) = clicked {
            self.finish_text_edit();
            if ctx.input(|i| i.modifiers.command || i.modifiers.shift) {
                self.toggle_selected(id);
            } else {
                self.selection = vec![id];
            }
        }
        if reveal.is_some() {
            self.pending_reveal = reveal;
        }
    }
}

fn kind_icon(kind: &LayerKind) -> Icon {
    use crate::model::ShapeKind;
    match kind {
        LayerKind::Image(_) => Icon::Crop,
        LayerKind::Text(_) => Icon::Text,
        LayerKind::Stroke(s) if s.highlighter => Icon::Highlighter,
        LayerKind::Stroke(_) => Icon::Pen,
        LayerKind::Shape(s) => match s.kind {
            ShapeKind::Rectangle => Icon::Rectangle,
            ShapeKind::Ellipse => Icon::Ellipse,
            ShapeKind::Arrow => Icon::Arrow,
        },
        LayerKind::Redact(_) => Icon::Blur,
        LayerKind::Step(_) => Icon::Step,
    }
}

/// Controls for how a layer looks. The same ones edit a selected layer and set up a tool.
fn style_controls(ui: &mut Ui, kind: &mut LayerKind, existing: bool) {
    let px = |ui: &mut Ui, v: &mut f32, lo: f32, hi: f32, tip: &str| {
        ui.add(DragValue::new(v).range(lo..=hi).speed(0.25).max_decimals(0).suffix(" px"))
            .on_hover_text(format!("{tip} (drag, or click to type)"));
    };
    match kind {
        LayerKind::Image(_) => {}
        LayerKind::Text(t) => {
            let name = format!("{}{}", t.font.label(), if t.bold { " Bold" } else { "" });
            let r = drop_button(ui, &name, "Font");
            Popup::menu(&r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                let lib = text_render::library();
                for f in FontChoice::ALL.into_iter().filter(|f| lib.is_available(*f)) {
                    ui.radio_value(&mut t.font, f, RichText::new(f.label()).family(lib.egui_family(f, false)));
                }
                ui.separator();
                ui.checkbox(&mut t.bold, "Bold");
                let mut on = t.background.a() > 0;
                if ui.checkbox(&mut on, "Background").changed() {
                    t.background = if on { Color32::WHITE } else { Color32::TRANSPARENT };
                }
                if on {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (c, name) in DRAWING_COLORS {
                            if swatch(ui, c, name, same_rgb(c, t.background)).clicked() {
                                t.background = c;
                            }
                        }
                    });
                }
            });
            px(ui, &mut t.size, 6.0, 400.0, "Text size");
            divider(ui);
            color_button(ui, &mut t.color);
        }
        LayerKind::Stroke(s) => {
            px(ui, &mut s.width, 1.0, 80.0, "Thickness");
            divider(ui);
            color_button(ui, &mut s.color);
        }
        LayerKind::Shape(s) => {
            px(ui, &mut s.width, 1.0, 40.0, "Thickness");
            divider(ui);
            color_button(ui, &mut s.color);
        }
        LayerKind::Step(s) => {
            if existing {
                ui.add(DragValue::new(&mut s.number).range(1..=999).speed(0.05).prefix("No. ")).on_hover_text("Number");
            }
            px(ui, &mut s.size, 14.0, 200.0, "Size");
            divider(ui);
            color_button(ui, &mut s.color);
        }
        LayerKind::Redact(r) => {
            for mode in RedactMode::ALL {
                let look = if r.mode == mode { Look::Active } else { Look::Plain };
                if pill(ui, mode.label(), None, look, 36.0).clicked() {
                    r.mode = mode;
                }
            }
            if r.mode != RedactMode::Solid {
                px(ui, &mut r.strength, 6.0, 60.0, "Strength");
            }
        }
    }
}
