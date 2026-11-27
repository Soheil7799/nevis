//! The notes around the open one, as the host knows them (`Vault`): what `[[` and `#` complete
//! from, where a picture or an embed's link points, an embedded note's text and the notes
//! linking here. The editor never walks a folder or reads another note itself; with no vault
//! (`Editor::set_vault(None)`) links complete to nothing, pictures and embeds are found only
//! beside the note (and embeds show as written), and no backlinks are listed.
//!
//! Clicking a link stays an `Event` (`Event::Link`): the host decides what it opens.

use std::path::{Path, PathBuf};

pub use nevis_core::vault::Note;

/// What completion offers from a vault: its files (relative to it, "/"-separated), its notes
/// (headings, tags and aliases, for `[[Note#`, `#` and aliases), and the daily notes' paths
/// for words such as "today".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    /// Every file in the vault, relative to it.
    pub files: Vec<String>,
    /// The vault's notes, read.
    pub notes: Vec<Note>,
    /// A word (`"today"`, `"tomorrow"`, `"yesterday"`) and the daily note it names.
    pub days: Vec<(&'static str, String)>,
}

/// A note linking to the open one: its file, its name as shown, and its lines with the link.
#[derive(Clone, Debug, PartialEq)]
pub struct Linked {
    /// The note's file.
    pub path: PathBuf,
    /// Its name as listed (its path in the vault, without ".md").
    pub name: String,
    /// Its first few lines that link here.
    pub lines: Vec<String>,
}

/// The notes a host keeps, as the editor asks about them. Every method gets the note asking
/// (`note`, `None` for one not saved yet) and may block on disk or a network: `listing`,
/// `resolve` and `backlinks` are only called off the UI thread, hence `Send + Sync`.
///
/// ```
/// use std::path::{Path, PathBuf};
/// use libnevis::vault::{Linked, Listing, Vault};
///
/// /// One folder of notes, nothing indexed.
/// struct Folder(PathBuf);
///
/// impl Vault for Folder {
///     fn root(&self, _note: Option<&Path>) -> Option<PathBuf> {
///         Some(self.0.clone())
///     }
///     fn listing(&self, _note: Option<&Path>) -> Listing {
///         Listing::default()
///     }
///     fn resolve(&self, link: &str, _note: Option<&Path>) -> Option<PathBuf> {
///         Some(self.0.join(link)).filter(|p| p.is_file())
///     }
///     fn read(&self, path: &Path) -> Option<String> {
///         std::fs::read_to_string(path).ok()
///     }
///     fn backlinks(&self, _note: &Path, _text: &str) -> Vec<Linked> {
///         Vec::new()
///     }
/// }
/// ```
pub trait Vault: Send + Sync + 'static {
    /// The folder of the vault holding `note`: files dropped from inside it are linked where
    /// they are, not copied. Called on the UI thread: keep it cheap.
    fn root(&self, note: Option<&Path>) -> Option<PathBuf>;

    /// What links and tags complete from, for `note`'s vault. Read again each time a
    /// completion starts.
    fn listing(&self, note: Option<&Path>) -> Listing;

    /// The file a link in `note` points at: `link` is its target decoded, ".md" added to a
    /// bare name, no heading (`nevis_core::links::split`). The editor looks beside the note
    /// first; this is asked when it isn't there.
    fn resolve(&self, link: &str, note: Option<&Path>) -> Option<PathBuf>;

    /// The text of the note at `path` (one `resolve` gave): an embed's, or the one whose
    /// headings `[[Note#` completes. Embeds call it on the UI thread, once per drawing.
    fn read(&self, path: &Path) -> Option<String>;

    /// The notes linking to `note`, whose text is `text` (its aliases count), for the list
    /// under the rendered view.
    fn backlinks(&self, note: &Path, text: &str) -> Vec<Linked>;
}
