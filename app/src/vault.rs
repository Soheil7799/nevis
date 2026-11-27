//! The notes around an open one, as nevis finds them on disk (`nevis_core::vault`): the
//! editor's `libnevis::Vault`. A note's vault is the nearest folder above it holding
//! `.obsidian`, else the window's folder when the note is inside it, else the note's own
//! folder. Every editor of a window shares one (`Tabs::tell_folder`); the editor calls the
//! slow parts off the UI thread.

use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use libnevis::vault::{Linked, Listing, Vault};
use nevis_core::{backlinks, daily, listing, obsidian, vault};

/// The vaults of a window's notes: `window_folder` is the folder its sidebar shows, if any.
pub struct Notes {
    pub window_folder: Option<PathBuf>,
}

impl Notes {
    /// The folder a note at `note` is in; an unsaved one is in the window's folder.
    fn folder_of(&self, note: Option<&Path>) -> Option<PathBuf> {
        match note {
            Some(note) => Some(note.parent().unwrap_or(Path::new(".")).to_owned()),
            None => self.window_folder.clone(),
        }
    }
}

impl Vault for Notes {
    fn root(&self, note: Option<&Path>) -> Option<PathBuf> {
        Some(vault::root_of(&self.folder_of(note)?, self.window_folder.as_deref()))
    }

    fn listing(&self, note: Option<&Path>) -> Listing {
        let Some(root) = self.root(note) else { return Listing::default() };
        let files = vault::files_in(&root);
        let notes: Vec<String> = files.iter().filter(|p| listing::is_note(p)).cloned().collect();
        let notes = vault::read_notes(&root, &notes);
        let settings = std::fs::read_to_string(root.join(".obsidian/daily-notes.json")).ok();
        let days = [("today", 0), ("tomorrow", 1), ("yesterday", -1)]
            .map(|(word, days)| (word, daily::path(libnevis::clock::today(days), settings.as_deref(), &[])))
            .to_vec();
        Listing { files, notes, days }
    }

    fn resolve(&self, link: &str, note: Option<&Path>) -> Option<PathBuf> {
        let folder = self.folder_of(note)?;
        vault::find(link, &folder, self.window_folder.as_deref())
    }

    fn read(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    /// Only in a window with a folder, as GTK nevis.
    fn backlinks(&self, note: &Path, text: &str) -> Vec<Linked> {
        let (Some(window_folder), Some(folder)) = (&self.window_folder, note.parent()) else { return Vec::new() };
        let root = vault::root_of(folder, Some(window_folder));
        let Ok(to) = note.strip_prefix(&root) else { return Vec::new() };
        let to = to.to_string_lossy().replace(MAIN_SEPARATOR, "/");
        let files = vault::files_in(&root);
        backlinks::find(&root, &to, &files, &obsidian::aliases(text))
            .into_iter()
            .map(|(path, mentions)| Linked {
                name: path.rsplit_once('.').map_or(path.as_str(), |(stem, _)| stem).to_owned(),
                path: root.join(&path),
                lines: mentions.iter().take(3).map(|m| m.text.chars().take(160).collect()).collect(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vault in a new folder under $TMPDIR, with `notes` (path, text) in it.
    fn vault(name: &str, notes: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nevis-vault-{name}-{}", std::process::id()));
        // Left over from an earlier run with this id, if any.
        std::fs::remove_dir_all(&root).ok();
        for (path, text) in notes {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        root
    }

    #[test]
    fn links_are_found_through_the_vault_and_its_notes_listed() {
        let root = vault("find", &[("Daily/Today.md", "![[Plans]]"), ("Trips/Plans.md", "# Plans\n#trip"), ("Other.md", "")]);
        let notes = Notes { window_folder: Some(root.clone()) };
        let today = root.join("Daily/Today.md");
        assert_eq!(notes.resolve("Plans.md", Some(&today)), Some(root.join("Trips/Plans.md")));
        assert_eq!(notes.resolve("Missing.md", Some(&today)), None);
        assert_eq!(notes.root(None), Some(root.clone()));
        let listing = notes.listing(Some(&today));
        assert!(listing.files.contains(&"Trips/Plans.md".to_owned()));
        let plans = listing.notes.iter().find(|n| n.path == "Trips/Plans.md").unwrap();
        assert_eq!(plans.headings, ["Plans"]);
        assert_eq!(listing.days.len(), 3);
        // No window folder, no saved note: nowhere to look.
        assert_eq!(Notes { window_folder: None }.root(None), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn backlinks_list_the_notes_linking_here_with_their_lines() {
        let root = vault(
            "backlinks",
            &[
                ("Plans.md", "---\naliases: [Trip plan]\n---\n# Plans\n"),
                ("Daily/Today.md", "First [[Plans]] here\nnothing\nand the [[Trip plan]] again\n"),
                ("یادداشت.md", "پیوند به [[Plans#Budget]]\n"),
                ("Other.md", "[[Daily/Today]] only\n"),
            ],
        );
        let note = root.join("Plans.md");
        let text = std::fs::read_to_string(&note).unwrap();
        let mut found = Notes { window_folder: Some(root.clone()) }.backlinks(&note, &text);
        found.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(
            found,
            vec![
                Linked {
                    path: root.join("Daily/Today.md"),
                    name: "Daily/Today".to_owned(),
                    lines: vec!["First [[Plans]] here".to_owned(), "and the [[Trip plan]] again".to_owned()],
                },
                Linked { path: root.join("یادداشت.md"), name: "یادداشت".to_owned(), lines: vec!["پیوند به [[Plans#Budget]]".to_owned()] },
            ]
        );
        // A window with no folder lists none, as GTK nevis.
        assert!(Notes { window_folder: None }.backlinks(&note, &text).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
