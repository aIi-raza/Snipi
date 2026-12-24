//! Preferences remembered between runs, in `%APPDATA%\Snipi\settings.json`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::hotkey::Combo;
use crate::snip::SnipMode;
use crate::theme::ThemeChoice;
use crate::tools::ToolSettings;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub snip_mode: SnipMode,
    pub delay_secs: u32,
    /// Put every new snip on the clipboard straight away.
    pub auto_copy: bool,
    /// Offer a small popup, rather than the editor, for snips taken from the tray.
    pub popup: bool,
    pub keep_recent: bool,
    pub recent_limit: usize,
    pub print_screen: bool,
    pub hotkey: Combo,
    pub export_transparent: bool,
    pub stitch_gap: f32,
    pub show_layers: bool,
    pub tools: ToolSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            snip_mode: SnipMode::Rectangle,
            delay_secs: 0,
            auto_copy: true,
            popup: true,
            keep_recent: true,
            recent_limit: 50,
            print_screen: true,
            hotkey: Combo::default(),
            export_transparent: false,
            stitch_gap: 0.0,
            show_layers: true,
            tools: ToolSettings::default(),
        }
    }
}

/// Settings as shared by the UI, hotkey, tray and snip threads.
pub type Shared = Arc<Mutex<Settings>>;

pub fn lock(shared: &Shared) -> MutexGuard<'_, Settings> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(crate::APP).join("settings.json"))
}

/// Missing or unreadable settings fall back to the defaults.
pub fn load() -> Settings {
    path().and_then(|p| std::fs::read(p).ok()).map(|b| parse(&b)).unwrap_or_default()
}

fn parse(bytes: &[u8]) -> Settings {
    serde_json::from_slice(bytes).unwrap_or_default()
}

pub fn save(s: &Settings) -> Result<(), String> {
    let path = path().ok_or("No settings folder.")?;
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().expect("has a parent"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
        std::fs::rename(&tmp, &path)
    };
    write().map_err(|e| format!("Could not save your settings: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_fallbacks() {
        let s = Settings { theme: ThemeChoice::Light, auto_copy: false, stitch_gap: 12.0, ..Default::default() };
        assert_eq!(parse(&serde_json::to_vec(&s).unwrap()), s);
        // Unknown and missing fields are fine; garbage gives the defaults.
        let old = parse(br#"{"theme":"Dark","someday":1}"#);
        assert_eq!(old.theme, ThemeChoice::Dark);
        assert!(old.auto_copy);
        assert_eq!(parse(b"nope"), Settings::default());
    }
}
