//! Snipi entry point.
//!
//! Usage: `snipi.exe [--background] [project.snipi | image.png ...]`
//!
//! `--background` starts hidden in the system tray (used by "Start with Windows").

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;

fn main() -> eframe::Result {
    let mut background = false;
    let mut files: Vec<PathBuf> = Vec::new();
    for arg in std::env::args_os().skip(1) {
        if arg == snipi::autostart::BACKGROUND_FLAG {
            background = true;
        } else {
            files.push(PathBuf::from(arg));
        }
    }

    // Only one Snipi at a time: if it is already running (e.g. in the tray), bring it
    // forward and hand it any files, then quit.
    if snipi::tray::forward_to_running_instance(&files, !background) {
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Snipi")
            .with_app_id("snipi")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([900.0, 560.0])
            .with_decorations(false)
            .with_icon(Arc::new(snipi::icons::app_icon(64)))
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Snipi",
        options,
        Box::new(move |cc| Ok(Box::new(snipi::app::SnipiApp::new(cc, files, background)))),
    )
}
