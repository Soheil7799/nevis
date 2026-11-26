//! The note's file on disk: saving it without ever leaving it half written, and telling when
//! another program changed it.
//!
//! Saving works as GTK nevis's (GtkSourceView's `FileSaver`, through GIO's `g_file_replace`):
//! the text goes to a new file beside the note, is flushed to the disk, and is then renamed over
//! the note in one step. A failed save leaves the note as it was. The note's permissions are
//! kept, and a symlink is followed (its target is replaced, the link stays).
//! shortcut: the owner and group aren't kept (a file of another user, saved by root); GIO
//! chowns the new file, do the same if nevis is ever run that way.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use ropey::Rope;

/// What the file on disk looked like: a different stamp means another program wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

/// The file's stamp; `None` if there is no file.
pub fn stamp(path: &Path) -> Option<Stamp> {
    fs::metadata(path).ok().map(|m| Stamp {
        modified: m.modified().ok(),
        len: m.len(),
    })
}

/// The file a save writes: a symlink's target, or the path itself for a new file.
pub fn target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// Writes `text` to `path` atomically; the new stamp.
pub fn save(path: &Path, text: &Rope) -> io::Result<Option<Stamp>> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let target = target(path);
    let dir = match target.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_owned(),
        _ => PathBuf::from("."),
    };
    let name = target.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "not a file name")
    })?;
    let tmp = dir.join(format!(
        ".{}.nevis-{}-{}",
        name.to_string_lossy(),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let file = File::options().write(true).create_new(true).open(&tmp)?;
        if let Ok(meta) = fs::metadata(&target) {
            file.set_permissions(meta.permissions())?;
        }
        let mut out = BufWriter::new(file);
        text.write_to(&mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        fs::rename(&tmp, &target)
    })();
    if let Err(err) = written {
        if let Err(cleanup) = fs::remove_file(&tmp)
            && cleanup.kind() != io::ErrorKind::NotFound
        {
            eprintln!("nevis-gpui: {}: {cleanup}", tmp.display());
        }
        return Err(err);
    }
    // The rename itself on the disk; the note is saved whatever this says.
    if let Err(err) = File::open(&dir).and_then(|d| d.sync_all()) {
        eprintln!("nevis-gpui: {}: {err}", dir.display());
    }
    Ok(stamp(&target))
}

/// What happened on disk since `known` was taken.
#[derive(Debug, PartialEq, Eq)]
pub enum Disk {
    Same,
    Changed,
    Deleted,
}

pub fn compare(known: Option<Stamp>, now: Option<Stamp>) -> Disk {
    match (known, now) {
        (Some(_), None) => Disk::Deleted,
        (a, b) if a == b => Disk::Same,
        _ => Disk::Changed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nevis-file-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        // Left by an earlier run with the same process id (ids repeat in a sandbox's namespace).
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Nothing but `names` is in `dir` (no temporary file left behind).
    fn only(dir: &Path, names: &[&str]) {
        let mut found: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        found.sort();
        assert_eq!(found, names);
    }

    #[test]
    fn saves_a_new_file_and_replaces_an_old_one_keeping_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = dir();
        let path = dir.join("note.md");
        save(&path, &Rope::from_str("first")).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let stamp = save(&path, &Rope::from_str("سلام\nsecond")).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "سلام\nsecond");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(stamp, super::stamp(&path));
        only(&dir, &["note.md"]);
    }

    #[test]
    fn a_symlink_stays_and_its_target_is_saved() {
        let dir = dir();
        fs::write(dir.join("real.md"), "old").unwrap();
        std::os::unix::fs::symlink(dir.join("real.md"), dir.join("link.md")).unwrap();
        save(&dir.join("link.md"), &Rope::from_str("new")).unwrap();
        assert!(fs::symlink_metadata(dir.join("link.md")).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(dir.join("real.md")).unwrap(), "new");
    }

    #[test]
    fn a_failed_save_leaves_everything_as_it_was() {
        let dir = dir();
        // A folder where the note should be: the rename fails.
        fs::create_dir(dir.join("note.md")).unwrap();
        fs::write(dir.join("note.md/inside"), "kept").unwrap();
        assert!(save(&dir.join("note.md"), &Rope::from_str("x")).is_err());
        assert_eq!(fs::read_to_string(dir.join("note.md/inside")).unwrap(), "kept");
        only(&dir, &["note.md"]);
        // A folder that doesn't exist.
        assert!(save(&dir.join("missing/note.md"), &Rope::from_str("x")).is_err());
    }

    #[test]
    fn another_program_writing_or_deleting_the_file_is_seen() {
        let dir = dir();
        let path = dir.join("note.md");
        let known = save(&path, &Rope::from_str("mine")).unwrap();
        assert_eq!(compare(known, stamp(&path)), Disk::Same);
        // As editors write: a new file renamed over it.
        fs::write(dir.join("other"), "theirs, longer").unwrap();
        fs::rename(dir.join("other"), &path).unwrap();
        assert_eq!(compare(known, stamp(&path)), Disk::Changed);
        fs::remove_file(&path).unwrap();
        assert_eq!(compare(known, stamp(&path)), Disk::Deleted);
        // A new note not saved yet, then created by someone else.
        assert_eq!(compare(None, stamp(&path)), Disk::Same);
        fs::write(&path, "x").unwrap();
        assert_eq!(compare(None, stamp(&path)), Disk::Changed);
    }
}
