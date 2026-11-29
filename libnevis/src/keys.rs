//! The editor's keys: every action is `libnevis::…`, and `bind_default_keys` binds them under
//! a key context the host names, so the host's own keys stay its own.
//!
//! The editor's root element (the note with its find bar) carries the host's context
//! (`Options::with_key_context`, `DEFAULT_CONTEXT` unless set). Inside it are these contexts,
//! which a host binding its own keys can target as `"<context> > Text"` and so on:
//!
//! - `Text`: the note's text, where typing and the caret's keys work;
//! - `FindBar`, with `Replacement` while the replace field has the focus;
//! - `Button`: a find bar button with the focus (Enter and Space press it);
//! - `GoToBar`: the go-to-line bar;
//! - `SpellMenu` and `Complete`, on `Text` while the note's menu or the completion shows;
//! - `Input`: a text input (`input::Input`: the find bar's fields, or one the host shows itself).
//!
//! The defaults leave every key loom uses unbound (`HOST_KEYS`): Ctrl+N, Ctrl+J, Ctrl+P,
//! Ctrl+B, Ctrl+E, Ctrl+, , Ctrl+/ , Ctrl+` and Alt+1 to Alt+4.

use std::fmt;
use std::rc::Rc;

use gpui::{App, KeyBinding, KeyBindingContextPredicate, SharedString};

/// The key context the editor uses unless the host names another (`Options::with_key_context`).
pub const DEFAULT_CONTEXT: &str = "Editor";

/// Where a default key works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Scope {
    /// Inside the editor: under the host's context, and in the part of it the predicate names
    /// (`""` for anywhere in the editor, else for example `"Text"` or `"FindBar"`).
    Editor(&'static str),
    /// In any text input (`input::Input`), inside the editor or not.
    Input,
}

/// One default key: its keystrokes (GPUI's syntax), the action's name and where it works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefaultKey {
    /// As GPUI writes keystrokes: `"ctrl-shift-z"`.
    pub keys: &'static str,
    /// The action's full name: `"libnevis::Undo"`, or `"zed::NoAction"` for a key taken away.
    pub action: &'static str,
    /// Where it works.
    pub scope: Scope,
}

impl DefaultKey {
    /// Whether the key runs a command. False for `"zed::NoAction"`, a key taken away from a
    /// part of the editor (Enter on a focused find-bar button, which presses it): a host
    /// building a shortcut sheet or a command palette from `DEFAULT_KEYS` skips those.
    pub fn is_command(&self) -> bool {
        self.action != "zed::NoAction"
    }
}

/// Keys the default table never binds: a host (loom) uses them for its own commands.
pub const HOST_KEYS: &[&str] = &[
    "ctrl-n", "ctrl-j", "ctrl-p", "ctrl-b", "ctrl-e", "ctrl-,", "ctrl-/", "ctrl-`", "alt-1", "alt-2", "alt-3", "alt-4",
];

const fn key(keys: &'static str, action: &'static str, scope: Scope) -> DefaultKey {
    DefaultKey { keys, action, scope }
}

const ANYWHERE: Scope = Scope::Editor("");
const TEXT: Scope = Scope::Editor("Text");
const BAR: Scope = Scope::Editor("FindBar");
const INPUT: Scope = Scope::Input;

/// Every key `bind_default_keys` binds, in the order bound: of two keys that match in the
/// same place, the later wins (the open menu's and the completion's over the caret's moves).
pub const DEFAULT_KEYS: &[DefaultKey] = &[
    // In any text input. Enter, and the keys it has no use for where it is, go on to the
    // contexts around it (the find bar's Enter, a list's ↑ ↓).
    key("backspace", "libnevis::InputBackspace", INPUT),
    key("shift-backspace", "libnevis::InputBackspace", INPUT),
    key("delete", "libnevis::InputDelete", INPUT),
    key("ctrl-backspace", "libnevis::InputDeleteWordBack", INPUT),
    key("ctrl-delete", "libnevis::InputDeleteWordForward", INPUT),
    key("left", "libnevis::InputLeft", INPUT),
    key("right", "libnevis::InputRight", INPUT),
    key("shift-left", "libnevis::InputSelectLeft", INPUT),
    key("shift-right", "libnevis::InputSelectRight", INPUT),
    key("ctrl-left", "libnevis::InputWordLeft", INPUT),
    key("ctrl-right", "libnevis::InputWordRight", INPUT),
    key("ctrl-shift-left", "libnevis::InputSelectWordLeft", INPUT),
    key("ctrl-shift-right", "libnevis::InputSelectWordRight", INPUT),
    key("up", "libnevis::InputUp", INPUT),
    key("down", "libnevis::InputDown", INPUT),
    key("shift-up", "libnevis::InputSelectUp", INPUT),
    key("shift-down", "libnevis::InputSelectDown", INPUT),
    key("home", "libnevis::InputHome", INPUT),
    key("end", "libnevis::InputEnd", INPUT),
    key("shift-home", "libnevis::InputSelectHome", INPUT),
    key("shift-end", "libnevis::InputSelectEnd", INPUT),
    key("ctrl-home", "libnevis::InputTextStart", INPUT),
    key("ctrl-end", "libnevis::InputTextEnd", INPUT),
    key("ctrl-shift-home", "libnevis::InputSelectTextStart", INPUT),
    key("ctrl-shift-end", "libnevis::InputSelectTextEnd", INPUT),
    key("ctrl-a", "libnevis::InputSelectAll", INPUT),
    key("ctrl-c", "libnevis::InputCopy", INPUT),
    key("ctrl-insert", "libnevis::InputCopy", INPUT),
    key("ctrl-x", "libnevis::InputCut", INPUT),
    key("shift-delete", "libnevis::InputCut", INPUT),
    key("ctrl-v", "libnevis::InputPaste", INPUT),
    key("shift-insert", "libnevis::InputPaste", INPUT),
    key("ctrl-z", "libnevis::InputUndo", INPUT),
    key("ctrl-shift-z", "libnevis::InputRedo", INPUT),
    key("ctrl-y", "libnevis::InputRedo", INPUT),
    key("enter", "libnevis::InputEnter", INPUT),
    key("shift-enter", "libnevis::InputNewline", INPUT),
    // GTK's emoji chooser key (GtkEntry, GtkTextView; GTK nevis lists it in its help). Only
    // macOS has a palette behind it (GPUI's Linux and Windows `show_character_palette` do
    // nothing), so elsewhere Ctrl+. stays free for the host; the action is there everywhere.
    #[cfg(target_os = "macos")]
    key("ctrl-.", "libnevis::InputShowCharacterPalette", INPUT),
    // Find: in the note or its bar.
    key("ctrl-f", "libnevis::Find", ANYWHERE),
    key("ctrl-h", "libnevis::Replace", ANYWHERE),
    key("f3", "libnevis::FindNext", ANYWHERE),
    key("ctrl-g", "libnevis::FindNext", ANYWHERE),
    key("shift-f3", "libnevis::FindPrevious", ANYWHERE),
    key("ctrl-shift-g", "libnevis::FindPrevious", ANYWHERE),
    key("escape", "libnevis::CloseFind", BAR),
    key("enter", "libnevis::FindNext", Scope::Editor("FindBar && !Replacement")),
    key("shift-enter", "libnevis::FindPrevious", Scope::Editor("FindBar && !Replacement")),
    key("enter", "libnevis::ReplaceOne", Scope::Editor("Replacement")),
    key("alt-c", "libnevis::ToggleCase", BAR),
    key("alt-w", "libnevis::ToggleWholeWords", BAR),
    key("alt-r", "libnevis::ToggleRegex", BAR),
    key("alt-l", "libnevis::ToggleInSelection", BAR),
    key("tab", "libnevis::NextControl", BAR),
    key("shift-tab", "libnevis::PreviousControl", BAR),
    // A focused button takes Enter as a press (GPUI's keyboard click), not as Find Next.
    key("enter", "zed::NoAction", Scope::Editor("Button")),
    // Go to Line: Ctrl+I as gedit and GNOME Text Editor (Ctrl+G is Find Next).
    key("ctrl-i", "libnevis::GoToLine", ANYWHERE),
    key("enter", "libnevis::ConfirmGoToLine", Scope::Editor("GoToBar")),
    key("escape", "libnevis::CloseGoToLine", Scope::Editor("GoToBar")),
    // The note's text.
    key("backspace", "libnevis::Backspace", TEXT),
    key("shift-backspace", "libnevis::Backspace", TEXT),
    key("delete", "libnevis::Delete", TEXT),
    key("ctrl-backspace", "libnevis::DeleteWordBack", TEXT),
    key("ctrl-delete", "libnevis::DeleteWordForward", TEXT),
    key("left", "libnevis::Left", TEXT),
    key("right", "libnevis::Right", TEXT),
    key("up", "libnevis::Up", TEXT),
    key("down", "libnevis::Down", TEXT),
    key("shift-left", "libnevis::SelectLeft", TEXT),
    key("shift-right", "libnevis::SelectRight", TEXT),
    key("shift-up", "libnevis::SelectUp", TEXT),
    key("shift-down", "libnevis::SelectDown", TEXT),
    key("ctrl-left", "libnevis::WordLeft", TEXT),
    key("ctrl-right", "libnevis::WordRight", TEXT),
    key("ctrl-shift-left", "libnevis::SelectWordLeft", TEXT),
    key("ctrl-shift-right", "libnevis::SelectWordRight", TEXT),
    key("ctrl-up", "libnevis::ParagraphUp", TEXT),
    key("ctrl-down", "libnevis::ParagraphDown", TEXT),
    key("home", "libnevis::Home", TEXT),
    key("end", "libnevis::End", TEXT),
    key("shift-home", "libnevis::SelectHome", TEXT),
    key("shift-end", "libnevis::SelectEnd", TEXT),
    key("ctrl-home", "libnevis::NoteStart", TEXT),
    key("ctrl-end", "libnevis::NoteEnd", TEXT),
    key("ctrl-shift-home", "libnevis::SelectNoteStart", TEXT),
    key("ctrl-shift-end", "libnevis::SelectNoteEnd", TEXT),
    key("pageup", "libnevis::PageUp", TEXT),
    key("pagedown", "libnevis::PageDown", TEXT),
    key("shift-pageup", "libnevis::SelectPageUp", TEXT),
    key("shift-pagedown", "libnevis::SelectPageDown", TEXT),
    key("ctrl-a", "libnevis::SelectAll", TEXT),
    key("enter", "libnevis::Enter", TEXT),
    key("shift-enter", "libnevis::Newline", TEXT),
    key("tab", "libnevis::Tab", TEXT),
    key("shift-tab", "libnevis::Outdent", TEXT),
    key("alt-up", "libnevis::MoveLinesUp", TEXT),
    key("alt-down", "libnevis::MoveLinesDown", TEXT),
    key("ctrl-k", "libnevis::MakeLink", TEXT),
    key("ctrl-z", "libnevis::Undo", TEXT),
    key("ctrl-shift-z", "libnevis::Redo", TEXT),
    key("ctrl-c", "libnevis::Copy", TEXT),
    key("ctrl-insert", "libnevis::Copy", TEXT),
    key("ctrl-x", "libnevis::Cut", TEXT),
    key("shift-delete", "libnevis::Cut", TEXT),
    key("ctrl-v", "libnevis::Paste", TEXT),
    key("shift-insert", "libnevis::Paste", TEXT),
    key("ctrl-s", "libnevis::Save", TEXT),
    key("ctrl-shift-s", "libnevis::SaveAs", TEXT),
    key("ctrl-shift-l", "libnevis::ToggleLineNumbers", TEXT),
    // The note's menu, and in it.
    key("shift-f10", "libnevis::SpellMenu", TEXT),
    key("menu", "libnevis::SpellMenu", TEXT),
    key("up", "libnevis::SpellMenuUp", Scope::Editor("SpellMenu")),
    key("down", "libnevis::SpellMenuDown", Scope::Editor("SpellMenu")),
    key("enter", "libnevis::SpellMenuPick", Scope::Editor("SpellMenu")),
    key("escape", "libnevis::SpellMenuClose", Scope::Editor("SpellMenu")),
    // While the completion shows.
    key("up", "libnevis::CompleteUp", Scope::Editor("Complete")),
    key("down", "libnevis::CompleteDown", Scope::Editor("Complete")),
    key("enter", "libnevis::CompleteAccept", Scope::Editor("Complete")),
    key("tab", "libnevis::CompleteAccept", Scope::Editor("Complete")),
    key("escape", "libnevis::CompleteDismiss", Scope::Editor("Complete")),
];

/// Why `bind_default_keys` bound nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeysError {
    /// The context is not one identifier (letters, digits, `_` or `-`).
    InvalidContext(String),
    /// A table row names no registered action, or keys GPUI cannot read (a library bug).
    BadRow(&'static str),
}

impl fmt::Display for KeysError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeysError::InvalidContext(context) => write!(f, "not a key context: {context:?}"),
            KeysError::BadRow(action) => write!(f, "default key for {action} not bound"),
        }
    }
}

impl std::error::Error for KeysError {}

/// Registers what the library needs app-wide. Today nothing: no globals, no keys. Call it
/// once anyway, so a later version can.
pub fn init(_cx: &mut App) {}

/// The predicate a row binds under, inside `context`.
fn predicate(context: &str, scope: Scope) -> String {
    match scope {
        Scope::Editor("") => context.to_owned(),
        Scope::Editor(part) => format!("{context} > ({part})"),
        Scope::Input => "Input".to_owned(),
    }
}

/// Binds `DEFAULT_KEYS` under `context`, the key context the editors use
/// (`Options::with_key_context`). A host may skip it and bind the actions its own way.
///
/// # Errors
///
/// [`KeysError::InvalidContext`] when `context` is not one identifier (letters, digits, `_`
/// and `-`).
///
/// ```no_run
/// # fn host(cx: &mut gpui::App) -> Result<(), libnevis::keys::KeysError> {
/// libnevis::init(cx);
/// libnevis::bind_default_keys(cx, "NoteEditor")?;
/// // …and each editor: Options::default().with_key_context("NoteEditor").
/// # Ok(()) }
/// ```
pub fn bind_default_keys(cx: &mut App, context: &str) -> Result<(), KeysError> {
    let identifier = !context.is_empty() && context.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    if !identifier {
        return Err(KeysError::InvalidContext(context.to_owned()));
    }
    let mut bindings = Vec::with_capacity(DEFAULT_KEYS.len());
    for row in DEFAULT_KEYS {
        let bad = || KeysError::BadRow(row.action);
        let action = cx.build_action(row.action, None).map_err(|_| bad())?;
        let predicate = KeyBindingContextPredicate::parse(&predicate(context, row.scope)).map_err(|_| bad())?;
        bindings.push(KeyBinding::load(row.keys, action, Some(Rc::new(predicate)), false, None, cx).map_err(|_| bad())?);
    }
    cx.bind_keys(bindings);
    Ok(())
}

/// `bindings` as people type them ("Ctrl+W"; a chord's keystrokes apart by commas,
/// "Ctrl+K, Ctrl+W"; alternatives apart by spaces, the strongest first), for a tooltip or a
/// menu; `fallback` when there are none, as before the first frame with them bound has been
/// drawn. [`shortcut_aria`] gives the same keys for `aria-keyshortcuts`.
///
/// `bindings` as `Window::bindings_for_action_in` or `bindings_for_action_in_context` give
/// them, the strongest last: the keys shown follow what the host bound, not what libnevis
/// guessed.
pub fn shortcut_text(bindings: &[KeyBinding], fallback: &str) -> SharedString {
    if bindings.is_empty() {
        return SharedString::new(fallback);
    }
    bindings.iter().rev().map(typed).collect::<Vec<_>>().join(" ").into()
}

/// As [`shortcut_text`], for `aria-keyshortcuts`: alternatives apart by spaces, chords left
/// out (the attribute has no way to write one), empty when only chords are bound.
pub fn shortcut_aria(bindings: &[KeyBinding], fallback: &str) -> SharedString {
    if bindings.is_empty() {
        return SharedString::new(fallback);
    }
    let single = bindings.iter().rev().filter(|binding| binding.keystrokes().len() == 1);
    single.map(typed).collect::<Vec<_>>().join(" ").into()
}

/// One binding as typed: "Ctrl+Shift+W", a chord "Ctrl+K, Ctrl+W".
fn typed(binding: &KeyBinding) -> String {
    let strokes = binding.keystrokes().iter().map(|stroke| {
        let m = stroke.modifiers();
        let mut out = String::new();
        for (on, name) in [(m.control, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+"), (m.platform, "Super+")] {
            if on {
                out += name;
            }
        }
        let mut key = stroke.key().chars();
        out.extend(key.next().into_iter().flat_map(char::to_uppercase));
        out + key.as_str()
    });
    strokes.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_read_as_typed_strongest_first() {
        let bound = [
            KeyBinding::new("f3", crate::input::InputCopy, None),
            KeyBinding::new("ctrl-shift-w", crate::input::InputCopy, None),
            KeyBinding::new("ctrl-,", crate::input::InputCopy, None),
        ];
        assert_eq!(shortcut_text(&bound, "x"), "Ctrl+, Ctrl+Shift+W F3");
        assert_eq!(shortcut_text(&[], "Ctrl+W"), "Ctrl+W");
    }

    #[test]
    fn a_chord_reads_apart_from_the_alternatives_and_stays_out_of_aria() {
        let bound = [
            KeyBinding::new("f3", crate::input::InputCopy, None),
            KeyBinding::new("ctrl-k ctrl-w", crate::input::InputCopy, None),
        ];
        assert_eq!(shortcut_text(&bound, "x"), "Ctrl+K, Ctrl+W F3");
        assert_eq!(shortcut_aria(&bound, "x"), "F3");
        assert_eq!(shortcut_aria(&bound[1..], "x"), "");
        assert_eq!(shortcut_aria(&[], "Ctrl+W"), "Ctrl+W");
    }

    #[test]
    fn a_key_taken_away_is_no_command() {
        let taken: Vec<&DefaultKey> = DEFAULT_KEYS.iter().filter(|k| !k.is_command()).collect();
        assert!(!taken.is_empty() && taken.iter().all(|k| k.action == "zed::NoAction"));
        assert!(DEFAULT_KEYS.iter().filter(|k| k.is_command()).all(|k| k.action.starts_with("libnevis::")));
    }

    #[test]
    fn the_defaults_leave_the_hosts_keys_alone() {
        for row in DEFAULT_KEYS {
            for stroke in row.keys.split_whitespace() {
                assert!(!HOST_KEYS.contains(&stroke), "{} binds {stroke}", row.action);
            }
        }
    }

    #[test]
    fn every_default_is_a_libnevis_action_under_the_hosts_context() {
        for row in DEFAULT_KEYS {
            // Or GPUI's `NoAction`, taking a key away from a part of the editor.
            assert!(row.action.starts_with("libnevis::") || row.action == "zed::NoAction", "{}", row.action);
            if let Scope::Editor(_) = row.scope {
                assert!(predicate("Host", row.scope).starts_with("Host"), "{}", row.action);
            }
            assert!(KeyBindingContextPredicate::parse(&predicate("Host", row.scope)).is_ok(), "{}", row.action);
        }
    }
}
