//! The editor's caret as drawn (its blink, `crate::caret`) and as told to screen readers (its
//! text runs placed on screen, `crate::a11y`, its value, and the actions a screen reader asks
//! for: focus, a new text, a new selection).

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Bounds, Context, Div, LineLayout, SharedString, Stateful, Window, accesskit, point, prelude::*};

use super::Editor;
use crate::a11y::TextRuns;
use crate::caret::Caret;

/// The editor hands a screen reader at most this much of a note, else an excerpt around the
/// caret: the runs go into the accessibility tree on every frame, a blink's too.
const A11Y_TEXT_LIMIT: usize = 64 * 1024;

/// The text, selection and mode the runs were built for: (version, selection, reversed, rendered).
type Key = (u64, Range<usize>, bool, bool);

/// The runs a frame hands the screen reader: placed in `layout` (prepaint), pushed by the
/// element's accessibility closure after it, and read by the actions that come later.
type Pushed = Rc<RefCell<Option<Rc<TextRuns>>>>;

pub(super) struct CaretState {
    blink: Caret,
    /// The last runs built and the whole text as a value (none above the limit, nor in the
    /// rendered view), kept while the text and selection stay (a blink redraws the editor).
    runs: Option<(Key, Rc<TextRuns>, Option<SharedString>)>,
    /// The runs placed on screen, the hash of the layout they were placed for, and its
    /// paragraphs' shapings (held, so no new shaping reuses an address that hash took).
    placed: Option<(u64, Rc<TextRuns>, Vec<Arc<LineLayout>>)>,
    pushed: Pushed,
    /// How many times runs were built or placed (a blink frame builds none).
    #[cfg(test)]
    pub(super) builds: usize,
}

impl CaretState {
    pub(super) fn new(cx: &mut Context<Editor>) -> Self {
        CaretState {
            blink: Caret::new(cx),
            runs: None,
            placed: None,
            pushed: Pushed::default(),
            #[cfg(test)]
            builds: 0,
        }
    }
}

/// What a frame's element gets for the screen reader.
pub(super) struct A11yText {
    pushed: Pushed,
    value: Option<SharedString>,
    version: u64,
}

impl Editor {
    /// Call in `render`: the blink follows focus and pauses on edits and moves; the text for a
    /// screen reader, only while one listens.
    pub(super) fn sync_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<A11yText> {
        let focus = self.focus.clone();
        let key = self.runs_key();
        self.caret.blink.sync(&focus, &key, self.theme.caret_blink(), window, cx);
        if !window.is_a11y_active() {
            // The screen reader has gone: what was kept for it goes too.
            if self.caret.pushed.borrow_mut().take().is_some() {
                self.caret.runs = None;
                self.caret.placed = None;
            }
            return None;
        }
        let (_, value) = self.text_runs();
        Some(A11yText { pushed: self.caret.pushed.clone(), value, version: self.version })
    }

    fn runs_key(&self) -> Key {
        (self.version, self.sel.clone(), self.reversed, self.reading.on)
    }

    /// The runs and value for the text and selection now, built again only when they changed.
    pub(super) fn text_runs(&mut self) -> (Rc<TextRuns>, Option<SharedString>) {
        let key = self.runs_key();
        if let Some((built, runs, value)) = &self.caret.runs
            && *built == key
        {
            return (runs.clone(), value.clone());
        }
        let (anchor, focus) = if self.reversed { (self.sel.end, self.sel.start) } else { (self.sel.start, self.sel.end) };
        // The rendered view takes no caret; it reads the note as written.
        let selection = (!self.reading.on).then_some((anchor, focus));
        let runs = Rc::new(TextRuns::from_rope(&self.rope, selection, A11Y_TEXT_LIMIT));
        let value = (!self.reading.on && self.rope.len_bytes() <= A11Y_TEXT_LIMIT).then(|| SharedString::from(self.rope.to_string()));
        #[cfg(test)]
        {
            self.caret.builds += 1;
        }
        self.caret.runs = Some((key, runs.clone(), value.clone()));
        (runs, value)
    }

    /// Call at the end of `layout`: the runs placed where their paragraphs were just laid out,
    /// for this frame's accessibility closure.
    pub(super) fn place_runs(&mut self, window: &Window) {
        if window.is_a11y_active() {
            let placed = self.placed_runs(window.scale_factor());
            *self.caret.pushed.borrow_mut() = Some(placed);
        }
    }

    /// The runs with the laid-out paragraphs' characters placed on screen (the others have no
    /// places), placed again only when the text, selection or layout changed.
    pub(super) fn placed_runs(&mut self, scale: f32) -> Rc<TextRuns> {
        let (runs, _) = self.text_runs();
        let mut hasher = DefaultHasher::new();
        self.runs_key().hash(&mut hasher);
        (scale.to_bits(), f32::from(self.text_left).to_bits(), self.font_size.to_bits()).hash(&mut hasher);
        (&self.theme.body, &self.theme.mono).hash(&mut hasher);
        for s in self.laid_out() {
            // The shaping too: a paragraph shaped again (another font) draws elsewhere.
            (s.line, s.start, s.len, s.drawn, Arc::as_ptr(&s.shaped)).hash(&mut hasher);
            [s.top, s.height, s.line_height, s.lines.width].map(|p| f32::from(p).to_bits()).hash(&mut hasher);
        }
        let layout = hasher.finish();
        if let Some((built, placed, _)) = &self.caret.placed
            && *built == layout
        {
            return placed.clone();
        }
        let placed = {
            let shown = self.laid_out();
            let boxes: Vec<_> = shown.iter().map(|s| (!s.drawn).then(|| s.lines.character_bounds())).collect();
            Rc::new(runs.with_bounds(scale, |range| {
                let i = shown.iter().position(|s| s.start <= range.start && range.start <= s.start + s.len)?;
                let (s, bounds) = (&shown[i], boxes[i].as_ref()?);
                // A paragraph's line break is its last character: its caret, after the text.
                let to_view = |at: usize| s.view.to_view((at - s.start).min(s.len));
                let b = bounds(to_view(range.start)..to_view(range.end));
                Some(Bounds::new(point(self.text_left, s.top) + b.origin, b.size))
            }))
        };
        #[cfg(test)]
        {
            self.caret.builds += 1;
        }
        let shapings = self.laid_out().iter().map(|s| s.shaped.clone()).collect();
        self.caret.placed = Some((layout, placed.clone(), shapings));
        placed
    }

    /// The editor's node with its text for a screen reader: the runs, the whole text as its
    /// value (within the limit), and the focus, value and selection actions.
    pub(super) fn with_a11y_text(&self, note: Stateful<Div>, a11y: Option<A11yText>, cx: &Context<Self>) -> Stateful<Div> {
        let Some(A11yText { pushed, value, version }) = a11y else { return note };
        let focus = self.focus.clone();
        let (entity, runs) = (cx.entity(), pushed.clone());
        let note = note
            .a11y_synthetic_children(move |b| {
                if let Some(runs) = pushed.borrow().as_ref() {
                    runs.push(b);
                }
            })
            .on_a11y_action(gpui::AccessibleAction::Focus, move |_, window, cx| window.focus(&focus, cx))
            .on_a11y_action(gpui::AccessibleAction::SetTextSelection, {
                let entity = entity.clone();
                move |data, _, cx| {
                    let Some(accesskit::ActionData::SetTextSelection(selection)) = data else { return };
                    let Some(runs) = runs.borrow().clone() else { return };
                    let (Some(anchor), Some(focus)) = (runs.byte_offset(selection.anchor), runs.byte_offset(selection.focus)) else {
                        return;
                    };
                    entity.update(cx, |editor, cx| {
                        // Asked of the text as it was told; an edit since moved its offsets.
                        if editor.version == version && !editor.reading.on {
                            editor.select(anchor, focus, cx);
                            editor.reveal = true;
                        }
                    });
                }
            });
        let Some(value) = value else { return note };
        note.aria_value(value).on_a11y_action(gpui::AccessibleAction::SetValue, move |data, window, cx| {
            let Some(accesskit::ActionData::Value(text)) = data else { return };
            entity.update(cx, |editor, cx| {
                if editor.version == version {
                    let all = 0..editor.rope.len_bytes();
                    editor.edit(all, &text.replace("\r\n", "\n"), false, window, cx);
                }
            });
        })
    }

    /// Whether to draw the caret now (blinking, or not focused).
    pub(super) fn caret_shown(&self, cx: &App) -> bool {
        self.caret.blink.visible(cx)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{AsyncApp, px};

    use crate::editor::pointer_tests::{draw, with_editor};

    /// A headless window has no screen reader (GPUI's accessibility is never active there), so
    /// this asks for the runs as a frame with one listening does, after frames that change
    /// nothing, as a blink's.
    #[test]
    fn frames_that_change_nothing_build_no_runs() {
        let out = Rc::new(RefCell::new(Vec::new()));
        let seen = out.clone();
        let text = (0..60).map(|i| format!("line {i} سطر")).collect::<Vec<_>>().join("\n");
        with_editor(text, async move |window, cx| {
            let place = |cx: &mut AsyncApp| window.update(cx, |e, _, _| (e.placed_runs(1.), e.caret.builds)).unwrap();
            let (first, built) = place(cx);
            let placed = first.run_bounds().iter().take_while(|b| b.is_some()).count();
            for _ in 0..3 {
                draw(window, cx);
            }
            let (again, after_frames) = place(cx);
            // Scrolled: placed again, built from the same runs.
            window.update(cx, |e, _, _| e.pending_scroll = px(30.)).unwrap();
            draw(window, cx);
            let (scrolled, after_scroll) = place(cx);
            // Shaped again in place (a word turned bold, its rows as they were): placed again.
            window.update(cx, |e, _, _| e.shown[0].shaped = Default::default()).unwrap();
            let (_, after_reshape) = place(cx);
            draw(window, cx);
            window.update(cx, |e, window, cx| e.edit(0..0, "x", false, window, cx)).unwrap();
            draw(window, cx);
            let (_, after_edit) = place(cx);
            seen.borrow_mut().extend([
                built,
                usize::from(Rc::ptr_eq(&first, &again)),
                after_frames - built,
                usize::from(Rc::ptr_eq(&first, &scrolled)),
                after_scroll - after_frames,
                after_reshape - after_scroll,
                after_edit - after_reshape,
                usize::from(placed > 5),
                usize::from(first.run_bounds().last().is_some_and(Option::is_none)),
            ]);
        });
        // Built and placed once; the same through the frames; placed again when scrolled, built
        // and placed again on an edit; placed again when shaped again; the first lines on screen
        // have places, the last none.
        assert_eq!(*out.borrow(), [2, 1, 0, 0, 1, 1, 2, 1, 1]);
    }
}
