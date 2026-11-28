//! A long paragraph's rows kept from one frame to the next.
//!
//! GPUI hands back the same shaped paragraph (one `Arc`) while its text, styling and width
//! stay the same, but `Lines::new` walks every glyph of it for the bidi rows each time it is
//! laid out: for a one-paragraph 1 MB note, ~37 ms a frame. So the rows of a paragraph at least
//! `KEPT_FROM` long are kept while GPUI's shaping of it is the same one (the same `LineLayout`,
//! held here so it is not freed and its address reused) wrapped at the same places. That is the
//! whole key: the rows depend only on the shaped line, its text (which GPUI shaped it from), its
//! wrap boundaries and the row height.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{LineLayout, Pixels, WrapBoundary, WrappedLine};

use crate::lines::Lines;

/// Shorter paragraphs are laid out again each frame (it costs less than keeping them).
const KEPT_FROM: usize = 4096;

/// A paragraph as shaped and wrapped, the width and row height it was laid out at, and its rows.
struct Entry {
    shaped: Arc<LineLayout>,
    wraps: Vec<WrapBoundary>,
    width: Pixels,
    line_height: Pixels,
    lines: Rc<Lines>,
}

/// The rows of the long paragraphs laid out in the last frame, and in this one so far.
#[derive(Default)]
pub(super) struct KeptLines {
    kept: Vec<Entry>,
    next: Vec<Entry>,
    /// How many times rows were asked for (the editor's caret reveal and its drawing both ask).
    #[cfg(test)]
    pub(super) asked: usize,
}

impl KeptLines {
    /// The rows of `line` (shaped from `text`), laid out to `width` in rows `line_height` tall.
    pub(super) fn lines(&mut self, text: &str, line: &WrappedLine, width: Pixels, line_height: Pixels) -> Rc<Lines> {
        #[cfg(test)]
        {
            self.asked += 1;
        }
        if text.len() < KEPT_FROM {
            return Rc::new(Lines::new(text, [&***line], width, line_height));
        }
        let same = |e: &&Entry| {
            Arc::ptr_eq(&e.shaped, &line.unwrapped_layout)
                && e.wraps[..] == line.wrap_boundaries[..]
                && (e.width, e.line_height) == (width, line_height)
        };
        // Asked for already this frame (the caret's reveal, then the drawing).
        if let Some(e) = self.next.iter().find(same) {
            return e.lines.clone();
        }
        let lines = match self.kept.iter().find(same) {
            Some(e) => e.lines.clone(),
            None => Rc::new(Lines::new(text, [&***line], width, line_height)),
        };
        self.next.push(Entry {
            shaped: line.unwrapped_layout.clone(),
            wraps: line.wrap_boundaries.to_vec(),
            width,
            line_height,
            lines: lines.clone(),
        });
        lines
    }

    /// A frame is laid out: only what it used is kept.
    pub(super) fn frame_done(&mut self) {
        self.kept = std::mem::take(&mut self.next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn rows_are_kept_while_the_shaping_is_the_same() {
        let text = "a".repeat(KEPT_FROM);
        let (one, other) = (WrappedLine::default(), WrappedLine::default());
        let mut kept = KeptLines::default();
        let first = kept.lines(&text, &one, px(500.), px(26.));
        kept.frame_done();
        assert!(Rc::ptr_eq(&first, &kept.lines(&text, &one, px(500.), px(26.))), "the same shaping: kept");
        assert!(!Rc::ptr_eq(&first, &kept.lines(&text, &other, px(500.), px(26.))), "shaped again: laid out again");
        assert!(!Rc::ptr_eq(&first, &kept.lines(&text, &one, px(500.), px(30.))), "another row height");
        kept.frame_done();
        kept.frame_done();
        assert!(!Rc::ptr_eq(&first, &kept.lines(&text, &one, px(500.), px(26.))), "a frame without it: forgotten");
        let short = kept.lines("short", &one, px(500.), px(26.));
        kept.frame_done();
        assert!(!Rc::ptr_eq(&short, &kept.lines("short", &one, px(500.), px(26.))), "a short one is never kept");
        let fresh = kept.lines(&text, &one, px(400.), px(26.));
        assert!(Rc::ptr_eq(&fresh, &kept.lines(&text, &one, px(400.), px(26.))), "asked again in the same frame: kept");
    }
}
