//! Developer hooks, driven by environment variables (unused in normal runs). The editor's own
//! (`NEVIS_SELECT`, `NEVIS_CLICK`, `NEVIS_TYPE`) are in `editor.rs`, the timing runs in
//! `bench.rs`.
//!
//! - `NEVIS_SNAPSHOT=out.png`: a picture of the window after its first paint (after `NEVIS_WAIT`,
//!   default 500 ms, then `NEVIS_SETTLE`, default 300 ms, as GTK nevis), then quit.
//! - `NEVIS_CONTROL=/path/cmds`: every 300 ms, if that file exists, its lines are run in order
//!   and the file is deleted (loom's `LOOM_CONTROL` protocol). Lines: `quit`, `snap:<file.png>`,
//!   and in debug and timing (`--features bench`) builds input as if from the user:
//!   `keys:ctrl-z shift-left …` (GPUI keystrokes),
//!   `type:<text>` (a key per character), `click:x,y[,count[,1 shift or 2 ctrl]]`, `drag:x1,y1,x2,y2`,
//!   `middle:x,y`, `right:x,y` and `scroll:x,y,dy` (window coordinates; dy in pixels, down is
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

use std::path::PathBuf;
use std::time::Duration;

use gpui::{App, AppContext, AsyncApp};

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
                            cx.background_spawn(async move { libnevis::devhooks::snap(&file) }).await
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
            let count = numbers.get(2).map_or(1, |&n| n as usize);
            events.extend(click(at(0), button, count, numbers.get(3)));
        }
        "scroll" if numbers.len() >= 3 => {
            events.push(PlatformInput::Scroll(gpui::ScrollEvent {
                position: at(0),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(numbers[2]))),
                ..Default::default()
            }));
        }
        "drag" if numbers.len() >= 4 => {
            let [down, up] = click(at(0), MouseButton::Left, 1, None);
            events.push(down);
            for step in 1..=10 {
                let t = step as f32 / 10.;
                events.push(PlatformInput::MouseMove(MouseMoveEvent {
                    position: at(0) + (at(2) - at(0)) * t,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }));
            }
            events.push(match up {
                PlatformInput::MouseUp(e) => PlatformInput::MouseUp(MouseUpEvent { position: at(2), ..e }),
                other => other,
            });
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
            libnevis::devhooks::set_pasted(gpui::ClipboardItem::new_image(&image));
            return Ok(());
        }
        "action" => {
            let action = cx.build_action(args.trim(), None).map_err(|e| e.to_string())?;
            return window
                .update(cx, |_, window, cx| window.dispatch_action(action, cx))
                .map_err(|e| e.to_string());
        }
        _ => return Err("not a command (quit, snap, keys, type, click, drag, middle, right, scroll, drag-file, drop-file, clip-image, action, window)".to_owned()),
    }
    window
        .update(cx, move |_, window, cx| {
            for key in &keys {
                let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).map_err(|e| format!("{key}: {e}"))?;
                window.dispatch_keystroke(keystroke, cx);
            }
            for event in events {
                window.dispatch_event(event, cx);
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?
}
