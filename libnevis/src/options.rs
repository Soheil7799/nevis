//! What the editor does, as the host decides (`Options`): the library reads no settings file,
//! no XDG base folder and no environment. The host builds them, passes them to `Editor::new`
//! and again to `Editor::set_options` when they change.

use std::path::{Path, PathBuf};

use gpui::SharedString;

/// The editor's behaviour. Built from `Default` with the `with_*` setters:
///
/// ```
/// let options = libnevis::Options::default().with_line_numbers(false).with_spell_check(true);
/// assert!(!options.line_numbers());
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Options {
    live_preview: bool,
    open_rendered: bool,
    line_numbers: bool,
    continue_lists: bool,
    autosave: bool,
    centered: bool,
    spell_check: bool,
    spell_language: Option<String>,
    spell_locales: Vec<String>,
    dictionary_dirs: Vec<PathBuf>,
    personal_dictionary_dir: Option<PathBuf>,
    key_context: SharedString,
}

impl Default for Options {
    /// As nevis's own defaults: Live Preview, line numbers, lists continued, Markdown opening
    /// rendered; no autosave, no spell checking (and no dictionaries: the host lists them).
    fn default() -> Self {
        Options {
            live_preview: true,
            open_rendered: true,
            line_numbers: true,
            continue_lists: true,
            autosave: false,
            centered: false,
            spell_check: false,
            spell_language: None,
            spell_locales: Vec::new(),
            dictionary_dirs: Vec::new(),
            personal_dictionary_dir: None,
            key_context: SharedString::new_static(crate::keys::DEFAULT_CONTEXT),
        }
    }
}

impl Options {
    /// Live Preview hides Markdown's markup away from the lines being edited.
    pub fn live_preview(&self) -> bool {
        self.live_preview
    }
    /// Sets `live_preview`.
    pub fn with_live_preview(mut self, on: bool) -> Self {
        self.live_preview = on;
        self
    }

    /// A Markdown note with text in it opens in the rendered view.
    pub fn open_rendered(&self) -> bool {
        self.open_rendered
    }
    /// Sets `open_rendered`.
    pub fn with_open_rendered(mut self, on: bool) -> Self {
        self.open_rendered = on;
        self
    }

    /// Line numbers show beside the source.
    pub fn line_numbers(&self) -> bool {
        self.line_numbers
    }
    /// Sets `line_numbers`.
    pub fn with_line_numbers(mut self, on: bool) -> Self {
        self.line_numbers = on;
        self
    }

    /// Enter continues a Markdown list or quote.
    pub fn continue_lists(&self) -> bool {
        self.continue_lists
    }
    /// Sets `continue_lists`.
    pub fn with_continue_lists(mut self, on: bool) -> Self {
        self.continue_lists = on;
        self
    }

    /// A note on disk is saved a second after typing stops.
    pub fn autosave(&self) -> bool {
        self.autosave
    }
    /// Sets `autosave`.
    pub fn with_autosave(mut self, on: bool) -> Self {
        self.autosave = on;
        self
    }

    /// The text keeps to a readable column in the middle.
    pub fn centered(&self) -> bool {
        self.centered
    }
    /// Sets `centered`.
    pub fn with_centered(mut self, on: bool) -> Self {
        self.centered = on;
        self
    }

    /// Misspelled words are underlined.
    pub fn spell_check(&self) -> bool {
        self.spell_check
    }
    /// Sets `spell_check`.
    pub fn with_spell_check(mut self, on: bool) -> Self {
        self.spell_check = on;
        self
    }

    /// The spelling language picked (a dictionary's name, `en_GB`), used when installed. The
    /// editor's language menu changes it and emits `Event::OptionsChanged`.
    pub fn spell_language(&self) -> Option<&str> {
        self.spell_language.as_deref()
    }
    /// Sets `spell_language`.
    pub fn with_spell_language(mut self, language: Option<String>) -> Self {
        self.spell_language = language;
        self
    }

    /// The system's languages in order (`en_US.UTF-8`, as `LANGUAGE` and `LANG` give them):
    /// with no language picked, the first one installed is used.
    pub fn spell_locales(&self) -> &[String] {
        &self.spell_locales
    }
    /// Sets `spell_locales`.
    pub fn with_spell_locales(mut self, locales: Vec<String>) -> Self {
        self.spell_locales = locales;
        self
    }

    /// The folders Hunspell dictionaries (`<name>.dic` and `.aff`) are looked for in, first
    /// first.
    pub fn dictionary_dirs(&self) -> &[PathBuf] {
        &self.dictionary_dirs
    }
    /// Sets `dictionary_dirs`.
    pub fn with_dictionary_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.dictionary_dirs = dirs;
        self
    }

    /// The folder of the personal word lists (`<language>.dic`, a word a line): read with the
    /// dictionaries, and added to. `None`: added words last until the editor goes.
    pub fn personal_dictionary_dir(&self) -> Option<&Path> {
        self.personal_dictionary_dir.as_deref()
    }
    /// Sets `personal_dictionary_dir`.
    pub fn with_personal_dictionary_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.personal_dictionary_dir = dir;
        self
    }

    /// The key context of the editor's root element, the one `bind_default_keys` was given
    /// (`keys::DEFAULT_CONTEXT` unless set).
    pub fn key_context(&self) -> &str {
        &self.key_context
    }
    /// Sets `key_context`.
    pub fn with_key_context(mut self, context: impl Into<SharedString>) -> Self {
        self.key_context = context.into();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_built_with_no_environment() {
        let options = Options::default()
            .with_live_preview(false)
            .with_spell_check(true)
            .with_spell_language(Some("en_GB".into()))
            .with_dictionary_dirs(vec![PathBuf::from("/dicts")]);
        assert!(!options.live_preview() && options.spell_check() && options.line_numbers());
        assert_eq!(options.spell_language(), Some("en_GB"));
        assert_eq!(options.dictionary_dirs(), [PathBuf::from("/dicts")]);
        assert_eq!(options.personal_dictionary_dir(), None);
        assert_ne!(options, Options::default());
    }
}
