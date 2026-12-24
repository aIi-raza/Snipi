//! The "Mountain storm" palette and the egui styling built from it. Five colours, used
//! in a dark and a light arrangement; everything the interface draws comes from here.

use egui::{vec2, Color32, CornerRadius, Stroke};
use serde::{Deserialize, Serialize};

const CROW_FEATHER: Color32 = Color32::from_rgb(0x14, 0x21, 0x28);
const CHIMNEY_SMOKE: Color32 = Color32::from_rgb(0x3B, 0x40, 0x47);
const SMOKEY_STONE: Color32 = Color32::from_rgb(0x9C, 0x9B, 0xA1);
const URBAN_GREY: Color32 = Color32::from_rgb(0xCA, 0xCA, 0xCC);
const LATTEO: Color32 = Color32::from_rgb(0xE8, 0xE8, 0xE6);

/// Selection outlines sit on arbitrary pictures, so they pair a dark and a light line.
pub const OUTLINE_DARK: Color32 = CROW_FEATHER;
pub const OUTLINE_LIGHT: Color32 = LATTEO;
/// The recording light.
pub const RECORDING: Color32 = Color32::from_rgb(0xD9, 0x2D, 0x3A);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeChoice {
    /// Follow the Windows light/dark setting.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::System => "Same as Windows",
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
        }
    }

    pub fn preference(self) -> egui::ThemePreference {
        match self {
            ThemeChoice::System => egui::ThemePreference::System,
            ThemeChoice::Light => egui::ThemePreference::Light,
            ThemeChoice::Dark => egui::ThemePreference::Dark,
        }
    }

    /// Resolve without egui (for the native popup and pinned windows).
    pub fn is_dark(self) -> bool {
        match self {
            ThemeChoice::System => !windows_uses_light(),
            ThemeChoice::Light => false,
            ThemeChoice::Dark => true,
        }
    }
}

#[cfg(windows)]
fn windows_uses_light() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value = wide("AppsUseLightTheme");
    let (mut data, mut size) = (1u32, 4u32);
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut _,
            &mut size,
        )
    };
    rc != 0 || data != 0
}

#[cfg(not(windows))]
fn windows_uses_light() -> bool {
    true
}

/// Colour roles.
pub struct Palette {
    /// Behind the snips.
    pub ground: Color32,
    /// Floating bars, tiles, menus and dialogs.
    pub panel: Color32,
    pub ink: Color32,
    /// Quiet text; readable on both `ground` and `panel`.
    pub muted: Color32,
    /// The one main action (New snip).
    pub primary: Color32,
    pub on_primary: Color32,
    /// The tool in use, and Copy.
    pub active: Color32,
    pub on_active: Color32,
    /// Ordinary buttons and fields on a panel.
    pub soft: Color32,
    pub line: Color32,
}

static DARK: Palette = Palette {
    ground: CHIMNEY_SMOKE,
    panel: CROW_FEATHER,
    ink: LATTEO,
    muted: URBAN_GREY,
    primary: LATTEO,
    on_primary: CROW_FEATHER,
    active: URBAN_GREY,
    on_active: CROW_FEATHER,
    soft: CHIMNEY_SMOKE,
    line: SMOKEY_STONE,
};

static LIGHT: Palette = Palette {
    ground: URBAN_GREY,
    panel: LATTEO,
    ink: CROW_FEATHER,
    muted: CHIMNEY_SMOKE,
    primary: CROW_FEATHER,
    on_primary: LATTEO,
    active: CHIMNEY_SMOKE,
    on_active: LATTEO,
    soft: URBAN_GREY,
    line: SMOKEY_STONE,
};

pub fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

pub fn current(ctx: &egui::Context) -> &'static Palette {
    palette(ctx.theme() == egui::Theme::Dark)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Install both themes' styles; egui picks one from the theme preference.
pub fn install(ctx: &egui::Context) {
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let p = palette(theme == egui::Theme::Dark);
        ctx.style_mut_of(theme, |style| {
            style.spacing.button_padding = vec2(10.0, 6.0);
            style.spacing.item_spacing = vec2(8.0, 8.0);
            style.spacing.interact_size.y = 32.0;
            let v = &mut style.visuals;
            v.panel_fill = p.ground;
            v.window_fill = p.panel;
            v.window_stroke = Stroke::NONE;
            v.window_corner_radius = CornerRadius::same(20);
            v.menu_corner_radius = CornerRadius::same(14);
            v.extreme_bg_color = p.soft;
            v.faint_bg_color = p.soft;
            v.hyperlink_color = p.ink;
            v.weak_text_color = Some(p.muted);
            v.selection.bg_fill = p.active;
            v.selection.stroke = Stroke::new(1.0, p.on_active);
            let shadow = Color32::from_black_alpha(70);
            v.window_shadow = egui::Shadow { offset: [0, 10], blur: 28, spread: 0, color: shadow };
            v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: shadow };
            let w = &mut v.widgets;
            w.noninteractive.fg_stroke = Stroke::new(1.0, p.ink);
            w.noninteractive.bg_stroke = Stroke::new(1.0, p.line.gamma_multiply(0.5));
            w.noninteractive.bg_fill = p.panel;
            w.noninteractive.weak_bg_fill = p.panel;
            for (state, amount) in [
                (&mut w.inactive, 0.0),
                (&mut w.hovered, 0.14),
                (&mut w.active, 0.24),
                (&mut w.open, 0.14),
            ] {
                let fill = mix(p.soft, p.ink, amount);
                state.bg_fill = fill;
                state.weak_bg_fill = fill;
                state.fg_stroke = Stroke::new(1.5, p.ink);
                state.bg_stroke = Stroke::NONE;
                state.expansion = 0.0;
            }
            // Keyboard focus is drawn with the hovered/active stroke.
            w.hovered.bg_stroke = Stroke::new(1.5, p.line);
            w.active.bg_stroke = Stroke::new(1.5, p.ink);
            // Unchecked boxes and slider rails need an edge against the panel.
            w.inactive.bg_stroke = Stroke::new(1.0, p.line.gamma_multiply(0.5));
            for state in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
                state.corner_radius = CornerRadius::same(10);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let (x, y) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (x + 0.05) / (y + 0.05)
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        for p in [&DARK, &LIGHT] {
            for (text, behind) in [
                (p.ink, p.ground),
                (p.ink, p.panel),
                (p.ink, p.soft),
                (p.muted, p.ground),
                (p.muted, p.panel),
                (p.on_primary, p.primary),
                (p.on_active, p.active),
            ] {
                assert!(contrast(text, behind) >= 4.5, "{text:?} on {behind:?}");
            }
        }
    }
}
