//! The editor's caret as drawn (its blink, `crate::caret`) and as told to screen readers (its
//! text runs, `crate::a11y`).

use std::ops::Range;
use std::rc::Rc;

use gpui::{App, Context, Window};

use super::Editor;
use crate::a11y::TextRuns;
use crate::caret::Caret;

/// The editor hands a screen reader at most this much of a note, else an excerpt around the
/// caret: the runs go into the accessibility tree on every frame, a blink's too.
const A11Y_TEXT_LIMIT: usize = 64 * 1024;

/// The text, selection and mode the runs were built for: (version, selection, reversed, rendered).
type Key = (u64, Range<usize>, bool, bool);

pub(super) struct CaretState {
    blink: Caret,
    /// The last runs built, kept while the text and selection stay (a blink redraws the editor).
    runs: Option<(Key, Rc<TextRuns>)>,
}

impl CaretState {
    pub(super) fn new(cx: &mut Context<Editor>) -> Self {
        CaretState { blink: Caret::new(cx), runs: None }
    }
}

impl Editor {
    /// Call in `render`: the blink follows focus and pauses on edits and moves; the text runs
    /// for a screen reader, only while one listens.
    pub(super) fn sync_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Rc<TextRuns>> {
        let focus = self.focus.clone();
        let key: Key = (self.version, self.sel.clone(), self.reversed, self.reading.on);
        self.caret.blink.sync(&focus, &key, self.theme.caret_blink(), window, cx);
        if !window.is_a11y_active() {
            self.caret.runs = None;
            return None;
        }
        if let Some((built, runs)) = &self.caret.runs
            && *built == key
        {
            return Some(runs.clone());
        }
        let (anchor, focus) = if self.reversed { (self.sel.end, self.sel.start) } else { (self.sel.start, self.sel.end) };
        // The rendered view takes no caret; it reads the note as written.
        let selection = (!self.reading.on).then_some((anchor, focus));
        let runs = Rc::new(TextRuns::from_rope(&self.rope, selection, A11Y_TEXT_LIMIT));
        self.caret.runs = Some((key, runs.clone()));
        Some(runs)
    }

    /// Whether to draw the caret now (blinking, or not focused).
    pub(super) fn caret_shown(&self, cx: &App) -> bool {
        self.caret.blink.visible(cx)
    }
}
