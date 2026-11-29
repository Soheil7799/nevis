//! Undo and redo, in steps grouped as GTK's text history (`gtktexthistory.c`) groups them, so
//! Ctrl+Z works as in GTK nevis: characters typed one after another are one step, and so are
//! characters deleted one after another (Backspace or Delete), but a step ends where a word
//! does. Typing "hello world" undoes as "world", then "hello ".
//!
//! The rest follows gpui-kit's undo manager (`crates/base/src/input/base/undo_manager.rs`):
//! each edit carries an [`Intent`] and only edits of the same intent join; any other edit (a
//! paste, a deleted selection, an IME commit) is a step of its own that nothing joins. Moving
//! the caret, undo, redo, saving and an edit that changes nothing end a step. A step keeps the
//! selection before it (put back by undo) and after it (put back by redo), with the end the
//! caret is on, and the auto-closed pairs tracked before and after it (gpui-kit
//! `auto_closed_pairs_before` / `_after`), so a closer typed after undo or redo still steps
//! over. At most [`MAX_STEPS`] steps and [`MAX_BYTES`] of text are kept, each step joining at
//! most [`MAX_KEYS_PER_STEP`] keys.
//!
//! Positions are byte offsets in the buffer; the editor applies what `undo` and `redo` return.

use std::collections::VecDeque;
use std::ops::Range;

use crate::aids::AutoClosed;

/// How many steps undo keeps; the oldest go first (gpui-kit `MAX_UNDO_TRANSACTIONS`).
pub const MAX_STEPS: usize = 1000;
/// How much text (old and new, undo and redo) the steps keep; the oldest go first past it,
/// though the newest step always stays.
pub const MAX_BYTES: usize = 64 << 20;
/// How many keys one step joins before the next starts a new step (gpui-kit
/// `MAX_CHANGES_PER_TRANSACTION`).
pub const MAX_KEYS_PER_STEP: usize = 1000;

/// What an edit is, which decides what it may join (gpui-kit `EditIntent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    /// Text typed at a caret by a key.
    Typing,
    /// One character deleted before the caret.
    Backspace,
    /// One character deleted after the caret.
    DeleteForward,
    /// Anything else: a step of its own, joined to nothing on either side.
    Atomic,
}

/// A selection and the end the caret is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// The selected bytes (empty: the caret).
    pub range: Range<usize>,
    /// The caret is at `range.start`.
    pub reversed: bool,
}

impl Selection {
    /// A caret at `at`.
    #[must_use]
    pub fn caret(at: usize) -> Self {
        Selection { range: at..at, reversed: false }
    }
}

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
    pub before: Selection,
    /// The selection after it, put back by redo.
    pub after: Selection,
    /// The auto-closed pairs tracked before the step, put back by undo (`None`: none).
    pub pairs_before: Option<AutoClosed>,
    /// The ones tracked after it, put back by redo.
    pub pairs_after: Option<AutoClosed>,
    intent: Intent,
    /// How many edits the step holds.
    keys: usize,
}

#[derive(Default)]
/// Undo and redo, and whether the text matches its file.
pub struct History {
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    /// The undo depth the file on disk matches; `None` when no depth does any more.
    saved: Option<usize>,
    /// The next edit starts a new step (gpui-kit `coalescing_boundary`).
    sealed: bool,
    /// The text the undo and redo steps hold, in bytes.
    bytes: usize,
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

impl Edit {
    fn bytes(&self) -> usize {
        self.old.len() + self.new.len()
    }

    /// Takes in `old` at `start` becoming `new`, an edit of this step's intent, when it
    /// continues the step (gpui-kit `is_adjacent`); says whether it did.
    fn join(&mut self, start: usize, old: &str, new: &str) -> bool {
        if self.keys >= MAX_KEYS_PER_STEP {
            return false;
        }
        match self.intent {
            // A word typed after a space is a new step.
            Intent::Typing if old.is_empty() && self.start + self.new.len() == start => {
                if ends_in_space(&self.new) && !spaces(new) {
                    return false;
                }
                self.new.push_str(new);
            }
            // The deleted text grows to the left.
            Intent::Backspace if new.is_empty() && start + old.len() == self.start => {
                if starts_with_space(&self.old) && !spaces(old) {
                    return false;
                }
                self.old.insert_str(0, old);
                self.start = start;
            }
            // It grows to the right.
            Intent::DeleteForward if new.is_empty() && start == self.start => {
                if ends_in_space(&self.old) && !spaces(old) {
                    return false;
                }
                self.old.push_str(old);
            }
            _ => return false,
        }
        self.keys += 1;
        self.after = Selection::caret(self.start + self.new.len());
        true
    }
}

impl History {
    /// A history whose start matches the file on disk.
    #[must_use]
    pub fn new() -> Self {
        History {
            saved: Some(0),
            ..Default::default()
        }
    }

    /// `old` at `start` became `new`, with `before` selected before it. The selection after
    /// the step is a caret after `new` until [`History::set_after`] says otherwise. Returns
    /// whether a step was recorded: an edit that changes nothing only ends the step.
    #[must_use = "whether a step was recorded"]
    pub fn record(&mut self, start: usize, old: String, new: String, before: Selection, intent: Intent) -> bool {
        if old == new {
            self.seal();
            return false;
        }
        self.bytes -= self.redo.drain(..).map(|e| e.bytes()).sum::<usize>();
        if self.saved.is_some_and(|depth| depth > self.undo.len()) {
            self.saved = None;
        }
        let joined = !self.sealed
            && intent != Intent::Atomic
            && self
                .undo
                .back_mut()
                .is_some_and(|last| last.intent == intent && last.join(start, &old, &new));
        self.bytes += old.len() + new.len();
        if !joined {
            if self.undo.len() >= MAX_STEPS {
                self.drop_oldest();
            }
            let after = Selection::caret(start + new.len());
            let (pairs_before, pairs_after) = (None, None);
            self.undo.push_back(Edit { start, old, new, before, after, pairs_before, pairs_after, intent, keys: 1 });
        }
        while self.bytes > MAX_BYTES && self.undo.len() > 1 {
            self.drop_oldest();
        }
        self.sealed = intent == Intent::Atomic;
        true
    }

    /// The oldest undo step goes.
    fn drop_oldest(&mut self) {
        if let Some(edit) = self.undo.pop_front() {
            self.bytes -= edit.bytes();
            // The saved depth moves down with the steps; at 0 it goes with the step dropped.
            self.saved = self.saved.and_then(|depth| depth.checked_sub(1));
        }
    }

    /// The step just recorded had `before` tracked before it (kept when it joined earlier
    /// edits) and leaves `after` (gpui-kit `record_auto_closed_pairs`).
    pub fn set_pairs(&mut self, before: AutoClosed, after: AutoClosed) {
        if let Some(last) = self.undo.back_mut() {
            last.pairs_before.get_or_insert(before);
            last.pairs_after = Some(after);
        }
    }

    /// The step just recorded leaves `after` tracked (gpui-kit `record_auto_closed_pairs_after`).
    pub fn set_pairs_after(&mut self, after: AutoClosed) {
        if let Some(last) = self.undo.back_mut() {
            last.pairs_after = Some(after);
        }
    }

    /// The step just recorded leaves `after` selected, which redo puts back.
    pub fn set_after(&mut self, after: Selection) {
        if let Some(last) = self.undo.back_mut() {
            last.after = after;
        }
    }

    /// The next edit starts a new step (the caret or the selection moved).
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// The step to take back: replace `start..start + new.len()` with `old`, then select
    /// `before`.
    pub fn undo(&mut self) -> Option<Edit> {
        let edit = self.undo.pop_back()?;
        self.redo.push(edit.clone());
        self.sealed = true;
        Some(edit)
    }

    /// The step to make again: replace `start..start + old.len()` with `new`, then select
    /// `after`.
    pub fn redo(&mut self) -> Option<Edit> {
        let edit = self.redo.pop()?;
        self.undo.push_back(edit.clone());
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
// Most tests record steps without asking whether each was recorded.
#[allow(unused_must_use)]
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
            h.record(at, String::new(), c.to_string(), Selection::caret(at), Intent::Typing);
            text.push(c);
        }
    }

    /// Backspaces once at the end of `text`.
    fn backspace(h: &mut History, text: &mut String) {
        let at = text.len();
        let c = text.pop().unwrap();
        h.record(at - c.len_utf8(), c.to_string(), String::new(), Selection::caret(at), Intent::Backspace);
    }

    /// `new` replaces `range` of `text` as one step of its own.
    fn replace(h: &mut History, text: &mut String, range: Range<usize>, new: &str) {
        let old = text[range.clone()].to_owned();
        let before = Selection { range: range.clone(), reversed: false };
        h.record(range.start, old, new.to_owned(), before, Intent::Atomic);
        text.replace_range(range, new);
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
            backspace(&mut h, &mut text);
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
            h.record(0, c.to_string(), String::new(), Selection::caret(0), Intent::DeleteForward);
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
        replace(&mut h, &mut text, at..at, "PASTE");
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
    fn only_edits_of_one_intent_join() {
        // Backspace then Delete at the same caret: two steps, though the text lines up.
        let mut text = "abc".to_owned();
        let mut h = History::new();
        h.record(1, "b".into(), String::new(), Selection::caret(2), Intent::Backspace);
        text.remove(1);
        h.record(1, "c".into(), String::new(), Selection::caret(1), Intent::DeleteForward);
        text.remove(1);
        assert_eq!(text, "a");
        undo(&mut h, &mut text);
        assert_eq!(text, "ac");
        // Typing over a selection is a step that the typing after it does not join.
        let (mut h, mut text) = (History::new(), "xy".to_owned());
        replace(&mut h, &mut text, 0..2, "a");
        type_in(&mut h, &mut text, "b");
        undo(&mut h, &mut text);
        assert_eq!(text, "a");
        undo(&mut h, &mut text);
        assert_eq!(text, "xy");
    }

    #[test]
    fn an_edit_that_changes_nothing_ends_the_step() {
        // As a composition cancelled between two keys (gpui-kit state.rs:5321-5324).
        let (mut h, mut text) = (History::new(), String::new());
        type_in(&mut h, &mut text, "ab");
        assert!(!h.record(2, String::new(), String::new(), Selection::caret(2), Intent::Atomic));
        type_in(&mut h, &mut text, "c");
        undo(&mut h, &mut text);
        assert_eq!(text, "ab");
    }

    #[test]
    fn a_composition_commit_is_one_step_of_its_own() {
        // The editor records a composition once, at commit, from where it started.
        let (mut h, mut text) = (History::new(), String::new());
        type_in(&mut h, &mut text, "ab");
        replace(&mut h, &mut text, 2..2, "日本語");
        type_in(&mut h, &mut text, "c");
        undo(&mut h, &mut text);
        assert_eq!(text, "ab日本語");
        undo(&mut h, &mut text);
        assert_eq!(text, "ab");
    }

    #[test]
    fn undo_and_redo_put_back_the_selection_and_its_caret_end() {
        let (mut h, mut text) = (History::new(), "hello".to_owned());
        let before = Selection { range: 1..4, reversed: true };
        h.record(1, "ell".into(), "E".into(), before.clone(), Intent::Atomic);
        text.replace_range(1..4, "E");
        let after = Selection { range: 0..2, reversed: true };
        h.set_after(after.clone());
        assert_eq!(h.undo().unwrap().before, before);
        assert_eq!(h.redo().unwrap().after, after);
        // Without `set_after` the caret ends after the new text; a joined step keeps the
        // selection it started with and moves its end.
        let (mut h, mut text) = (History::new(), String::new());
        type_in(&mut h, &mut text, "ab");
        let e = h.undo().unwrap();
        assert_eq!((e.before, e.after), (Selection::caret(0), Selection::caret(2)));
        let mut text = "abc".to_owned();
        backspace(&mut h, &mut text);
        backspace(&mut h, &mut text);
        let e = h.undo().unwrap();
        assert_eq!((e.before, e.after), (Selection::caret(3), Selection::caret(1)));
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

    #[test]
    fn the_oldest_steps_go_past_the_cap_and_the_saved_depth_follows() {
        let (mut h, mut text) = (History::new(), String::new());
        for _ in 0..10 {
            let at = text.len();
            replace(&mut h, &mut text, at..at, "x");
        }
        h.mark_saved();
        for _ in 0..MAX_STEPS {
            let at = text.len();
            replace(&mut h, &mut text, at..at, "y");
        }
        assert_eq!(h.undo.len(), MAX_STEPS);
        // Undoing every "y" is the saved text again, though 10 steps below it are gone.
        for _ in 0..MAX_STEPS {
            undo(&mut h, &mut text);
        }
        assert!(!h.is_modified());
        assert!(h.undo().is_none());
        // A saved depth that fell off the bottom is gone for good.
        let mut h = History::new();
        for _ in 0..=MAX_STEPS {
            h.record(0, String::new(), "z".into(), Selection::caret(0), Intent::Atomic);
        }
        while h.undo().is_some() {}
        assert!(h.is_modified());
    }

    #[test]
    fn the_oldest_steps_go_past_the_byte_budget_and_the_saved_depth_follows() {
        let mut h = History::new();
        let big = || "x".repeat(MAX_BYTES / 2);
        h.record(0, String::new(), big(), Selection::caret(0), Intent::Atomic);
        h.mark_saved();
        h.record(0, String::new(), big(), Selection::caret(0), Intent::Atomic);
        assert_eq!(h.undo.len(), 2, "at the budget, both kept");
        h.record(0, String::new(), "y".into(), Selection::caret(0), Intent::Atomic);
        assert_eq!(h.undo.len(), 2, "past it, the oldest goes");
        assert_eq!(h.bytes, MAX_BYTES / 2 + 1);
        // The saved depth moved down with it: both steps undone, the text is the saved one.
        while h.undo().is_some() {}
        assert!(!h.is_modified());
        // Redo keeps its bytes counted until a new edit drops them; one step over the budget
        // on its own stays.
        h.record(0, String::new(), "x".repeat(MAX_BYTES + 1), Selection::caret(0), Intent::Atomic);
        assert_eq!((h.undo.len(), h.bytes), (1, MAX_BYTES + 1));
    }

    #[test]
    fn a_step_keeps_the_pairs_before_its_first_edit_and_after_its_last() {
        let (mut h, mut text) = (History::new(), String::new());
        let pairs = |n: usize| {
            let mut p = AutoClosed::default();
            for _ in 0..n {
                p.record(&(0..0), "()");
            }
            p
        };
        type_in(&mut h, &mut text, "a");
        h.set_pairs(pairs(1), pairs(2));
        type_in(&mut h, &mut text, "b");
        h.set_pairs(pairs(2), pairs(3));
        let e = h.undo().unwrap();
        assert_eq!((e.pairs_before, e.pairs_after), (Some(pairs(1)), Some(pairs(3))));
    }

    #[test]
    fn a_long_run_of_keys_splits_at_the_cap() {
        let mut text = "a".repeat(MAX_KEYS_PER_STEP + 1);
        let mut h = History::new();
        for _ in 0..=MAX_KEYS_PER_STEP {
            backspace(&mut h, &mut text);
        }
        undo(&mut h, &mut text);
        assert_eq!(text, "a");
        undo(&mut h, &mut text);
        assert_eq!(text.len(), MAX_KEYS_PER_STEP + 1);
    }
}
