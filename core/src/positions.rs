//! Where the cursor was in each file, so reopening a file puts you back there.

use std::cell::RefCell;
use std::path::PathBuf;

/// Files remembered at most; the least recently used are forgotten first.
pub const LIMIT: usize = 500;

thread_local! {
    /// The store, read from disk on first use and shared by all windows.
    static STORE: RefCell<Option<Positions>> = const { RefCell::new(None) };
}

/// Where the cursor was in `path` when it was last closed: (line, column).
pub fn recall(path: &str) -> Option<(u32, u32)> {
    with_store(|store| store.get(path))
}

/// Remembers where the cursor is in `path`, and saves the store.
pub fn keep(path: &str, line: u32, column: u32) {
    keep_all([(path, line, column)]);
}

/// Remembers where the cursor is in each file of `places` (path, line, column), the last
/// most recent, and saves the store once.
pub fn keep_all<'a>(places: impl IntoIterator<Item = (&'a str, u32, u32)>) {
    let text = with_store(|store| store.remember_all(places));
    let file = store_file();
    // Only the cursor's place is lost: said, not asked about.
    if let Err(err) = crate::disk::write(&file, &text) {
        eprintln!("nevis: {}: {err}", file.display());
    }
}

fn with_store<T>(f: impl FnOnce(&mut Positions) -> T) -> T {
    STORE.with_borrow_mut(|slot| {
        f(slot.get_or_insert_with(|| Positions::parse(&std::fs::read_to_string(store_file()).unwrap_or_default())))
    })
}

fn store_file() -> PathBuf {
    state_dir().join("positions")
}

/// nevis's folder for remembered state: `$XDG_STATE_HOME/nevis`, by default
/// `~/.local/state/nevis`.
pub fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".local").join("state"));
    base.join(STATE_NAME.get().copied().unwrap_or("nevis"))
}

static STATE_NAME: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Keeps this program's session, drafts and positions in a folder of its own name, set once at
/// start: nevis-gpui uses "nevis-gpui" while GTK nevis is installed beside it, so neither drops
/// the other's drafts. shortcut: drop at the switch (ticket 22), so GTK nevis's session carries over.
pub fn set_state_name(name: &'static str) {
    let _ = STATE_NAME.set(name);
}

/// Cursor positions by file path, most recently used first.
#[derive(Debug, Default, PartialEq)]
pub struct Positions(Vec<Entry>);

#[derive(Debug, PartialEq)]
struct Entry {
    path: String,
    line: u32,
    column: u32,
}

impl Positions {
    /// Reads the stored form: one "line\tcolumn\tpath" per line, the path last so it may
    /// itself contain tabs.
    pub fn parse(text: &str) -> Self {
        let entries = text
            .lines()
            .filter_map(|row| {
                let mut fields = row.splitn(3, '\t');
                let line = fields.next()?.parse().ok()?;
                let column = fields.next()?.parse().ok()?;
                let path = fields.next()?;
                Some(Entry { path: path.to_owned(), line, column })
            })
            .collect();
        Self(entries)
    }

    /// The stored form `parse` reads.
    pub fn to_text(&self) -> String {
        self.0.iter().map(|e| format!("{}\t{}\t{}\n", e.line, e.column, e.path)).collect()
    }

    /// Where the cursor was in `path`: (line, column), both from 0, the column in characters.
    pub fn get(&self, path: &str) -> Option<(u32, u32)> {
        self.0.iter().find(|e| e.path == path).map(|e| (e.line, e.column))
    }

    /// Remembers where the cursor is in `path`, as the most recent; past `LIMIT` files, the
    /// least recently used is forgotten.
    pub fn remember(&mut self, path: &str, line: u32, column: u32) {
        self.0.retain(|e| e.path != path);
        self.0.insert(0, Entry { path: path.to_owned(), line, column });
        self.0.truncate(LIMIT);
    }

    /// Remembers each of `places` in turn; the stored form after.
    fn remember_all<'a>(&mut self, places: impl IntoIterator<Item = (&'a str, u32, u32)>) -> String {
        for (path, line, column) in places {
            self.remember(path, line, column);
        }
        self.to_text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_where_the_cursor_was() {
        let mut positions = Positions::default();
        positions.remember("/notes/a.md", 12, 4);
        assert_eq!(positions.get("/notes/a.md"), Some((12, 4)));
        assert_eq!(positions.get("/notes/b.md"), None);
    }

    #[test]
    fn survives_a_round_trip_through_its_file() {
        let mut positions = Positions::default();
        positions.remember("/notes/a.md", 12, 4);
        positions.remember("/notes/b.md", 1, 0);
        let text = positions.to_text();
        assert_eq!(text, "1\t0\t/notes/b.md\n12\t4\t/notes/a.md\n");
        assert_eq!(Positions::parse(&text), positions);
    }

    #[test]
    fn remembering_a_file_again_moves_it_to_the_front_once() {
        let mut positions = Positions::default();
        positions.remember("/a.md", 1, 0);
        positions.remember("/b.md", 2, 0);
        positions.remember("/a.md", 9, 3);
        assert_eq!(positions.to_text(), "9\t3\t/a.md\n2\t0\t/b.md\n");
    }

    #[test]
    fn many_places_kept_at_once_read_as_kept_one_by_one() {
        let mut one_by_one = Positions::default();
        one_by_one.remember("/a.md", 1, 0);
        one_by_one.remember("/b.md", 2, 5);
        one_by_one.remember("/a.md", 3, 1);
        let mut at_once = Positions::default();
        let text = at_once.remember_all([("/a.md", 1, 0), ("/b.md", 2, 5), ("/a.md", 3, 1)]);
        assert_eq!(at_once, one_by_one);
        assert_eq!(text, "3\t1\t/a.md\n2\t5\t/b.md\n");
    }

    #[test]
    fn forgets_the_least_recently_used_beyond_the_limit() {
        let mut positions = Positions::default();
        for n in 0..=LIMIT {
            positions.remember(&format!("/{n}.md"), 1, 0);
        }
        assert_eq!(positions.to_text().lines().count(), LIMIT);
        assert_eq!(positions.get("/0.md"), None);
        assert_eq!(positions.get(&format!("/{LIMIT}.md")), Some((1, 0)));
    }

    #[test]
    fn skips_broken_lines_in_its_file() {
        let positions = Positions::parse("x\t1\t/bad-line.md\n5\t/no-column.md\n\n7\t2\t/ok.md\n");
        assert_eq!(positions.to_text(), "7\t2\t/ok.md\n");
    }

    #[test]
    fn keeps_paths_with_tabs_and_persian_intact() {
        let mut positions = Positions::default();
        positions.remember("/یادداشت‌ها/a\tb.md", 3, 1);
        let reread = Positions::parse(&positions.to_text());
        assert_eq!(reread.get("/یادداشت‌ها/a\tb.md"), Some((3, 1)));
    }
}
