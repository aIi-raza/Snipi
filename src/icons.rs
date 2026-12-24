//! Toolbar icons drawn as vectors (crisp at any DPI, no icon font needed).

use egui::{pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui};

use crate::app::ACCENT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Select,
    Text,
    Pen,
    Highlighter,
    Rectangle,
    Ellipse,
    Arrow,
    Crop,
    Undo,
    Redo,
}

pub fn icon_button(ui: &mut Ui, icon: Icon, selected: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let radius = CornerRadius::same(6);
        if selected {
            painter.rect_filled(rect, radius, ACCENT.gamma_multiply(0.18));
            painter.rect_stroke(rect, radius, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
        } else if resp.hovered() {
            painter.rect_filled(rect, radius, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        let color = if selected { ACCENT } else { ui.visuals().text_color() };
        paint_icon(painter, rect.shrink(7.0), icon, color);
    }
    resp.on_hover_text(tooltip)
}

pub fn swatch(ui: &mut Ui, color: Color32, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 32.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let c = rect.center();
        if selected {
            painter.circle_stroke(c, 10.0, Stroke::new(2.0, ACCENT));
        } else if resp.hovered() {
            painter.circle_stroke(c, 10.0, Stroke::new(1.0, ui.visuals().weak_text_color()));
        }
        painter.circle_filled(c, 7.5, color);
        painter.circle_stroke(c, 7.5, Stroke::new(1.0, Color32::from_black_alpha(60)));
    }
    resp
}

fn paint_icon(p: &Painter, r: Rect, icon: Icon, color: Color32) {
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    let s = Stroke::new(1.6, color);
    match icon {
        Icon::Select => {
            let pts = vec![
                at(0.22, 0.02),
                at(0.22, 0.82),
                at(0.42, 0.64),
                at(0.56, 0.96),
                at(0.70, 0.90),
                at(0.56, 0.58),
                at(0.84, 0.58),
            ];
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Text => {
            let s = Stroke::new(2.2, color);
            p.line_segment([at(0.12, 0.12), at(0.88, 0.12)], s);
            p.line_segment([at(0.5, 0.12), at(0.5, 0.92)], s);
            p.line_segment([at(0.34, 0.92), at(0.66, 0.92)], Stroke::new(1.6, color));
        }
        Icon::Pen => {
            let body = vec![at(0.78, 0.04), at(0.96, 0.22), at(0.32, 0.86), at(0.14, 0.68)];
            p.add(Shape::closed_line(body, s));
            p.add(Shape::convex_polygon(vec![at(0.14, 0.68), at(0.32, 0.86), at(0.04, 0.96)], color, Stroke::NONE));
        }
        Icon::Highlighter => {
            p.line_segment([at(0.04, 0.88), at(0.96, 0.88)], Stroke::new(4.0, Color32::from_rgb(255, 214, 0)));
            let body = vec![at(0.62, 0.04), at(0.90, 0.32), at(0.48, 0.74), at(0.20, 0.46)];
            p.add(Shape::closed_line(body, s));
            p.line_segment([at(0.20, 0.46), at(0.30, 0.72)], s);
            p.line_segment([at(0.48, 0.74), at(0.30, 0.72)], s);
        }
        Icon::Rectangle => {
            p.rect_stroke(Rect::from_min_max(at(0.06, 0.16), at(0.94, 0.84)), CornerRadius::same(1), s, StrokeKind::Middle);
        }
        Icon::Ellipse => {
            let rr = Rect::from_min_max(at(0.04, 0.14), at(0.96, 0.86));
            p.add(Shape::closed_line(crate::geom::ellipse_points(rr, 40), s));
        }
        Icon::Arrow => {
            p.line_segment([at(0.08, 0.92), at(0.80, 0.20)], Stroke::new(1.8, color));
            p.add(Shape::convex_polygon(vec![at(0.96, 0.04), at(0.90, 0.46), at(0.54, 0.10)], color, Stroke::NONE));
        }
        Icon::Crop => {
            let s = Stroke::new(1.8, color);
            p.add(Shape::line(vec![at(0.22, 0.0), at(0.22, 0.78), at(1.0, 0.78)], s));
            p.add(Shape::line(vec![at(0.0, 0.22), at(0.78, 0.22), at(0.78, 1.0)], s));
        }
        Icon::Undo | Icon::Redo => {
            let flip = icon == Icon::Redo;
            let fx = |x: f32| if flip { 1.0 - x } else { x };
            let c = at(fx(0.52), 0.58);
            let radius = r.width() * 0.36;
            let arc: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let t = std::f32::consts::PI * (1.0 + i as f32 / 16.0 * 1.1);
                    let x = (t.cos() * radius) * if flip { -1.0 } else { 1.0 };
                    c + vec2(x, t.sin() * radius)
                })
                .collect();
            let start = arc[0];
            p.add(Shape::line(arc, s));
            p.add(Shape::convex_polygon(
                vec![start + vec2(0.0, 5.0), start + vec2(if flip { 4.5 } else { -4.5 }, -1.5), start + vec2(if flip { -4.5 } else { 4.5 }, -1.5)],
                color,
                Stroke::NONE,
            ));
        }
    }
}

/// The window/taskbar icon: a rounded accent square with white crop marks.
pub fn app_icon(size: u32) -> egui::IconData {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let radius = s * 0.22;
    let inside_rounded = |x: f32, y: f32| {
        let cx = x.clamp(radius, s - radius);
        let cy = y.clamp(radius, s - radius);
        (x - cx).powi(2) + (y - cy).powi(2) <= radius * radius
    };
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let i = ((y * size + x) * 4) as usize;
            if !inside_rounded(fx, fy) {
                continue;
            }
            let mut c = [0u8, 103, 192, 255];
            let (u, v) = (fx / s, fy / s);
            let t = 0.075;
            let mark1 = (u - 0.30).abs() < t / 2.0 && (0.16..0.72).contains(&v)
                || (v - 0.70).abs() < t / 2.0 && (0.30..0.84).contains(&u);
            let mark2 = (u - 0.70).abs() < t / 2.0 && (0.28..0.84).contains(&v)
                || (v - 0.30).abs() < t / 2.0 && (0.16..0.70).contains(&u);
            if mark1 || mark2 {
                c = [255, 255, 255, 255];
            }
            rgba[i..i + 4].copy_from_slice(&c);
        }
    }
    egui::IconData { rgba, width: size, height: size }
}
