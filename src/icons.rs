//! Interface icons as tiny vector paths on a 24 x 24 grid. The same shapes are drawn by
//! egui in the editor and by tiny-skia in the native popup.

use egui::{pos2, Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Select, Crop, Text, Arrow, Rectangle, Ellipse, Pen, Highlighter, Step, Blur,
    Undo, Redo, Copy, Plus, Down, Trash, Close, Minimize, Maximize, Restore, Pin, Save, More,
    Scroll, Clip, Play, Folder, Up,
}

impl Icon {
    pub const ALL: [Icon; 28] = [
        Icon::Select, Icon::Crop, Icon::Text, Icon::Arrow, Icon::Rectangle, Icon::Ellipse, Icon::Pen,
        Icon::Highlighter, Icon::Step, Icon::Blur, Icon::Undo, Icon::Redo, Icon::Copy, Icon::Plus,
        Icon::Down, Icon::Trash, Icon::Close, Icon::Minimize, Icon::Maximize, Icon::Restore, Icon::Pin,
        Icon::Save, Icon::More, Icon::Scroll, Icon::Clip, Icon::Play, Icon::Folder, Icon::Up,
    ];

    /// Commands: `M x y`, `L x y`, `C` (cubic), `O cx cy rx ry` (ellipse), `Z`. All absolute.
    fn path(self) -> &'static str {
        match self {
            Icon::Select => "M 6 3 L 18 13 L 12 13.8 L 9.5 20 Z",
            Icon::Crop => "M 7 2 L 7 17 L 22 17 M 2 7 L 17 7 L 17 22",
            Icon::Text => "M 5 7 L 5 4 L 19 4 L 19 7 M 12 4 L 12 20 M 9 20 L 15 20",
            Icon::Arrow => "M 5 19 L 19 5 M 10 5 L 19 5 L 19 14",
            Icon::Rectangle => "M 4 6 L 20 6 L 20 18 L 4 18 Z",
            Icon::Ellipse => "O 12 12 9 7",
            Icon::Pen => "M 4 20 L 5 16 L 16 5 L 19 8 L 8 19 Z",
            Icon::Highlighter => "M 4 21 L 20 21 M 8 15 L 16 4 L 20 7 L 12 18 L 8 18 Z",
            Icon::Step => "O 12 12 9 9 M 10 9 L 12 7.5 L 12 16",
            Icon::Blur => "M 12 3 C 12 3 18 9.5 18 14 C 18 17.3 15.3 20 12 20 C 8.7 20 6 17.3 6 14 C 6 9.5 12 3 12 3 Z M 12 17 C 13.7 17 15 15.7 15 14",
            Icon::Undo => "M 9 5 L 4 10 L 9 15 M 4 10 L 14 10 C 17 10 19 12 19 15 C 19 18 17 20 14 20 L 11 20",
            Icon::Redo => "M 15 5 L 20 10 L 15 15 M 20 10 L 10 10 C 7 10 5 12 5 15 C 5 18 7 20 10 20 L 13 20",
            Icon::Copy => "M 9 9 L 20 9 L 20 20 L 9 20 Z M 5 15 L 4 15 L 4 4 L 15 4 L 15 5",
            Icon::Plus => "M 12 5 L 12 19 M 5 12 L 19 12",
            Icon::Down => "M 6 9 L 12 15 L 18 9",
            Icon::Up => "M 6 15 L 12 9 L 18 15",
            Icon::Trash => "M 4 7 L 20 7 M 9 7 L 9 4 L 15 4 L 15 7 M 6 7 L 7 20 L 17 20 L 18 7",
            Icon::Close => "M 6 6 L 18 18 M 18 6 L 6 18",
            Icon::Minimize => "M 6 12 L 18 12",
            Icon::Maximize => "M 6 6 L 18 6 L 18 18 L 6 18 Z",
            Icon::Restore => "M 5 9 L 15 9 L 15 19 L 5 19 Z M 9 9 L 9 5 L 19 5 L 19 15 L 15 15",
            Icon::Pin => "M 9 3 L 15 3 L 14 10 L 18 14 L 6 14 L 10 10 Z M 12 14 L 12 21",
            Icon::Save => "M 5 4 L 16 4 L 19 7 L 19 20 L 5 20 Z M 8 4 L 8 9 L 15 9 L 15 4 M 8 20 L 8 14 L 16 14 L 16 20",
            Icon::Scroll => "M 6 3 L 18 3 L 18 13 M 6 3 L 6 13 M 12 9 L 12 21 M 8 17 L 12 21 L 16 17",
            Icon::Clip => "M 3 7 L 15 7 L 15 17 L 3 17 Z M 15 11 L 21 8 L 21 16 L 15 13",
            Icon::Play => "M 8 5 L 19 12 L 8 19 Z",
            Icon::Folder => "M 3 19 L 3 5 L 9 5 L 11 8 L 21 8 L 21 19 Z",
            Icon::More => "O 5.5 12 0.9 0.9 O 12 12 0.9 0.9 O 18.5 12 0.9 0.9",
        }
    }

    /// Flattened outlines in grid units, each with a "closed" flag.
    pub fn outlines(self) -> Vec<(Vec<Pos2>, bool)> {
        let mut out: Vec<(Vec<Pos2>, bool)> = Vec::new();
        let mut words = self.path().split_ascii_whitespace();
        while let Some(cmd) = words.next() {
            let mut num = || words.next().and_then(|w| w.parse::<f32>().ok()).expect("icon path number");
            match cmd {
                "M" => out.push((vec![pos2(num(), num())], false)),
                "L" => {
                    let p = pos2(num(), num());
                    out.last_mut().expect("M first").0.push(p);
                }
                "C" => {
                    let (c1, c2, end) = (pos2(num(), num()), pos2(num(), num()), pos2(num(), num()));
                    let pts = &mut out.last_mut().expect("M first").0;
                    let a = *pts.last().expect("M first");
                    for i in 1..=10 {
                        let t = i as f32 / 10.0;
                        let u = 1.0 - t;
                        let v = a.to_vec2() * (u * u * u)
                            + c1.to_vec2() * (3.0 * u * u * t)
                            + c2.to_vec2() * (3.0 * u * t * t)
                            + end.to_vec2() * (t * t * t);
                        pts.push(v.to_pos2());
                    }
                }
                "O" => {
                    let (cx, cy, rx, ry) = (num(), num(), num(), num());
                    let r = Rect::from_center_size(pos2(cx, cy), egui::vec2(rx, ry) * 2.0);
                    out.push((crate::geom::ellipse_points(r, 36), true));
                }
                "Z" => out.last_mut().expect("M first").1 = true,
                other => panic!("bad icon command {other}"),
            }
        }
        out
    }
}

/// Draw `icon` centred on `center`, `size` points across.
pub fn paint(p: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let k = size / 24.0;
    let stroke = Stroke::new(1.8 * k.max(0.8), color);
    for (pts, closed) in icon.outlines() {
        let pts: Vec<Pos2> = pts.iter().map(|q| center + (*q - pos2(12.0, 12.0)) * k).collect();
        p.add(if closed { Shape::closed_line(pts, stroke) } else { Shape::line(pts, stroke) });
    }
}

/// The window/taskbar icon: a rounded light square with dark crop marks.
pub fn app_icon(size: u32) -> egui::IconData {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let radius = s * 0.24;
    let coverage = |x: f32, y: f32| {
        let cx = x.clamp(radius, s - radius);
        let cy = y.clamp(radius, s - radius);
        (radius + 0.5 - ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()).clamp(0.0, 1.0)
    };
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (u, v) = (fx / s, fy / s);
            let t = 0.09;
            let mark1 = (u - 0.30).abs() < t / 2.0 && (0.16..0.74).contains(&v)
                || (v - 0.70).abs() < t / 2.0 && (0.26..0.84).contains(&u);
            let mark2 = (u - 0.70).abs() < t / 2.0 && (0.26..0.84).contains(&v)
                || (v - 0.30).abs() < t / 2.0 && (0.16..0.74).contains(&u);
            let c = if mark1 || mark2 { [0x14, 0x21, 0x28] } else { [0xE8, 0xE8, 0xE6] };
            let i = ((y * size + x) * 4) as usize;
            rgba[i..i + 3].copy_from_slice(&c);
            rgba[i + 3] = (coverage(fx, fy) * 255.0) as u8;
        }
    }
    egui::IconData { rgba, width: size, height: size }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_and_stays_on_the_grid() {
        let grid = Rect::from_min_max(pos2(1.0, 1.0), pos2(23.0, 23.0));
        for icon in Icon::ALL {
            let outlines = icon.outlines();
            assert!(!outlines.is_empty());
            for (pts, _) in outlines {
                assert!(pts.len() >= 2 && pts.iter().all(|p| grid.contains(*p)), "{icon:?}");
            }
        }
    }
}
