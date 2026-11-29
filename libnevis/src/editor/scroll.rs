//! The paragraphs' measured heights and the note's scrollbar: how tall the note is and how far
//! it is scrolled, from the heights (estimated where none was measured), and the scrollbar's
//! handle on that.
//!
//! The editor scrolls by an anchor (`top_line`, `top_offset`), not a pixel offset, and shapes
//! only the paragraphs in view. So the note's height is a sum of measured heights and, for
//! paragraphs never measured, an estimate from their length. A height dropped by a restyle or
//! a width change is kept as last measured, so the thumb does not jump each time Live Preview
//! hides markup again or a key is typed.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{Bounds, Pixels, Point, Size, point, px, size};

use super::Shaped;
use crate::scrollbar::ScrollbarHandle;

/// One paragraph's measure.
#[derive(Clone, Copy, Default)]
struct Measure {
    /// Its height as styled and wrapped now; `None` once its text, styling or width changed.
    now: Option<Pixels>,
    /// As last measured, kept when `now` is dropped (`None`: never measured).
    last: Option<Pixels>,
    /// Its characters, for an estimate while it was never measured.
    chars: usize,
}

/// The paragraphs' heights, the shaping of those in the last frame, and the note's estimated
/// height. Everything that changes how a paragraph is shaped (its text, the styling, the
/// width, the fonts) drops its height and its shaping together, here.
pub(super) struct Heights {
    lines: Vec<Measure>,
    /// Paragraphs shaped since the last frame and in it, by line, for as long as their height
    /// holds: a frame that changes nothing shapes nothing (a 1 MB paragraph's text runs take
    /// ~14 ms to build).
    shaped: Vec<(usize, Rc<Shaped>)>,
    /// The estimate as of the last `measure`: characters per row and rows' height per
    /// estimated row (`scale`, 1 until something is measured).
    per_row: f32,
    scale: f32,
    row: Pixels,
    /// How many paragraphs were shaped (`set`), for the tests.
    #[cfg(test)]
    pub(super) shapings: usize,
}

impl Heights {
    /// Lines of `chars` characters each, none measured.
    pub(super) fn new(chars: impl IntoIterator<Item = usize>) -> Self {
        let lines = chars.into_iter().map(|chars| Measure { chars, ..Measure::default() }).collect();
        Heights {
            lines,
            shaped: Vec::new(),
            per_row: 80.,
            scale: 1.,
            row: px(0.),
            #[cfg(test)]
            shapings: 0,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.lines.len()
    }

    /// Line `ix`'s height now, if measured since it last changed.
    pub(super) fn get(&self, ix: usize) -> Option<Pixels> {
        self.lines.get(ix)?.now
    }

    /// The heights now of the lines from `ix` on.
    pub(super) fn heights_from(&self, ix: usize) -> impl Iterator<Item = Option<Pixels>> + '_ {
        self.lines.get(ix..).unwrap_or_default().iter().map(|m| m.now)
    }

    /// Line `ix` as shaped now, if it was shaped since it last changed.
    pub(super) fn shaped(&self, ix: usize) -> Option<Rc<Shaped>> {
        self.shaped.iter().find(|(line, _)| *line == ix).map(|(_, s)| s.clone())
    }

    /// Line `ix` was shaped as `shaped`: its height now, kept with the shaping.
    pub(super) fn set(&mut self, ix: usize, shaped: Rc<Shaped>) {
        #[cfg(test)]
        {
            self.shapings += 1;
        }
        if self.measured(ix, shaped.height()) {
            self.shaped.retain(|(line, _)| *line != ix);
            self.shaped.push((ix, shaped));
        }
    }

    /// Line `ix` is `h` tall now; false if there is no such line.
    fn measured(&mut self, ix: usize, h: Pixels) -> bool {
        let Some(m) = self.lines.get_mut(ix) else { return false };
        (m.now, m.last) = (Some(h), Some(h));
        true
    }

    /// Every line's height and shaping is out of date (a restyle, new fonts, another width).
    pub(super) fn forget_all(&mut self) {
        for m in &mut self.lines {
            m.now = None;
        }
        self.shaped.clear();
    }

    /// Lines `range`'s heights and shapings are out of date (new code colours there).
    pub(super) fn forget(&mut self, range: Range<usize>) {
        for m in self.lines.get_mut(range.clone()).unwrap_or_default() {
            m.now = None;
        }
        self.shaped.retain(|(line, _)| !range.contains(line));
    }

    /// Lines `first..=last` became lines of `chars` characters each (an edit).
    pub(super) fn splice(&mut self, first: usize, last: usize, chars: impl IntoIterator<Item = usize>) {
        let last = last.min(self.lines.len().saturating_sub(1));
        if first > last {
            return;
        }
        let before = self.lines.len();
        self.lines.splice(first..=last, chars.into_iter().map(|chars| Measure { chars, ..Measure::default() }));
        let moved = self.lines.len() as isize - before as isize;
        self.shaped.retain_mut(|(line, _)| {
            let after = *line > last;
            if after {
                *line = line.saturating_add_signed(moved);
            }
            after || *line < first
        });
    }

    /// A frame was laid out showing lines `shown`: the shapings of the others go.
    pub(super) fn frame_done(&mut self, shown: Range<usize>) {
        self.shaped.retain(|(line, _)| shown.contains(line));
    }

    /// The height estimated for line `m` (as last measured if it ever was).
    fn estimated(&self, m: &Measure) -> Pixels {
        m.last.unwrap_or_else(|| self.rows(m.chars) * self.scale)
    }

    /// The rows' height a line of `chars` characters wraps into at `per_row`.
    fn rows(&self, chars: usize) -> Pixels {
        self.row * (chars as f32 / self.per_row).ceil().max(1.)
    }

    /// Takes in what was measured, and returns how far the anchor is from the note's top and
    /// the note's height. A line never measured is estimated from its length: characters per
    /// row as the wrapped lines measured show (`per_row_guess` until one is), in rows `row`
    /// tall, scaled as the measured lines are to their own such estimate (headings, pictures).
    /// So the thumb barely changes as the lines are measured.
    pub(super) fn measure(&mut self, top_line: usize, top_offset: Pixels, row: Pixels, per_row_guess: f32) -> (Pixels, Pixels) {
        self.row = row.max(px(1.));
        let (mut chars, mut rows) = (0., 0.);
        for m in &self.lines {
            if let Some(h) = m.last {
                let n = (h / self.row).round();
                // Wrapped (a short line as tall is a heading or has pictures: `scale` takes that).
                if n >= 2. && m.chars as f32 > per_row_guess {
                    // Its last row is half full, on average.
                    chars += m.chars as f32;
                    rows += n - 0.5;
                }
            }
        }
        self.per_row = if rows > 0. { (chars / rows).max(1.) } else { per_row_guess.max(1.) };
        // One more pass: the measured heights, and the rows estimated for the measured lines
        // (for `scale`) and the others, in all and above the anchor's line.
        #[derive(Default, Clone, Copy)]
        struct Sums {
            measured: Pixels,
            measured_rows: Pixels,
            unmeasured_rows: Pixels,
        }
        let (mut above, mut all) = (Sums::default(), Sums::default());
        for (ix, m) in self.lines.iter().enumerate() {
            if ix == top_line {
                above = all;
            }
            let rows = self.rows(m.chars);
            match m.last {
                Some(h) => (all.measured, all.measured_rows) = (all.measured + h, all.measured_rows + rows),
                None => all.unmeasured_rows += rows,
            }
        }
        if top_line >= self.lines.len() {
            above = all;
        }
        self.scale = if all.measured_rows > px(0.) { all.measured / all.measured_rows } else { 1. };
        let height = |s: Sums| s.measured + s.unmeasured_rows * self.scale;
        let (above, total) = (height(above), height(all));
        (above + top_offset, total)
    }

    /// The anchor `y` from the note's top: the line and how far into it.
    pub(super) fn anchor_at(&self, y: Pixels) -> (usize, Pixels) {
        let mut top = px(0.);
        for (ix, m) in self.lines.iter().enumerate() {
            let h = self.estimated(m);
            if y < top + h {
                return (ix, y - top);
            }
            top += h;
        }
        (self.lines.len().saturating_sub(1), y - top)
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

    const ROW: Pixels = px(20.);

    #[test]
    fn a_line_never_measured_is_estimated_by_its_length() {
        let mut h = Heights::new([10, 0, 120, 200]);
        let (at, total) = h.measure(3, px(5.), ROW, 50.);
        assert_eq!(total, ROW * (1. + 1. + 3. + 4.), "50 characters a row, one row at least");
        assert_eq!(at, ROW * 5. + px(5.));
        assert_eq!(h.anchor_at(at), (3, px(5.)), "and back");
        assert_eq!(h.anchor_at(px(0.)), (0, px(0.)));
        // Measured: a wrapped line says how many characters a row takes (120 in 2.5 rows),
        // and the short one twice as tall as its row says the rows are taller.
        h.measured(0, ROW * 2.);
        h.measured(2, ROW * 3.);
        let (_, total) = h.measure(0, px(0.), ROW, 50.);
        // 48 a row; the measured lines are 5 rows for an estimate of 4: 1.25 per row.
        assert_eq!(total, ROW * 2. + ROW * 1.25 + ROW * 3. + ROW * 5. * 1.25);
    }

    /// Line lengths as a note has them: a short title and lines, some paragraphs, then long
    /// paragraphs; and their heights wrapped at 60 characters a row.
    fn note() -> (Vec<usize>, Vec<Pixels>) {
        let mut seed = 7u32;
        let lengths: Vec<usize> = (0..2000)
            .map(|ix| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let r = (seed >> 16) as usize;
                if ix < 40 && ix % 4 != 0 { r % 40 } else { 80 + r % 400 }
            })
            .collect();
        let heights = lengths.iter().map(|&n| ROW * (n as f32 / 60.).ceil().max(1.)).collect();
        (lengths, heights)
    }

    #[test]
    fn the_estimate_barely_moves_as_lines_are_measured() {
        let (lengths, heights) = note();
        let truth: Pixels = heights.iter().copied().sum();
        let mut h = Heights::new(lengths.iter().copied());
        // A screen at a time, from the top, as scrolling measures them; the guess is 20% off.
        let mut worst = 0f32;
        for screen in (0..lengths.len()).step_by(30) {
            for (ix, &height) in heights.iter().enumerate().skip(screen).take(30) {
                h.measured(ix, height);
            }
            let (_, total) = h.measure(screen, px(0.), ROW, 50.);
            worst = worst.max(((total - truth) / truth).abs());
        }
        assert!(worst < 0.03, "the note's height is off by {:.1}% at worst", worst * 100.);
    }

    #[test]
    fn a_dropped_height_is_kept_and_an_edit_moves_them() {
        let mut h = Heights::new([10, 10, 10]);
        h.measured(0, px(10.));
        h.measured(1, px(20.));
        h.measured(2, px(40.));
        // A restyle drops them all; the scrollbar keeps them until they are measured again.
        h.forget_all();
        assert_eq!(h.get(1), None);
        assert_eq!(h.measure(0, px(0.), ROW, 50.).1, px(70.));
        h.measured(0, px(12.));
        h.forget(2..3);
        assert_eq!((h.get(0), h.get(2)), (Some(px(12.)), None));
        assert_eq!(h.measure(0, px(0.), ROW, 50.).1, px(72.));
        // Line 1 split in two short lines: 0, the two new ones (estimated), then the old line 2.
        h.splice(1, 1, [5, 5]);
        assert_eq!(h.len(), 4);
        let (at, total) = h.measure(3, px(0.), ROW, 50.);
        let row = (px(12.) + px(40.)) / (ROW * 2.);
        let near = |a: Pixels, b: Pixels| (a - b).abs() < px(0.01);
        assert!(near(total, px(12.) + ROW * row * 2. + px(40.)), "one row each, scaled as the measured: {total:?}");
        assert!(near(at, total - px(40.)), "{at:?}");
        assert_eq!(h.heights_from(2).collect::<Vec<_>>(), [None, None]);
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
