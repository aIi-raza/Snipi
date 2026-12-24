//! Snipi — a Windows screenshot, annotation and snip-stitching tool.
//!
//! The crate is a library (so the document model, renderer and project format can be
//! tested and scripted on their own) plus a thin `main.rs` that starts the GUI.

pub mod app;
pub mod autostart;
pub mod canvas;
pub mod capture;
pub mod export;
pub mod geom;
pub mod history;
pub mod hotkey;
pub mod icons;
pub mod model;
pub mod overlay;
pub mod project;
pub mod snip;
pub mod text_render;
pub mod tray;
