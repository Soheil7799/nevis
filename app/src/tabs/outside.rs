//! Files and folders opened from outside (a terminal, a file manager, the launcher): the first
//! launch's, and every later one's, handed over by `instance.rs`. As GTK nevis's
//! `window::activate` and `window::open_files`.

use std::path::PathBuf;

use gpui::{App, WindowHandle};
use nevis_core::session::{self, WindowState};
use nevis_core::settings;

use super::{Dormant, How, Tabs};

/// What nevis opens for `paths` (absolute): the files in tabs, the first folder in the
/// sidebar. With none, the notes as they were left; with no window open, the last session
/// comes back too, or is set aside (Settings: files from outside in a window).
pub fn open(paths: Vec<PathBuf>, cx: &mut App) {
    let windows: Vec<WindowHandle<Tabs>> = cx.windows().into_iter().filter_map(|w| w.downcast::<Tabs>()).collect();
    let Some(&front) = cx.active_window().and_then(|w| w.downcast::<Tabs>()).as_ref().or(windows.last()) else {
        return first(paths, cx);
    };
    let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.is_dir());
    let folder = folders.into_iter().next();
    if files.is_empty() && folder.is_none() {
        // A plain launch: the windows set aside come back, else the one in front comes forward.
        let set_aside = cx.try_global::<Dormant>().map(|d| d.0.clone()).unwrap_or_default();
        if !set_aside.is_empty() {
            cx.set_global(Dormant(Vec::new()));
            let restored = session::merged(set_aside);
            let folder = restored.as_ref().and_then(|w| w.folder.clone());
            return report(window(restored, folder, Vec::new(), cx));
        }
        return activate(front, cx);
    }
    // A file open already comes forward where it is.
    let mut rest = Vec::new();
    for file in files {
        let host = windows.iter().find(|w| w.read(cx).is_ok_and(|tabs| tabs.has(&file, cx)));
        match host {
            Some(&host) => {
                let again = file.clone();
                match host.update(cx, |tabs, window, cx| tabs.open(file, None, How::NewTab, window, cx)) {
                    Ok(()) => activate(host, cx),
                    // Its window went meanwhile: opened with the rest.
                    Err(_) => rest.push(again),
                }
            }
            None => rest.push(file),
        }
    }
    if rest.is_empty() && folder.is_none() {
        return;
    }
    // Set to tabs: the window in front, unless it shows another folder. Set to windows: a new
    // one, unless the one in front has nothing but a new, empty note.
    let in_tabs = !settings::get().outside_in_window;
    let fits = front.read(cx).is_ok_and(|tabs| {
        let folder_fits = folder.is_none() || tabs.folder.is_none();
        folder_fits && (in_tabs || tabs.is_pristine(cx))
    });
    if !fits {
        return report(window(None, folder, rest, cx));
    }
    let again = (folder.clone(), rest.clone());
    let opened = front.update(cx, |tabs, window, cx| {
        if let Some(folder) = folder {
            tabs.show_folder(folder, window, cx);
        }
        for file in rest {
            tabs.open(file, None, How::NewTab, window, cx);
        }
    });
    match opened {
        Ok(()) => activate(front, cx),
        // The window in front can't take them (it went meanwhile): a new one does.
        Err(err) => {
            eprintln!("nevis-gpui: the window in front didn't open them: {err}");
            report(window(None, again.0, again.1, cx));
        }
    }
}

/// With no window open: the first launch's paths, or a later one's after every window closed
/// (the service keeps running).
fn first(paths: Vec<PathBuf>, cx: &mut App) {
    let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.is_dir());
    let given = folders.into_iter().next();
    // The session on disk has everything a window closing kept: the windows set aside included.
    let last = if session::enabled() { session::load().windows } else { Vec::new() };
    let alone = !files.is_empty() || given.is_some();
    let restored = if !alone || !settings::get().outside_in_window {
        cx.set_global(Dormant(Vec::new()));
        session::merged(last)
    } else {
        // Files from outside in a window of their own: the last session set aside, kept.
        cx.set_global(Dormant(last));
        None
    };
    let folder = given.or_else(|| restored.as_ref().and_then(|w| w.folder.clone()));
    if let Err(err) = window(restored, folder, files, cx) {
        eprintln!("nevis-gpui: no window: {err}");
        if !crate::service::is_service(cx) {
            cx.quit();
        }
    }
}

/// A new window: `restored`'s tabs (what the session kept), then `files`.
fn window(
    restored: Option<WindowState>,
    folder: Option<PathBuf>,
    files: Vec<PathBuf>,
    cx: &mut App,
) -> Result<WindowHandle<Tabs>, String> {
    super::open_window(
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
                tabs.open(path, None, How::NewTab, window, cx);
            }
        },
        cx,
    )
}

fn report(opened: Result<WindowHandle<Tabs>, String>) {
    if let Err(err) = opened {
        eprintln!("nevis-gpui: no window: {err}");
    }
}

/// `window` to the front.
/// shortcut: GPUI asks the compositor for its own activation token, not the launcher's
/// (`XDG_ACTIVATION_TOKEN`), so a strict compositor may only mark it urgent; pass the token
/// through the request and GPUI's `activate` if that shows.
fn activate(window: WindowHandle<Tabs>, cx: &mut App) {
    let _ = window.update(cx, |_, window, _| window.activate_window());
}

impl Tabs {
    /// `path` is open in one of this window's tabs.
    fn has(&self, path: &std::path::Path, cx: &App) -> bool {
        self.tabs.iter().any(|tab| tab.editor.read(cx).path() == Some(path))
    }

    /// Nothing but a new, empty note: a window files from outside may fill.
    fn is_pristine(&self, cx: &App) -> bool {
        self.folder.is_none()
            && self.tabs.len() == 1
            && self.tabs[0].draft.is_none()
            && self.tabs[0].editor.read(cx).path().is_none()
            && !self.tabs[0].editor.read(cx).is_modified()
    }
}
