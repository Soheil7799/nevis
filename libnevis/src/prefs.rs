//! The settings the editor follows (`Current`, a global the host sets) and the two it changes
//! itself (line numbers and spell checking, from its menus). nevis-editor's Settings window
//! sets them too (`app/src/prefs`).
//!
//! shortcut: libnevis 04, a global plus nevis's settings file; the host is to hand the editor
//! `Options` and hear about changes as events.

use gpui::{App, Global};
use nevis_core::settings::{self, Settings};

/// The settings in use, set again on every change: observe it to follow them.
pub struct Current(pub Settings);

impl Global for Current {}

/// Changes the settings, keeps them, and has every window follow.
pub fn change(edit: impl FnOnce(&mut Settings), cx: &mut App) {
    settings::change(edit);
    let now = settings::get();
    if cx.try_global::<Current>().is_none_or(|c| c.0 != now) {
        cx.set_global(Current(now));
        // The tab bar and Settings read the settings as they draw.
        cx.refresh_windows();
    }
}
