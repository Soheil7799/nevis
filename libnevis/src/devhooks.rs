//! The editor's developer hooks (unused in normal runs; the protocol is in nevis-editor's
//! `app/src/devhooks.rs`): Markdown opening as source in timing runs, `NEVIS_SNAPSHOT` after
//! the first paint, and the picture `clip-image:` leaves for the next paste.
//!
//! shortcut: libnevis 04, environment reads and a process spawn inside the library; the host is
//! to drive these through `Options` and `Event`s.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{App, AppContext, AsyncApp};

/// Whether a Markdown note may open rendered: always, but in timing runs unless
/// `NEVIS_BENCH_RENDERED=1` (as GTK nevis).
pub fn opens_rendered() -> bool {
    std::env::var_os("NEVIS_BENCH").is_none() || std::env::var_os("NEVIS_BENCH_RENDERED").is_some_and(|v| v == "1")
}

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

thread_local! {
    static PASTED: std::cell::Cell<Option<gpui::ClipboardItem>> = const { std::cell::Cell::new(None) };
}

/// What the next paste gets instead of the clipboard (`clip-image:`).
pub fn set_pasted(item: gpui::ClipboardItem) {
    PASTED.set(Some(item));
}

/// What `clip-image:` left for the next paste, taken.
pub fn pasted() -> Option<gpui::ClipboardItem> {
    PASTED.take()
}

/// A picture of gamescope's screen (the window, alone in it), once it is written. Blocks: run
/// it on a background thread.
pub fn snap(path: &Path) -> Result<(), String> {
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
