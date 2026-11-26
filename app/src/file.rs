//! The note's file on disk: saving it without ever leaving it half written, and telling when
//! another program changed it (`nevis_core::disk`, shared with nevis's other files); moving
//! files without ever replacing one.

use std::ffi::CString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub use nevis_core::disk::{Disk, Stamp, compare, stamp, target};
use ropey::Rope;

/// Writes `text` to `path` atomically; the new stamp.
pub fn save(path: &Path, text: &Rope) -> io::Result<Option<Stamp>> {
    nevis_core::disk::write_with(path, |out| text.write_to(out))
}

/// Renames `from` to `to`, failing (`AlreadyExists`) if `to` exists: checked and renamed in one
/// step (`renameat2`'s `RENAME_NOREPLACE`), so a file made meanwhile is never replaced. Where
/// the file system can't, a hard link and an unlink do the same.
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let c = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput));
    let (old, new) = (c(from)?, c(to)?);
    // SAFETY: both are valid NUL-terminated paths that outlive the call; AT_FDCWD makes
    // relative paths relative to the working folder, as `rename` does.
    let done = unsafe { libc::renameat2(libc::AT_FDCWD, old.as_ptr(), libc::AT_FDCWD, new.as_ptr(), libc::RENAME_NOREPLACE) };
    if done == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::EINVAL | libc::ENOSYS) => {
            fs::hard_link(from, to)?;
            fs::remove_file(from)
        }
        _ => Err(err),
    }
}

/// Moves `from` to `to`, never replacing a file there: renamed, or across file systems copied
/// (to a new file only) and then removed.
pub fn move_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    match rename_noreplace(from, to) {
        Err(err) if err.raw_os_error() == Some(libc::EXDEV) => {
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
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(dir.join("b.md")).unwrap(), "b");
        assert!(move_noreplace(&dir.join("a.md"), &dir.join("b.md")).is_err());
        assert_eq!(fs::read_to_string(dir.join("a.md")).unwrap(), "a");
        move_noreplace(&dir.join("a.md"), &dir.join("c.md")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("c.md")).unwrap(), "a");
        assert!(!dir.join("a.md").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
