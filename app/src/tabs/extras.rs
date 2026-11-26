//! A folder window's extras, as GTK nevis's window: today's note (Ctrl+D, as Obsidian's daily
//! notes), new notes from the folder's templates (the command palette's "New note from a
//! template"), and the links to a renamed note following it, after asking.

use std::path::{Path, PathBuf};

use gpui::{AppContext, Context, PromptLevel, Window};
use nevis_core::{backlinks, daily, listing, templates, vault};

use super::{How, Tabs};
use crate::palette::Picker;

/// The names of the folders in `folder`.
fn subfolders(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The notes in `folder` and its subfolders, `depth` levels down at most, hidden ones left out.
fn notes_under(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut notes = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if depth > 0 && !name.starts_with('.') {
                notes.extend(notes_under(&entry.path(), depth - 1));
            }
        } else if listing::is_note(&name) {
            notes.push(entry.path());
        }
    }
    notes
}

/// Where today's note of the folder `root` is.
fn daily_path(root: &Path, date: (i32, u32, u32)) -> PathBuf {
    let obsidian = std::fs::read_to_string(root.join(".obsidian/daily-notes.json")).ok();
    let folders = subfolders(root);
    let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
    root.join(daily::path(date, obsidian.as_deref(), &folders))
}

/// The templates of the folder `root` (in its templates folder, three levels down at most),
/// sorted by their names there, and that folder.
fn templates_of(root: &Path) -> Option<(PathBuf, Vec<PathBuf>)> {
    let obsidian = std::fs::read_to_string(root.join(".obsidian/templates.json")).ok();
    let folders = subfolders(root);
    let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
    let folder = root.join(templates::folder(obsidian.as_deref(), &folders)?);
    let mut found = notes_under(&folder, 3);
    found.sort_by_key(|path| path.strip_prefix(&folder).map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default());
    (!found.is_empty()).then_some((folder, found))
}

/// A new note called `name` from `template`, made `when` (local date and time): its text, and
/// where `{{cursor}}` was (line and column), which is taken out.
pub fn from_template(template: &str, name: &str, when: (i32, u32, u32, u32, u32, u32)) -> (String, Option<(u32, u32)>) {
    let (year, month, day, hour, minute, _) = when;
    let title = Path::new(name).file_stem().map_or(name.to_owned(), |stem| stem.to_string_lossy().into_owned());
    let text = templates::fill(template, &title, (year, month, day), (hour, minute));
    match text.find("{{cursor}}") {
        Some(at) => {
            let before = &text[..at];
            let line = before.matches('\n').count() as u32;
            let column = before.rsplit('\n').next().map_or(0, |last| last.chars().count()) as u32;
            (text.replacen("{{cursor}}", "", 1), Some((line, column)))
        }
        None => (text, None),
    }
}

/// The vault at `root` as it was before its note `old` was renamed `new` (the files the links
/// were written against), and the notes linking to `old`. Reads the disk.
fn linking(root: &Path, old: &str, new: &str) -> (Vec<String>, Vec<String>) {
    let files: Vec<String> = vault::files_in(root).into_iter().map(|f| if f == new { old.to_owned() } else { f }).collect();
    // Links by an alias still lead to the note under its new name: those stay.
    let found = backlinks::find(root, old, &files, &[]).into_iter().map(|(path, _)| path).collect();
    (files, found)
}

impl Tabs {
    /// Ctrl+D: today's note in the folder, made first if there is none yet.
    pub(super) fn daily_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.folder.clone() else {
            return self.alert("Daily notes go in a folder", "Open a folder first (Ctrl+Shift+O), then press Ctrl+D again.", window, cx);
        };
        let path = daily_path(&root, crate::clock::today(0));
        if !path.exists() {
            let made = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map(drop));
            if let Err(err) = made {
                return self.alert("Couldn't make today's note", &format!("{err} ({})", path.display()), window, cx);
            }
        }
        self.open(path, None, How::NewTab, window, cx);
    }

    /// The folder's templates to pick from; the new note's name is asked for next.
    pub(super) fn pick_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.folder.clone() else {
            let detail = "Open a folder first (Ctrl+Shift+O), with your templates in its templates folder.";
            return self.alert("Templates are in a folder", detail, window, cx);
        };
        let Some((folder, found)) = templates_of(&root) else {
            let detail = "Put notes in a folder called templates (or the one Obsidian's Templates settings name), then try again.";
            return self.alert("No templates yet", detail, window, cx);
        };
        // In a subfolder of the templates folder: "Work/Meeting".
        let names: Vec<String> = found
            .iter()
            .map(|path| {
                let name = path.strip_prefix(&folder).unwrap_or(path).to_string_lossy().into_owned();
                name.strip_suffix(".md").map_or(name.clone(), str::to_owned)
            })
            .collect();
        // In the open note's folder, else the window's.
        let here = self.current().and_then(|e| e.read(cx).path()?.parent().map(Path::to_owned)).unwrap_or(root);
        let this = cx.entity().downgrade();
        let pick = Box::new(move |ix: usize, window: &mut Window, cx: &mut gpui::App| {
            let Some(template) = found.get(ix).cloned() else { return };
            let here = here.clone();
            this.update(cx, |tabs, cx| tabs.ask_new_note_from(here, Some(template), window, cx)).ok();
        });
        self.show_popup(move |_, cx| Picker::choices("New note from template", "Templates", names, pick, cx), window, cx);
    }

    /// After the note at `from` was renamed to `to`: the notes linking to it are looked for, and
    /// if there are any, the user is asked whether their links should follow. An open note with
    /// unsaved changes gets the change in its tab; the others are rewritten on disk.
    pub(super) fn offer_relink(&mut self, from: &Path, to: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = from.parent() else { return };
        let root = vault::root_of(folder, self.folder.as_deref());
        let relative = |path: &Path| path.strip_prefix(&root).ok().map(|p| p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"));
        let (Some(old), Some(new)) = (relative(from), relative(to)) else { return };
        let (searched, wanted, renamed) = (root.clone(), old.clone(), new.clone());
        let finding = cx.background_spawn(async move { linking(&searched, &wanted, &renamed) });
        cx.spawn_in(window, async move |this, cx| {
            let (files, found) = finding.await;
            if found.is_empty() {
                return;
            }
            let name = |path: &str| path.rsplit('/').next().unwrap_or(path).trim_end_matches(".md").to_owned();
            let message = format!("Update the links to “{}”?", name(&old));
            let detail = match found.len() {
                1 => format!("1 note links to it. Its links can point at “{}” instead.", name(&new)),
                count => format!("{count} notes link to it. Their links can point at “{}” instead.", name(&new)),
            };
            let Ok(answer) = this.update_in(cx, |_, window, cx| {
                window.prompt(PromptLevel::Info, &message, Some(&detail), &["Leave Them", "Update Links"], cx)
            }) else {
                return;
            };
            if answer.await.ok() != Some(1) {
                return;
            }
            this.update_in(cx, |tabs, window, cx| tabs.relink(&root, &found, (&old, &new), &files, window, cx)).ok();
        })
        .detach();
    }

    /// The links in `found` (notes of the vault at `root`) to `old` point at `new` instead.
    fn relink(&mut self, root: &Path, found: &[String], (old, new): (&str, &str), files: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let mut failed = Vec::new();
        for path in found {
            let on_disk = root.join(path);
            let open = self.tabs.iter().map(|t| t.editor.clone()).find(|e| {
                let e = e.read(cx);
                e.path() == Some(on_disk.as_path()) && e.is_modified()
            });
            match open {
                Some(editor) => editor.update(cx, |e, cx| {
                    if let Some(text) = vault::relink(&e.rope.to_string(), path, old, new, files) {
                        e.replace_changed(&text, window, cx);
                    }
                }),
                None => {
                    let rewritten = std::fs::read_to_string(&on_disk)
                        .map(|text| vault::relink(&text, path, old, new, files))
                        .and_then(|text| text.map_or(Ok(()), |text| std::fs::write(&on_disk, text)));
                    if let Err(err) = rewritten {
                        failed.push(format!("{path}: {err}"));
                    }
                }
            }
        }
        if !failed.is_empty() {
            self.alert("Some links weren't updated", &failed.join("\n"), window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_is_filled_and_the_caret_goes_to_its_cursor() {
        let template = "# {{title}}\n\nMade {{date}} {{time}}\n- {{cursor}}\n";
        let (text, caret) = from_template(template, "Trip.md", (2026, 11, 26, 9, 5, 0));
        assert_eq!(text, "# Trip\n\nMade 2026-11-26 09:05\n- \n");
        assert_eq!(caret, Some((3, 2)));
        assert_eq!(from_template("سلام {{title}}", "یادداشت.md", (2026, 1, 1, 0, 0, 0)), ("سلام یادداشت".to_owned(), None));
    }

    #[test]
    fn the_notes_linking_to_a_renamed_one_are_found_and_follow_it() {
        let root = std::env::temp_dir().join(format!("nevis-relink-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Trips")).unwrap();
        std::fs::write(root.join("Trips/Sicily.md"), "# Sicily\n").unwrap();
        std::fs::write(root.join("Plans.md"), "See [[Sicily#Food|the food]] and [other](Trips/Sicily.md).\n").unwrap();
        std::fs::write(root.join("Other.md"), "No links.\n").unwrap();
        std::fs::rename(root.join("Trips/Sicily.md"), root.join("Trips/Palermo.md")).unwrap();
        let (files, found) = linking(&root, "Trips/Sicily.md", "Trips/Palermo.md");
        assert_eq!(found, ["Plans.md"]);
        assert!(files.contains(&"Trips/Sicily.md".to_owned()) && !files.contains(&"Trips/Palermo.md".to_owned()));
        let text = std::fs::read_to_string(root.join("Plans.md")).unwrap();
        assert_eq!(
            vault::relink(&text, "Plans.md", "Trips/Sicily.md", "Trips/Palermo.md", &files).as_deref(),
            Some("See [[Palermo#Food|the food]] and [other](Trips/Palermo.md).\n")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn todays_note_and_the_templates_come_from_the_folder() {
        let root = std::env::temp_dir().join(format!("nevis-extras-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Journal")).unwrap();
        std::fs::create_dir_all(root.join("Templates/Work")).unwrap();
        std::fs::write(root.join("Templates/Work/Meeting.md"), "").unwrap();
        std::fs::write(root.join("Templates/Day.md"), "").unwrap();
        std::fs::write(root.join("Templates/picture.png"), "").unwrap();
        assert_eq!(daily_path(&root, (2026, 11, 26)), root.join("Journal/2026-11-26.md"));
        std::fs::create_dir_all(root.join(".obsidian")).unwrap();
        std::fs::write(root.join(".obsidian/daily-notes.json"), r#"{"folder":"Days","format":"DD.MM.YYYY"}"#).unwrap();
        assert_eq!(daily_path(&root, (2026, 11, 26)), root.join("Days/26.11.2026.md"));
        let (folder, found) = templates_of(&root).unwrap();
        assert_eq!(folder, root.join("Templates"));
        assert_eq!(found, [root.join("Templates/Day.md"), root.join("Templates/Work/Meeting.md")]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
