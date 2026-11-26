//! nevis-gpui: nevis on GPUI, under way. One window, one note, in nevis's theme and fonts.
//!
//! `nevis-gpui <file>`. The window's Wayland app id is `NEVIS_APP_ID`
//! (default `dev.shirvani.NevisGpui`). Dev hooks: `devhooks.rs`; timing runs: `bench.rs`.

mod bench;
mod bidi;
mod devhooks;
mod editor;
mod fonts;
mod lines;
mod markdown;
mod theme;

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
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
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
        cx.on_action(|_: &Quit, cx| cx.quit());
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
            let editor = cx.new(|cx| editor::Editor::new(path, &text, cx));
            let focus = editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            editor
        });
        if let Err(err) = opened {
            eprintln!("nevis-gpui: no window: {err}");
            cx.quit();
        }
    });
}
