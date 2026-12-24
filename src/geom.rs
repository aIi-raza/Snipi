//! Small geometry helpers shared by on-screen drawing, hit testing and export, so
//! that every renderer produces exactly the same shapes.

use egui::{pos2, Pos2, Rect, Vec2};

/// Distance from `p` to the segment `a`–`b`.
pub fn dist_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 <= f32::EPSILON {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Distance from `p` to the outline of `r` (zero on the outline, positive inside or out).
pub fn dist_to_rect_outline(p: Pos2, r: Rect) -> f32 {
    if r.contains(p) {
        let dx = (p.x - r.min.x).min(r.max.x - p.x);
        let dy = (p.y - r.min.y).min(r.max.y - p.y);
        dx.min(dy)
    } else {
        let dx = (r.min.x - p.x).max(p.x - r.max.x).max(0.0);
        let dy = (r.min.y - p.y).max(p.y - r.max.y).max(0.0);
        (dx * dx + dy * dy).sqrt()
    }
}

pub fn point_in_triangle(p: Pos2, t: [Pos2; 3]) -> bool {
    let sign = |a: Pos2, b: Pos2, c: Pos2| (a.x - c.x) * (b.y - c.y) - (b.x - c.x) * (a.y - c.y);
    let d1 = sign(p, t[0], t[1]);
    let d2 = sign(p, t[1], t[2]);
    let d3 = sign(p, t[2], t[0]);
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

/// Arrow head length for a given stroke width.
pub fn arrow_head_len(width: f32) -> f32 {
    (width * 3.5).max(12.0)
}

/// Returns the end point of the shaft and the head triangle `[tip, left, right]`.
pub fn arrow_geometry(tail: Pos2, tip: Pos2, width: f32) -> (Pos2, [Pos2; 3]) {
    let v = tip - tail;
    let len = v.length();
    let dir = if len > f32::EPSILON { v / len } else { Vec2::X };
    let head_len = arrow_head_len(width).min(len.max(1.0));
    let half = head_len * 0.55;
    let base = tip - dir * head_len;
    let perp = dir.rot90();
    // Stop the shaft a little inside the head so round caps don't poke out of the tip.
    let shaft_end = base + dir * (head_len * 0.25).min(head_len);
    (shaft_end, [tip, base + perp * half, base - perp * half])
}

/// Polygon approximation of the ellipse inscribed in `r`.
pub fn ellipse_points(r: Rect, segments: usize) -> Vec<Pos2> {
    let c = r.center();
    let (rx, ry) = (r.width() * 0.5, r.height() * 0.5);
    (0..segments)
        .map(|i| {
            let t = i as f32 / segments as f32 * std::f32::consts::TAU;
            pos2(c.x + rx * t.cos(), c.y + ry * t.sin())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_distance() {
        let a = pos2(0.0, 0.0);
        let b = pos2(10.0, 0.0);
        assert_eq!(dist_to_segment(pos2(5.0, 3.0), a, b), 3.0);
        assert_eq!(dist_to_segment(pos2(-4.0, 3.0), a, b), 5.0);
        assert_eq!(dist_to_segment(pos2(1.0, 1.0), a, a), 2f32.sqrt());
    }

    #[test]
    fn rect_outline_distance() {
        let r = Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 10.0));
        assert_eq!(dist_to_rect_outline(pos2(5.0, 1.0), r), 1.0);
        assert_eq!(dist_to_rect_outline(pos2(13.0, 14.0), r), 5.0);
    }

    #[test]
    fn arrow_tip_is_tip() {
        let (shaft_end, head) = arrow_geometry(pos2(0.0, 0.0), pos2(100.0, 0.0), 4.0);
        assert_eq!(head[0], pos2(100.0, 0.0));
        assert!(shaft_end.x < 100.0 && shaft_end.x > 80.0);
        assert!(point_in_triangle(pos2(95.0, 0.0), head));
        assert!(!point_in_triangle(pos2(50.0, 0.0), head));
    }
}
