//! Copied from loom `ui/src/lines.rs` at loom commit 910048c (MIT, same author); nevis uses it
//! one paragraph at a time.
//!
//! The composer's text as drawn: hard lines (split at '\n'), each wrapped into rows and
//! aligned by its own direction (first strong character, as Pango does). Byte offsets are
//! into the whole text; points are relative to the text's top-left corner.

use gpui::{Bounds, Pixels, Point, TextAlign, WrappedLineLayout, point, px};

use crate::bidi::{self, Row};

/// One hard line, wrapped into rows.
pub struct Para {
    /// Its start byte in the text.
    pub start: usize,
    /// Its length in bytes.
    pub len: usize,
    /// Left or right, by its first strong letter.
    pub align: TextAlign,
    /// Its rows, top to bottom.
    pub rows: Vec<Row>,
    /// Where each row starts, from the line's start.
    row_starts: Vec<usize>,
    /// Every cluster start on the line.
    all: Vec<usize>,
    /// For each row, whether it was broken inside a word (no space before the next row: a
    /// long URL), so its end is a place of its own, after its last letter.
    mid_word: Vec<bool>,
}

/// What a point on the text hits ([`Lines::index_and_side_at`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The caret boundary nearest to the point.
    pub index: usize,
    /// The start byte of the glyph (cluster) under the point; `None` beside a row's glyphs,
    /// above or below the text.
    pub glyph: Option<usize>,
    /// Past the end of a row broken inside a word (a long URL): the offset after its last
    /// letter. `index` is before that letter, as the row's end and the next row's start are
    /// one offset; a caret placed here is drawn with [`Lines::caret_at_row_end`].
    pub row_end: Option<usize>,
}

/// A text's hard lines, laid out to a width.
pub struct Lines {
    /// Its lines.
    pub paras: Vec<Para>,
    /// The width wrapped to.
    pub width: Pixels,
    /// Each row's height.
    pub line_height: Pixels,
    /// Every glyph's start byte and box, by byte: gathered the first time
    /// [`Lines::character_bounds`] is asked, then kept with the shaping.
    glyphs: std::cell::OnceCell<Vec<(usize, Bounds<Pixels>)>>,
}

/// The hard lines of `text` with their start bytes.
pub fn split(text: &str) -> Vec<(usize, &str)> {
    let mut start = 0;
    text.split('\n')
        .map(|line| {
            let s = start;
            start += line.len() + 1;
            (s, line)
        })
        .collect()
}

/// Right for a line whose first strong letter reads right to left, else left.
pub fn line_align(line: &str) -> TextAlign {
    if bidi::first_strong_rtl(line) {
        TextAlign::Right
    } else {
        TextAlign::Left
    }
}

impl Lines {
    /// `layouts`: one per hard line of `text`, in order (gpui's `shape_text` output).
    pub fn new<'a>(
        text: &str,
        layouts: impl IntoIterator<Item = &'a WrappedLineLayout>,
        width: Pixels,
        line_height: Pixels,
    ) -> Self {
        let paras = split(text)
            .into_iter()
            .zip(layouts)
            .map(|((start, line), layout)| {
                let rows = bidi::wrapped_rows(layout, line);
                let row_starts = rows
                    .iter()
                    .enumerate()
                    .map(|(r, row)| {
                        if r == 0 {
                            0
                        } else {
                            row.cells
                                .iter()
                                .map(|c| c.index)
                                .min()
                                .unwrap_or(line.len())
                        }
                    })
                    .collect();
                let row_starts: Vec<usize> = row_starts;
                let mid_word = (0..rows.len())
                    .map(|r| {
                        row_starts.get(r + 1).is_some_and(|&next| {
                            line.get(..next).and_then(|before| before.chars().next_back()).is_some_and(|c| !c.is_whitespace())
                        })
                    })
                    .collect();
                Para {
                    start,
                    len: line.len(),
                    align: line_align(line),
                    all: bidi::cluster_starts(&rows),
                    rows,
                    row_starts,
                    mid_word,
                }
            })
            .collect();
        Self {
            paras,
            width,
            line_height,
            glyphs: std::cell::OnceCell::new(),
        }
    }

    /// All the rows.
    pub fn row_count(&self) -> usize {
        self.paras.iter().map(|p| p.rows.len()).sum()
    }

    fn para_of(&self, index: usize) -> usize {
        self.paras
            .iter()
            .rposition(|p| p.start <= index)
            .unwrap_or(0)
    }

    /// (line, row in it, row's top y).
    fn locate(&self, index: usize) -> (usize, usize, Pixels) {
        let p = self.para_of(index);
        let local = index - self.paras[p].start;
        let r = self.paras[p]
            .row_starts
            .iter()
            .rposition(|&s| s <= local)
            .unwrap_or(0);
        let above: usize = self.paras[..p].iter().map(|p| p.rows.len()).sum();
        (p, r, self.line_height * (above + r) as f32)
    }

    fn row_left(&self, para: &Para, row: &Row) -> Pixels {
        bidi::align_offset(para.align, self.width, row.width)
    }

    /// The caret before byte `index`: its x, and the top of its row.
    pub fn caret(&self, index: usize) -> Point<Pixels> {
        let (p, r, y) = self.locate(index);
        let para = &self.paras[p];
        let row = &para.rows[r];
        let local = index - para.start;
        let row_end = para.row_starts.get(r + 1).copied().unwrap_or(para.len);
        let x = if local >= row_end {
            // nevis: at the paragraph's end the caret sits at the end of its direction (Pango's
            // strong cursor), even after a run of the other direction ("note سلام|").
            if para.align == TextAlign::Right { px(0.) } else { row.width }
        } else {
            match row
                .cells
                .iter()
                .filter(|c| c.index <= local)
                .max_by_key(|c| c.index)
            {
                Some(c) if c.rtl => c.right,
                Some(c) => c.left,
                None => px(0.),
            }
        };
        // An empty row sits at its alignment edge.
        let x = if row.cells.is_empty() && para.align == TextAlign::Right {
            row.width
        } else {
            x
        };
        point(self.row_left(para, row) + x, y)
    }

    /// The caret at byte `index` drawn at the end of the row before it, where `index` starts a
    /// row that a word was broken across ([`Hit::row_end`]); elsewhere as [`Lines::caret`].
    pub fn caret_at_row_end(&self, index: usize) -> Point<Pixels> {
        let (p, r, y) = self.locate(index);
        let para = &self.paras[p];
        let starts_row = r > 0 && para.row_starts[r] == index - para.start;
        match para.rows.get(r.wrapping_sub(1)) {
            Some(prev) if starts_row && para.mid_word[r - 1] => {
                // The row's end in reading order, as `caret` puts a paragraph's end.
                let x = if para.align == TextAlign::Right { px(0.) } else { prev.width };
                point(self.row_left(para, prev) + x, y - self.line_height)
            }
            _ => self.caret(index),
        }
    }

    /// The start and end of the wrapped row holding byte `index` (the end is the next row's
    /// start).
    pub fn row_range(&self, index: usize) -> (usize, usize) {
        let (p, r, _) = self.locate(index);
        let para = &self.paras[p];
        let end = para.row_starts.get(r + 1).copied().unwrap_or(para.len);
        (para.start + para.row_starts[r], para.start + end)
    }

    /// The byte boundary nearest to `p`, clamped to the text. Past the end of a wrapped row
    /// (not its paragraph's last) it is the row's last cluster start: the row's end and the
    /// next row's start are one byte offset, and a caret there draws on the next row.
    pub fn index_at(&self, p: Point<Pixels>) -> usize {
        self.index_and_side_at(p).index
    }

    /// What `p` hits: the boundary nearest to it (as [`Lines::index_at`]) and the glyph under
    /// it. `index == glyph` when `p` is on the glyph's near half in reading order (its left half
    /// left to right, its right half right to left); on the far half, `index` is past it.
    pub fn index_and_side_at(&self, p: Point<Pixels>) -> Hit {
        let mut row_ix = (p.y / self.line_height).max(0.) as usize;
        let inside = p.y >= px(0.) && p.y < self.line_height * self.row_count() as f32;
        let last = self.paras.len().saturating_sub(1);
        for (ix, para) in self.paras.iter().enumerate() {
            if row_ix < para.rows.len() || ix == last {
                let r = row_ix.min(para.rows.len().saturating_sub(1));
                let Some(row) = para.rows.get(r) else { break };
                let x = p.x - self.row_left(para, row);
                let mut local = bidi::index_for_x_in(row, &para.all, para.len, x);
                let mut row_end = None;
                if let Some(&next) = para.row_starts.get(r + 1)
                    && local >= next
                {
                    let start = para.row_starts[r];
                    let before = para.all.partition_point(|&c| c < next);
                    local = para.all[..before].last().copied().filter(|&c| c >= start).unwrap_or(start);
                    row_end = para.mid_word[r].then_some(para.start + next);
                }
                let glyph = row
                    .cells
                    .iter()
                    .find(|c| inside && x >= c.left && x < c.right)
                    .map(|c| para.start + c.index);
                return Hit { index: para.start + local, glyph, row_end };
            }
            row_ix -= para.rows.len();
        }
        Hit { index: 0, glyph: None, row_end: None }
    }

    /// The boundary on the row above (`-1`) or below (`1`) nearest to the caret's x; past the
    /// first or last row, the text's start or end.
    pub fn vertical(&self, index: usize, dir: i32, text_len: usize) -> usize {
        self.vertical_x(index, dir, self.caret(index).x, text_len)
    }

    /// The boundary on the row above (`-1`) or below (`1`) from `index`, nearest to `x` (the
    /// goal column kept across short rows); past the first or last row, the text's start or end.
    pub fn vertical_x(&self, index: usize, dir: i32, x: Pixels, text_len: usize) -> usize {
        let y = self.caret(index).y + self.line_height * (0.5 + dir as f32);
        if y < px(0.) {
            0
        } else if y >= self.line_height * self.row_count() as f32 {
            text_len
        } else {
            self.index_at(point(x, y))
        }
    }

    /// A byte range's box as drawn, from the text's top-left corner, for a screen reader's
    /// character places ([`crate::a11y::TextRuns::with_bounds`]): around the glyphs that start
    /// in it, right-to-left ones where they are drawn; where none does (a line break, a
    /// character inside a ligature, an empty range), a zero-width box at its caret. The glyphs
    /// are gathered on the first call and kept (change `paras` before it, not after).
    pub fn character_bounds(&self) -> impl Fn(std::ops::Range<usize>) -> Bounds<Pixels> + '_ {
        let glyphs = self.glyphs.get_or_init(|| {
            let mut glyphs = Vec::new();
            let mut y = px(0.);
            for para in &self.paras {
                for row in &para.rows {
                    let left = self.row_left(para, row);
                    glyphs.extend(row.cells.iter().map(|c| {
                        (para.start + c.index, Bounds::from_corners(point(left + c.left, y), point(left + c.right, y + self.line_height)))
                    }));
                    y += self.line_height;
                }
            }
            glyphs.sort_by_key(|(index, _)| *index);
            glyphs
        });
        move |range| {
            let first = glyphs.partition_point(|(index, _)| *index < range.start);
            glyphs[first..]
                .iter()
                .take_while(|(index, _)| *index < range.end)
                .map(|(_, b)| *b)
                .reduce(|all, b| all.union(&b))
                .unwrap_or_else(|| Bounds::new(self.caret(range.start), gpui::size(px(0.), self.line_height)))
        }
    }

    /// Selection rectangles for bytes `lo..hi`: one per visual piece of each row.
    pub fn spans(&self, lo: usize, hi: usize) -> Vec<Bounds<Pixels>> {
        let mut out = Vec::new();
        let mut y = px(0.);
        for para in &self.paras {
            for row in &para.rows {
                if hi > para.start && lo <= para.start + para.len {
                    let left = self.row_left(para, row);
                    let (a, b) = (lo.saturating_sub(para.start), hi - para.start.min(hi));
                    for (x0, x1) in bidi::selected_spans(row, a, b) {
                        out.push(Bounds::from_corners(
                            point(left + x0, y),
                            point(left + x1, y + self.line_height),
                        ));
                    }
                }
                y += self.line_height;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::WrapBoundary;
    use std::sync::Arc;

    const LH: Pixels = px(20.);
    const W: Pixels = px(400.);

    fn unwrapped(line: &str) -> WrappedLineLayout {
        WrappedLineLayout {
            unwrapped_layout: Arc::new(crate::bidi::tests::shape(line)),
            wrap_boundaries: Default::default(),
            wrap_width: None,
        }
    }

    fn lines(text: &str) -> (Vec<WrappedLineLayout>, Lines) {
        let layouts: Vec<_> = split(text).iter().map(|(_, l)| unwrapped(l)).collect();
        let lines = Lines::new(text, &layouts, W, LH);
        (layouts, lines)
    }

    const MIXED: &str = "hello world\nسلام دنیا\n\nlast";

    #[test]
    fn splits_lines_with_their_own_direction() {
        assert_eq!(
            split(MIXED),
            [(0, "hello world"), (12, "سلام دنیا"), (30, ""), (31, "last")]
        );
        let (_, l) = lines(MIXED);
        assert_eq!(l.row_count(), 4);
        let aligns: Vec<_> = l.paras.iter().map(|p| p.align).collect();
        assert_eq!(
            aligns,
            [
                TextAlign::Left,
                TextAlign::Right,
                TextAlign::Left,
                TextAlign::Left
            ]
        );
        // The Persian line starts at the right edge, on the second row.
        let c = l.caret(12);
        assert!((c.x - W).abs() < px(0.5), "{c:?}");
        assert_eq!(c.y, LH);
        // An English line starts at the left.
        assert_eq!(l.caret(31), point(px(0.), LH * 3.));
    }

    #[test]
    fn clicks_land_on_their_line() {
        let (_, l) = lines(MIXED);
        assert_eq!(l.index_at(point(px(-5.), px(5.))), 0);
        assert_eq!(
            l.index_at(point(px(-5.), LH * 1.5)),
            12 + "سلام دنیا".len(),
            "left of RTL = end"
        );
        assert_eq!(
            l.index_at(point(W + px(5.), LH * 1.5)),
            12,
            "right of RTL = start"
        );
        assert_eq!(l.index_at(point(px(50.), LH * 2.5)), 30, "empty line");
        assert_eq!(
            l.index_at(point(px(500.), LH * 9.)),
            MIXED.len(),
            "below the text"
        );
        for i in [0, 5, 11, 12, 20, 30, 31, 33, MIXED.len()] {
            let c = l.caret(i);
            assert_eq!(l.index_at(point(c.x, c.y + LH / 2.)), i, "round trip {i}");
        }
    }

    #[test]
    fn up_and_down_keep_the_x() {
        let t = "abcdef\nabcdef\nabc";
        let (_, l) = lines(t);
        assert_eq!(
            l.vertical(9, 1, t.len()),
            16,
            "c|d on line 2 -> line 3 at the same x"
        );
        assert_eq!(l.vertical(9, -1, t.len()), 2);
        assert_eq!(
            l.vertical(2, -1, t.len()),
            0,
            "up from the first row: start"
        );
        assert_eq!(
            l.vertical(15, 1, t.len()),
            t.len(),
            "down from the last row: end"
        );
        assert_eq!(
            l.vertical(6, 1, t.len()),
            13,
            "line end to the next line's end"
        );
        // From an RTL line down to an LTR one: the caret's screen x is kept, so the start of
        // the Persian line (right edge) goes to the end of the English one.
        let t = "سلام\nabc";
        let (_, l) = lines(t);
        assert_eq!(l.vertical(0, 1, t.len()), t.len());
    }

    #[test]
    fn wrapped_rows() {
        // "hello world" wrapped before "world" (glyph 6): two rows, the second starting at 0.
        let mut layout = unwrapped("hello world");
        layout.wrap_boundaries = vec![WrapBoundary {
            run_ix: 0,
            glyph_ix: 6,
        }]
        .into();
        let l = Lines::new("hello world", [&layout], W, LH);
        assert_eq!(l.row_count(), 2);
        assert_eq!(l.caret(6), point(px(0.), LH));
        assert_eq!(l.index_at(point(px(1.), LH * 1.5)), 6);
        // Past the first row's end: before its last character (the space), still on row 1.
        assert_eq!(l.index_at(point(W, LH * 0.5)), 5);
        assert_eq!(l.caret(5).y, px(0.));
        // Past the last row's end: the paragraph's end.
        assert_eq!(l.index_at(point(W, LH * 1.5)), 11);
        assert!(l.vertical(8, -1, 11) < 6, "up from row 2 lands on row 1");
        assert_eq!(l.spans(0, 11).len(), 2);
        // The first glyph of row 2 is boxed on row 2, at its left.
        let w = l.character_bounds()(6..7);
        assert_eq!((w.left(), w.top()), (px(0.), LH));
        // A row broken at a space has no end of its own.
        assert_eq!(l.index_and_side_at(point(W, LH * 0.5)).row_end, None);
    }

    #[test]
    fn a_click_past_a_url_broken_mid_word_lands_after_its_last_letter() {
        let url = "https://example.com/a/very/long/path";
        let mut layout = unwrapped(url);
        layout.wrap_boundaries = vec![WrapBoundary { run_ix: 0, glyph_ix: 20 }].into();
        let l = Lines::new(url, [&layout], W, LH);
        assert_eq!(l.row_count(), 2);
        let hit = l.index_and_side_at(point(W, LH * 0.5));
        assert_eq!(hit.row_end, Some(20), "after the '/' that ends row 1");
        assert_eq!(hit.index, 19, "index_at is unchanged: before it");
        // Drawn at row 1's end, right of its last letter; the same offset typed to is row 2's start.
        let end = l.caret_at_row_end(20);
        assert_eq!(end.y, px(0.));
        assert!(end.x > l.caret(19).x, "{end:?} after {:?}", l.caret(19));
        assert_eq!(l.caret(20), point(px(0.), LH));
        // Elsewhere it is the caret.
        assert_eq!(l.caret_at_row_end(5), l.caret(5));
        assert_eq!(l.index_and_side_at(point(W, LH * 1.5)).row_end, None, "the last row: the paragraph's end");
    }

    #[test]
    fn character_boxes_sit_where_drawn() {
        let (_, l) = lines(MIXED);
        let bounds = l.character_bounds();
        assert!(l.glyphs.get().is_some(), "the glyphs kept for the next frame's runs");
        let h = bounds(0..1);
        assert_eq!((h.left(), h.top(), h.size.height), (px(0.), px(0.), LH));
        assert!(h.size.width > px(0.));
        // Each English letter is right of the one before.
        assert!(bounds(1..2).left() >= h.right() - px(0.5));
        // The line break: no glyph, a zero-width box at the line's end.
        let end = bounds(11..12);
        assert_eq!((end.size.width, end.left()), (px(0.), l.caret(11).x));
        // The Persian line's first letter is drawn at the right edge, its second left of it.
        let first = bounds(12..14);
        assert!((first.right() - W).abs() < px(0.5), "{first:?}");
        assert_eq!(first.top(), LH);
        assert!(bounds(14..16).right() <= first.left() + px(0.5));
        // An empty line: its caret.
        assert_eq!(bounds(30..30), Bounds::new(l.caret(30), gpui::size(px(0.), LH)));
    }

    #[test]
    fn a_hit_says_which_glyph_and_which_half() {
        let (_, l) = lines("foo. سلام");
        let dot = (l.caret(3).x, l.caret(4).x);
        let quarter = (dot.1 - dot.0) / 4.;
        // The near half of "." puts the caret before it, the far half after; both hit ".".
        assert_eq!(l.index_and_side_at(point(dot.0 + quarter, LH / 2.)), Hit { index: 3, glyph: Some(3), row_end: None });
        assert_eq!(l.index_and_side_at(point(dot.1 - quarter, LH / 2.)), Hit { index: 4, glyph: Some(3), row_end: None });
        // The far half of the last "o": past it, on the "o".
        let o_end = l.caret(3).x;
        assert_eq!(l.index_and_side_at(point(o_end - px(0.5), LH / 2.)), Hit { index: 3, glyph: Some(2), row_end: None });
        // A Persian letter's near half is its right one.
        let sin = "foo. ".len();
        let right = l.caret(sin).x;
        assert_eq!(l.index_and_side_at(point(right - px(1.), LH / 2.)), Hit { index: sin, glyph: Some(sin), row_end: None });
        // Beside the glyphs, above and below the text: no glyph.
        assert_eq!(l.index_and_side_at(point(px(-5.), LH / 2.)).glyph, None);
        assert_eq!(l.index_and_side_at(point(px(5.), -LH)).glyph, None);
        assert_eq!(l.index_and_side_at(point(px(5.), LH * 3.)).glyph, None);
    }

    #[test]
    fn selection_across_lines() {
        let (_, l) = lines(MIXED);
        let s = l.spans(6, 16);
        assert_eq!(s.len(), 2, "{s:?}");
        assert_eq!(s[1].top(), LH);
        assert!(
            (s[1].right() - W).abs() < px(0.5),
            "the Persian part hugs the right edge"
        );
    }
}
