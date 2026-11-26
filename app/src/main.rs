//! nevis-gpui: nevis on GPUI, under way. One window, one note, in nevis's theme and fonts.
//!
//! `nevis-gpui <file>`. The window's Wayland app id is `NEVIS_APP_ID`
//! (default `dev.shirvani.NevisGpui`). Dev hooks: `devhooks.rs`; timing runs: `bench.rs`.

mod aids;
mod bench;
mod bidi;
mod devhooks;
mod editor;
mod field;
mod file;
mod fonts;
mod gutter;
mod history;
mod lines;
mod markdown;
mod syntax;
mod theme;
mod words;

use std::path::PathBuf;

use gpui::{
    App, AppContext, Bounds, Focusable, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions,
    actions, px, size,
};

const APP_ID: &str = "dev.shirvani.NevisGpui";

actions!(nevis, [Quit]);

fn main() {
    let app_id = std::env::var("NEVIS_APP_ID").unwrap_or_else(|_| APP_ID.to_owned());
    let Some(path) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: nevis-gpui <file>");
        std::process::exit(2);
    };
    // Taken before reading, so a change made meanwhile is noticed, never missed.
    let disk = file::stamp(&path);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // A new note: created by the first save.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            eprintln!("nevis-gpui: {}: {err}", path.display());
            std::process::exit(1);
        }
    };
    gpui_platform::application().run(move |cx: &mut App| {
        fonts::load(cx);
        theme::init(cx);
        devhooks::start(cx);
        editor::bind_keys(cx);
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);
        // Asks about unsaved changes first (never while a question is on screen).
        // Deferred: the key's window is still being updated while its action runs.
        cx.on_action(|_: &Quit, cx| {
            cx.defer(|cx| {
                let windows: Vec<_> = cx
                    .windows()
                    .into_iter()
                    .filter_map(|w| w.downcast::<editor::Editor>())
                    .collect();
                let mut may_quit = true;
                for window in windows {
                    match window.update(cx, |editor, window, cx| editor.may_leave(true, window, cx)) {
                        Ok(may_leave) => may_quit &= may_leave,
                        // Never quit past unsaved text that couldn't be asked about.
                        Err(err) => {
                            eprintln!("nevis-gpui: not quitting: {err}");
                            may_quit = false;
                        }
                    }
                }
                if may_quit {
                    cx.quit();
                }
            });
        });
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let title = path
            .file_name()
            .map_or_else(|| "nevis".into(), |n| n.to_string_lossy().into_owned());
        let bounds = Bounds::centered(None, size(px(900.), px(1000.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            app_id: Some(app_id),
            ..Default::default()
        };
        // Timing runs are unfocused windows: keep their full frame rate, or the numbers measure
        // GPUI's 30 fps cap for inactive windows.
        let options = if std::env::var_os("NEVIS_BENCH").is_some() {
            WindowOptions {
                inactive_frame_interval: None,
                low_power_frame_interval: None,
                ..options
            }
        } else {
            options
        };
        let opened = cx.open_window(options, |window, cx| {
            let editor = cx.new(|cx| editor::Editor::new(path, &text, disk, window, cx));
            let focus = editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            let asked = editor.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                asked
                    .update(cx, |editor, cx| editor.may_leave(false, window, cx))
                    .unwrap_or(true)
            });
            editor
        });
        if let Err(err) = opened {
            eprintln!("nevis-gpui: no window: {err}");
            cx.quit();
        }
    });
}
