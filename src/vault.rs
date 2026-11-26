//! A vault: the folder of notes that links are followed in. As in Obsidian, that's the folder
//! holding `.obsidian`, or else the folder the window shows.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gio, glib};

use crate::{listing, obsidian, outline};
pub use nevis_core::vault::{relink, resolve};

/// Notes bigger than this aren't read for the index (nobody writes a 4 MB note by hand).
const BIGGEST: u64 = 4 << 20;

/// A note's headings and tags, to go to (Ctrl+P) and to complete as they are typed.
pub struct Note {
    pub path: String,
    pub headings: Vec<String>,
    pub tags: Vec<String>,
    /// Other names links may call it by (its front matter's `aliases`).
    pub aliases: Vec<String>,
}

/// More files than this aren't listed (a vault that big is someone's home folder).
const MOST: usize = 50_000;

/// What was read of each vault, and when: kept for a while, as reading takes a moment.
type Kept<T> = RefCell<HashMap<PathBuf, (Instant, Rc<Vec<T>>)>>;

thread_local! {
    static FILES: Kept<String> = RefCell::new(HashMap::new());
    static INDEXES: Kept<Note> = RefCell::new(HashMap::new());
    static READING: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

/// The vault a note in `note_folder` belongs to: the nearest folder holding `.obsidian`, else
/// the window's folder when the note is inside it, else the note's own folder.
pub fn root_of(note_folder: &Path, window_folder: Option<&Path>) -> PathBuf {
    note_folder
        .ancestors()
        .find(|folder| folder.join(".obsidian").is_dir())
        .or_else(|| window_folder.filter(|folder| note_folder.starts_with(folder)))
        .unwrap_or(note_folder)
        .to_path_buf()
}

/// Every file in the vault at `root`, relative to it with `/` between folders, hidden ones left
/// out. Kept for a few seconds: drawing a note follows all its links at once.
pub fn files(root: &Path) -> Rc<Vec<String>> {
    let kept = FILES.with_borrow(|kept| {
        kept.get(root).filter(|(when, _)| when.elapsed() < Duration::from_secs(5)).map(|(_, files)| files.clone())
    });
    kept.unwrap_or_else(|| {
        let files = Rc::new(walk(root));
        FILES.with_borrow_mut(|kept| kept.insert(root.to_path_buf(), (Instant::now(), files.clone())));
        files
    })
}

/// Forgets the listings: nevis made, renamed or removed a file.
pub fn forget() {
    FILES.with_borrow_mut(HashMap::clear);
    INDEXES.with_borrow_mut(HashMap::clear);
}

/// The notes of the vault at `root` with their headings and tags, as last read. Older than
/// half a minute (or never read), they are read again in the background, and `ready` runs with
/// them then; meanwhile the old ones, if any, are returned.
pub fn index(root: &Path, ready: impl FnOnce(Rc<Vec<Note>>) + 'static) -> Option<Rc<Vec<Note>>> {
    let kept = INDEXES.with_borrow(|kept| kept.get(root).map(|(when, notes)| (when.elapsed(), notes.clone())));
    if let Some((age, notes)) = &kept
        && *age < Duration::from_secs(30)
    {
        return Some(notes.clone());
    }
    if READING.with_borrow_mut(|reading| reading.insert(root.to_path_buf())) {
        let notes: Vec<String> = files(root).iter().filter(|path| listing::is_note(path)).cloned().collect();
        let (dir, key) = (root.to_path_buf(), root.to_path_buf());
        glib::spawn_future_local(async move {
            let read = gio::spawn_blocking(move || read_notes(&dir, &notes)).await;
            READING.with_borrow_mut(|reading| reading.remove(&key));
            let Ok(read) = read else { return };
            let read = Rc::new(read);
            INDEXES.with_borrow_mut(|kept| kept.insert(key, (Instant::now(), read.clone())));
            ready(read);
        });
    }
    kept.map(|(_, notes)| notes)
}

/// Each note's headings and tags, read on a few threads.
fn read_notes(root: &Path, notes: &[String]) -> Vec<Note> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let share = notes.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let running: Vec<_> = notes
            .chunks(share)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .filter_map(|path| {
                            let on_disk = root.join(path);
                            if std::fs::metadata(&on_disk).is_ok_and(|m| m.len() > BIGGEST) {
                                return None;
                            }
                            let text = std::fs::read_to_string(&on_disk).ok()?;
                            let headings = outline::headings(&text).into_iter().map(|heading| heading.text).collect();
                            let mut tags: Vec<String> = obsidian::tags(&text).into_iter().map(|range| text[range].to_owned()).collect();
                            tags.sort();
                            tags.dedup();
                            let aliases = obsidian::aliases(&text);
                            Some(Note { path: path.clone(), headings, tags, aliases })
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        running.into_iter().flat_map(|thread| thread.join().unwrap_or_default()).collect()
    })
}

fn walk(root: &Path) -> Vec<String> {
    let (mut files, mut folders) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            // Links to folders aren't followed: they could loop.
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                Ok(_) => {
                    if let Ok(relative) = entry.path().strip_prefix(root) {
                        files.push(relative.to_string_lossy().replace(MAIN_SEPARATOR, "/"));
                    }
                }
                Err(_) => {}
            }
            if files.len() >= MOST {
                return files;
            }
        }
    }
    files
}

/// The note `target` (a link's path, its `.md` aside) is another name of, by `notes`' aliases,
/// case aside: for a link no file's name matches, as Obsidian falls back to aliases.
pub fn by_alias(target: &str, notes: &[Note]) -> Option<String> {
    let name = target.strip_suffix(".md").unwrap_or(target).to_lowercase();
    notes.iter().find(|note| note.aliases.iter().any(|alias| alias.to_lowercase() == name)).map(|note| note.path.clone())
}

/// The aliases of the note at `path` under `root`, as the vault's index has them (none before
/// it is first read).
pub fn aliases_of(root: &Path, path: &str) -> Vec<String> {
    index(root, |_| {}).and_then(|notes| notes.iter().find(|note| note.path == path).map(|note| note.aliases.clone())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(path: &str, aliases: &[&str]) -> Note {
        Note { path: path.to_owned(), headings: Vec::new(), tags: Vec::new(), aliases: aliases.iter().map(|alias| alias.to_string()).collect() }
    }

    #[test]
    fn a_name_no_file_has_is_looked_for_among_aliases() {
        let notes = vec![note("Other.md", &[]), note("Trips/Plan.md", &["Sicily trip", "Trip 2026"])];
        assert_eq!(by_alias("sicily TRIP", &notes).as_deref(), Some("Trips/Plan.md"));
        assert_eq!(by_alias("Trip 2026.md", &notes).as_deref(), Some("Trips/Plan.md"));
        assert_eq!(by_alias("Nowhere", &notes), None);
    }
}
