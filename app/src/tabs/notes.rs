//! Notes made, renamed and trashed from the window, as GTK nevis's: Ctrl+N (and the sidebar's
//! "+") asks for a new note's name in a folder window; a sidebar row's menu (right-click or
//! Shift+F10) has New Note Here, Rename, Move to Trash and Show in File Manager. A renamed
//! note's links are offered to follow it (`extras.rs`).

use std::path::{Path, PathBuf};

use gpui::{App, Context, Pixels, Point, PromptLevel, Window, point, px};
use nevis_core::{listing, names};

use super::{How, Tabs};
use crate::ask::Ask;
use crate::menu::{self, Menu};

/// The names in `folder`, to suggest a new note's name not taken.
fn child_names(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

/// Why `name` can't be used in `folder` (unless it is `unchanged`), if it can't.
fn taken(folder: Option<&Path>, name: &str, unchanged: &str) -> Result<(), String> {
    match folder {
        Some(folder) if name != unchanged && folder.join(name).exists() => Err("A file with that name already exists.".to_owned()),
        _ => Ok(()),
    }
}

/// Where `path` is once `from` moved to `to`, if it was at or under `from`.
fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let below = path.strip_prefix(from).ok()?;
    Some(if below.as_os_str().is_empty() { to.to_owned() } else { to.join(below) })
}

impl Tabs {
    /// Ctrl+N: a named note in a folder window (in the open note's folder, else the window's);
    /// elsewhere a new tab.
    pub(super) fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.folder.clone().map(|root| {
            let open = self.current().and_then(|e| e.read(cx).path()?.parent().map(Path::to_owned));
            open.unwrap_or(root)
        });
        match folder {
            Some(folder) => self.ask_new_note(folder, window, cx),
            None => self.new_tab(window, cx),
        }
    }

    /// Asks for a new note's name, makes it (empty) in `folder` and opens it.
    pub(super) fn ask_new_note(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_new_note_from(folder, None, window, cx);
    }

    /// Asks for a new note's name, makes it in `folder` (empty, or from `template`) and opens
    /// it, the caret at the template's `{{cursor}}`.
    pub(super) fn ask_new_note_from(&mut self, folder: PathBuf, template: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let suggestion = names::new_note(&child_names(&folder));
        let this = cx.entity().downgrade();
        let checked = folder.clone();
        let check = move |input: &str| {
            let name = names::chosen(input).map_err(str::to_owned)?;
            taken(Some(&checked), &name, "").map(|()| name)
        };
        let done = move |name: String, window: &mut Window, cx: &mut App| {
            let path = folder.join(&name);
            let (text, caret) = match &template {
                Some(template) => match std::fs::read_to_string(template) {
                    Ok(text) => super::extras::from_template(&text, &name, crate::clock::local(0)),
                    Err(err) => {
                        let detail = format!("{err} ({})", template.display());
                        this.update(cx, |tabs, cx| tabs.alert("Could not read the template", &detail, window, cx)).ok();
                        return;
                    }
                },
                None => (String::new(), None),
            };
            let made = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .and_then(|mut file| std::io::Write::write_all(&mut file, text.as_bytes()));
            this.update(cx, |tabs, cx| match made {
                Ok(()) => {
                    tabs.open(path, None, How::NewTab, window, cx);
                    if let (Some((line, column)), Some(editor)) = (caret, tabs.current()) {
                        editor.update(cx, |e, cx| e.go_to_place(line, column, cx));
                    }
                }
                Err(err) => tabs.alert("Could not create the note", &format!("{err} ({})", path.display()), window, cx),
            })
            .ok();
        };
        self.show_popup(move |_, cx| Ask::new("New note", &suggestion, check, done, cx), window, cx);
    }

    /// Asks for a new name for a file or folder and renames it; its open tabs follow along.
    pub(super) fn ask_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let current = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let is_dir = path.is_dir();
        let parent = path.parent().map(Path::to_owned);
        let (unchanged, original) = (current.clone(), current.clone());
        let checked = parent.clone();
        let check = move |input: &str| {
            let name = if is_dir { names::chosen_folder(input) } else { names::chosen(input) }.map_err(str::to_owned)?;
            taken(checked.as_deref(), &name, &original).map(|()| name)
        };
        let this = cx.entity().downgrade();
        let done = move |name: String, window: &mut Window, cx: &mut App| {
            let Some(parent) = parent.as_ref().filter(|_| name != unchanged) else { return };
            let to = parent.join(&name);
            this.update(cx, |tabs, cx| match crate::file::rename_noreplace(&path, &to) {
                Ok(()) => {
                    tabs.follow_move(&path, &to, window, cx);
                    if !is_dir && listing::is_note(&unchanged) {
                        tabs.offer_relink(&path, &to, window, cx);
                    }
                }
                Err(err) => tabs.alert("Could not rename", &format!("{err} ({})", path.display()), window, cx),
            })
            .ok();
        };
        self.show_popup(move |_, cx| Ask::new("Rename", &current, check, done, cx), window, cx);
    }

    /// The tabs of files at or under `from`, in every window, follow it to `to` (a tab left on
    /// the old path would make the file again there when saved).
    fn follow_move(&mut self, from: &Path, to: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_move_here(from, to, window, cx);
        // This window is out of `cx.windows()` while it is updated; every other one through its own update.
        let me = cx.entity_id();
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<Tabs>()) {
            handle
                .update(cx, |tabs, window, cx| {
                    if cx.entity_id() != me {
                        tabs.follow_move_here(from, to, window, cx);
                    }
                })
                .ok();
        }
    }

    /// This window's tabs of files at or under `from` follow it to `to`.
    fn follow_move_here(&mut self, from: &Path, to: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.tabs.iter().map(|t| t.editor.clone()).collect();
        for editor in editors {
            let Some(new) = editor.read(cx).path().and_then(|p| moved(p, from, to)) else { continue };
            editor.update(cx, |e, cx| e.moved_to(new, window, cx));
        }
        self.store_soon(cx);
        cx.notify();
    }

    /// Moves a file or folder to the trash, after asking.
    pub(super) fn ask_trash(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let message = format!("Move “{name}” to the trash?");
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("You can restore it from the trash."),
            &["Cancel", "Move to Trash"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(1) {
                return;
            }
            let trashed = nevis_core::trash::home()
                .ok_or_else(|| std::io::Error::other("no home folder"))
                .and_then(|bin| nevis_core::trash::trash(&path, &bin));
            if let Err(err) = trashed {
                let detail = format!("{err} ({})", path.display());
                this.update_in(cx, |tabs, window, cx| tabs.alert("Could not move it to the trash", &detail, window, cx)).ok();
            }
        })
        .detach();
    }

    /// A sidebar row's menu: new note there, rename, move to trash, show in the file manager.
    /// At `at`, or (from the keyboard) under the sidebar's header.
    /// shortcut: Shift+F10 puts it at the sidebar's top, not by the row; anchor it to the row's
    /// bounds if it reads as lost.
    pub(super) fn row_menu(&mut self, path: PathBuf, is_dir: bool, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        type Act = fn(&mut Tabs, PathBuf, &mut Window, &mut Context<Tabs>);
        let this = cx.entity().downgrade();
        let item = |run: Act, target: PathBuf| -> menu::Run {
            let this = this.clone();
            Box::new(move |window, cx| {
                this.update(cx, |tabs, cx| run(tabs, target.clone(), window, cx)).ok();
            })
        };
        let items = row_items(&path, is_dir)
            .into_iter()
            .map(|(label, row)| {
                let run = match row {
                    Row::NewHere(here) => item(Tabs::ask_new_note, here),
                    Row::Rename(path) => item(Tabs::ask_rename, path),
                    Row::Trash(path) => item(Tabs::ask_trash, path),
                    // The portal's file manager opens the folder with the row's file selected.
                    Row::Reveal(path) => Box::new(move |_: &mut Window, cx: &mut App| cx.reveal_path(&path)),
                };
                (label, run)
            })
            .collect();
        let at = at.unwrap_or(point(px(24.), px(40.)));
        self.show_popup(move |_, cx| Menu::new("File", at, items, cx), window, cx);
    }
}

/// What a sidebar row's menu item does, to the path it carries.
#[derive(Debug, PartialEq)]
enum Row {
    NewHere(PathBuf),
    Rename(PathBuf),
    Trash(PathBuf),
    Reveal(PathBuf),
}

/// A sidebar row's menu, as GTK nevis's: a new note in the folder (the row's, or the one it is
/// in), rename, trash, and the row shown in the file manager.
fn row_items(path: &Path, is_dir: bool) -> Vec<(&'static str, Row)> {
    let here = if is_dir { Some(path.to_owned()) } else { path.parent().map(Path::to_owned) };
    let mut items: Vec<(&'static str, Row)> = here.map(|here| ("New Note Here…", Row::NewHere(here))).into_iter().collect();
    items.push(("Rename…", Row::Rename(path.to_owned())));
    items.push(("Move to Trash", Row::Trash(path.to_owned())));
    items.push(("Show in File Manager", Row::Reveal(path.to_owned())));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_in_file_manager_reveals_the_row_itself() {
        let note = Path::new("/n/Trips/a.md");
        let items = row_items(note, false);
        assert_eq!(items[0], ("New Note Here…", Row::NewHere(PathBuf::from("/n/Trips"))));
        assert_eq!(items.last(), Some(&("Show in File Manager", Row::Reveal(note.to_owned()))));
        let folder = Path::new("/n/Trips");
        let items = row_items(folder, true);
        assert_eq!(items[0].1, Row::NewHere(folder.to_owned()));
        assert_eq!(items.last().map(|i| &i.1), Some(&Row::Reveal(folder.to_owned())));
    }

    #[test]
    fn tabs_under_a_moved_folder_follow_it() {
        let (from, to) = (Path::new("/n/old"), Path::new("/n/new"));
        assert_eq!(moved(Path::new("/n/old"), from, to), Some(PathBuf::from("/n/new")));
        assert_eq!(moved(Path::new("/n/old/a/b.md"), from, to), Some(PathBuf::from("/n/new/a/b.md")));
        assert_eq!(moved(Path::new("/n/older.md"), from, to), None);
    }

    #[test]
    fn a_name_in_use_is_refused_unless_it_is_the_unchanged_one() {
        let folder = std::env::temp_dir().join(format!("nevis-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.md"), "").unwrap();
        assert!(taken(Some(&folder), "a.md", "").is_err());
        assert!(taken(Some(&folder), "a.md", "a.md").is_ok());
        assert!(taken(Some(&folder), "b.md", "a.md").is_ok());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
