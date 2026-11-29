//! Developer hooks, driven by environment variables (unused in normal runs). The timing runs
//! are libnevis's `bench.rs` (its `bench` feature).
//!
//! - Debug builds, for screenshots, given to the first tab: `NEVIS_SELECT=a-b` starts with
//!   bytes a..b selected (the caret at b); after the first frame `NEVIS_CLICK=x,y` shift-clicks
//!   there (window coordinates), then `NEVIS_TYPE=text` types it (a key per character).
//! - `NEVIS_SNAPSHOT=out.png`: a picture of the window after its first paint (after `NEVIS_WAIT`,
//!   default 500 ms, then `NEVIS_SETTLE`, default 300 ms, as GTK nevis), then quit.
//! - `NEVIS_CONTROL=/path/cmds`: every 300 ms, if that file exists, its lines are run in order
//!   and the file is deleted (loom's `LOOM_CONTROL` protocol). Lines: `quit`, `snap:<file.png>`,
//!   and in debug and timing (`--features bench`) builds input as if from the user:
//!   `keys:ctrl-z shift-left …` (GPUI keystrokes, each pressed and released),
//!   `type:<text>` (a key per character), `click:x,y[,count[,1 shift or 2 ctrl]]`, `drag:x1,y1,x2,y2[,1 held[,count]]`
//!   (held: no release until `release:x,y`; count 2 or 3: a double- or triple-click drag),
//!   `middle:x,y`, `right:x,y`, `move:x,y` (the pointer moved there, no button held: hover) and `scroll:x,y,dy` (window coordinates; dy in pixels, down is
//!   negative), `action:<namespace::Name>` (any action, as a key bound to it would),
//!   `drag-file:x,y,<file>` then `drop-file:x,y` (a file dragged in from a file manager and
//!   dropped there; a frame apart, so the drop finds what is under it) and `clip-image:<file.png>`
//!   (that picture is what the next paste gets, as a screenshot copied; headless gamescope
//!   hands an app nothing it put on the clipboard itself). Input goes to the first window, or
//!   after `window:settings` to Settings (`window:main` back).
//! - `NEVIS_APP_ID=dev.shirvani.Nevis<Suffix>`: the window's Wayland app id (`main.rs`).
//! - `NEVIS_BENCH_RENDERED=1`: timing runs (`NEVIS_BENCH`) open Markdown rendered, as other
//!   runs do; without it they open the source.
//! - Test runs keep away from the real settings and themes with `XDG_CONFIG_HOME=<dir>`.
//!
//! Pictures need headless gamescope (`app/bench/shot.sh`, or `gamescope --backend headless
//! --expose-wayland -- nevis-gpui note.md`): GPUI can't render a window offscreen on Linux, and
//! a compositor may draw no frames for a window on a hidden workspace.
//! shortcut: gamescope only; implement GPUI's `render_to_image` for Linux to snap anywhere.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{App, AppContext, AsyncApp, Entity};

use crate::editor::Editor;

/// Whether a Markdown note may open rendered: always, but in timing runs unless
/// `NEVIS_BENCH_RENDERED=1` (as GTK nevis).
pub fn opens_rendered() -> bool {
    std::env::var_os("NEVIS_BENCH").is_none() || std::env::var_os("NEVIS_BENCH_RENDERED").is_some_and(|v| v == "1")
}

/// Called as a window of tabs draws (`editor`: its tab in front). The first time, it starts
/// `NEVIS_SNAPSHOT`'s wait, and in debug builds gives the editor `NEVIS_SELECT`, then (after
/// that frame) `NEVIS_CLICK` and `NEVIS_TYPE`.
pub fn drawing(editor: Option<&Entity<Editor>>, cx: &mut App) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(path) = std::env::var_os("NEVIS_SNAPSHOT").map(PathBuf::from) {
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
    if !cfg!(debug_assertions) {
        return;
    }
    if let Some(editor) = editor
        && let Some((a, b)) = std::env::var("NEVIS_SELECT").ok().and_then(|v| {
            let (a, b) = v.split_once('-')?;
            Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
        })
    {
        editor.update(cx, |e, cx| e.select(a, b, cx));
    }
    let click = std::env::var("NEVIS_CLICK").ok();
    let typed = std::env::var("NEVIS_TYPE").ok();
    // After this frame is drawn: a click finds what it lands on.
    cx.defer(move |cx| {
        for (command, args) in [("click", click.map(|c| c + ",1,1")), ("type", typed)] {
            if let Some(args) = args
                && let Err(err) = input(command, &args, cx)
            {
                eprintln!("nevis-gpui: NEVIS_{}: {err}", command.to_uppercase());
            }
        }
    });
}

thread_local! {
    static PASTED: std::cell::Cell<Option<gpui::ClipboardItem>> = const { std::cell::Cell::new(None) };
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
                        (command, args) if cfg!(debug_assertions) || cfg!(feature = "bench") => {
                            cx.update(|cx| input(command, args, cx))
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

/// A control line's input, given to the first window.
fn input(command: &str, args: &str, cx: &mut App) -> Result<(), String> {
    use gpui::{
        Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        PlatformInput, point, px,
    };
    thread_local! {
        static TO_SETTINGS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if command == "window" {
        TO_SETTINGS.set(args.trim() == "settings");
        return Ok(());
    }
    let window = if TO_SETTINGS.get() {
        crate::prefs::window(cx).ok_or("Settings is not open")?.into()
    } else {
        *cx.windows().first().ok_or("no window")?
    };
    let numbers: Vec<f32> = args.split(',').filter_map(|n| n.trim().parse().ok()).collect();
    let at = |i: usize| point(px(numbers[i]), px(numbers[i + 1]));
    let click = |position, button, click_count, held: Option<&f32>| {
        let modifiers = Modifiers {
            shift: held == Some(&1.),
            control: held == Some(&2.),
            ..Default::default()
        };
        [
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position,
                modifiers,
                click_count,
                first_mouse: false,
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position,
                modifiers,
                click_count,
            }),
        ]
    };
    let mut keys = Vec::new();
    let mut events = Vec::new();
    match command {
        "keys" => keys.extend(args.split_whitespace().map(str::to_owned)),
        "type" => keys.extend(args.chars().map(|c| match c {
            ' ' => "space".to_owned(),
            '\t' => "tab".to_owned(),
            c => c.to_string(),
        })),
        "click" | "middle" | "right" if numbers.len() >= 2 => {
            let button = match command {
                "middle" => MouseButton::Middle,
                "right" => MouseButton::Right,
                _ => MouseButton::Left,
            };
            let count = click_count(numbers.get(2));
            events.extend(click(at(0), button, count, numbers.get(3)));
        }
        "move" if numbers.len() >= 2 => {
            events.push(PlatformInput::MouseMove(MouseMoveEvent {
                position: at(0),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }));
        }
        "scroll" if numbers.len() >= 3 => {
            events.push(PlatformInput::Scroll(gpui::ScrollEvent {
                position: at(0),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(numbers[2]))),
                ..Default::default()
            }));
        }
        "drag" if numbers.len() >= 4 => {
            let count = click_count(numbers.get(5));
            let [down, up] = click(at(0), MouseButton::Left, count, None);
            events.push(down);
            for step in 1..=10 {
                let t = step as f32 / 10.;
                events.push(PlatformInput::MouseMove(MouseMoveEvent {
                    position: at(0) + (at(2) - at(0)) * t,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }));
            }
            if numbers.get(4) != Some(&1.) {
                events.push(match up {
                    PlatformInput::MouseUp(e) => PlatformInput::MouseUp(MouseUpEvent { position: at(2), ..e }),
                    other => other,
                });
            }
        }
        "release" if numbers.len() >= 2 => {
            let [_, up] = click(at(0), MouseButton::Left, 1, None);
            events.push(up);
        }
        "drag-file" if numbers.len() >= 2 => {
            let file = args.splitn(3, ',').nth(2).ok_or("drag-file:x,y,<file>")?;
            let paths = gpui::ExternalPaths([PathBuf::from(file.trim())].into_iter().collect());
            events.push(PlatformInput::FileDrop(gpui::FileDropEvent::Entered { position: at(0), paths }));
        }
        "drop-file" if numbers.len() >= 2 => {
            events.push(PlatformInput::FileDrop(gpui::FileDropEvent::Submit { position: at(0) }));
        }
        "clip-image" => {
            let bytes = std::fs::read(args.trim()).map_err(|e| format!("{}: {e}", args.trim()))?;
            let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes);
            PASTED.set(Some(gpui::ClipboardItem::new_image(&image)));
            return Ok(());
        }
        "action" => {
            let action = cx.build_action(args.trim(), None).map_err(|e| e.to_string())?;
            return window
                .update(cx, |_, window, cx| window.dispatch_action(action, cx))
                .map_err(|e| e.to_string());
        }
        _ => return Err("not a command (quit, snap, keys, type, click, drag, release, move, middle, right, scroll, drag-file, drop-file, clip-image, action, window)".to_owned()),
    }
    window
        .update(cx, move |_, window, cx| {
            for key in &keys {
                let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).map_err(|e| format!("{key}: {e}"))?;
                window.dispatch_keystroke(keystroke.clone(), cx);
                // Released too, as a keyboard does: a focused button is pressed on the release.
                window.dispatch_event(PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
            }
            for event in events {
                window.dispatch_event(event, cx);
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?
}

/// A script's click count: single, double or triple (1 when left out); a negative or huge
/// number would otherwise wrap into a count no click has.
fn click_count(n: Option<&f32>) -> usize {
    n.map_or(1, |&n| n as usize).clamp(1, 3)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_click_count_is_one_to_three() {
        assert_eq!(super::click_count(None), 1);
        assert_eq!(super::click_count(Some(&2.)), 2);
        assert_eq!(super::click_count(Some(&0.)), 1);
        assert_eq!(super::click_count(Some(&-4.)), 1);
        assert_eq!(super::click_count(Some(&9.)), 3);
    }
}
