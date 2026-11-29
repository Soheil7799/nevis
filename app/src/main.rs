//! nevis-app: nevis, a window of notes in tabs, in nevis's theme and fonts,
//! kept from one run to the next (`tabs.rs`).
//!
//! `nevis-app [file… | folder]`: the files in tabs and the folder in the sidebar, joining the
//! last session (Settings: files from outside in a window, alone); with none, the last
//! session, else an empty note. One runs per app id: a second launch hands its paths to it
//! (`service.rs`; `nevis` does so without loading GPUI), and `--service` keeps it
//! ready with no window. The window's
//! Wayland app id is `NEVIS_APP_ID` (default `dev.shirvani.Nevis`). Dev hooks:
//! `devhooks.rs`; timing runs: libnevis's `src/bench.rs`.

mod ask;
mod commands;
mod devhooks;
mod finder;
mod folder_search;
mod help;
mod instance;
mod menu;
mod palette;
mod prefs;
mod prompt;
mod quick_open;
mod service;
mod sidebar;
mod tabs;
mod theme;
mod vault;

// The editor and its parts are libnevis's; named here, so `crate::editor` and the like still work.
use libnevis::{bidi, clock, editor, file, fonts, input};

use gpui::{App, KeyBinding, actions};

const APP_ID: &str = instance::DEFAULT_APP_ID;

actions!(nevis, [Quit]);

fn main() {
    let signals = service::catch_stop_signals()
        .inspect_err(|err| eprintln!("nevis: stop signals not caught (they quit at once): {err}"))
        .ok();
    // shortcut: the session and drafts stay in ~/.local/state/nevis-gpui, the folder nevis
    // 0.4.0 (nevis-gpui) kept them in, so open tabs survive the rename; ~/.local/state/nevis
    // holds GTK nevis's. Merge the two, keeping both apps' drafts, if one folder is wanted.
    nevis_core::positions::set_state_name("nevis-gpui");
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let service = args.iter().any(|arg| arg == "--service");
    args.retain(|arg| arg != "--service");
    let paths = instance::absolute(args);
    // A second launch hands its paths to the first and ends here.
    let listener = service::claim(&paths, service);
    gpui_platform::application().run(move |cx: &mut App| {
        fonts::load(cx);
        theme::init(cx);
        prefs::init(cx);
        devhooks::start(cx);
        libnevis::init(cx);
        // Each editor keeps `Options`' default key context, the one bound here.
        if let Err(err) = libnevis::bind_default_keys(cx, libnevis::keys::DEFAULT_CONTEXT) {
            eprintln!("nevis: the editor's keys: {err}");
        }
        tabs::bind_keys(cx);
        commands::bind_keys(cx);
        // Every question a window asks, in nevis's own dialog (GPUI's own is white, mouse only).
        cx.set_prompt_builder(prompt::build);
        finder::bind_keys(cx);
        sidebar::bind_keys(cx);
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);
        // Deferred: the key's window is still being updated while its action runs.
        cx.on_action(|_: &Quit, cx| cx.defer(tabs::quit));
        service::listen(listener, signals, service, cx);
        cx.on_window_closed(|cx, _| {
            // Settings alone keeps nevis open no longer than the last window of notes; the
            // service stays with none.
            if cx.windows().iter().all(|w| w.downcast::<tabs::Tabs>().is_none())
                && !service::is_service(cx)
            {
                cx.quit();
            }
        })
        .detach();
        if !service {
            tabs::outside::open(paths, cx);
        }
    });
}
