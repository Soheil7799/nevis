//! Settings (Ctrl+, or the gear at the end of the tab bar), as GTK nevis's `src/prefs.rs`: a
//! window of its own, 860 × 640, not modal. A click in a nevis window puts it away (a real
//! click, caught before the window's own handlers: not the window turning active, which focus
//! following the mouse does on the way past), as do Esc and its × button.
//!
//! Every change is saved at once (`nevis_core::settings`, `look.rs`: the files GTK nevis
//! writes) and followed by every window: `Current` is set again, and every editor is given its
//! new `Options` (`init`). The editors' own toggles (line numbers, spelling) come back as
//! `Event::OptionsChanged` and are kept the same way.

mod look;
mod window;

use std::path::{Path, PathBuf};

use gpui::{App, AppContext, Global, KeyBinding, WindowHandle, actions, px, size};
use libnevis::{MenuItem, Options};
use libnevis::editor::{Editor, Event};
use nevis_core::settings::{self, Settings};

pub use window::SettingsWindow;

actions!(
    prefs,
    [
        /// Opens Settings.
        OpenSettings,
        /// Closes Settings.
        Close,
        /// The page above in the side menu.
        PrevPage,
        /// The page below in the side menu.
        NextPage,
        Page1,
        Page2,
        Page3,
        Page4,
        /// The next control (Tab).
        FocusNext,
        /// The control before (Shift+Tab).
        FocusPrev,
    ]
);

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

/// An editor's options: the settings, and where spelling finds dictionaries and words.
pub fn options(cx: &App) -> Options {
    let s = cx.global::<Current>().0;
    Options::default()
        .with_live_preview(s.live_preview)
        .with_open_rendered(s.open_rendered && crate::devhooks::opens_rendered())
        .with_line_numbers(s.line_numbers)
        .with_continue_lists(s.continue_lists)
        .with_autosave(s.autosave)
        .with_centered(s.centered)
        .with_spell_check(s.spell_check)
        .with_spell_language(saved_language())
        .with_spell_locales(locales())
        .with_dictionary_dirs(dictionary_dirs())
        // Enchant's personal word lists, where libspelling added words for GTK nevis.
        .with_personal_dictionary_dir(Some(config_dir().join("enchant")))
        .with_menu_items(menu_items())
}

/// The note's right-click menu, as GTK nevis's text menu and its extra items have it: the
/// editor's commands with the window's own among them.
/// shortcut: Export, Print and the reading views join once nevis-gpui has them (#11, #19).
fn menu_items() -> Vec<MenuItem> {
    let mut items = MenuItem::defaults();
    // Before Save, in its group.
    let at = items.iter().position(|i| i.action() == "libnevis::Save").unwrap_or(items.len());
    items.splice(
        at..at,
        [
            MenuItem::new("New Tab", "tabs::NewTab", 3),
            MenuItem::new("Open…", "tabs::Open", 3),
            MenuItem::new("Open Folder…", "tabs::OpenFolder", 3),
        ],
    );
    items.push(MenuItem::new("Keyboard Shortcuts", "commands::ShowHelp", 5));
    items.push(MenuItem::new("About nevis", "commands::About", 5));
    items
}

/// An editor's own change of its options (`Event::OptionsChanged`): kept, and every editor
/// follows.
fn keep(options: &Options, cx: &mut App) {
    if let Some(language) = options.spell_language()
        && saved_language().as_deref() != Some(language)
        && let Err(err) = save_language(language)
    {
        eprintln!("nevis-gpui: spell language not kept: {err}");
    }
    change(|s| {
        s.line_numbers = options.line_numbers();
        s.spell_check = options.spell_check();
    }, cx);
}

fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".config"))
}

/// Where Hunspell dictionaries are looked for: the user's, then the system's.
fn dictionary_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::home_dir().unwrap_or_default();
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"));
    dirs.push(data_home.join("hunspell"));
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    for dir in data_dirs.split(':').filter(|d| d.starts_with('/')) {
        for sub in ["hunspell", "myspell", "myspell/dicts"] {
            dirs.push(Path::new(dir).join(sub));
        }
    }
    dirs
}

/// The system's languages, in GLib's order (`LANGUAGE` is a list).
fn locales() -> Vec<String> {
    let mut out = Vec::new();
    for name in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(name) {
            out.extend(value.split(':').filter(|v| !v.is_empty()).map(str::to_owned));
        }
    }
    out
}

/// The GTK app's file for the spelling language picked last.
fn language_file() -> PathBuf {
    config_dir().join("nevis").join("spell-language")
}

fn saved_language() -> Option<String> {
    let text = std::fs::read_to_string(language_file()).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn save_language(language: &str) -> std::io::Result<()> {
    let path = language_file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, language)
}

/// The Settings window while it is open, and the page it shows (kept for the next time).
#[derive(Default)]
struct Open {
    window: Option<WindowHandle<SettingsWindow>>,
    page: usize,
}

impl Global for Open {}

pub fn init(cx: &mut App) {
    cx.set_global(Current(settings::get()));
    // Every editor (a tab's, or a rendered half's) follows the settings, and keeps its own
    // toggles in them.
    cx.observe_new::<Editor>(|_, _, cx| {
        cx.observe_global::<Current>(|editor, cx| editor.set_options(options(cx), cx)).detach();
        cx.subscribe_self(|editor: &mut Editor, event: &Event, cx| {
            if let Event::OptionsChanged = event {
                let options = editor.options().clone();
                keep(&options, cx);
            }
        })
        .detach();
    })
    .detach();
    let context = Some("Settings");
    cx.bind_keys([
        KeyBinding::new("ctrl-,", OpenSettings, Some("Tabs")),
        KeyBinding::new("escape", Close, context),
        KeyBinding::new("ctrl-pageup", PrevPage, context),
        KeyBinding::new("ctrl-pagedown", NextPage, context),
        KeyBinding::new("alt-1", Page1, context),
        KeyBinding::new("alt-2", Page2, context),
        KeyBinding::new("alt-3", Page3, context),
        KeyBinding::new("alt-4", Page4, context),
        KeyBinding::new("tab", FocusNext, context),
        KeyBinding::new("shift-tab", FocusPrev, context),
    ]);
    cx.on_action(|_: &OpenSettings, cx| cx.defer(|cx| open(None, cx)));
}

/// Shows Settings (at `page`, else where it was last), opening its window if needed.
pub fn open(page: Option<usize>, cx: &mut App) {
    let open = cx.default_global::<Open>();
    if let Some(page) = page {
        open.page = page;
    }
    let (handle, page) = (open.window, open.page);
    if let Some(handle) = handle
        && handle
            .update(cx, |settings, window, cx| {
                settings.show_page(page, window, cx);
                window.activate_window();
            })
            .is_ok()
    {
        return;
    }
    let app_id = std::env::var("NEVIS_APP_ID").unwrap_or_else(|_| crate::APP_ID.to_owned());
    let bounds = gpui::Bounds::centered(None, size(px(860.), px(640.)), cx);
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
        titlebar: Some(gpui::TitlebarOptions { title: Some("Settings".into()), ..Default::default() }),
        app_id: Some(app_id),
        ..Default::default()
    };
    match cx.open_window(options, |window, cx| cx.new(|cx| SettingsWindow::new(page, window, cx))) {
        Ok(handle) => cx.default_global::<Open>().window = Some(handle),
        Err(err) => eprintln!("nevis-gpui: no Settings window: {err}"),
    }
}

/// Puts Settings away, if open. From outside its window (a click in another one).
pub fn close(cx: &mut App) {
    let Some(handle) = cx.try_global::<Open>().and_then(|o| o.window) else { return };
    cx.global_mut::<Open>().window = None;
    if let Err(err) = handle.update(cx, |_, window, _| window.remove_window()) {
        eprintln!("nevis-gpui: Settings: {err}");
    }
}

/// The Settings window, if open (dev hooks send it input).
pub fn window(cx: &App) -> Option<WindowHandle<SettingsWindow>> {
    cx.try_global::<Open>().and_then(|o| o.window)
}

/// The themes folder changed: Settings lists its themes again.
pub fn themes_changed(cx: &mut App) {
    if let Some(handle) = window(cx)
        && let Err(err) = handle.update(cx, |settings, _, cx| settings.reread(cx))
    {
        eprintln!("nevis-gpui: Settings: {err}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_menu_lists_the_window_commands_among_the_editors() {
        let labels: Vec<String> = super::menu_items().iter().map(|i| format!("{}:{}", i.group(), i.label())).collect();
        let wanted = [
            "2:Cut", "2:Copy", "2:Paste", "2:Select All", "2:Make Link", "3:New Tab", "3:Open…", "3:Open Folder…", "3:Save",
            "3:Save As…", "4:Find…", "5:Keyboard Shortcuts", "5:About nevis",
        ];
        assert_eq!(labels, wanted);
    }
}
