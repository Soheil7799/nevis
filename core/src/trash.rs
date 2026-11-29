//! Moving a file or folder to the trash, as the freedesktop.org trash spec has it (what GIO's
//! `g_file_trash` does for the home trash): the file goes to `$XDG_DATA_HOME/Trash/files`
//! and a `.trashinfo` beside it in `Trash/info` says where it came from, so a file manager
//! can put it back.
//!
//! shortcut: the home trash only, by renaming; a file on another filesystem (a USB stick)
//! fails with the rename's error instead of going to that drive's `.Trash-$UID`. Add the
//! per-volume trash if notes on other drives turn out to matter.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The home trash: `$XDG_DATA_HOME/Trash`, by default `~/.local/share/Trash`.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
        .map(|data| data.join("Trash"))
}

/// Moves `path` (absolute) to the trash in `trash`.
///
/// # Errors
///
/// Fails when `path` has no file name, when the trash's folders or its info file can't be made or
/// written, or when the move fails (the info file is taken back then).
pub fn trash(path: &Path, trash: &Path) -> io::Result<()> {
    let name = path.file_name().ok_or_else(|| io::Error::other("no file name"))?.to_string_lossy().into_owned();
    let (files, info) = (trash.join("files"), trash.join("info"));
    fs::create_dir_all(&files)?;
    fs::create_dir_all(&info)?;
    // The info file is made first, and only if new: it claims the name in the trash.
    for n in 1.. {
        let candidate = if n == 1 { name.clone() } else { numbered(&name, n) };
        let info_path = info.join(format!("{candidate}.trashinfo"));
        let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(&info_path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };
        if files.join(&candidate).exists() {
            fs::remove_file(&info_path)?;
            continue;
        }
        let deleted = date_time(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
        let written = file
            .write_all(format!("[Trash Info]\nPath={}\nDeletionDate={deleted}\n", encode(&path.to_string_lossy())).as_bytes())
            .and_then(|()| fs::rename(path, files.join(&candidate)));
        if let Err(err) = written {
            fs::remove_file(&info_path).ok();
            return Err(err);
        }
        return Ok(());
    }
    unreachable!("the names in the trash run out")
}

/// "notes.md" as the `n`th of that name: "notes.2.md".
fn numbered(name: &str, n: u32) -> String {
    match name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()) {
        Some((stem, extension)) => format!("{stem}.{n}.{extension}"),
        None => format!("{name}.{n}"),
    }
}

/// A path as the trash info writes it: bytes outside the URI's unreserved set percent-encoded.
fn encode(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `secs` since 1970 as "YYYY-MM-DDThh:mm:ss".
/// shortcut: in UTC where the spec asks for local time; file managers show it, nothing reads it.
fn date_time(secs: u64) -> String {
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trashed_file_moves_with_where_it_came_from_and_a_second_gets_a_number() {
        let root = std::env::temp_dir().join(format!("nevis-trash-{}", std::process::id()));
        let (notes, bin) = (root.join("notes"), root.join("Trash"));
        fs::create_dir_all(&notes).unwrap();
        let note = notes.join("یادداشت.md");
        fs::write(&note, "one").unwrap();
        trash(&note, &bin).unwrap();
        assert!(!note.exists());
        assert_eq!(fs::read_to_string(bin.join("files/یادداشت.md")).unwrap(), "one");
        let info = fs::read_to_string(bin.join("info/یادداشت.md.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/"), "{info}");
        assert!(info.contains("/notes/%DB%8C"), "{info}");
        fs::write(&note, "two").unwrap();
        trash(&note, &bin).unwrap();
        assert_eq!(fs::read_to_string(bin.join("files/یادداشت.2.md")).unwrap(), "two");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn dates_are_written_as_the_spec_has_them() {
        assert_eq!(date_time(0), "1970-01-01T00:00:00");
        assert_eq!(date_time(1_764_158_400), "2025-11-26T12:00:00");
    }

    #[test]
    fn a_file_missing_fails_and_leaves_no_info_behind() {
        let root = std::env::temp_dir().join(format!("nevis-trash-missing-{}", std::process::id()));
        assert!(trash(&root.join("gone.md"), &root.join("Trash")).is_err());
        assert_eq!(fs::read_dir(root.join("Trash/info")).unwrap().count(), 0);
        fs::remove_dir_all(&root).unwrap();
    }
}
