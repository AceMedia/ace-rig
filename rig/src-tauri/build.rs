//! Builds the taskbar library (`../taskbar-hook/dll`) before the app and puts it where
//! `tauri.conf.json` picks it up as a resource: next to ace-rig.exe, both in `target/` and
//! in the installer.

use std::path::Path;
use std::process::Command;

fn main() {
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        taskbar_library();
    }
    tauri_build::build()
}

fn taskbar_library() {
    let from = Path::new("../taskbar-hook");
    for p in ["Cargo.toml", "Cargo.lock", "src", "dll"] {
        println!("cargo:rerun-if-changed={}", from.join(p).display());
    }
    let var = |n: &str| std::env::var(n).unwrap_or_default();
    // Its own target folder: cargo is holding ours while this runs.
    let target_dir = Path::new(&var("OUT_DIR")).join("taskbar-hook");
    let status = Command::new(var("CARGO"))
        .args(["build", "--release", "--locked", "-p", "ace-taskbar-hook", "--target", &var("TARGET"), "--manifest-path"])
        .arg(from.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        // Set by clippy and rust-analyzer for the app's own crates.
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .status()
        .expect("cargo did not start");
    assert!(status.success(), "the taskbar library did not build");
    let built = target_dir.join(var("TARGET")).join("release").join("ace_taskbar_hook.dll");
    let bytes = std::fs::read(&built).expect("the taskbar library was not built");
    let to = Path::new("hook/ace_taskbar_hook.dll");
    // Written only when it is new: tauri watches it, and would build again and again.
    if std::fs::read(to).ok().as_deref() != Some(&bytes) {
        std::fs::create_dir_all("hook").and_then(|_| std::fs::write(to, bytes)).expect("the taskbar library could not be copied");
    }
}
