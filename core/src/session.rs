//! The open windows and tabs, kept across runs: nevis comes back as it was left, unsaved
//! notes included (their text lives in draft files beside the session file).

use std::io;
use std::path::PathBuf;

use crate::disk::{self, Stamp};

/// The windows left open, kept across runs.
#[derive(Debug, Default, PartialEq)]
pub struct Session {
    /// The windows, in order.
    pub windows: Vec<WindowState>,
}

/// A window: its folder, its tabs and the one in front.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowState {
    /// The folder in the sidebar, if any.
    pub folder: Option<PathBuf>,
    /// The tab in front.
    pub active: usize,
    /// Its tabs, in order.
    pub tabs: Vec<TabState>,
}

/// A tab: its file or draft, the cursor's place and how it is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct TabState {
    /// The file shown, if it has one.
    pub path: Option<PathBuf>,
    /// The draft holding unsaved text, if any: its name in the drafts folder.
    pub draft: Option<String>,
    /// The cursor's line, counting from 0.
    pub line: u32,
    /// The cursor's column: characters into its line, counting from 0.
    pub column: u32,
    /// Showing the rendered view rather than the source.
    pub reading: bool,
    /// Showing the source and the rendered view side by side.
    pub side_by_side: bool,
    /// The file as it was when the draft was written: a file changed since is asked about
    /// before the draft's text is saved over it. `Some(None)`: there was no file then (one
    /// made since is asked about too); `None`: not known (no "disk" row, as before nevis 0.4).
    pub disk: Option<Option<Stamp>>,
}

impl Session {
    /// Reads the stored form (see `to_text`).
    pub fn parse(text: &str) -> Session {
        let mut windows: Vec<WindowState> = Vec::new();
        // Whether the row before was a tab, kept: a "disk" row belongs to it.
        let mut last_tab = false;
        for row in text.lines() {
            let after_tab = std::mem::take(&mut last_tab);
            let mut fields = row.split('\t');
            match fields.next() {
                Some("window") => {
                    let mut rest = row.splitn(3, '\t').skip(1);
                    let Some(active) = rest.next().and_then(|n| n.parse().ok()) else { continue };
                    let folder = rest.next().map(PathBuf::from).filter(|folder| folder.is_absolute());
                    windows.push(WindowState { folder, active, tabs: Vec::new() });
                }
                Some("tab") => {
                    let mut rest = row.splitn(6, '\t').skip(1);
                    let (Some(view), Some(line), Some(column), Some(draft), Some(path)) =
                        (rest.next(), rest.next(), rest.next(), rest.next(), rest.next())
                    else {
                        continue;
                    };
                    let (Ok(line), Ok(column)) = (line.parse(), column.parse()) else { continue };
                    // Only absolute paths, and only plain draft names: a damaged or edited
                    // file must not make nevis open files elsewhere.
                    let path = Some(PathBuf::from(path)).filter(|path| path.is_absolute());
                    let draft = Some(draft).filter(|draft| is_draft_name(draft)).map(str::to_owned);
                    if path.is_none() && draft.is_none() {
                        continue;
                    }
                    let tab = TabState { path, draft, line, column, reading: view == "r", side_by_side: view == "s", disk: None };
                    if windows.is_empty() {
                        windows.push(WindowState { folder: None, active: 0, tabs: Vec::new() });
                    }
                    if let Some(window) = windows.last_mut() {
                        window.tabs.push(tab);
                        last_tab = true;
                    }
                }
                // The tab just read's file stamp (rows nevis 0.3 and older skip).
                Some("disk") if after_tab => {
                    let tab = windows.last_mut().and_then(|w| w.tabs.last_mut());
                    if let Some(tab) = tab {
                        tab.disk = match row.split_once('\t') {
                            Some((_, "-")) => Some(None),
                            Some((_, stamp)) => Stamp::parse(stamp).map(Some),
                            None => None,
                        };
                    }
                }
                _ => {}
            }
        }
        windows.retain(|window| !window.tabs.is_empty());
        for window in &mut windows {
            window.active = window.active.min(window.tabs.len() - 1);
        }
        Session { windows }
    }

    /// One line per window ("window", its active tab, its folder) followed by one per tab
    /// ("tab", r, e or s for the view (rendered, source, side by side), line, column, draft or -, path); tab-separated, with
    /// paths last so that they may hold tabs themselves. A tab whose draft was written over a
    /// file is followed by "disk", the file's stamp then (`Stamp::to_text`), or - if there was
    /// no file then.
    pub fn to_text(&self) -> String {
        let mut text = String::from("nevis session 1\n");
        for window in &self.windows {
            let folder = window.folder.as_ref().map(|f| f.to_string_lossy()).unwrap_or_default();
            text.push_str(&format!("window\t{}\t{folder}\n", window.active));
            for tab in &window.tabs {
                let view = if tab.side_by_side { "s" } else if tab.reading { "r" } else { "e" };
                let draft = tab.draft.as_deref().unwrap_or("-");
                let path = tab.path.as_ref().map(|p| p.to_string_lossy()).unwrap_or_default();
                text.push_str(&format!("tab\t{view}\t{}\t{}\t{draft}\t{path}\n", tab.line, tab.column));
                if let Some(stamp) = tab.disk {
                    let stamp = stamp.map_or_else(|| "-".to_owned(), |s| s.to_text());
                    text.push_str(&format!("disk\t{stamp}\n"));
                }
            }
        }
        text
    }
}

/// Whether sessions are kept: always, except in measurement runs (NEVIS_SESSION=1 there too)
/// and once `disable`d.
pub fn enabled() -> bool {
    if DISABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    // Measurement runs: the GTK app's `devhooks::active`.
    let measuring = std::env::var_os("NEVIS_BENCH").is_some() || std::env::var_os("NEVIS_SNAPSHOT").is_some();
    !measuring || std::env::var_os("NEVIS_SESSION").is_some_and(|v| v == "1")
}

static DISABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// No session kept by this process from now on (another one keeps it): quitting asks about
/// unsaved changes instead.
pub fn disable() {
    DISABLED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The session left last time; empty when there is none.
pub fn load() -> Session {
    Session::parse(&std::fs::read_to_string(session_file()).unwrap_or_default())
}

/// Keeps `session` for next time, and lets go of drafts it no longer has. If it couldn't be
/// written, every draft stays: the session on disk may still list them.
///
/// # Errors
///
/// Fails when the session file can't be written.
pub fn store(session: &Session) -> io::Result<()> {
    store_in(&crate::positions::state_dir(), session)
}

fn store_in(state: &std::path::Path, session: &Session) -> io::Result<()> {
    disk::write(&state.join(SESSION), &session.to_text())?;
    let kept: Vec<&str> = session.windows.iter().flat_map(|w| &w.tabs).filter_map(|t| t.draft.as_deref()).collect();
    // Letting go is tidying: a draft left behind is harmless.
    let Ok(entries) = std::fs::read_dir(state.join("drafts")) else { return Ok(()) };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_draft_name(&name) && !kept.contains(&name.as_str()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// `windows` as one window: all their tabs in order, a file open in several once (with its
/// unsaved text, if one has some; if two have, the other as a note of its own), the first folder any showed, and the first window's tab in
/// front. A session comes back as tabs, not as a window for every file once opened.
pub fn merged(windows: Vec<WindowState>) -> Option<WindowState> {
    let folder = windows.iter().find_map(|window| window.folder.clone());
    let mut tabs: Vec<TabState> = Vec::new();
    let mut active = None;
    for (n, window) in windows.into_iter().enumerate() {
        for (i, tab) in window.tabs.into_iter().enumerate() {
            let front = n == 0 && i == window.active;
            let twin = tab.path.as_ref().and_then(|path| tabs.iter().position(|t| t.path.as_ref() == Some(path)));
            let at = match twin {
                Some(at) => match (&tabs[at].draft, &tab.draft) {
                    (None, Some(_)) => {
                        tabs[at] = tab;
                        at
                    }
                    // Unsaved text in both: the second comes back as a note of its own,
                    // unsaved, rather than lost.
                    (Some(_), Some(_)) => {
                        tabs.push(TabState { path: None, ..tab });
                        tabs.len() - 1
                    }
                    _ => at,
                },
                None => {
                    tabs.push(tab);
                    tabs.len() - 1
                }
            };
            if front {
                active = Some(at);
            }
        }
    }
    (!tabs.is_empty()).then(|| WindowState { folder, active: active.unwrap_or(0), tabs })
}

/// A name for a new draft.
pub fn new_draft_name() -> String {
    use std::hash::{BuildHasher, Hasher};
    // Each `RandomState` is keyed afresh: 64 random bits, as GLib's two random ints were.
    format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())
}

/// Writes `text` to the draft called `name` (see `new_draft_name`), replacing it.
///
/// # Errors
///
/// Fails when `name` isn't a draft's name (1 to 32 hex digits), or when the drafts folder or
/// the file can't be written.
pub fn write_draft(name: &str, text: &str) -> io::Result<()> {
    if !is_draft_name(name) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("not a draft name: {name}")));
    }
    disk::write(&drafts_dir().join(name), text)
}

/// The text of the draft called `name`; `None` when there is none or it can't be read.
pub fn read_draft(name: &str) -> Option<String> {
    is_draft_name(name).then(|| std::fs::read_to_string(drafts_dir().join(name)).ok()).flatten()
}

/// Removes the draft called `name`, if there is one.
pub fn remove_draft(name: &str) {
    if is_draft_name(name) {
        let _ = std::fs::remove_file(drafts_dir().join(name));
    }
}

fn session_file() -> PathBuf {
    crate::positions::state_dir().join(SESSION)
}

const SESSION: &str = "session";

fn drafts_dir() -> PathBuf {
    crate::positions::state_dir().join("drafts")
}

/// Draft names are a few hexadecimal digits, nothing that could point outside their folder.
pub fn is_draft_name(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(path: Option<&str>, draft: Option<&str>, line: u32, column: u32, reading: bool) -> TabState {
        TabState { path: path.map(PathBuf::from), draft: draft.map(str::to_owned), line, column, reading, side_by_side: false, disk: None }
    }

    #[test]
    fn windows_and_tabs_come_back_as_they_were_written() {
        let session = Session {
            windows: vec![
                WindowState {
                    folder: Some("/home/me/Notes".into()),
                    active: 1,
                    tabs: vec![tab(Some("/home/me/Notes/todo.md"), None, 12, 3, true), tab(None, Some("3fa9c2"), 0, 0, false)],
                },
                WindowState { folder: None, active: 0, tabs: vec![tab(Some("/tmp/a b\tc.txt"), Some("77"), 1, 2, false)] },
            ],
        };
        assert_eq!(Session::parse(&session.to_text()), session);
    }

    #[test]
    fn a_tab_side_by_side_comes_back_so() {
        let split = TabState { side_by_side: true, ..tab(Some("/n/a.md"), None, 3, 1, false) };
        let session = Session { windows: vec![WindowState { folder: None, active: 0, tabs: vec![split] }] };
        assert_eq!(Session::parse(&session.to_text()), session);
    }

    fn a_unsaved_too() -> TabState {
        tab(Some("/n/a.md"), Some("77"), 5, 0, false)
    }

    #[test]
    fn a_session_of_many_windows_comes_back_as_one_with_all_their_tabs() {
        let a = tab(Some("/n/a.md"), None, 1, 0, false);
        let b = tab(Some("/n/b.md"), None, 2, 0, true);
        let draft = tab(None, Some("3fa9c2"), 0, 0, false);
        let a_unsaved = tab(Some("/n/a.md"), Some("77"), 5, 0, false);
        let windows = vec![
            WindowState { folder: None, active: 1, tabs: vec![a.clone(), b.clone()] },
            WindowState { folder: Some("/n".into()), active: 0, tabs: vec![draft.clone(), a_unsaved.clone()] },
            WindowState { folder: Some("/other".into()), active: 0, tabs: vec![b.clone()] },
        ];
        // The first folder any had; a file open twice once, its unsaved text kept; the first
        // window's tab in front.
        assert_eq!(
            merged(windows),
            Some(WindowState { folder: Some("/n".into()), active: 1, tabs: vec![a_unsaved, b, draft] })
        );
        assert_eq!(merged(Vec::new()), None);
        // Unsaved text in two windows: none of it lost.
        let other = tab(Some("/n/a.md"), Some("88"), 1, 0, false);
        let both = vec![
            WindowState { folder: None, active: 0, tabs: vec![a_unsaved_too()] },
            WindowState { folder: None, active: 0, tabs: vec![other] },
        ];
        let tabs = merged(both).unwrap().tabs;
        assert_eq!(tabs.iter().filter_map(|t| t.draft.as_deref()).collect::<Vec<_>>(), ["77", "88"]);
        assert_eq!(tabs[1].path, None);
    }

    #[test]
    fn damaged_or_unsafe_lines_are_skipped_and_the_rest_kept() {
        let text = "nevis session 1
window\t0\t/home/me
tab\tr\t1\t2\t-\t/home/me/a.md
this line is garbage
tab\tr\tx\t2\t-\t/home/me/bad-number.md
tab\te\t0\t0\t../../etc/passwd\t
tab\te\t0\t0\t-\trelative/path.md
tab\te\t0\t0\t-\t
tab\tr\t5\t6\t-\t/home/me/b.md
";
        let tabs = &Session::parse(text).windows[0].tabs;
        assert_eq!(tabs, &[tab(Some("/home/me/a.md"), None, 1, 2, true), tab(Some("/home/me/b.md"), None, 5, 6, true)]);
    }

    #[test]
    fn a_draft_over_a_file_keeps_the_file_stamp_and_old_sessions_still_read() {
        let dir = crate::disk::tests::dir();
        std::fs::write(dir.join("todo.md"), "todo").unwrap();
        let stamp = crate::disk::stamp(&dir.join("todo.md"));
        let drafted = TabState { disk: Some(stamp), ..tab(Some("/n/todo.md"), Some("3f"), 1, 0, false) };
        // A draft of a file that didn't exist yet keeps that too.
        let unmade = TabState { disk: Some(None), ..tab(Some("/n/new.md"), Some("4a"), 0, 0, false) };
        let tabs = vec![drafted, unmade, tab(Some("/n/b.md"), None, 0, 0, false)];
        let session = Session { windows: vec![WindowState { folder: None, active: 0, tabs }] };
        let text = session.to_text();
        assert!(text.contains("\t/n/new.md\ndisk\t-\n"));
        assert_eq!(Session::parse(&text), session);
        // nevis 0.3's form, with no "disk" rows, reads as before; a "disk" row after a skipped
        // tab, or a damaged one, belongs to no tab.
        let old = "window\t0\t\ntab\te\t1\t0\t3f\t/n/todo.md\ntab\te\t0\t0\t-\trelative\ndisk\t5\t5\ntab\te\t0\t0\t-\t/n/b.md\ndisk\tx\n";
        let tabs = &Session::parse(old).windows[0].tabs;
        assert_eq!(tabs, &[tab(Some("/n/todo.md"), Some("3f"), 1, 0, false), tab(Some("/n/b.md"), None, 0, 0, false)]);
    }

    #[test]
    fn drafts_stay_when_the_session_cannot_be_written() {
        use std::os::unix::fs::PermissionsExt;
        let state = crate::disk::tests::dir();
        std::fs::create_dir(state.join("drafts")).unwrap();
        std::fs::write(state.join("drafts/aa"), "unsaved").unwrap();
        // The session file can't be replaced (a folder in its place): no draft is let go.
        std::fs::create_dir(state.join("session")).unwrap();
        assert!(store_in(&state, &Session::default()).is_err());
        assert!(state.join("drafts/aa").exists());
        std::fs::remove_dir(state.join("session")).unwrap();
        // A read-only state folder: the error comes back too.
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o555)).unwrap();
        let denied = store_in(&state, &Session::default());
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(denied.is_err());
        assert!(state.join("drafts/aa").exists());
        // Written: drafts it doesn't list go.
        store_in(&state, &Session::default()).unwrap();
        assert!(!state.join("drafts/aa").exists());
        assert!(write_draft("../x", "t").is_err());
    }

    #[test]
    fn windows_are_made_whole() {
        let text = "tab\te\t0\t0\t-\t/home/me/early.md
window\t9\t
tab\te\t0\t0\t-\t/home/me/x.md
window\t0\t/home/me/empty
";
        let session = Session::parse(text);
        let shape: Vec<(usize, usize)> = session.windows.iter().map(|w| (w.tabs.len(), w.active)).collect();
        // Early tabs get a window of their own; the active tab is one that exists; a window
        // left without tabs is dropped.
        assert_eq!(shape, [(1, 0), (1, 0)]);
    }
}
