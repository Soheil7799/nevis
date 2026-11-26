//! nevis-gpui: nevis on GPUI, under way. A window of notes in tabs, in nevis's theme and fonts,
//! kept from one run to the next (`tabs.rs`).
//!
//! `nevis-gpui [file… | folder]`: the files in tabs and the folder in the sidebar, joining the
//! last session (Settings: files from outside in a window, alone); with none, the last
//! session, else an empty note. The window's
//! Wayland app id is `NEVIS_APP_ID` (default `dev.shirvani.NevisGpui`). Dev hooks:
//! `devhooks.rs`; timing runs: `bench.rs`.

mod aids;
mod ask;
mod bench;
mod bidi;
mod blocks;
mod commands;
mod devhooks;
mod editor;
mod field;
mod file;
mod finder;
mod folder_search;
mod fonts;
mod gutter;
mod help;
mod history;
mod lines;
mod markdown;
mod menu;
mod palette;
mod prefs;
mod prompt;
mod quick_open;
mod sidebar;
mod syntax;
mod tabs;
mod theme;
mod words;

use std::path::PathBuf;

use gpui::{App, KeyBinding, actions};
use nevis_core::session;

const APP_ID: &str = "dev.shirvani.NevisGpui";

actions!(nevis, [Quit]);

fn main() {
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    gpui_platform::application().run(move |cx: &mut App| {
        fonts::load(cx);
        theme::init(cx);
        prefs::init(cx);
        devhooks::start(cx);
        editor::bind_keys(cx);
        tabs::bind_keys(cx);
        commands::bind_keys(cx);
        // Every question a window asks, in nevis's own dialog (GPUI's own is white, mouse only).
        cx.set_prompt_builder(prompt::build);
        finder::bind_keys(cx);
        sidebar::bind_keys(cx);
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);
        // Deferred: the key's window is still being updated while its action runs.
        cx.on_action(|_: &Quit, cx| cx.defer(tabs::quit));
        cx.on_window_closed(|cx, _| {
            // Settings alone keeps nevis open no longer than the last window of notes.
            if cx.windows().iter().all(|w| w.downcast::<tabs::Tabs>().is_none()) {
                cx.quit();
            }
        })
        .detach();
        // A folder given shows in the sidebar (the first one, if several).
        let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.is_dir());
        let given = folders.into_iter().next().map(|f| std::path::absolute(&f).unwrap_or(f));
        let last = if session::enabled() { session::load().windows } else { Vec::new() };
        let alone = !files.is_empty() || given.is_some();
        let restored = if !alone || !nevis_core::settings::get().outside_in_window {
            session::merged(last)
        } else {
            // Files from outside in a window of their own: the last session set aside, kept.
            cx.set_global(tabs::Dormant(last));
            None
        };
        let folder = given.or_else(|| restored.as_ref().and_then(|w| w.folder.clone()));
        let opened = tabs::open_window(
            folder,
            move |tabs, window, cx| {
                if let Some(state) = restored {
                    let mut active = 0;
                    for (ix, tab) in state.tabs.into_iter().enumerate() {
                        // A file deleted since comes back only if it has unsaved text.
                        let gone = tab.draft.is_none() && tab.path.as_ref().is_some_and(|p| !p.exists());
                        if !gone && tabs.restore(tab, window, cx) && ix <= state.active {
                            active = tabs.len() - 1;
                        }
                    }
                    tabs.set_active(active);
                }
                for path in files {
                    tabs.open(path, None, tabs::How::NewTab, window, cx);
                }
            },
            cx,
        );
        if let Err(err) = opened {
            eprintln!("nevis-gpui: no window: {err}");
            cx.quit();
        }
    });
}
