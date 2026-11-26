//! Developer hooks, driven by environment variables (unused in normal runs). The editor's own
//! (`NEVIS_SELECT`, `NEVIS_CLICK`, `NEVIS_TYPE`) are in `editor.rs`, the timing runs in
//! `bench.rs`.
//!
//! - `NEVIS_SNAPSHOT=out.png`: a picture of the window after its first paint (after `NEVIS_WAIT`,
//!   default 500 ms, then `NEVIS_SETTLE`, default 300 ms, as GTK nevis), then quit.
//! - `NEVIS_CONTROL=/path/cmds`: every 300 ms, if that file exists, its lines are run in order
//!   and the file is deleted (loom's `LOOM_CONTROL` protocol). Lines: `quit`, `snap:<file.png>`.
//! - `NEVIS_APP_ID=dev.shirvani.Nevis<Suffix>`: the window's Wayland app id (`main.rs`).
//! - Test runs keep away from the real settings and themes with `XDG_CONFIG_HOME=<dir>`.
//!
//! Pictures need headless gamescope (`app/bench/shot.sh`, or `gamescope --backend headless
//! --expose-wayland -- nevis-gpui note.md`): GPUI can't render a window offscreen on Linux, and
//! a compositor may draw no frames for a window on a hidden workspace.
//! shortcut: gamescope only; implement GPUI's `render_to_image` for Linux to snap anywhere.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{App, AppContext, AsyncApp};

/// Called after each paint: the first one starts `NEVIS_SNAPSHOT`'s wait.
pub fn painted(cx: &mut App) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    let Some(path) = std::env::var_os("NEVIS_SNAPSHOT").map(PathBuf::from) else {
        return;
    };
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let ms = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let wait = Duration::from_millis(ms("NEVIS_WAIT", 500) + ms("NEVIS_SETTLE", 300));
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(wait).await;
        if let Err(err) = cx.background_spawn(async move { snap(&path) }).await {
            eprintln!("nevis-gpui: NEVIS_SNAPSHOT: {err}");
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Starts following `NEVIS_CONTROL`, if set.
pub fn start(cx: &mut App) {
    if let Some(path) = std::env::var_os("NEVIS_CONTROL").map(PathBuf::from) {
        cx.spawn(async move |cx: &mut AsyncApp| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if let Err(err) = std::fs::remove_file(&path) {
                    eprintln!("nevis-gpui: NEVIS_CONTROL: {err}");
                }
                for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    let result = match line.split_once(':').unwrap_or((line, "")) {
                        ("quit", _) => {
                            cx.update(|cx| cx.quit());
                            Ok(())
                        }
                        ("snap", file) => {
                            let file = PathBuf::from(file);
                            cx.background_spawn(async move { snap(&file) }).await
                        }
                        _ => Err("not a command (quit, snap:<file.png>)".to_owned()),
                    };
                    if let Err(err) = result {
                        eprintln!("nevis-gpui: NEVIS_CONTROL: {line}: {err}");
                    }
                }
            }
        })
        .detach();
    }
}

/// A picture of gamescope's screen (the window, alone in it), once it is written. Blocks: run
/// it on a background thread.
fn snap(path: &Path) -> Result<(), String> {
    let display = std::env::var("GAMESCOPE_WAYLAND_DISPLAY")
        .ok()
        .or_else(|| {
            std::env::var("WAYLAND_DISPLAY")
                .ok()
                .filter(|d| d.starts_with("gamescope"))
        })
        .ok_or("pictures need headless gamescope (see devhooks.rs)")?;
    // An older picture there would pass for the new one.
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let status = std::process::Command::new("gamescopectl")
        .arg("screenshot")
        .arg(path)
        .env("GAMESCOPE_WAYLAND_DISPLAY", display)
        .status()
        .map_err(|e| format!("gamescopectl: {e}"))?;
    if !status.success() {
        return Err(format!("gamescopectl: {status}"));
    }
    // gamescope writes it at its next frame; quitting before then would lose it (gamescope ends
    // with its only client).
    for _ in 0..50 {
        if std::fs::metadata(path).is_ok_and(|m| m.len() > 0) {
            std::thread::sleep(Duration::from_millis(200));
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("{}: not written in 5 s", path.display()))
}
