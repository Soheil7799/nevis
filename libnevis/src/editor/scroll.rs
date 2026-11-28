//! The note's scrollbar: how tall the note is and how far it is scrolled, from the paragraphs'
//! cached heights (estimated where none was measured), and the scrollbar's handle on that.
//!
//! The editor scrolls by an anchor (`top_line`, `top_offset`), not a pixel offset, and shapes
//! only the paragraphs in view. So the note's height is a sum of measured heights and, for
//! paragraphs never measured, their average. A height dropped by a restyle or a width change
//! is kept here as last measured, so the thumb does not jump each time Live Preview hides
//! markup again or a key is typed.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Bounds, Pixels, Point, Size, point, px, size};

use crate::scrollbar::ScrollbarHandle;

/// Heights as last measured, line by line (`None`: never measured).
#[derive(Default)]
pub(super) struct Estimate {
    seen: Vec<Option<Pixels>>,
    /// The average of `seen`'s heights (a row before any is measured).
    average: Pixels,
}

impl Estimate {
    pub(super) fn new(lines: usize) -> Self {
        Estimate { seen: vec![None; lines], average: px(0.) }
    }

    /// Lines `first..=last` became `added + 1` lines (as `Editor::replace` splices `heights`).
    pub(super) fn splice(&mut self, first: usize, last: usize, added: usize) {
        let last = last.min(self.seen.len().saturating_sub(1));
        if first <= last {
            self.seen.splice(first..=last, std::iter::repeat_n(None, added + 1));
        }
    }

    /// Takes in what `heights` measured, and returns how far the anchor is from the note's
    /// top and the note's height.
    pub(super) fn measure(
        &mut self,
        heights: &[Option<Pixels>],
        top_line: usize,
        top_offset: Pixels,
        row: Pixels,
    ) -> (Pixels, Pixels) {
        self.seen.resize(heights.len(), None);
        let (mut known, mut count) = (px(0.), 0usize);
        for (seen, h) in self.seen.iter_mut().zip(heights) {
            if h.is_some() {
                *seen = *h;
            }
            if let Some(h) = *seen {
                known += h;
                count += 1;
            }
        }
        self.average = if count == 0 { row } else { known / count as f32 };
        let above: Pixels = self.seen[..top_line.min(self.seen.len())]
            .iter()
            .map(|h| h.unwrap_or(self.average))
            .sum();
        let unknown = self.seen.len() - count;
        (above + top_offset, known + self.average * unknown as f32)
    }

    /// The anchor `y` from the note's top: the line and how far into it.
    pub(super) fn anchor_at(&self, y: Pixels) -> (usize, Pixels) {
        let mut top = px(0.);
        for (ix, h) in self.seen.iter().enumerate() {
            let h = h.unwrap_or(self.average);
            if y < top + h {
                return (ix, y - top);
            }
            top += h;
        }
        (self.seen.len().saturating_sub(1), y - top)
    }
}

/// What the scrollbar reads of the note, as of its last layout, and where a drag asked it to go.
#[derive(Default)]
struct Shared {
    viewport: Bounds<Pixels>,
    /// How far the view is scrolled from the note's top (`>= 0`), and how far it can be.
    scrolled: Pixels,
    extent: Pixels,
    /// A scroll the bar asked for, from the note's top, taken at the next layout.
    wanted: Option<Pixels>,
}

/// The editor's [`ScrollbarHandle`]: shared with the bar element, set at each layout.
#[derive(Clone, Default)]
pub(super) struct NoteScroll(Rc<RefCell<Shared>>);

impl NoteScroll {
    /// What the last layout shows: the view, how far down it is (`scrolled`) and the note's
    /// height. The bar's end puts the note's end at the view's bottom, as gpui-kit's outside
    /// its code mode (`input/base/element.rs` `empty_bottom_height`); the wheel still scrolls
    /// on until the last line is at the top, the thumb staying at the end meanwhile.
    pub(super) fn laid_out(&self, viewport: Bounds<Pixels>, scrolled: Pixels, height: Pixels) {
        let mut s = self.0.borrow_mut();
        s.viewport = viewport;
        s.scrolled = scrolled;
        s.extent = (height - viewport.size.height).max(px(0.));
    }

    /// The scroll the bar asked for since the last layout, from the note's top.
    pub(super) fn take_wanted(&self) -> Option<Pixels> {
        self.0.borrow_mut().wanted.take()
    }
}

impl ScrollbarHandle for NoteScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().viewport
    }

    fn offset(&self) -> Point<Pixels> {
        let s = self.0.borrow();
        point(px(0.), -s.wanted.unwrap_or(s.scrolled))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut s = self.0.borrow_mut();
        s.wanted = Some((-offset.y).clamp(px(0.), s.extent));
    }

    fn content_size(&self) -> Size<Pixels> {
        let s = self.0.borrow();
        size(s.viewport.size.width, s.viewport.size.height + s.extent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmeasured_lines_count_as_the_average() {
        let mut e = Estimate::new(4);
        let heights = [Some(px(10.)), Some(px(30.)), None, None];
        let (at, total) = e.measure(&heights, 3, px(5.), px(26.));
        assert_eq!(total, px(80.), "two measured, two at their average 20");
        assert_eq!(at, px(65.), "10 + 30 + 20 above line 3, 5 into it");
        assert_eq!(e.anchor_at(px(65.)), (3, px(5.)), "and back");
        assert_eq!(e.anchor_at(px(0.)), (0, px(0.)));
        assert_eq!(e.anchor_at(px(39.)), (1, px(29.)));
    }

    #[test]
    fn nothing_measured_counts_rows() {
        let mut e = Estimate::new(3);
        assert_eq!(e.measure(&[None, None, None], 0, px(0.), px(26.)).1, px(78.));
    }

    #[test]
    fn a_dropped_height_is_kept_and_an_edit_moves_them() {
        let mut e = Estimate::new(3);
        e.measure(&[Some(px(10.)), Some(px(20.)), Some(px(40.))], 0, px(0.), px(26.));
        // A restyle drops them all; the next frame measures only line 0 again.
        assert_eq!(e.measure(&[Some(px(12.)), None, None], 0, px(0.), px(26.)).1, px(72.));
        // Line 1 split in two: 0, the two new ones (unmeasured), then the old line 2.
        e.splice(1, 1, 1);
        let (at, total) = e.measure(&[None, None, None, None], 3, px(0.), px(26.));
        assert_eq!(total, px(12. + 26. * 2. + 40.), "the new lines at the average of 12 and 40");
        assert_eq!(at, px(12. + 52.));
    }

    #[test]
    fn a_reload_measures_the_new_text_afresh() {
        use super::super::pointer_tests::{draw, with_editor};
        let tall = vec!["word ".repeat(400); 200].join("\n");
        let short = vec!["x"; 200].join("\n");
        let height = |text: String, reload: Option<String>| {
            let got = Rc::new(std::cell::Cell::new(px(0.)));
            let out = got.clone();
            with_editor(text, async move |window, cx| {
                if let Some(short) = reload {
                    // Measured at the end too, then reloaded with short lines and drawn at the top.
                    window.update(cx, |e, _, _| (e.top_line, e.top_offset) = (190, px(0.))).unwrap();
                    draw(window, cx);
                    window
                        .update(cx, |e, window, cx| {
                            e.reload(&short, None, window, cx);
                            (e.top_line, e.top_offset) = (0, px(0.));
                        })
                        .unwrap();
                    draw(window, cx);
                }
                out.set(window.read_with(cx, |e, _| e.bar.content_size().height).unwrap());
            });
            got.get()
        };
        assert_eq!(height(tall, Some(short.clone())), height(short, None));
    }

    #[test]
    fn the_bar_scrolls_within_the_note() {
        let note = NoteScroll::default();
        let view = Bounds::new(point(px(0.), px(0.)), size(px(600.), px(400.)));
        note.laid_out(view, px(100.), px(300.));
        assert_eq!(note.content_size().height, px(400.), "shorter than the view: no bar");
        note.laid_out(view, px(100.), px(2000.));
        assert_eq!(note.content_size().height, px(2000.), "the bar ends with the note's end at the bottom");
        assert_eq!(note.offset().y, px(-100.));
        note.set_offset(point(px(0.), px(-5000.)));
        assert_eq!(note.offset().y, px(-1600.), "a drag past the end stops at it");
        assert_eq!(note.take_wanted(), Some(px(1600.)));
        assert_eq!(note.take_wanted(), None);
    }
}
