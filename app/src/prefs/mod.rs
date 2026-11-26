//! Settings (Ctrl+, or the gear at the end of the tab bar), as GTK nevis's `src/prefs.rs`: a
//! window of its own, 860 × 640, not modal. A click in a nevis window puts it away (a real
//! click, caught before the window's own handlers: not the window turning active, which focus
//! following the mouse does on the way past), as do Esc and its × button.
//!
//! Every change is saved at once (`nevis_core::settings`, `look.rs`: the files GTK nevis
//! writes) and followed by every window: `Current` is set again, and editors observe it.

mod look;
mod window;

use gpui::{App, AppContext, Global, KeyBinding, WindowHandle, actions, px, size};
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

/// The Settings window while it is open, and the page it shows (kept for the next time).
#[derive(Default)]
struct Open {
    window: Option<WindowHandle<SettingsWindow>>,
    page: usize,
}

impl Global for Open {}

pub fn init(cx: &mut App) {
    cx.set_global(Current(settings::get()));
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
