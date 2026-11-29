//! Writing files without ever leaving them half written, and telling when another program
//! changed one. Shared by the notes' saves, drafts, the session and every remembered setting.
//!
//! Writing works as GTK nevis's saves (GtkSourceView's `FileSaver`, through GIO's
//! `g_file_replace`): the text goes to a new file beside the old, is flushed to the disk, and
//! is then renamed over it in one step. A failed write leaves the old file as it was. Its
//! permissions are kept, and a symlink is followed (its target is replaced, the link stays).
//! shortcut: the owner and group aren't kept (a file of another user, saved by root); GIO
//! chowns the new file, do the same if nevis is ever run that way.
//! shortcut: hard links and ACLs aren't kept (the rename makes a new file); write in place
//! when the file has other links or an ACL, if notes ever live in such places.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

/// What the file on disk looked like: a different stamp means another program wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

impl Stamp {
    /// "nanoseconds since 1970 (or -) length", as the session keeps it.
    pub fn to_text(self) -> String {
        let modified = self.modified.and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok());
        match modified {
            Some(since) => format!("{}\t{}", since.as_nanos(), self.len),
            None => format!("-\t{}", self.len),
        }
    }

    /// Reads `to_text`'s form; `None` if it doesn't read.
    pub fn parse(text: &str) -> Option<Stamp> {
        let (modified, len) = text.split_once('\t')?;
        let modified = match modified {
            "-" => None,
            nanos => {
                let nanos: u128 = nanos.parse().ok()?;
                let since = Duration::new(u64::try_from(nanos / 1_000_000_000).ok()?, (nanos % 1_000_000_000) as u32);
                Some(SystemTime::UNIX_EPOCH.checked_add(since)?)
            }
        };
        Some(Stamp { modified, len: len.parse().ok()? })
    }
}

/// The file's stamp; `None` if there is no file.
pub fn stamp(path: &Path) -> Option<Stamp> {
    fs::metadata(path).ok().map(|m| Stamp { modified: m.modified().ok(), len: m.len() })
}

/// The file a write replaces: a symlink's target, or the path itself for a new file.
pub fn target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// Writes `text` to `path` atomically, making its folder first if need be (for nevis's own
/// files: drafts, the session, settings).
///
/// # Errors
///
/// Fails as `write_with` does, or when the folder can't be made.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    write_with(path, |out| out.write_all(text.as_bytes())).map(drop)
}

/// Writes what `fill` writes to `path` atomically (its folder must exist); the new stamp.
///
/// # Errors
///
/// Fails when `path` has no file name, when the file is read-only, when the temporary file
/// can't be made or written (an error from `fill` included), or when the rename fails. The
/// file is left as it was then.
pub fn write_with(path: &Path, fill: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<Option<Stamp>> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let target = target(path);
    let dir = match target.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_owned(),
        _ => PathBuf::from("."),
    };
    let name = target.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file name"))?;
    // Unique to this process and write: two writes of one file never share a temporary file.
    let tmp = dir.join(format!(".{}.nevis-{}-{}", name.to_string_lossy(), std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let existing = fs::metadata(&target).ok();
    // A read-only file stays as it is, as GIO's saves refuse it: the rename would replace it.
    if existing.as_ref().is_some_and(|meta| std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o200 == 0) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file is read-only"));
    }
    let written = (|| {
        let file = File::options().write(true).create_new(true).open(&tmp)?;
        if let Some(meta) = existing {
            file.set_permissions(meta.permissions())?;
        }
        let mut out = BufWriter::new(file);
        fill(&mut out)?;
        out.flush()?;
        // On the disk before the rename, or a crash could leave an empty file in its place.
        out.get_ref().sync_all()?;
        fs::rename(&tmp, &target)
    })();
    if let Err(err) = written {
        if let Err(cleanup) = fs::remove_file(&tmp)
            && cleanup.kind() != io::ErrorKind::NotFound
        {
            eprintln!("nevis: {}: {cleanup}", tmp.display());
        }
        return Err(err);
    }
    // The rename itself on the disk; the file is written whatever this says.
    if let Err(err) = File::open(&dir).and_then(|d| d.sync_all()) {
        eprintln!("nevis: {}: {err}", dir.display());
    }
    Ok(stamp(&target))
}

/// What happened on disk since `known` was taken.
#[derive(Debug, PartialEq, Eq)]
pub enum Disk {
    /// The file is as it was.
    Same,
    /// The file changed, or there is a file where there was none.
    Changed,
    /// The file was there and is gone.
    Deleted,
}

/// What happened to a file between two stamps: `known`, taken earlier, and `now`.
pub fn compare(known: Option<Stamp>, now: Option<Stamp>) -> Disk {
    match (known, now) {
        (Some(_), None) => Disk::Deleted,
        (a, b) if a == b => Disk::Same,
        _ => Disk::Changed,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A new empty folder for one test.
    pub(crate) fn dir() -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("nevis-core-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        // Left by an earlier run with the same process id (ids repeat in a sandbox's namespace).
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Nothing but `names` is in `dir` (no temporary file left behind).
    fn only(dir: &Path, names: &[&str]) {
        let mut found: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        found.sort();
        assert_eq!(found, names);
    }

    #[test]
    fn writes_a_new_file_and_replaces_an_old_one_keeping_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = dir();
        let path = dir.join("note.md");
        write(&path, "first").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let stamp = write_with(&path, |out| out.write_all("سلام\nsecond".as_bytes())).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "سلام\nsecond");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(stamp, super::stamp(&path));
        only(&dir, &["note.md"]);
    }

    #[test]
    fn a_symlink_stays_and_its_target_is_written() {
        let dir = dir();
        fs::write(dir.join("real.md"), "old").unwrap();
        std::os::unix::fs::symlink(dir.join("real.md"), dir.join("link.md")).unwrap();
        write(&dir.join("link.md"), "new").unwrap();
        assert!(fs::symlink_metadata(dir.join("link.md")).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(dir.join("real.md")).unwrap(), "new");
    }

    #[test]
    fn a_failed_write_leaves_everything_as_it_was_and_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let dir = dir();
        // A folder where the file should be: the rename fails.
        fs::create_dir(dir.join("note.md")).unwrap();
        fs::write(dir.join("note.md/inside"), "kept").unwrap();
        assert!(write(&dir.join("note.md"), "x").is_err());
        assert_eq!(fs::read_to_string(dir.join("note.md/inside")).unwrap(), "kept");
        only(&dir, &["note.md"]);
        // A folder that doesn't exist, and may not be made.
        assert!(write_with(&dir.join("missing/note.md"), |_| Ok(())).is_err());
        let locked = dir.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("old"), "old").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let denied = write(&locked.join("old"), "new");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(denied.is_err());
        assert_eq!(fs::read_to_string(locked.join("old")).unwrap(), "old");
    }

    #[test]
    fn a_read_only_file_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = dir();
        let path = dir.join("note.md");
        fs::write(&path, "kept").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        let err = write(&path, "new").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_to_string(&path).unwrap(), "kept");
        only(&dir, &["note.md"]);
    }

    #[test]
    fn another_program_writing_or_deleting_the_file_is_seen() {
        let dir = dir();
        let path = dir.join("note.md");
        let known = write_with(&path, |out| out.write_all(b"mine")).unwrap();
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

    #[test]
    fn a_stamp_reads_back_as_written() {
        let dir = dir();
        fs::write(dir.join("a"), "abc").unwrap();
        let stamp = stamp(&dir.join("a")).unwrap();
        assert_eq!(Stamp::parse(&stamp.to_text()), Some(stamp));
        let unknown = Stamp { modified: None, len: 7 };
        assert_eq!(Stamp::parse(&unknown.to_text()), Some(unknown));
        assert_eq!(Stamp::parse("x\t1"), None);
        assert_eq!(Stamp::parse("12"), None);
    }
}
