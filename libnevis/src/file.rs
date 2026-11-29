//! The note's file on disk: saving it without ever leaving it half written, and telling when
//! another program changed it (`nevis_core::disk`, shared with nevis's other files); moving
//! files without ever replacing one.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub use nevis_core::disk::{Disk, Stamp, compare, stamp, target};
use ropey::Rope;

use crate::Error;

/// Writes `text` to `path` atomically; the new stamp.
///
/// # Errors
///
/// [`Error::Io`] when the file can't be written (the folder or the file is read-only, the
/// disk is full); the file on disk is then left as it was.
pub fn save(path: &Path, text: &Rope) -> Result<Option<Stamp>, Error> {
    Ok(nevis_core::disk::write_with(path, |out| text.write_to(out))?)
}

/// Renames `from` to `to`, failing (`AlreadyExists`) if `to` exists: checked and renamed in one
/// step (`renameat2`'s `RENAME_NOREPLACE`), so a file made meanwhile is never replaced. Where
/// the file system can't, a hard link and an unlink do the same.
///
/// # Errors
///
/// [`Error::Io`]: `AlreadyExists` when `to` exists, or the rename's own error.
pub fn rename_noreplace(from: &Path, to: &Path) -> Result<(), Error> {
    Ok(rename_io(from, to)?)
}

fn rename_io(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;
    // CWD makes relative paths relative to the working folder, as `rename` does.
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::INVAL | Errno::NOSYS) => {
            fs::hard_link(from, to)?;
            fs::remove_file(from)
        }
        Err(err) => Err(err.into()),
    }
}

/// Moves `from` to `to`, never replacing a file there: renamed, or across file systems copied
/// (to a new file only) and then removed.
///
/// # Errors
///
/// [`Error::Io`]: `AlreadyExists` when `to` exists, or the rename's, copy's or removal's own
/// error.
pub fn move_noreplace(from: &Path, to: &Path) -> Result<(), Error> {
    Ok(move_io(from, to)?)
}

pub(crate) fn move_io(from: &Path, to: &Path) -> io::Result<()> {
    match rename_io(from, to) {
        Err(err) if err.raw_os_error() == Some(rustix::io::Errno::XDEV.raw_os_error()) => {
            let mut source = fs::File::open(from)?;
            let mut target = fs::File::options().write(true).create_new(true).open(to)?;
            let copied = io::copy(&mut source, &mut target).and_then(|_| target.flush()).and_then(|()| target.sync_all());
            if let Err(err) = copied {
                fs::remove_file(to).ok();
                return Err(err);
            }
            fs::remove_file(from)
        }
        done => done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_never_replaces_a_file() {
        let dir = std::env::temp_dir().join(format!("nevis-rename-test-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.md"), "a").unwrap();
        fs::write(dir.join("b.md"), "b").unwrap();
        let err = rename_noreplace(&dir.join("a.md"), &dir.join("b.md")).unwrap_err();
        assert!(matches!(err, Error::Io(e) if e.kind() == io::ErrorKind::AlreadyExists));
        assert_eq!(fs::read_to_string(dir.join("b.md")).unwrap(), "b");
        assert!(move_noreplace(&dir.join("a.md"), &dir.join("b.md")).is_err());
        assert_eq!(fs::read_to_string(dir.join("a.md")).unwrap(), "a");
        move_noreplace(&dir.join("a.md"), &dir.join("c.md")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("c.md")).unwrap(), "a");
        assert!(!dir.join("a.md").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
