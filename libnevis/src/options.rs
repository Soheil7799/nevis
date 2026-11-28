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
    auto_close: bool,
    autosave: bool,
    centered: bool,
    highlight_current_line: bool,
    spell_check: bool,
    spell_language: Option<String>,
    spell_locales: Vec<String>,
    dictionary_dirs: Vec<PathBuf>,
    personal_dictionary_dir: Option<PathBuf>,
    key_context: SharedString,
    menu_items: Vec<MenuItem>,
}

/// A command in the note's right-click menu: its label, the action it runs (by its full
/// name, as `App::build_action` takes it) and its group, 2 to 8 (a line is drawn between two
/// groups; corrections and the spelling languages are kept around them).
///
/// ```
/// use libnevis::{MenuItem, Options};
///
/// let mut items = MenuItem::defaults();
/// items.push(MenuItem::new("About", "my_app::About", 5));
/// let options = Options::default().with_menu_items(items);
/// assert_eq!(options.menu_items().last().map(|i| i.action()), Some("my_app::About"));
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    label: SharedString,
    action: SharedString,
    group: u8,
}

impl MenuItem {
    /// An item for `action`, in `group`.
    pub fn new(label: impl Into<SharedString>, action: impl Into<SharedString>, group: u8) -> Self {
        MenuItem { label: label.into(), action: action.into(), group }
    }

    /// The library's own commands, as the menu has them unless the host sets its list: Cut,
    /// Copy, Paste, Select All and Make Link (group 2), Save and Save As (3), Find (4). Cut and
    /// Copy show only with a selection, Make Link only in Markdown.
    pub fn defaults() -> Vec<MenuItem> {
        [
            ("Cut", "libnevis::Cut", 2),
            ("Copy", "libnevis::Copy", 2),
            ("Paste", "libnevis::Paste", 2),
            ("Select All", "libnevis::SelectAll", 2),
            ("Make Link", "libnevis::MakeLink", 2),
            ("Save", "libnevis::Save", 3),
            ("Save As…", "libnevis::SaveAs", 3),
            ("Find…", "libnevis::Find", 4),
        ]
        .into_iter()
        .map(|(label, action, group)| MenuItem::new(SharedString::new_static(label), SharedString::new_static(action), group))
        .collect()
    }

    /// What the menu shows.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The action's full name.
    pub fn action(&self) -> &str {
        &self.action
    }

    /// Its group.
    pub fn group(&self) -> u8 {
        self.group
    }
}

impl Default for Options {
    /// As nevis's own defaults: Live Preview, line numbers, lists continued, brackets paired,
    /// the current line highlighted, Markdown opening rendered; no autosave, no spell checking
    /// (and no dictionaries: the host lists them).
    fn default() -> Self {
        Options {
            live_preview: true,
            open_rendered: true,
            line_numbers: true,
            continue_lists: true,
            auto_close: true,
            autosave: false,
            centered: false,
            highlight_current_line: true,
            spell_check: false,
            spell_language: None,
            spell_locales: Vec::new(),
            dictionary_dirs: Vec::new(),
            personal_dictionary_dir: None,
            key_context: SharedString::new_static(crate::keys::DEFAULT_CONTEXT),
            menu_items: MenuItem::defaults(),
        }
    }
}

impl Options {
    /// Live Preview hides Markdown's markup away from the lines being edited.
    pub fn live_preview(&self) -> bool {
        self.live_preview
    }
    /// Sets `live_preview`.
    #[must_use]
    pub fn with_live_preview(mut self, on: bool) -> Self {
        self.live_preview = on;
        self
    }

    /// A Markdown note with text in it opens in the rendered view.
    pub fn open_rendered(&self) -> bool {
        self.open_rendered
    }
    /// Sets `open_rendered`.
    #[must_use]
    pub fn with_open_rendered(mut self, on: bool) -> Self {
        self.open_rendered = on;
        self
    }

    /// Line numbers show beside the source.
    pub fn line_numbers(&self) -> bool {
        self.line_numbers
    }
    /// Sets `line_numbers`.
    #[must_use]
    pub fn with_line_numbers(mut self, on: bool) -> Self {
        self.line_numbers = on;
        self
    }

    /// Enter continues a Markdown list or quote.
    pub fn continue_lists(&self) -> bool {
        self.continue_lists
    }
    /// Sets `continue_lists`.
    #[must_use]
    pub fn with_continue_lists(mut self, on: bool) -> Self {
        self.continue_lists = on;
        self
    }

    /// Brackets and quotes are typed in pairs, a selection is wrapped in them (in Markdown in
    /// `*`, `_`, `~` and backticks too), and Backspace in an empty pair takes both halves.
    pub fn auto_close(&self) -> bool {
        self.auto_close
    }
    /// Sets `auto_close`.
    #[must_use]
    pub fn with_auto_close(mut self, on: bool) -> Self {
        self.auto_close = on;
        self
    }

    /// A note on disk is saved a second after typing stops.
    pub fn autosave(&self) -> bool {
        self.autosave
    }
    /// Sets `autosave`.
    #[must_use]
    pub fn with_autosave(mut self, on: bool) -> Self {
        self.autosave = on;
        self
    }

    /// The text keeps to a readable column in the middle.
    pub fn centered(&self) -> bool {
        self.centered
    }
    /// Sets `centered`.
    #[must_use]
    pub fn with_centered(mut self, on: bool) -> Self {
        self.centered = on;
        self
    }

    /// The caret's paragraph has a tinted background while nothing is selected (on by
    /// default, as GTK nevis's `highlight-current-line`).
    pub fn highlight_current_line(&self) -> bool {
        self.highlight_current_line
    }
    /// Sets `highlight_current_line`.
    #[must_use]
    pub fn with_highlight_current_line(mut self, on: bool) -> Self {
        self.highlight_current_line = on;
        self
    }

    /// Misspelled words are underlined.
    pub fn spell_check(&self) -> bool {
        self.spell_check
    }
    /// Sets `spell_check`.
    #[must_use]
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
    #[must_use]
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
    #[must_use]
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
    #[must_use]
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
    #[must_use]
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
    #[must_use]
    pub fn with_key_context(mut self, context: impl Into<SharedString>) -> Self {
        self.key_context = context.into();
        self
    }

    /// The commands in the note's right-click menu, in order (`MenuItem::defaults` unless set):
    /// the host adds its own here, the library names none of the host's actions.
    pub fn menu_items(&self) -> &[MenuItem] {
        &self.menu_items
    }
    /// Sets `menu_items`.
    #[must_use]
    pub fn with_menu_items(mut self, items: Vec<MenuItem>) -> Self {
        self.menu_items = items;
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
