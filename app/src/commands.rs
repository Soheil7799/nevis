//! Every command by name, for the command palette (Ctrl+Shift+P) and the shortcut sheet (F1).
//!
//! The keys shown come from the keymap itself (`cx.key_bindings()`), so neither can drift
//! from what the keys do; this table only names the actions and sorts them into sections.
//! A test checks that every action of the app has a name here.

use std::collections::HashMap;

use gpui::{App, KeyBinding, Modifiers, Window, actions};

actions!(
    commands,
    [
        /// Opens the command palette: every command, run by its name.
        ShowPalette,
        /// Opens the outline: the note's headings, to go to one.
        ShowOutline,
        /// Shows every keyboard shortcut.
        ShowHelp,
        /// What nevis is, its version and licence.
        About,
    ]
);

/// The keys of the palette, the outline and the sheet, and those inside them and the prompts.
pub fn bind_keys(cx: &mut App) {
    let context = Some("Tabs");
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-p", ShowPalette, context),
        KeyBinding::new("ctrl-r", ShowOutline, context),
        KeyBinding::new("f1", ShowHelp, context),
        KeyBinding::new("ctrl-?", ShowHelp, context),
    ]);
    crate::help::bind_keys(cx);
    crate::prompt::bind_keys(cx);
}

/// What nevis is: Settings' About page, as in GTK nevis.
pub fn about(_: &mut Window, cx: &mut App) {
    crate::prefs::open(Some(3), cx);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    File,
    Tabs,
    Find,
    /// Keys of the find bar itself: they work only there, so the palette leaves them out.
    FindBar,
    /// Keys of the folder sidebar, when it has the focus: the sheet's only.
    Sidebar,
    Help,
    View,
    Edit,
    /// Table commands, without keys: the palette's only.
    Table,
    /// Keys that type or delete, and caret moves: the sheet's only.
    Typing,
    Moving,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::File => "File",
            Section::Tabs => "Tabs",
            Section::Find => "Find",
            Section::FindBar => "In the find bar",
            Section::Sidebar => "In the sidebar",
            Section::Help => "Help",
            Section::View => "View",
            Section::Edit => "Editing",
            Section::Table => "Tables",
            Section::Typing => "Typing",
            Section::Moving => "Moving the caret",
        }
    }

    fn in_palette(self) -> bool {
        !matches!(self, Section::FindBar | Section::Sidebar | Section::Typing | Section::Moving)
    }
}

/// The shortcut sheet's two columns, in order.
pub const LEFT: &[Section] = &[Section::File, Section::Tabs, Section::Find, Section::FindBar, Section::Sidebar, Section::Help];
pub const RIGHT: &[Section] = &[Section::View, Section::Edit, Section::Typing, Section::Moving];

use Section::*;

/// Each action's name for people, and its section; in the order listed.
const NAMES: &[(&str, &str, Section)] = &[
    ("tabs::NewNote", "New note (named, in a folder window)", File),
    ("tabs::NewFromTemplate", "New note from a template", File),
    ("tabs::DailyNote", "Today's note (in a folder window)", File),
    ("tabs::NewTab", "New tab", File),
    ("tabs::NewWindow", "New window", File),
    ("tabs::Open", "Open a file", File),
    ("tabs::OpenFolder", "Open a folder", File),
    ("tabs::QuickOpen", "Go to a file, heading or #tag", File),
    ("tabs::SearchFolder", "Search in the folder", File),
    ("libnevis::Save", "Save", File),
    ("libnevis::SaveAs", "Save as", File),
    ("tabs::CloseTab", "Close tab", File),
    ("tabs::ReopenTab", "Reopen closed tab", File),
    ("tabs::CloseWindow", "Close window", File),
    ("nevis::Quit", "Quit, keeping every tab", File),
    ("tabs::NextTab", "Next tab", Tabs),
    ("tabs::PrevTab", "Previous tab", Tabs),
    ("tabs::MoveTabLeft", "Move tab left", Tabs),
    ("tabs::MoveTabRight", "Move tab right", Tabs),
    ("tabs::Tab1", "First tab", Tabs),
    ("tabs::Tab2", "Tab 2", Tabs),
    ("tabs::Tab3", "Tab 3", Tabs),
    ("tabs::Tab4", "Tab 4", Tabs),
    ("tabs::Tab5", "Tab 5", Tabs),
    ("tabs::Tab6", "Tab 6", Tabs),
    ("tabs::Tab7", "Tab 7", Tabs),
    ("tabs::Tab8", "Tab 8", Tabs),
    ("tabs::Tab9", "Last tab", Tabs),
    ("libnevis::Find", "Find", Find),
    ("libnevis::Replace", "Replace", Find),
    ("libnevis::FindNext", "Next match", Find),
    ("libnevis::FindPrevious", "Previous match", Find),
    ("libnevis::ReplaceOne", "Replace this match", FindBar),
    ("libnevis::ReplaceAll", "Replace all", FindBar),
    ("libnevis::ToggleCase", "Match case", FindBar),
    ("libnevis::ToggleWholeWords", "Whole words", FindBar),
    ("libnevis::ToggleRegex", "Regular expression", FindBar),
    ("libnevis::ToggleInSelection", "In selection", FindBar),
    ("libnevis::NextControl", "Next field or button", FindBar),
    ("libnevis::PreviousControl", "Previous field or button", FindBar),
    ("libnevis::CloseFind", "Close the find bar", FindBar),
    ("commands::ShowHelp", "This cheat sheet", Help),
    ("commands::ShowPalette", "Command palette: run any command by name", Help),
    ("commands::About", "About nevis", Help),
    ("commands::ShowOutline", "Go to a heading", View),
    ("libnevis::GoToLine", "Go to a line", View),
    ("tabs::ToggleSidebar", "Folder sidebar", View),
    ("tabs::ToggleReading", "Rendered view ⇄ source", View),
    ("tabs::SideBySide", "Source and rendered side by side", View),
    ("libnevis::ToggleLineNumbers", "Line numbers", View),
    ("libnevis::ToggleSpellCheck", "Check spelling", View),
    ("libnevis::Undo", "Undo", Edit),
    ("libnevis::Redo", "Redo", Edit),
    ("libnevis::Cut", "Cut", Edit),
    ("libnevis::Copy", "Copy", Edit),
    ("libnevis::Paste", "Paste", Edit),
    ("libnevis::SelectAll", "Select all", Edit),
    ("libnevis::MakeLink", "Make a link", Edit),
    ("libnevis::SpellMenu", "The note's menu: corrections, cut, copy, paste, link", Edit),
    ("libnevis::MoveLinesUp", "Move lines up", Edit),
    ("libnevis::MoveLinesDown", "Move lines down", Edit),
    ("libnevis::Outdent", "Outdent, or the previous table cell", Edit),
    ("libnevis::TableAddColumn", "Table: add a column", Table),
    ("libnevis::TableDeleteColumn", "Table: delete the column", Table),
    ("libnevis::TableAlignLeft", "Table: align the column left", Table),
    ("libnevis::TableAlignCenter", "Table: center the column", Table),
    ("libnevis::TableAlignRight", "Table: align the column right", Table),
    ("libnevis::Enter", "New line, continuing a list or table", Typing),
    ("libnevis::Newline", "Line break only", Typing),
    ("libnevis::Tab", "Indent, or the next table cell", Typing),
    ("libnevis::Backspace", "Delete the character before", Typing),
    ("libnevis::Delete", "Delete the character after", Typing),
    ("libnevis::DeleteWordBack", "Delete the word before", Typing),
    ("libnevis::DeleteWordForward", "Delete the word after", Typing),
    ("sidebar::RowUp", "Row up", Sidebar),
    ("sidebar::RowDown", "Row down", Sidebar),
    ("sidebar::Expand", "Open the folder, or go into it", Sidebar),
    ("sidebar::Collapse", "Close the folder, or go up", Sidebar),
    ("sidebar::Activate", "Open the file, or open or close the folder", Sidebar),
    ("sidebar::RowMenu", "The row's menu: new note, rename, trash, show in the file manager", Sidebar),
    ("tabs::NextControl", "Next button", Moving),
    ("tabs::PreviousControl", "Previous button", Moving),
    ("tabs::NextRegion", "Next part of the window", Moving),
    ("tabs::PreviousRegion", "Previous part of the window", Moving),
    ("libnevis::Left", "Left", Moving),
    ("libnevis::Right", "Right", Moving),
    ("libnevis::Up", "Up", Moving),
    ("libnevis::Down", "Down", Moving),
    ("libnevis::WordLeft", "A word left", Moving),
    ("libnevis::WordRight", "A word right", Moving),
    ("libnevis::ParagraphUp", "Paragraph up", Moving),
    ("libnevis::ParagraphDown", "Paragraph down", Moving),
    ("libnevis::Home", "Start of the row", Moving),
    ("libnevis::End", "End of the row", Moving),
    ("libnevis::NoteStart", "Start of the note", Moving),
    ("libnevis::NoteEnd", "End of the note", Moving),
    ("libnevis::PageUp", "Page up", Moving),
    ("libnevis::PageDown", "Page down", Moving),
    ("libnevis::SelectLeft", "Select left", Moving),
    ("libnevis::SelectRight", "Select right", Moving),
    ("libnevis::SelectUp", "Select up", Moving),
    ("libnevis::SelectDown", "Select down", Moving),
    ("libnevis::SelectWordLeft", "Select a word left", Moving),
    ("libnevis::SelectWordRight", "Select a word right", Moving),
    ("libnevis::SelectHome", "Select to the start of the row", Moving),
    ("libnevis::SelectEnd", "Select to the end of the row", Moving),
    ("libnevis::SelectNoteStart", "Select to the start of the note", Moving),
    ("libnevis::SelectNoteEnd", "Select to the end of the note", Moving),
    ("libnevis::SelectPageUp", "Select a page up", Moving),
    ("libnevis::SelectPageDown", "Select a page down", Moving),
];

/// Keys that only work inside one widget, as its own (the text field's are the editor's
/// again; the popups' and prompts' say so in them): by namespace, or by name.
const INTERNAL: &[&str] = &[
    "libnevis::Input",
    "finder::",
    "prompt::",
    "help::",
    "libnevis::SpellMenuUp",
    "libnevis::SpellMenuDown",
    "libnevis::SpellMenuPick",
    "libnevis::SpellMenuClose",
    "libnevis::Complete",
    "libnevis::ConfirmGoToLine",
    "libnevis::CloseGoToLine",
    // A key taken away (a focused button's Enter, which presses it): no command.
    "zed::NoAction",
];

/// A command as the palette lists it.
pub struct Command {
    pub name: &'static str,
    pub label: &'static str,
    pub keys: Vec<String>,
}

/// One row of the shortcut sheet.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub label: String,
    pub keys: Vec<String>,
}

/// Every bound action's keys as keycap labels ("Ctrl+Shift+P"), in the order bound.
pub fn bound_keys(cx: &App) -> HashMap<&'static str, Vec<String>> {
    let mut keys: HashMap<&'static str, Vec<String>> = HashMap::new();
    for binding in cx.key_bindings().borrow().bindings() {
        let name = binding.action().name();
        if INTERNAL.iter().any(|ns| name.starts_with(ns)) {
            continue;
        }
        let label = binding.keystrokes().iter().map(|k| keycap(k.modifiers(), k.key())).collect::<Vec<_>>().join(" ");
        let list = keys.entry(name).or_default();
        if !list.contains(&label) {
            list.push(label);
        }
    }
    keys
}

/// The palette's commands, in the table's order, each with its keys.
pub fn palette(keys: &HashMap<&'static str, Vec<String>>) -> Vec<Command> {
    NAMES
        .iter()
        .filter(|(_, _, section)| section.in_palette())
        .map(|&(name, label, _)| Command { name, label, keys: keys.get(name).cloned().unwrap_or_default() })
        .collect()
}

/// The sheet's rows for `section`: each of its actions that has keys. `None` gives the
/// bound actions not in the table (named by their action), so none is left out.
pub fn rows(section: Option<Section>, keys: &HashMap<&'static str, Vec<String>>) -> Vec<Row> {
    let row = |label: &str, name: &str| keys.get(name).map(|keys| Row { label: label.to_owned(), keys: keys.clone() });
    match section {
        Some(section) => NAMES.iter().filter(|(_, _, s)| *s == section).filter_map(|(name, label, _)| row(label, name)).collect(),
        None => {
            let mut rest: Vec<&&str> = keys.keys().filter(|name| !NAMES.iter().any(|(n, _, _)| n == *name)).collect();
            rest.sort();
            rest.into_iter().filter_map(|name| row(name, name)).collect()
        }
    }
}

/// A keystroke as GTK labels it: "Ctrl+Shift+Page Down", "Alt+1", "F1".
pub fn keycap(modifiers: &Modifiers, key: &str) -> String {
    let mut label = String::new();
    for (on, name) in [
        (modifiers.control, "Ctrl+"),
        (modifiers.alt, "Alt+"),
        (modifiers.shift, "Shift+"),
        (modifiers.platform, "Super+"),
        (modifiers.function, "Fn+"),
    ] {
        if on {
            label.push_str(name);
        }
    }
    let key = match key {
        "pageup" => "Page Up".to_owned(),
        "pagedown" => "Page Down".to_owned(),
        "escape" => "Esc".to_owned(),
        "enter" => "Enter".to_owned(),
        key => {
            let mut chars = key.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        }
    };
    label.push_str(&key);
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound(pairs: &[(&'static str, &str)]) -> HashMap<&'static str, Vec<String>> {
        let mut keys: HashMap<&'static str, Vec<String>> = HashMap::new();
        for (name, key) in pairs {
            keys.entry(name).or_default().push((*key).to_owned());
        }
        keys
    }

    #[test]
    fn every_action_of_the_app_has_a_name_and_a_section() {
        let missing: Vec<&str> = gpui::generate_list_of_all_registered_actions()
            .map(|action| action.name)
            .filter(|name| !INTERNAL.iter().any(|internal| name.starts_with(internal)))
            .filter(|name| ["libnevis::", "tabs::", "nevis::", "commands::", "sidebar::"].iter().any(|ns| name.starts_with(ns)))
            .filter(|name| !NAMES.iter().any(|(n, _, _)| n == name))
            .collect();
        assert!(missing.is_empty(), "no name for {missing:?}");
    }

    /// libnevis's default keys: each command has a name in the sheet (or is a widget's own),
    /// and a key taken away (`zed::NoAction`) is left out of it.
    #[test]
    fn the_sheet_names_libnevis_commands_and_skips_keys_taken_away() {
        let internal = |name: &str| INTERNAL.iter().any(|ns| name.starts_with(ns));
        for key in libnevis::keys::DEFAULT_KEYS {
            if key.is_command() {
                assert!(internal(key.action) || NAMES.iter().any(|(n, _, _)| *n == key.action), "no name for {}", key.action);
            } else {
                assert!(internal(key.action), "{} would show in the sheet", key.action);
            }
        }
    }

    #[test]
    fn keys_read_as_keycaps() {
        let ctrl_shift = Modifiers { control: true, shift: true, ..Default::default() };
        assert_eq!(keycap(&ctrl_shift, "p"), "Ctrl+Shift+P");
        assert_eq!(keycap(&ctrl_shift, "pagedown"), "Ctrl+Shift+Page Down");
        assert_eq!(keycap(&Modifiers { alt: true, ..Default::default() }, "1"), "Alt+1");
        assert_eq!(keycap(&Modifiers::none(), "f1"), "F1");
        assert_eq!(keycap(&Modifiers::none(), "escape"), "Esc");
    }

    #[test]
    fn the_sheet_lists_bound_actions_in_their_section_with_every_key() {
        let keys = bound(&[("libnevis::Copy", "Ctrl+C"), ("libnevis::Copy", "Ctrl+Insert"), ("libnevis::Save", "Ctrl+S")]);
        assert_eq!(rows(Some(Section::Edit), &keys), [Row { label: "Copy".into(), keys: vec!["Ctrl+C".into(), "Ctrl+Insert".into()] }]);
        // Unbound actions (Undo here) are not shortcuts.
        assert!(!rows(Some(Section::Edit), &keys).iter().any(|r| r.label == "Undo"));
        assert_eq!(rows(Some(Section::File), &keys)[0].label, "Save");
    }

    #[test]
    fn a_key_for_an_unnamed_action_still_shows() {
        let keys = bound(&[("sidebar::Toggle", "Ctrl+Shift+E")]);
        assert_eq!(rows(None, &keys), [Row { label: "sidebar::Toggle".into(), keys: vec!["Ctrl+Shift+E".into()] }]);
    }

    #[test]
    fn every_sheet_section_is_in_a_column() {
        for section in [File, Tabs, Find, FindBar, Sidebar, Help, View, Edit, Typing, Moving] {
            assert!(LEFT.contains(&section) || RIGHT.contains(&section), "{section:?}");
        }
    }

    #[test]
    fn the_palette_offers_commands_with_their_keys_but_no_caret_moves() {
        let keys = bound(&[("tabs::NewTab", "Ctrl+T"), ("libnevis::Left", "Left")]);
        let commands = palette(&keys);
        let new_tab = commands.iter().find(|c| c.name == "tabs::NewTab").expect("New tab");
        assert_eq!(new_tab.keys, ["Ctrl+T"]);
        assert!(commands.iter().any(|c| c.name == "libnevis::TableAddColumn"));
        assert!(!commands.iter().any(|c| c.name == "libnevis::Left" || c.name == "libnevis::ToggleCase"));
    }

    #[test]
    fn typing_narrows_the_palette_best_match_first() {
        let commands = palette(&HashMap::new());
        let labels: Vec<String> = commands.iter().map(|c| c.label.to_owned()).collect();
        let found = nevis_core::fuzzy::rank("close tab", &labels);
        assert_eq!(commands[found[0]].name, "tabs::CloseTab");
        let found = nevis_core::fuzzy::rank("tbl del", &labels);
        assert_eq!(commands[found[0]].name, "libnevis::TableDeleteColumn");
        assert!(nevis_core::fuzzy::rank("zzzz", &labels).is_empty());
    }
}
