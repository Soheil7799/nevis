//! A vault: the folder of notes that links are followed in. As in Obsidian, that's the folder
//! holding `.obsidian`, or else the folder the window shows.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gio, glib};

use crate::listing;
pub use nevis_core::vault::{Note, by_alias, read_notes, relink, resolve, root_of};

/// What was read of each vault, and when: kept for a while, as reading takes a moment.
type Kept<T> = RefCell<HashMap<PathBuf, (Instant, Rc<Vec<T>>)>>;

thread_local! {
    static FILES: Kept<String> = RefCell::new(HashMap::new());
    static INDEXES: Kept<Note> = RefCell::new(HashMap::new());
    static READING: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

/// Every file in the vault at `root`, relative to it with `/` between folders, hidden ones left
/// out. Kept for a few seconds: drawing a note follows all its links at once.
pub fn files(root: &Path) -> Rc<Vec<String>> {
    let kept = FILES.with_borrow(|kept| {
        kept.get(root).filter(|(when, _)| when.elapsed() < Duration::from_secs(5)).map(|(_, files)| files.clone())
    });
    kept.unwrap_or_else(|| {
        let files = Rc::new(nevis_core::vault::files_in(root));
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

/// The aliases of the note at `path` under `root`, as the vault's index has them (none before
/// it is first read).
pub fn aliases_of(root: &Path, path: &str) -> Vec<String> {
    index(root, |_| {}).and_then(|notes| notes.iter().find(|note| note.path == path).map(|note| note.aliases.clone())).unwrap_or_default()
}
