//! Puts the app icon inside `snipi.exe`, so the Start menu, taskbar pins and File Explorer
//! can show it. (The window and tray icons are drawn at run time instead.)

use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/snipi.rc");
    println!("cargo:rerun-if-changed=assets/snipi.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join(if msvc { "snipi.res" } else { "snipi.o" });
    let mut tool = if msvc {
        let mut c = Command::new("rc.exe");
        c.args(["/nologo", "/i", "assets", "/fo"]).arg(&out).arg("assets/snipi.rc");
        c
    } else {
        let mut c = Command::new("windres");
        c.args(["-I", "assets", "assets/snipi.rc", "-O", "coff", "-o"]).arg(&out);
        c
    };
    // Snipi still works without it, so a missing tool is only worth a warning.
    match tool.status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", out.display()),
        _ => println!("cargo:warning=No resource compiler found, so snipi.exe will have no icon"),
    }
}
