//! Snipi — a Windows screenshot, annotation and snip-stitching tool.
//!
//! The crate is a library (so the document model, renderer and project format can be
//! tested and scripted on their own) plus a thin `main.rs` that starts the GUI.

pub mod app;
pub mod autostart;
pub mod canvas;
pub mod capture;
pub mod chrome;
pub mod dialogs;
pub mod export;
pub mod float;
pub mod geom;
pub mod history;
pub mod hotkey;
pub mod icons;
pub mod model;
pub mod ocr;
pub mod overlay;
pub mod project;
pub mod recent;
pub mod record;
pub mod scroll;
pub mod settings;
pub mod snip;
pub mod text_render;
pub mod theme;
pub mod tools;
pub mod tray;

/// Debug builds go by another name, so they keep their own settings and can run beside
/// an installed Snipi.
pub const APP: &str = if cfg!(debug_assertions) { "Snipi-dev" } else { "Snipi" };
