//! Pasted images (saved as PNG files) and dropped files (copied): in `attachments/` beside the
//! note, and linked from it.
//! A note with no file yet keeps them aside until its first save brings them beside it.

use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::{links, positions};

/// Where images pasted into a note with no file yet wait for its first save.
pub fn aside() -> PathBuf {
    positions::state_dir().join("attachments")
}

/// How a link to an image kept `aside` starts, as `link` writes it, and how it starts once the
/// image is beside the note.
pub fn starts(aside: &str) -> (String, &'static str) {
    (format!("]({}/", encode(aside)), "](attachments/")
}

/// A pasted image's file name, from when it was pasted: "Pasted image 2026-10-08 16-20-11.png",
/// numbered when `taken` says that name is in use.
pub fn name(when: (i32, u32, u32, u32, u32, u32), taken: impl Fn(&str) -> bool) -> String {
    let (year, month, day, hour, minute, second) = when;
    free(&format!("Pasted image {year:04}-{month:02}-{day:02} {hour:02}-{minute:02}-{second:02}.png"), taken)
}

/// `name`, or once it is `taken` "name 2.ext", "name 3.ext" and on, as Obsidian numbers them.
pub fn free(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, extension) = match name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()) {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (name, String::new()),
    };
    (1..)
        .map(|n| if n == 1 { name.to_owned() } else { format!("{stem} {n}{extension}") })
        .find(|name| !taken(name))
        .unwrap_or_default()
}

/// Copies `file` (dropped on a note) into `folder`, made if need be, under its own name or a
/// free one; that name. A file of that name made meanwhile is never replaced.
///
/// # Errors
///
/// Fails when `file` has no file name or can't be read, when `folder` can't be made, or when
/// the copy can't be written (a part-written copy is removed).
pub fn copy_in(file: &Path, folder: &Path) -> io::Result<String> {
    let own = file.file_name().ok_or_else(|| io::Error::other("not a file"))?.to_string_lossy().into_owned();
    fs::create_dir_all(folder)?;
    let mut source = fs::File::open(file)?;
    loop {
        let name = free(&own, |name| folder.join(name).symlink_metadata().is_ok());
        let path = folder.join(&name);
        let mut copy = match fs::File::options().write(true).create_new(true).open(&path) {
            Ok(copy) => copy,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };
        if let Err(err) = io::copy(&mut source, &mut copy) {
            fs::remove_file(&path).ok();
            return Err(err);
        }
        return Ok(name);
    }
}

/// `file`'s path from folder `from`, with `/` and `..` (both absolute and already resolved),
/// for linking a file of the vault where it is.
pub fn relative(from: &Path, file: &Path) -> String {
    let (from, file): (Vec<_>, Vec<_>) = (from.components().collect(), file.components().collect());
    let same = from.iter().zip(&file).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_owned(); from.len() - same];
    parts.extend(file[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    parts.join("/")
}

/// The Markdown for an attachment at `path`: a picture for an image, else a link by its name.
pub fn file_link(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let picture = name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif"].contains(&extension.to_lowercase().as_str()));
    if picture { link(path) } else { format!("[{name}]({})", encode(path)) }
}

/// The Markdown for the image at `path` (relative to the note, or absolute), with spaces and
/// the like percent-encoded, as Obsidian and GitHub write and read it.
pub fn link(path: &str) -> String {
    format!("![]({})", encode(path))
}

fn encode(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            ' ' => encoded.push_str("%20"),
            '%' => encoded.push_str("%25"),
            '(' => encoded.push_str("%28"),
            ')' => encoded.push_str("%29"),
            '<' => encoded.push_str("%3C"),
            '>' => encoded.push_str("%3E"),
            c => encoded.push(c),
        }
    }
    encoded
}

/// `text` with the images kept `aside` (an absolute folder) while the note had no file linked
/// in `attachments/` beside it instead, and the names of those images, to move there.
pub fn settle(text: &str, aside: &str) -> (String, Vec<String>) {
    let mut moved = Vec::new();
    let settled = settle_with(text, aside, |name| {
        moved.push(name.to_owned());
        Some(name.to_owned())
    });
    (settled, moved)
}

/// `text` with each link to a file kept `aside` handed to `place`, which moves the file (named
/// as the link says) beside the note and gives its name there; the link then points to it in
/// `attachments/`. A link `place` gives no name for stays as it was, as does one whose name
/// isn't a plain file name (a link typed or pasted with "../" must not move other files).
pub fn settle_with(text: &str, aside: &str, mut place: impl FnMut(&str) -> Option<String>) -> String {
    // As `link` wrote them: "](" and the encoded path, which has no ")" of its own.
    let (start, settled_start) = starts(aside);
    let mut settled = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(&start) {
        let after = &rest[at + start.len()..];
        let Some(end) = after.find(')') else { break };
        let name = links::decode(&after[..end]);
        match Some(name).filter(|name| is_plain_name(name)).and_then(|name| place(&name)) {
            Some(placed) => {
                settled.push_str(&rest[..at]);
                settled.push_str(settled_start);
                settled.push_str(&encode(&placed));
                settled.push(')');
            }
            None => settled.push_str(&rest[..at + start.len() + end + 1]),
        }
        rest = &after[end + 1..];
    }
    settled.push_str(rest);
    settled
}

/// A file name of its own, not a path: no "/", not "." or "..", not empty.
pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHEN: (i32, u32, u32, u32, u32, u32) = (2026, 10, 8, 16, 20, 11);

    #[test]
    fn a_pasted_image_is_named_by_when_and_numbered_if_taken() {
        assert_eq!(name(WHEN, |_| false), "Pasted image 2026-10-08 16-20-11.png");
        assert_eq!(name(WHEN, |name| name == "Pasted image 2026-10-08 16-20-11.png"), "Pasted image 2026-10-08 16-20-11 2.png");
    }

    #[test]
    fn a_dropped_file_is_copied_in_under_a_free_name_and_linked_by_kind() {
        let root = std::env::temp_dir().join(format!("nevis-attach-{}", std::process::id()));
        let (outside, folder) = (root.join("outside"), root.join("note/attachments"));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("plan (v2).pdf"), "pdf").unwrap();
        assert_eq!(copy_in(&outside.join("plan (v2).pdf"), &folder).unwrap(), "plan (v2).pdf");
        assert_eq!(copy_in(&outside.join("plan (v2).pdf"), &folder).unwrap(), "plan (v2) 2.pdf");
        assert_eq!(fs::read_to_string(folder.join("plan (v2) 2.pdf")).unwrap(), "pdf");
        assert!(outside.join("plan (v2).pdf").exists());
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(file_link("attachments/plan (v2).pdf"), "[plan (v2).pdf](attachments/plan%20%28v2%29.pdf)");
        assert_eq!(file_link("attachments/Sea.JPG"), "![](attachments/Sea.JPG)");
        assert_eq!(free("README", |name| name == "README"), "README 2");
    }

    #[test]
    fn links_percent_encode_what_would_break_them_and_keep_other_letters() {
        assert_eq!(link("attachments/Pasted image 2026-10-08 16-20-11.png"), "![](attachments/Pasted%20image%202026-10-08%2016-20-11.png)");
        assert_eq!(link("a (copy) 100%.png"), "![](a%20%28copy%29%20100%25.png)");
        assert_eq!(link("پیوست‌ها/عکس.png"), "![](پیوست‌ها/عکس.png)");
    }

    #[test]
    fn a_vault_file_is_linked_by_its_path_from_the_note() {
        let rel = |from: &str, file: &str| relative(Path::new(from), Path::new(file));
        assert_eq!(rel("/v/notes", "/v/notes/a.png"), "a.png");
        assert_eq!(rel("/v/notes/trips", "/v/media/my pic.png"), "../../media/my pic.png");
        assert_eq!(rel("/v", "/v/media/b.pdf"), "media/b.pdf");
    }

    #[test]
    fn images_kept_aside_move_beside_the_note_on_its_first_save() {
        let aside = "/home/me/.local/state/nevis/attachments";
        let text = "Before\n![](/home/me/.local/state/nevis/attachments/Pasted%20image%201.png)\n![](other.png) and ![](/elsewhere/x.png)\n";
        let (settled, moved) = settle(text, aside);
        assert_eq!(settled, "Before\n![](attachments/Pasted%20image%201.png)\n![](other.png) and ![](/elsewhere/x.png)\n");
        assert_eq!(moved, vec!["Pasted image 1.png".to_owned()]);
    }

    #[test]
    fn settling_renames_as_told_and_never_takes_a_path() {
        let aside = "/s/attachments";
        let text = "![](/s/attachments/a.png) ![](/s/attachments/../../home/me/x.md) ![](/s/attachments/b%2Fc.png) ![](/s/attachments/gone.png)";
        let mut asked = Vec::new();
        let settled = settle_with(text, aside, |name| {
            asked.push(name.to_owned());
            (name == "a.png").then(|| "a 2.png".to_owned())
        });
        // Only the plain names are asked about; a name not placed keeps its link.
        assert_eq!(asked, ["a.png", "gone.png"]);
        assert_eq!(settled, "![](attachments/a%202.png) ![](/s/attachments/../../home/me/x.md) ![](/s/attachments/b%2Fc.png) ![](/s/attachments/gone.png)");
        let (_, moved) = settle(text, aside);
        assert_eq!(moved, ["a.png", "gone.png"]);
    }
}
