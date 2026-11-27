//! Undo and redo, in steps grouped as GTK's text history (`gtktexthistory.c`) groups them, so
//! Ctrl+Z works as in GTK nevis: characters typed one after another are one step, and so are
//! characters deleted one after another (Backspace or Delete), but a step ends where a word
//! does. Typing "hello world" undoes as "world", then "hello ". Pastes, deleted selections and
//! IME commits are steps of their own; moving the caret, undo and saving end a step.
//!
//! Positions are byte offsets in the buffer; the editor applies what `undo` and `redo` return.

use std::ops::Range;

/// One step: at `start`, `old` became `new`.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    /// Where the step starts, in bytes.
    pub start: usize,
    /// The text it replaced.
    pub old: String,
    /// The text it put there.
    pub new: String,
    /// The selection before the step, put back by undo.
    pub sel_before: Range<usize>,
    /// A single character typed or deleted, which later ones may join.
    single: bool,
}

#[derive(Default)]
/// Undo and redo, and whether the text matches its file.
pub struct History {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// The undo depth the file on disk matches; `None` when no depth does any more.
    saved: Option<usize>,
    /// The next edit starts a new step.
    sealed: bool,
}

fn spaces(text: &str) -> bool {
    !text.is_empty() && text.chars().all(char::is_whitespace)
}

fn ends_in_space(text: &str) -> bool {
    text.chars().next_back().is_some_and(char::is_whitespace)
}

fn starts_with_space(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_whitespace)
}

impl History {
    /// A history whose start matches the file on disk.
    pub fn new() -> Self {
        History {
            saved: Some(0),
            ..Default::default()
        }
    }

    /// `old` at `start` became `new`; `single` when one character was typed or deleted by a
    /// key (it may join the last step).
    pub fn record(&mut self, start: usize, old: String, new: String, sel_before: Range<usize>, single: bool) {
        if old == new {
            return;
        }
        self.redo.clear();
        if self.saved.is_some_and(|depth| depth > self.undo.len()) {
            self.saved = None;
        }
        let joined = !self.sealed
            && single
            && self.undo.last_mut().is_some_and(|last| {
                if !last.single {
                    return false;
                }
                if old.is_empty() && !last.new.is_empty() && last.start + last.new.len() == start {
                    // Typed after the last typing; a word typed after a space is a new step.
                    if ends_in_space(&last.new) && !spaces(&new) {
                        return false;
                    }
                    last.new.push_str(&new);
                    true
                } else if new.is_empty() && last.new.is_empty() && start + old.len() == last.start {
                    // Backspace: the deleted text grows to the left.
                    if starts_with_space(&last.old) && !spaces(&old) {
                        return false;
                    }
                    last.old.insert_str(0, &old);
                    last.start = start;
                    true
                } else if new.is_empty() && last.new.is_empty() && start == last.start {
                    // Delete: it grows to the right.
                    if ends_in_space(&last.old) && !spaces(&old) {
                        return false;
                    }
                    last.old.push_str(&old);
                    true
                } else {
                    false
                }
            });
        if !joined {
            self.undo.push(Edit {
                start,
                old,
                new,
                sel_before,
                single,
            });
        }
        self.sealed = false;
    }

    /// The next edit starts a new step (the caret moved).
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// The step to take back: replace `start..start + new.len()` with `old`, then select
    /// `sel_before`.
    pub fn undo(&mut self) -> Option<Edit> {
        let edit = self.undo.pop()?;
        self.redo.push(edit.clone());
        self.sealed = true;
        Some(edit)
    }

    /// The step to make again: replace `start..start + old.len()` with `new`.
    pub fn redo(&mut self) -> Option<Edit> {
        let edit = self.redo.pop()?;
        self.undo.push(edit.clone());
        self.sealed = true;
        Some(edit)
    }

    /// The buffer now matches the file on disk.
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.undo.len());
        self.sealed = true;
    }

    /// The buffer no longer matches the file, whatever is undone, until the next save.
    pub fn forget_saved(&mut self) {
        self.saved = None;
    }

    /// The buffer differs from what was last loaded or saved.
    pub fn is_modified(&self) -> bool {
        self.saved != Some(self.undo.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applies `edit` (or its reverse) to `text`.
    fn apply(text: &mut String, edit: &Edit, forward: bool) {
        let (from, to) = if forward { (&edit.old, &edit.new) } else { (&edit.new, &edit.old) };
        text.replace_range(edit.start..edit.start + from.len(), to);
    }

    /// Types `typed` at the end of `text`, one character at a time.
    fn type_in(h: &mut History, text: &mut String, typed: &str) {
        for c in typed.chars() {
            let at = text.len();
            h.record(at, String::new(), c.to_string(), at..at, true);
            text.push(c);
        }
    }

    fn undo(h: &mut History, text: &mut String) {
        let e = h.undo().expect("a step to undo");
        apply(text, &e, false);
    }

    #[test]
    fn typing_undoes_a_word_at_a_time() {
        let (mut h, mut text) = (History::new(), String::new());
        type_in(&mut h, &mut text, "hello world");
        undo(&mut h, &mut text);
        assert_eq!(text, "hello ");
        undo(&mut h, &mut text);
        assert_eq!(text, "");
        assert!(h.undo().is_none());
    }

    #[test]
    fn persian_words_are_steps_too() {
        let (mut h, mut text) = (History::new(), String::new());
        type_in(&mut h, &mut text, "می‌خواهم بروم");
        undo(&mut h, &mut text);
        assert_eq!(text, "می‌خواهم ");
    }

    #[test]
    fn backspacing_and_deleting_group_by_word() {
        let mut text = "one two".to_owned();
        let mut h = History::new();
        // Backspace from the end: "owt" then " " join (a space after a word), "e" does not.
        for _ in 0..5 {
            let at = text.len();
            let c = text.pop().unwrap();
            h.record(at - 1, c.to_string(), String::new(), at..at, true);
        }
        assert_eq!(text, "on");
        undo(&mut h, &mut text);
        assert_eq!(text, "one");
        undo(&mut h, &mut text);
        assert_eq!(text, "one two");
        // Delete at the start: "o", "n", "e", then " " joins, "t" starts a new step.
        let mut h = History::new();
        for _ in 0..5 {
            let c = text.remove(0);
            h.record(0, c.to_string(), String::new(), 0..0, true);
        }
        assert_eq!(text, "wo");
        undo(&mut h, &mut text);
        assert_eq!(text, "two");
        undo(&mut h, &mut text);
        assert_eq!(text, "one two");
    }

    #[test]
    fn a_paste_or_a_caret_move_is_its_own_step() {
        let (mut h, mut text) = (History::new(), String::new());
        type_in(&mut h, &mut text, "ab");
        let at = text.len();
        h.record(at, String::new(), "PASTE".into(), at..at, false);
        text.push_str("PASTE");
        type_in(&mut h, &mut text, "c");
        h.seal();
        type_in(&mut h, &mut text, "d");
        undo(&mut h, &mut text);
        assert_eq!(text, "abPASTEc");
        undo(&mut h, &mut text);
        assert_eq!(text, "abPASTE");
        undo(&mut h, &mut text);
        assert_eq!(text, "ab");
    }

    #[test]
    fn redo_brings_back_and_a_new_edit_clears_it() {
        let (mut h, mut text) = (History::new(), String::new());
        type_in(&mut h, &mut text, "x y");
        undo(&mut h, &mut text);
        let e = h.redo().unwrap();
        apply(&mut text, &e, true);
        assert_eq!(text, "x y");
        undo(&mut h, &mut text);
        type_in(&mut h, &mut text, "z");
        assert!(h.redo().is_none());
        assert_eq!(text, "x z");
    }

    #[test]
    fn modified_follows_the_saved_depth() {
        let (mut h, mut text) = (History::new(), String::new());
        assert!(!h.is_modified());
        type_in(&mut h, &mut text, "a");
        assert!(h.is_modified());
        h.mark_saved();
        assert!(!h.is_modified());
        // Typing after a save never joins the saved step.
        type_in(&mut h, &mut text, "b");
        assert!(h.is_modified());
        undo(&mut h, &mut text);
        assert!(!h.is_modified());
        assert_eq!(text, "a");
        undo(&mut h, &mut text);
        assert!(h.is_modified());
        // A new edit below the saved depth: the saved state can't come back by redo.
        type_in(&mut h, &mut text, "c");
        undo(&mut h, &mut text);
        assert!(h.is_modified());
    }
}
