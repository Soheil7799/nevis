//! The window's folder: its sidebar (Ctrl+B), quick open (Ctrl+P), the search through its notes
//! (Ctrl+Shift+F, and a #tag clicked), and links followed through it, as GTK nevis's window.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{AppContext, Context, Entity, Focusable, PathPromptOptions, Window};
use nevis_core::{listing, vault};

use super::{How, Popup, Tabs};
use crate::folder_search::{self, FolderSearch};
use crate::quick_open::{self, QuickOpen};
use crate::sidebar::{self, Sidebar};

fn how(new_tab: bool) -> How {
    if new_tab { How::NewTab } else { How::Replace }
}

impl Tabs {
    /// The folder this window browses, or else the one its file is in.
    fn browsed_folder(&self, cx: &gpui::App) -> Option<PathBuf> {
        self.folder.clone().or_else(|| {
            let editor = self.current()?.read(cx);
            editor.path()?.parent().map(Path::to_owned)
        })
    }

    /// `folder` in the sidebar, shown.
    pub fn show_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let sidebar = cx.new(|cx| Sidebar::new(folder.clone(), cx));
        let subscription = cx.subscribe_in(&sidebar, window, |this, _, event: &sidebar::Event, window, cx| match event {
            sidebar::Event::Open { path, new_tab } => this.open(path.clone(), None, how(*new_tab), window, cx),
            sidebar::Event::NewNote => this.new_note(window, cx),
            sidebar::Event::Menu { path, is_dir, at } => this.row_menu(path.clone(), *is_dir, *at, window, cx),
        });
        if let Some(path) = self.current().and_then(|e| e.read(cx).path().map(Path::to_owned)) {
            sidebar.update(cx, |s, cx| s.select(&path, cx));
        }
        for tab in &self.tabs {
            tab.editor.update(cx, |e, _| e.window_folder = Some(folder.clone()));
        }
        self.folder = Some(folder);
        self.tell_folder(cx);
        self.sidebar = Some((sidebar, subscription));
        self.sidebar_shown = true;
        self.store_soon(cx);
        cx.notify();
    }

    /// The sidebar shown or hidden; the first time, for this window's folder or its file's.
    pub(super) fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.is_some() {
            self.sidebar_shown = !self.sidebar_shown;
            if !self.sidebar_shown {
                self.focus_current(window, cx);
            }
            return cx.notify();
        }
        if let Some(folder) = self.browsed_folder(cx) {
            self.show_folder(folder, window, cx);
        }
    }

    pub(super) fn sidebar_view(&self) -> Option<Entity<Sidebar>> {
        self.sidebar.as_ref().filter(|_| self.sidebar_shown).map(|(s, _)| s.clone())
    }

    pub(super) fn popup_view(&self) -> Option<gpui::AnyView> {
        match &self.popup {
            Some((Popup::Quick(view), _)) => Some(view.clone().into()),
            Some((Popup::Search(view), _)) => Some(view.clone().into()),
            None => None,
        }
    }

    fn focus_current(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.current() {
            window.focus(&editor.focus_handle(cx), cx);
        }
    }

    fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.focus_current(window, cx);
        cx.notify();
    }

    /// Quick open on this window's folder, or its file's; closes it if open.
    pub(super) fn quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.popup, Some((Popup::Quick(_), _))) {
            return self.close_popup(window, cx);
        }
        let Some(root) = self.browsed_folder(cx) else { return };
        let view = cx.new(|cx| QuickOpen::new(root, window, cx));
        let subscription = cx.subscribe_in(&view, window, |this, _, event: &quick_open::Event, window, cx| {
            this.close_popup(window, cx);
            match event {
                quick_open::Event::Open { path, heading, new_tab } => {
                    this.open(path.clone(), heading.clone(), how(*new_tab), window, cx);
                }
                quick_open::Event::Tag(tag) => this.search_for(tag, window, cx),
                quick_open::Event::Closed => {}
            }
        });
        // One popup at a time: the palette, outline or sheet goes.
        self.command_popup = Default::default();
        self.popup = Some((Popup::Quick(view), subscription));
        cx.notify();
    }

    /// The search through the notes of this window's folder (or its file's); closes it if open.
    pub(super) fn search_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.popup, Some((Popup::Search(_), _))) {
            return self.close_popup(window, cx);
        }
        self.search_for("", window, cx);
    }

    /// The search through the folder's notes for `text` (a tag clicked or chosen).
    pub(super) fn search_for(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((Popup::Search(view), _)) = &self.popup {
            if !text.is_empty() {
                view.update(cx, |s, cx| s.set_query(text, window, cx));
            }
            return;
        }
        let Some(root) = self.browsed_folder(cx) else { return };
        let view = cx.new(|cx| FolderSearch::new(root, text, window, cx));
        let subscription = cx.subscribe_in(&view, window, |this, _, event: &folder_search::Event, window, cx| {
            this.close_popup(window, cx);
            if let folder_search::Event::Open { path, line, in_line, new_tab } = event {
                this.open_at_hit(path.clone(), *line, in_line.clone(), how(*new_tab), window, cx);
            }
        });
        // One popup at a time: the palette, outline or sheet goes.
        self.command_popup = Default::default();
        self.popup = Some((Popup::Search(view), subscription));
        cx.notify();
    }

    /// Opens `path` with `in_line` (bytes) of `line` selected.
    fn open_at_hit(&mut self, path: PathBuf, line: usize, in_line: Range<usize>, how: How, window: &mut Window, cx: &mut Context<Self>) {
        self.open(path.clone(), None, how, window, cx);
        if let Some(editor) = self.current().filter(|e| e.read(cx).path() == Some(path.as_path())).cloned() {
            editor.update(cx, |e, cx| e.select_on_line(line, in_line, cx));
        }
    }

    /// Ctrl+Shift+O: a folder for the sidebar, picked in the folder dialog.
    pub(super) fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let folder = match picked.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(err)) => {
                    let err = err.to_string();
                    this.update_in(cx, |tabs, window, cx| tabs.alert("No folder dialog", &err, window, cx)).ok();
                    return;
                }
            };
            this.update_in(cx, |tabs, window, cx| tabs.show_folder(folder, window, cx)).ok();
        })
        .detach();
    }

    /// Follows a link to `target` in the note at `from` (none: a new note) as Obsidian does:
    /// through the vault in the background, by path, name or alias; a note not found is made
    /// beside this one. Text files open in a tab, other files in their app.
    pub(super) fn follow_link(
        &mut self,
        from: Option<PathBuf>,
        (target, heading, new_tab): (String, Option<String>, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let window_folder = self.folder.clone();
        let note_folder = from
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| window_folder.clone())
            .or_else(|| std::env::current_dir().ok());
        let Some(note_folder) = note_folder else { return };
        let found = cx.background_spawn(async move {
            vault::find(&target, &note_folder, window_folder.as_deref()).unwrap_or_else(|| new_note_for(&note_folder, &target))
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = found.await;
            this.update_in(cx, |tabs, window, cx| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if listing::shown(&name, false, false) {
                    tabs.open(path, heading, how(new_tab), window, cx);
                } else {
                    cx.open_with_system(&path);
                }
            })
            .ok();
        })
        .detach();
    }
}

/// Where a link to a note not there yet makes it: beside the note, `.md` added to a bare name.
fn new_note_for(folder: &Path, target: &str) -> PathBuf {
    let path = folder.join(target);
    if path.extension().is_none() { path.with_extension("md") } else { path }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_to_a_missing_note_makes_it_beside_this_one() {
        let here = Path::new("/notes/Daily");
        assert_eq!(new_note_for(here, "Plans"), here.join("Plans.md"));
        assert_eq!(new_note_for(here, "Trips/Sicily.md"), here.join("Trips/Sicily.md"));
        assert_eq!(new_note_for(here, "Figure.png"), here.join("Figure.png"));
    }
}
