//! Copied from loom `ui/src/bidi.rs` at loom commit 910048c (MIT, same author), changed:
//! `first_strong_rtl` inlined from loom-proto, tests use nevis's fonts.
//!
//! Caret and hit-testing geometry on gpui's shaped lines, right-to-left included.
//!
//! gpui's own `LineLayout::x_for_index` / `index_for_x` assume glyphs run in byte order, which
//! RTL text breaks, and `TextLayout::position_for_index` ignores alignment. These work on the
//! glyphs as drawn, sorted by x: the Linux shaper (cosmic-text) hands an RTL run's glyphs over
//! in logical order with x decreasing.

use gpui::{LineLayout, Pixels, ShapedGlyph, TextAlign, WrappedLineLayout, px};

/// A glyph as drawn on its row: cluster start byte, left and right x from the row's left edge,
/// and whether it reads right to left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// The cluster's start byte in the line.
    pub index: usize,
    /// Its left edge, from the row's left.
    pub left: Pixels,
    /// Its right edge, from the row's left.
    pub right: Pixels,
    /// It reads right to left.
    pub rtl: bool,
}

/// One drawn row of a line: its cells in visual order and its width.
pub struct Row {
    /// The row's glyphs, left to right on screen.
    pub cells: Vec<Cell>,
    /// The row's width.
    pub width: Pixels,
}

/// Whether `text`'s first strong letter reads right to left (Persian digits and punctuation are
/// weak, so `۱۲ hello` is left to right).
pub fn first_strong_rtl(text: &str) -> bool {
    text.chars().find_map(strong_dir).unwrap_or(false)
}

/// `Some(true)` for a strong right-to-left letter, `Some(false)` for a strong left-to-right one, `None` for a weak or neutral character.
pub fn strong_dir(c: char) -> Option<bool> {
    let u = c as u32;
    // Letters only: Persian/Arabic digits (۱۲۳) and punctuation (، ؟) are weak or neutral in bidi.
    // nevis: the left-to-right mark code lines start with (`markdown::View`) is strong.
    if c == '\u{200E}' {
        Some(false)
    } else if c.is_alphabetic() && matches!(u, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF) {
        Some(true)
    } else if c.is_alphabetic() {
        Some(false)
    } else {
        None
    }
}

/// The cells of a row's glyphs, in visual order, x measured from `row_left`.
/// Direction: the character's own when it is a strong letter; otherwise a glyph is
/// right-to-left when its visual neighbours' byte indices run backwards; a lone neutral takes
/// the paragraph's direction.
fn cells(
    glyphs: &mut [&ShapedGlyph],
    row_left: Pixels,
    row_right: Pixels,
    text: &str,
) -> Vec<Cell> {
    glyphs.sort_by(|a, b| a.position.x.as_f32().total_cmp(&b.position.x.as_f32()));
    let para_rtl = first_strong_rtl(text);
    (0..glyphs.len())
        .map(|k| {
            let g = glyphs[k];
            let right = glyphs.get(k + 1).map_or(row_right, |n| n.position.x);
            let own = text
                .get(g.index..)
                .and_then(|t| t.chars().next())
                .and_then(strong_dir);
            let rtl = own.unwrap_or_else(|| {
                match (
                    k.checked_sub(1).map(|p| glyphs[p].index),
                    glyphs.get(k + 1).map(|n| n.index),
                ) {
                    (Some(prev), _) if prev > g.index => true,
                    (_, Some(next)) if next < g.index => true,
                    (Some(_), _) | (_, Some(_)) => false,
                    (None, None) => para_rtl,
                }
            });
            Cell {
                index: g.index,
                left: g.position.x - row_left,
                right: right - row_left,
                rtl,
            }
        })
        .collect()
}

/// A line's rows as drawn: split at its wrap boundaries (none for a single-row line).
pub fn rows(layout: &LineLayout, wraps: &[gpui::WrapBoundary], text: &str) -> Vec<Row> {
    let mut out = Vec::new();
    let mut current: Vec<&ShapedGlyph> = Vec::new();
    let mut left = px(0.);
    let mut wraps = wraps.iter().peekable();
    for (run_ix, run) in layout.runs.iter().enumerate() {
        for (glyph_ix, g) in run.glyphs.iter().enumerate() {
            if wraps
                .next_if(|w| w.run_ix == run_ix && w.glyph_ix == glyph_ix)
                .is_some()
            {
                out.push(Row {
                    cells: cells(&mut current, left, g.position.x, text),
                    width: g.position.x - left,
                });
                current.clear();
                left = g.position.x;
            }
            current.push(g);
        }
    }
    out.push(Row {
        cells: cells(&mut current, left, layout.width, text),
        width: layout.width - left,
    });
    out
}

/// The rows of one hard line of a wrapped text layout.
pub fn wrapped_rows(line: &WrappedLineLayout, text: &str) -> Vec<Row> {
    rows(&line.unwrapped_layout, &line.wrap_boundaries, text)
}

/// Where a row of `width` starts inside `align_width` under `align`.
pub fn align_offset(align: TextAlign, align_width: Pixels, width: Pixels) -> Pixels {
    match align {
        TextAlign::Left => px(0.),
        TextAlign::Center => (align_width - width) / 2.0,
        TextAlign::Right => align_width - width,
    }
}

/// The byte where the cluster starting at `index` ends: the next cluster's start, or `len`.
fn cluster_end(all: &[usize], index: usize, len: usize) -> usize {
    all.iter()
        .copied()
        .filter(|&i| i > index)
        .min()
        .unwrap_or(len)
}

/// The caret position (byte boundary) nearest to `x` on `row` (x from the row's left).
/// `all` holds every cluster start of the whole line, `len` its length.
pub fn index_for_x_in(row: &Row, all: &[usize], len: usize, x: Pixels) -> usize {
    let (Some(first), Some(last)) = (row.cells.first(), row.cells.last()) else {
        return 0;
    };
    let end = |c: &Cell| cluster_end(all, c.index, len);
    if x < first.left {
        return if first.rtl { end(first) } else { first.index };
    }
    let cell = row.cells.iter().find(|c| x < c.right).unwrap_or(last);
    if x >= last.right {
        return if last.rtl { last.index } else { end(last) };
    }
    let before_mid = x < (cell.left + cell.right) / 2.0;
    // Left half of an LTR glyph is before it; left half of an RTL glyph is after it.
    if before_mid != cell.rtl {
        cell.index
    } else {
        end(cell)
    }
}

/// Every cluster start on the line, sorted.
pub fn cluster_starts(rows: &[Row]) -> Vec<usize> {
    let mut all: Vec<usize> = rows
        .iter()
        .flat_map(|r| r.cells.iter().map(|c| c.index))
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Where the caret before byte `index` goes on a single-row line: the leading edge of the
/// glyph at `index` (its right edge when right to left), or the trailing edge of the last
/// character at the end.
#[cfg(test)]
pub fn caret_x(line: &LineLayout, text: &str, index: usize) -> Pixels {
    let row = rows(line, &[], text).remove(0);
    if index >= text.len() {
        return match row.cells.iter().max_by_key(|c| c.index) {
            Some(c) if c.rtl => c.left,
            Some(c) => c.right,
            None => px(0.),
        };
    }
    match row
        .cells
        .iter()
        .filter(|c| c.index <= index)
        .max_by_key(|c| c.index)
    {
        Some(c) if c.rtl => c.right,
        Some(c) => c.left,
        None => px(0.),
    }
}

/// The byte boundary nearest to `x` on a single-row line.
#[cfg(test)]
pub fn index_for_x(line: &LineLayout, text: &str, x: Pixels) -> usize {
    let rows = rows(line, &[], text);
    let all = cluster_starts(&rows);
    index_for_x_in(&rows[0], &all, text.len(), x)
}

/// The x spans (from the row's left) of the row's glyphs whose cluster lies in `lo..hi`,
/// adjacent ones merged: one span per visual piece of a bidi selection.
pub fn selected_spans(row: &Row, lo: usize, hi: usize) -> Vec<(Pixels, Pixels)> {
    let mut out: Vec<(Pixels, Pixels)> = Vec::new();
    for c in row.cells.iter().filter(|c| c.index >= lo && c.index < hi) {
        match out.last_mut() {
            Some(last) if (last.1 - c.left).abs() < px(0.5) => last.1 = c.right,
            _ => out.push((c.left, c.right)),
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use gpui::{Font, FontFallbacks, FontRun, FontStyle, FontWeight, PlatformTextSystem};
    use gpui_wgpu::CosmicTextSystem;

    #[test]
    fn only_letters_are_strong() {
        assert_eq!(strong_dir('س'), Some(true));
        assert_eq!(strong_dir('a'), Some(false));
        for weak in ['۱', '٣', '،', '؟', '1', ' '] {
            assert_eq!(strong_dir(weak), None, "{weak}");
        }
    }

    /// Lays `text` out with the real Linux shaper: Persian in Vazirmatn, the rest in Onest.
    pub(crate) fn shape(text: &str) -> LineLayout {
        let ts = CosmicTextSystem::new("Vazirmatn");
        let onest: &[u8] = include_bytes!("../fonts/onest.ttf");
        let vazirmatn: &[u8] = include_bytes!("../fonts/Vazirmatn-Regular.ttf");
        ts.add_fonts(vec![onest.into(), vazirmatn.into()]).unwrap();
        let font = |family: &str| Font {
            family: family.to_owned().into(),
            features: Default::default(),
            fallbacks: Some(FontFallbacks::from_fonts(vec!["Vazirmatn".into()])),
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let (sans, fa) = (
            ts.font_id(&font("Onest")).unwrap(),
            ts.font_id(&font("Vazirmatn")).unwrap(),
        );
        let runs: Vec<FontRun> = crate::fonts::by_script(text)
            .into_iter()
            .map(|(len, persian)| FontRun {
                len,
                font_id: if persian { fa } else { sans },
            })
            .collect();
        ts.layout_line(text, px(14.67), &runs)
    }

    fn boundaries(text: &str) -> Vec<usize> {
        text.char_indices()
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect()
    }

    #[test]
    fn ltr_caret_runs_left_to_right() {
        let t = "hello world";
        let l = shape(t);
        let xs: Vec<_> = boundaries(t).iter().map(|&i| caret_x(&l, t, i)).collect();
        assert!(xs.windows(2).all(|w| w[0] < w[1]), "{xs:?}");
        assert_eq!(xs[0], px(0.));
        assert_eq!(*xs.last().unwrap(), l.width);
    }

    #[test]
    fn persian_caret_runs_right_to_left() {
        let t = "سلام دنیا";
        let l = shape(t);
        let xs: Vec<_> = boundaries(t).iter().map(|&i| caret_x(&l, t, i)).collect();
        assert!(xs.windows(2).all(|w| w[0] >= w[1]), "{xs:?}");
        assert!(
            (xs[0] - l.width).abs() < px(0.5),
            "start at the right: {xs:?}"
        );
        assert!(
            xs.last().unwrap().abs() < px(0.5),
            "end at the left: {xs:?}"
        );
    }

    #[test]
    fn click_round_trips_every_boundary() {
        for t in [
            "hello world",
            "سلام دنیا",
            "loom در حالت dark",
            "سلام hello دنیا",
        ] {
            let l = shape(t);
            for i in boundaries(t) {
                let x = caret_x(&l, t, i);
                // Just inside the caret's side of the gap: the same boundary comes back, or
                // one with the same caret position (bidi run edges share an x).
                let back = index_for_x(&l, t, x);
                assert!(
                    (caret_x(&l, t, back) - x).abs() < px(0.5),
                    "{t:?}: {i} at {x:?} came back as {back} at {:?}",
                    caret_x(&l, t, back)
                );
            }
        }
    }

    #[test]
    fn mixed_selection_is_split_visually() {
        // RTL paragraph with an English word: selecting "م h" (the space between) covers the
        // end of the Persian run and the start of the English one, which are far apart.
        let t = "سلام hello دنیا";
        let l = shape(t);
        let rows = rows(&l, &[], t);
        let all_spans = selected_spans(&rows[0], 0, t.len());
        assert_eq!(all_spans.len(), 1, "whole line is one span");
        let lo = "سلا".len();
        let hi = "سلام he".len();
        let spans = selected_spans(&rows[0], lo, hi);
        assert_eq!(spans.len(), 2, "{spans:?}");
    }

    #[test]
    fn clicks_beyond_the_ends() {
        let t = "سلام";
        let l = shape(t);
        assert_eq!(
            index_for_x(&l, t, px(-10.)),
            t.len(),
            "left of RTL text is its end"
        );
        assert_eq!(
            index_for_x(&l, t, l.width + px(10.)),
            0,
            "right of it is its start"
        );
        let t = "abc";
        let l = shape(t);
        assert_eq!(index_for_x(&l, t, px(-10.)), 0);
        assert_eq!(index_for_x(&l, t, l.width + px(10.)), 3);
    }
}

#[cfg(test)]
mod leading_digits {
    /// Every digit of `t` has a glyph. cosmic-text 0.19 dropped the left-to-right span that
    /// opens a right-to-left line (digits before Persian), so "286 سلام" drew as "سلام"; nevis
    /// patches it in `vendor/cosmic-text` (vendor/PATCHES.md).
    fn assert_digits_drawn(t: &str) {
        let l = super::tests::shape(t);
        let drawn: Vec<usize> = l.runs.iter().flat_map(|r| &r.glyphs).map(|g| g.index).collect();
        for (i, c) in t.char_indices().filter(|(_, c)| c.is_numeric()) {
            assert!(drawn.contains(&i), "{t:?}: {c:?} at byte {i} has no glyph");
        }
    }

    #[test]
    fn digits_opening_a_right_to_left_line_are_drawn() {
        assert_digits_drawn("286 سلام");
        assert_digits_drawn("۲۸۶ سلام");
    }

    #[test]
    fn numbered_persian_list_lines_keep_their_numbers() {
        assert_digits_drawn("286. سلام");
        assert_digits_drawn("۲۸۶. سلام دنیا");
        assert_digits_drawn("1. یک\u{a0}۲. دو");
    }

    /// The digits opening a right-to-left line count in its width: the glyphs start at 0 and
    /// end inside it. cosmic-text measured their first word as 0 wide, so "۴۵؛۳" (a go-to-line
    /// entry) drew from -17 px and the one-line input showed half of it (vendor/PATCHES.md).
    #[test]
    fn digits_opening_a_right_to_left_line_are_measured() {
        for t in ["۴۵؛۳", "45؛3", "۲۸۶ سلام", "286. سلام", "۴۵ ؛ ۳", "سلام ۴۵"] {
            let l = super::tests::shape(t);
            let xs: Vec<f32> = l.runs.iter().flat_map(|r| &r.glyphs).map(|g| g.position.x.as_f32()).collect();
            let (min, max) = xs.iter().fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
            assert!(min > -0.01, "{t:?}: a glyph at {min}");
            assert!(max < l.width.as_f32(), "{t:?}: a glyph at {max}, past the width {:?}", l.width);
        }
    }

    #[test]
    fn digits_in_the_middle_of_lines_are_drawn() {
        // Right-to-left paragraph, digits mid-line; left-to-right paragraph with Persian and
        // Arabic-Indic digits mid-line.
        assert_digits_drawn("سلام 286 دنیا");
        assert_digits_drawn("سلام ۲۸۶ دنیا");
        assert_digits_drawn("page ۲۸۶ and ٢٨٦ of 300");
        assert_digits_drawn("hello سلام 286 world");
    }

    /// Onest is one variable file (wght 100-900): bold must shape and draw heavier, not at 400
    /// (vendor/PATCHES.md, "Variable fonts draw the weight asked for").
    #[test]
    fn a_variable_font_draws_bold() {
        use gpui::{Font, FontRun, FontStyle, FontWeight, PlatformTextSystem, px};
        use gpui_wgpu::CosmicTextSystem;

        let ts = CosmicTextSystem::new("Onest");
        let onest: &[u8] = include_bytes!("../fonts/onest.ttf");
        ts.add_fonts(vec![onest.into()]).unwrap();
        let font = |weight| Font {
            family: "Onest".into(),
            features: Default::default(),
            fallbacks: None,
            weight,
            style: FontStyle::Normal,
        };
        let regular = ts.font_id(&font(FontWeight::NORMAL)).unwrap();
        let bold = ts.font_id(&font(FontWeight::BOLD)).unwrap();
        assert_ne!(regular, bold);
        assert_eq!(ts.font_id(&font(FontWeight::BOLD)).unwrap(), bold);
        assert_eq!(ts.font_weight_and_style(bold).unwrap(), (FontWeight::BOLD, FontStyle::Normal));
        assert_eq!(
            ts.font_weight_and_style(regular).unwrap(),
            (FontWeight::NORMAL, FontStyle::Normal)
        );

        let text = "Hello wide world";
        let width = |font_id| {
            let layout = ts.layout_line(text, px(14.67), &[FontRun { len: text.len(), font_id }]);
            assert!(layout.runs.iter().all(|run| run.font_id == font_id));
            layout.width
        };
        assert!(width(bold) > width(regular));

        let ink = |font_id| {
            let params = gpui::RenderGlyphParams {
                font_id,
                glyph_id: ts.glyph_for_char(font_id, 'l').unwrap(),
                font_size: px(32.),
                subpixel_variant: Default::default(),
                scale_factor: 1.,
                is_emoji: false,
                subpixel_rendering: false,
                dilation: 0,
            };
            let bounds = ts.glyph_raster_bounds(&params).unwrap();
            let (_, bytes) = ts.rasterize_glyph(&params, bounds).unwrap();
            bytes.iter().map(|&b| u64::from(b)).sum::<u64>()
        };
        assert!(ink(bold) > ink(regular) * 5 / 4, "{} vs {}", ink(bold), ink(regular));
    }
}

#[cfg(test)]
mod many_spans {
    //! nevis patches cosmic-text to look only at the attribute spans overlapping each word and
    //! shape span (vendor/PATCHES.md, "Long paragraphs with many spans"); before, a 1 MB
    //! paragraph took 20 s to shape.
    use cosmic_text::{
        Attrs, AttrsList, Color, Family, FontSystem, ShapeLine, Shaping, UnderlineStyle, Weight,
        fontdb,
    };
    use std::time::{Duration, Instant};

    fn font_system() -> FontSystem {
        let onest: &[u8] = include_bytes!("../fonts/onest.ttf");
        let vazirmatn: &[u8] = include_bytes!("../fonts/Vazirmatn-Regular.ttf");
        FontSystem::new_with_fonts([
            fontdb::Source::Binary(std::sync::Arc::new(onest.to_vec())),
            fontdb::Source::Binary(std::sync::Arc::new(vazirmatn.to_vec())),
        ])
    }

    /// A stable digest (FNV-1a) of everything shaping produced, font ids left out.
    fn digest(line: &ShapeLine) -> u64 {
        let mut out = String::new();
        for span in &line.spans {
            out += &format!("{:?}{:?}", span.level, span.decoration_spans);
            for word in &span.words {
                out += &format!("|{}", word.blank);
                for g in &word.glyphs {
                    out += &format!(
                        ",{}-{}:{}:{}:{}:{:?}",
                        g.start, g.end, g.glyph_id, g.font_weight.0, g.x_advance, g.color_opt
                    );
                }
            }
        }
        out.bytes()
            .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    }

    /// Bold across a word's middle (the slow path), colour only (the fast path), underline and
    /// strike spans, default gaps, and a Persian run (more than one shape span).
    #[test]
    fn shaping_a_multi_span_paragraph_is_unchanged() {
        let text = "Plain words then bold half-words, colour, underline سلام دنیا struck and done.";
        let base = Attrs::new().family(Family::Name("Onest"));
        let mut attrs = AttrsList::new(&base);
        let at = |s: &str| text.find(s).unwrap();
        attrs.add_span(at("then") + 2..at("bold") + 4, &base.clone().weight(Weight::BOLD));
        attrs.add_span(at("colour")..at("colour") + 6, &base.clone().color(Color::rgb(200, 0, 0)));
        attrs.add_span(at("underline")..at("دنیا"), &base.clone().underline(UnderlineStyle::Single));
        attrs.add_span(at("struck")..at("struck") + 6, &base.clone().strikethrough());

        let line = ShapeLine::new(&mut font_system(), text, &attrs, Shaping::Advanced, 4);
        assert!(line.spans.len() > 1, "the Persian run is a shape span of its own");
        assert!(line.spans.iter().any(|s| !s.decoration_spans.is_empty()));
        // Recorded with the unpatched cosmic-text 0.19.0.
        assert_eq!(digest(&line), EXPECTED);
    }
    const EXPECTED: u64 = 8_309_724_226_424_009_103;

    /// `words` words in Onest, every other one bold, so every word is its own attribute span.
    fn shape_time(words: usize) -> Duration {
        let text = "lorem ipsum dolor sit amet ".repeat(words / 5);
        let base = Attrs::new().family(Family::Name("Onest"));
        let mut attrs = AttrsList::new(&base);
        let mut start = 0;
        for (i, word) in text.split_inclusive(' ').enumerate() {
            if i % 2 == 0 {
                attrs.add_span(start..start + word.len(), &base.clone().weight(Weight::BOLD));
            }
            start += word.len();
        }
        let mut fs = font_system();
        // Warm the word cache, so the timing is the span bookkeeping more than shaping.
        ShapeLine::new(&mut fs, &text, &attrs, Shaping::Advanced, 4);
        // The fastest of five: a busy machine slows single runs, never the best one much.
        (0..5)
            .map(|_| {
                let t = Instant::now();
                ShapeLine::new(&mut fs, &text, &attrs, Shaping::Advanced, 4);
                t.elapsed()
            })
            .min()
            .unwrap_or_default()
    }

    /// Linear in the paragraph's length: four times the words (and spans) takes well under
    /// sixteen times as long. The unpatched code was quadratic here.
    #[test]
    fn a_long_many_span_paragraph_shapes_in_linear_time() {
        let small = shape_time(5_000);
        let large = shape_time(20_000);
        eprintln!("5k words: {small:?}, 20k words: {large:?}");
        assert!(large < small * 8, "5k words: {small:?}, 20k words: {large:?}");
    }
}

#[cfg(test)]
mod wrapping {
    //! nevis assigns each glyph to its row once in GPUI's `LineLayout::wrap` (vendor/PATCHES.md,
    //! "Wrapping in linear time"); before, every row scanned every glyph, and a 1 MB
    //! one-paragraph note took 7.7 s to open.
    use gpui::{PlatformTextSystem, SharedString, TextRun, TextSystem, WindowTextSystem, WrappedLine, px};
    use gpui_wgpu::CosmicTextSystem;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn text_system() -> WindowTextSystem {
        let ts = CosmicTextSystem::new("Vazirmatn");
        let onest: &[u8] = include_bytes!("../fonts/onest.ttf");
        let vazirmatn: &[u8] = include_bytes!("../fonts/Vazirmatn-Regular.ttf");
        ts.add_fonts(vec![onest.into(), vazirmatn.into()]).unwrap();
        WindowTextSystem::new(Arc::new(TextSystem::new(Arc::new(ts))))
    }

    fn runs(text: &str) -> Vec<TextRun> {
        crate::fonts::by_script(text)
            .into_iter()
            .map(|(len, persian)| TextRun {
                len,
                font: crate::fonts::font(
                    if persian { "Vazirmatn" } else { "Onest" }.into(),
                    gpui::FontWeight::NORMAL,
                ),
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            })
            .collect()
    }

    fn shape(ts: &WindowTextSystem, text: &str, wrap: Option<f32>, clamp: Option<usize>) -> WrappedLine {
        ts.shape_text(SharedString::from(text.to_owned()), px(14.67), &runs(text), wrap.map(px), clamp)
            .unwrap()
            .remove(0)
    }

    /// A stable digest (FNV-1a) of the rows: every glyph in drawn order with its run and
    /// position, and the wrap boundaries.
    fn digest(line: &WrappedLine) -> u64 {
        let mut out = format!("{:?}|", line.wrap_boundaries());
        for run in line.runs() {
            out += &format!("[{:?}", run.font_id);
            for g in &run.glyphs {
                out += &format!(",{}:{:?}:{:?}", g.index, g.id, g.position);
            }
        }
        out.bytes()
            .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    }

    const ENGLISH: &str = "The quick brown fox jumps over the lazy dog, then naps in the warm afternoon \
        sun while the river runs on past the old mill and the bridge.";
    const PERSIAN: &str = "امروز صبح زود از خانه بیرون رفتم و در کوچه‌های قدیمی شهر قدم زدم تا به بازار \
        رسیدم و نان تازه خریدم.";
    const MIXED: &str = "در سال ۱۴۰۳ نسخه 2.5 از Nevis را با فونت Vazirmatn نوشتم، و بعد page 42 of \
        the manual را خواندم.";

    /// Every row of English, Persian and mixed-direction paragraphs at several widths (and
    /// clamped to two rows), glyph for glyph, as the unpatched wrap gave them.
    #[test]
    fn wrapped_rows_are_unchanged() {
        let ts = text_system();
        let mut got = Vec::new();
        for text in [ENGLISH, PERSIAN, MIXED] {
            for wrap in [60., 150., 333., 900.] {
                got.push(digest(&shape(&ts, text, Some(wrap), None)));
            }
            got.push(digest(&shape(&ts, text, Some(150.), Some(2))));
        }
        // Recorded with the unpatched wrap. The Persian and mixed paragraphs at 900 px fit on
        // one row (no wrap): those two were recorded again once a line's glyphs came left to
        // right (vendor/PATCHES.md, "Glyphs left to right"); the rest are as recorded first.
        assert_eq!(got, EXPECTED);
    }

    /// Every row's glyphs come left to right, as GPUI's painting and `index_for_x` read them,
    /// in a line that fits as in one that wraps (cosmic-text listed a right-to-left line from
    /// its right end).
    #[test]
    fn glyphs_come_left_to_right() {
        let ts = text_system();
        for text in [ENGLISH, PERSIAN, MIXED, HARAKAT] {
            for wrap in [None, Some(150.)] {
                let line = shape(&ts, text, wrap, None);
                let mut rows = vec![Vec::new()];
                let mut wraps = line.wrap_boundaries().iter().peekable();
                for (run_ix, run) in line.runs().iter().enumerate() {
                    for (glyph_ix, g) in run.glyphs.iter().enumerate() {
                        if wraps.next_if(|w| w.run_ix == run_ix && w.glyph_ix == glyph_ix).is_some() {
                            rows.push(Vec::new());
                        }
                        rows.last_mut().unwrap().push(g.position.x);
                    }
                }
                for row in rows {
                    assert!(row.is_sorted(), "{text:?} at {wrap:?}: {row:?}");
                }
            }
        }
    }
    /// Marks (harakat) drawn offset from their base letters.
    const HARAKAT: &str = "مُحَمَّد و عَلِیّ به مَدرِسه رَفتَند و کِتابِ تازه‌ای خَریدَند.";

    /// Where a byte index is drawn and in which font, in Persian and mixed lines on one row,
    /// whose glyphs are not in byte order: the glyph at that index, as GPUI's helpers assumed
    /// of left-to-right text (they took the first glyph at or after it, the line's left end).
    #[test]
    fn helpers_find_the_glyph_at_an_index_out_of_byte_order() {
        let ts = text_system();
        for text in [PERSIAN, MIXED, HARAKAT, ENGLISH] {
            let layout = ts.layout_line(text, px(14.67), &runs(text), None);
            let glyphs: Vec<(gpui::FontId, &gpui::ShapedGlyph)> =
                layout.runs.iter().flat_map(|r| r.glyphs.iter().map(move |g| (r.font_id, g))).collect();
            for (index, _) in text.char_indices() {
                let Some(&(font, glyph)) = glyphs.iter().filter(|(_, g)| g.index >= index).min_by_key(|(_, g)| g.index) else {
                    assert_eq!(layout.x_for_index(index), layout.width);
                    continue;
                };
                let first = glyphs.iter().find(|(_, g)| g.index == glyph.index).unwrap();
                assert_eq!(layout.x_for_index(index), first.1.position.x, "{text:?} at {index}");
                assert_eq!(layout.font_id_for_index(index), Some(font), "{text:?} at {index}");
            }
            assert_eq!(layout.x_for_index(text.len() + 1), layout.width);
        }
    }

    /// `split_at` puts every glyph before the byte index on the left and the rest on the
    /// right, wherever it lies in a right-to-left line.
    #[test]
    fn split_at_splits_by_index_out_of_byte_order() {
        let ts = text_system();
        for text in [PERSIAN, MIXED, HARAKAT] {
            let layout = ts.layout_line(text, px(14.67), &runs(text), None);
            let total: usize = layout.runs.iter().map(|r| r.glyphs.len()).sum();
            let at = text.char_indices().nth(text.chars().count() / 2).unwrap().0;
            let (left, right) = layout.split_at(at);
            let left: Vec<usize> = left.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| g.index)).collect();
            let right: Vec<usize> = right.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| g.index)).collect();
            assert_eq!(left.len() + right.len(), total, "{text:?}");
            assert!(left.iter().all(|&i| i < at), "{text:?}: {left:?}");
            assert!(right.iter().all(|&i| i + at < text.len()), "{text:?}: {right:?}");
        }
    }

    const EXPECTED: [u64; 15] = [
        13_521_635_816_429_792_155,
        7_530_332_168_993_992_768,
        3_735_948_214_291_971_695,
        2_923_610_736_354_209_028,
        1_392_248_173_009_819_767,
        303_513_613_791_211_807,
        12_046_611_926_559_612_520,
        327_426_396_911_018_652,
        5_238_669_171_113_172_339,
        16_760_688_936_828_324_521,
        14_964_674_213_689_099_727,
        10_767_506_181_530_397_490,
        8_469_420_102_733_958_614,
        9_309_070_721_500_530_974,
        10_889_943_010_905_338_053,
    ];

    /// A wrapped Persian paragraph reads from its first row: the text's first character is
    /// drawn before the first wrap boundary, and the rows start in reading order.
    #[test]
    fn a_wrapped_persian_paragraph_starts_on_the_first_row() {
        let line = shape(&text_system(), PERSIAN, Some(150.), None);
        let starts = line.row_starts();
        assert!(starts.len() > 2, "{starts:?}");
        assert!(starts.windows(2).all(|w| w[0] < w[1]), "{starts:?}");
        let first = line.wrap_boundaries()[0];
        let row0: Vec<usize> = line
            .runs()
            .iter()
            .enumerate()
            .flat_map(|(run_ix, run)| run.glyphs.iter().enumerate().map(move |(glyph_ix, g)| (run_ix, glyph_ix, g.index)))
            .take_while(|&(r, g, _)| (r, g) < (first.run_ix, first.glyph_ix))
            .map(|(_, _, index)| index)
            .collect();
        assert!(row0.contains(&0), "{row0:?}");
        assert!(row0.iter().all(|&index| index < starts[1]), "{row0:?} {starts:?}");
    }

    /// Wrapping only, the fastest of five runs: the unwrapped layout is cached first.
    fn wrap_time(bytes: usize) -> Duration {
        let text = ENGLISH.repeat(bytes / ENGLISH.len());
        let ts = text_system();
        shape(&ts, &text, None, None);
        // The fastest of five: a busy machine slows single runs, never the best one much.
        // Each at its own width: a wrapped layout is cached by its width.
        (0..5)
            .map(|run| {
                let t = Instant::now();
                let line = shape(&ts, &text, Some(900. + run as f32), None);
                let elapsed = t.elapsed();
                assert!(line.wrap_boundaries().len() > 10);
                elapsed
            })
            .min()
            .unwrap_or_default()
    }

    /// Linear in the paragraph's length: four times the text wraps in well under sixteen times
    /// as long. The unpatched wrap was quadratic here.
    #[test]
    fn a_long_paragraph_wraps_in_linear_time() {
        let small = wrap_time(40_000);
        let large = wrap_time(160_000);
        eprintln!("40 KB: {small:?}, 160 KB: {large:?}");
        assert!(large < small * 8, "40 KB: {small:?}, 160 KB: {large:?}");
    }
}

#[cfg(test)]
mod clipped_paint {
    //! nevis paints only the rows of a wrapped line inside the content mask (vendor/PATCHES.md,
    //! "Painting the rows in view"); before, GPUI's `paint_line` walked every glyph of the
    //! paragraph each frame, however little of it showed.
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use gpui::{
        App, AppContext, AsyncApp, Bounds, ContentMask, Context, IntoElement, Render, Scene, SharedString,
        StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window, WindowBounds, WindowHandle, WindowOptions,
        WrappedLine, canvas, point, prelude::*, px, size,
    };

    type Paint = Rc<RefCell<Box<dyn Fn(&mut Window, &mut App)>>>;

    /// The window's root: a canvas painting whatever the test put in `Paint`.
    struct Canvas(Paint);

    impl Render for Canvas {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let paint = self.0.clone();
            canvas(|_, _, _| {}, move |_, _, window, cx| (paint.borrow())(window, cx)).size_full()
        }
    }

    /// Opens a headless 800 by 3000 window with the bundled fonts and runs `test` on it.
    fn with_canvas(test: impl AsyncFnOnce(WindowHandle<Canvas>, Paint, &mut AsyncApp) + 'static) {
        let open = |cx: &mut gpui::App| {
            let onest: &[u8] = include_bytes!("../fonts/onest.ttf");
            let vazirmatn: &[u8] = include_bytes!("../fonts/Vazirmatn-Regular.ttf");
            cx.text_system().add_fonts(vec![onest.into(), vazirmatn.into()]).unwrap();
            let paint: Paint = Rc::new(RefCell::new(Box::new(|_, _| {})));
            let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(3000.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            let shared = paint.clone();
            (cx.open_window(options, |_, cx| cx.new(|_| Canvas(shared))).unwrap(), paint)
        };
        crate::headless(open, async |(window, paint), cx| test(window, paint, cx).await);
    }

    /// Script runs (Onest or Vazirmatn), every second one red, every third underlined and
    /// every fifth struck through, so decorations run across rows and start inside them.
    fn runs(text: &str) -> Vec<TextRun> {
        crate::fonts::by_script(text)
            .into_iter()
            .enumerate()
            .map(|(ix, (len, persian))| TextRun {
                len,
                font: crate::fonts::font(if persian { "Vazirmatn" } else { "Onest" }.into(), gpui::FontWeight::NORMAL),
                color: if ix % 2 == 0 { gpui::black() } else { gpui::red() },
                background_color: None,
                underline: (ix % 3 == 0).then_some(UnderlineStyle { thickness: px(1.), color: None, wavy: ix % 2 == 0 }),
                strikethrough: (ix % 5 == 0).then_some(StrikethroughStyle { thickness: px(1.), color: None }),
            })
            .collect()
    }

    fn shape(window: &Window, text: &str, wrap: f32) -> WrappedLine {
        let text = SharedString::from(text.to_owned());
        window.text_system().shape_text(text.clone(), px(14.67), &runs(&text), Some(px(wrap)), None).unwrap().remove(0)
    }

    /// A stable digest (FNV-1a) of what shows: every glyph sprite and underline whose bounds
    /// meet its content mask, with its colour (sorted: the draw order is not compared).
    fn digest(scene: &Scene) -> u64 {
        let shows = |b: &Bounds<gpui::ScaledPixels>, m: &ContentMask<gpui::ScaledPixels>| b.intersects(&m.bounds);
        let mut seen: Vec<String> = Vec::new();
        seen.extend(scene.monochrome_sprites.iter().filter(|s| shows(&s.bounds, &s.content_mask)).map(|s| format!("m{:?}{:?}", s.bounds, s.color)));
        seen.extend(scene.subpixel_sprites.iter().filter(|s| shows(&s.bounds, &s.content_mask)).map(|s| format!("s{:?}{:?}", s.bounds, s.color)));
        seen.extend(scene.polychrome_sprites.iter().filter(|s| shows(&s.bounds, &s.content_mask)).map(|s| format!("p{:?}", s.bounds)));
        seen.extend(scene.underlines.iter().filter(|u| shows(&u.bounds, &u.content_mask)).map(|u| format!("u{:?}{:?}{:?}", u.bounds, u.color, u.wavy)));
        seen.sort();
        seen.concat().bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    }

    /// Paints `text` wrapped at `wrap`, aligned `align`, from `top`, inside `clip`; returns
    /// the scene's digest and how many glyph sprites show.
    fn painted(window: WindowHandle<Canvas>, paint: &Paint, text: &'static str, align: TextAlign, clip: Bounds<gpui::Pixels>, cx: &mut AsyncApp) -> (u64, usize) {
        *paint.borrow_mut() = Box::new(move |window, cx| {
            let line = shape(window, text, 150.);
            let origin = point(px(20.3), px(13.7));
            let height = line.size(px(22.)).height;
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                line.paint(origin, px(22.), align, Some(Bounds::new(origin, size(px(150.), height))), window, cx).unwrap();
            });
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            (digest(scene), scene.monochrome_sprites.len() + scene.subpixel_sprites.len())
        })
        .unwrap()
    }

    const TEXT: &str = "The quick brown fox jumps over the lazy dog, then naps in the warm sun. \
        امروز صبح زود از خانه بیرون رفتم و در کوچه‌های قدیمی شهر قدم زدم. \
        در سال ۱۴۰۳ نسخه 2.5 از Nevis را با فونت Vazirmatn نوشتم، و بعد page 42 of the manual را خواندم. \
        The quick brown fox jumps over the lazy dog, then naps in the warm sun.";

    /// English, Persian and mixed-direction rows with colours, underlines and strikes, left and
    /// right aligned, under masks showing all of it, none, a few middle rows, from inside a
    /// row, and the last rows: what shows is glyph for glyph what the unpatched paint showed.
    #[test]
    fn what_shows_is_unchanged() {
        with_canvas(async |window, paint, cx| {
            let clips = [
                Bounds::new(point(px(0.), px(0.)), size(px(800.), px(3000.))),
                Bounds::new(point(px(0.), px(2000.)), size(px(800.), px(100.))),
                Bounds::new(point(px(0.), px(100.)), size(px(800.), px(80.))),
                Bounds::new(point(px(60.), px(111.)), size(px(70.), px(37.))),
                Bounds::new(point(px(0.), px(300.)), size(px(800.), px(400.))),
            ];
            let mut got = Vec::new();
            for align in [TextAlign::Left, TextAlign::Right] {
                for clip in clips {
                    got.push(painted(window, &paint, TEXT, align, clip, cx));
                }
            }
            eprintln!("{got:?}");
            assert!(got[0].1 > 200 && got[1].1 == 0 && got[2].1 > 0, "{got:?}");
            // Recorded with the unpatched paint.
            assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), EXPECTED);
        });
    }
    const EXPECTED: [u64; 10] = [
        2_855_630_584_697_276_172,
        14_695_981_039_346_656_037,
        5_683_552_636_274_327_542,
        11_772_990_953_240_076_025,
        6_827_747_742_648_824_298,
        16_553_361_928_205_692_884,
        14_695_981_039_346_656_037,
        6_235_741_550_206_323_482,
        11_307_909_220_004_755_242,
        17_331_581_310_225_606_988,
    ];

    /// A link (red, underlined) inside a Persian line, English or Persian, on one row and
    /// wrapped: every underline lies under red glyphs only, and every red glyph has one under it.
    #[test]
    fn a_link_in_a_persian_line_is_underlined_alone() {
        with_canvas(async |window, paint, cx| {
            let lines: [(&'static str, &'static str, f32); 5] = [
                ("امروز https://example.org را خواندم و بعد رفتم.", "https://example.org", 600.),
                ("سلام پیوند فارسی دنیا و باز هم متن.", "پیوند فارسی", 600.),
                ("این نوشتهٔ مُحَمَّد است و باز هم متن.", "مُحَمَّد", 600.),
                ("امروز صبح زود از خانه https://example.org/a/long/path را خواندم و بعد رفتم.", "https://example.org/a/long/path", 260.),
                ("امروز صبح زود از خانه بیرون رفتم و پیوند فارسی بلند در کوچه را دیدم.", "پیوند فارسی بلند در کوچه", 220.),
            ];
            for (text, link, wrap) in lines {
                let at = text.find(link).unwrap();
                let mut runs = Vec::new();
                for (start, len) in [(0, at), (at, link.len()), (at + link.len(), text.len() - at - link.len())] {
                    for (piece, persian) in crate::fonts::by_script(&text[start..start + len]) {
                        let is_link = start == at;
                        runs.push(TextRun {
                            len: piece,
                            font: crate::fonts::font(if persian { "Vazirmatn" } else { "Onest" }.into(), gpui::FontWeight::NORMAL),
                            color: if is_link { gpui::red() } else { gpui::black() },
                            background_color: None,
                            underline: is_link.then_some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
                            strikethrough: None,
                        });
                    }
                }
                *paint.borrow_mut() = Box::new(move |window, cx| {
                    let shaped = window.text_system().shape_text(text.into(), px(14.67), &runs, Some(px(wrap)), None).unwrap().remove(0);
                    shaped.paint(point(px(10.), px(10.)), px(22.), TextAlign::Right, Some(Bounds::new(point(px(10.), px(10.)), size(px(wrap), px(500.)))), window, cx).unwrap();
                });
                let (glyphs, underlines) = cx
                    .update_window(window.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                        let scene = window.rendered_scene();
                        let red: gpui::Hsla = gpui::red();
                        let glyphs: Vec<(bool, Bounds<gpui::ScaledPixels>)> = scene.monochrome_sprites.iter().map(|s| (s.color == red, s.bounds)).chain(scene.subpixel_sprites.iter().map(|s| (s.color == red, s.bounds))).collect();
                        (glyphs, scene.underlines.iter().map(|u| u.bounds).collect::<Vec<_>>())
                    })
                    .unwrap();
                assert!(!underlines.is_empty(), "{text}: no underline");
                // On one row: rows are 22 px from y 10 (a mark above its letter is still on it).
                let row = |y: f32| ((y - 10.) / 22.).floor();
                let rows = |a: &Bounds<gpui::ScaledPixels>, u: &Bounds<gpui::ScaledPixels>| row(a.origin.y.0 + a.size.height.0 / 2.) == row(u.top().0);
                for u in &underlines {
                    assert!(u.size.width.0 > 0., "{text}: an empty underline {u:?}");
                    for (is_red, g) in &glyphs {
                        let centre = g.origin.x.0 + g.size.width.0 / 2.;
                        let under = rows(g, u) && u.left().0 < centre && centre < u.right().0;
                        assert!(!under || *is_red, "{text}: the underline {u:?} runs under a black glyph {g:?}");
                    }
                }
                for (_, g) in glyphs.iter().filter(|g| g.0) {
                    let centre = g.origin.x.0 + g.size.width.0 / 2.;
                    assert!(underlines.iter().any(|u| rows(g, u) && u.left().0 <= centre && centre <= u.right().0), "{text}: the link's glyph {g:?} has no underline: {underlines:?}");
                }
            }
        });
    }

    /// A background on one word of a Persian line (folder search's mark), on one row and
    /// wrapped: the backgrounds cover that word's glyphs (red) and no other glyph.
    /// GPUI's background walk went through the runs once; with glyphs left to right it lost
    /// the mark in a one-row right-to-left line (vendor/PATCHES.md, "Glyphs left to right").
    #[test]
    fn a_marked_word_in_a_persian_line_has_the_background_alone() {
        with_canvas(async |window, paint, cx| {
            let lines: [(&'static str, &'static str, f32); 3] = [
                ("سلام پیوند فارسی دنیا و باز هم متن.", "پیوند", 600.),
                ("امروز https://example.org را خواندم و بعد رفتم.", "example", 600.),
                ("امروز صبح زود از خانه بیرون رفتم و پیوند فارسی بلند در کوچه را دیدم.", "پیوند", 220.),
            ];
            let mark: gpui::Hsla = gpui::yellow();
            for (text, word, wrap) in lines {
                let at = text.find(word).unwrap();
                let mut runs = Vec::new();
                for (start, len) in [(0, at), (at, word.len()), (at + word.len(), text.len() - at - word.len())] {
                    for (piece, persian) in crate::fonts::by_script(&text[start..start + len]) {
                        let marked = start == at;
                        runs.push(TextRun {
                            len: piece,
                            font: crate::fonts::font(if persian { "Vazirmatn" } else { "Onest" }.into(), gpui::FontWeight::NORMAL),
                            color: if marked { gpui::red() } else { gpui::black() },
                            background_color: marked.then_some(mark),
                            underline: None,
                            strikethrough: None,
                        });
                    }
                }
                *paint.borrow_mut() = Box::new(move |window, cx| {
                    let shaped = window.text_system().shape_text(text.into(), px(14.67), &runs, Some(px(wrap)), None).unwrap().remove(0);
                    let bounds = Some(Bounds::new(point(px(10.), px(10.)), size(px(wrap), px(500.))));
                    shaped.paint_background(point(px(10.), px(10.)), px(22.), TextAlign::Right, bounds, window, cx).unwrap();
                    shaped.paint(point(px(10.), px(10.)), px(22.), TextAlign::Right, bounds, window, cx).unwrap();
                });
                let (glyphs, marks) = cx
                    .update_window(window.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                        let scene = window.rendered_scene();
                        let red: gpui::Hsla = gpui::red();
                        let glyphs: Vec<(bool, Bounds<gpui::ScaledPixels>)> = scene.monochrome_sprites.iter().map(|s| (s.color == red, s.bounds)).chain(scene.subpixel_sprites.iter().map(|s| (s.color == red, s.bounds))).collect();
                        let marks = scene.quads.iter().filter(|q| q.background.as_solid() == Some(mark)).map(|q| q.bounds).collect::<Vec<_>>();
                        (glyphs, marks)
                    })
                    .unwrap();
                assert!(!marks.is_empty(), "{text}: no background");
                let on = |g: &Bounds<gpui::ScaledPixels>, m: &Bounds<gpui::ScaledPixels>| {
                    let (x, y) = (g.origin.x.0 + g.size.width.0 / 2., g.origin.y.0 + g.size.height.0 / 2.);
                    m.left().0 < x && x < m.right().0 && m.top().0 <= y && y <= m.bottom().0
                };
                for m in &marks {
                    assert!(m.size.width.0 > 0., "{text}: an empty background {m:?}");
                    for (is_red, g) in &glyphs {
                        assert!(!on(g, m) || *is_red, "{text}: the background {m:?} runs under an unmarked glyph {g:?}");
                    }
                }
                for (_, g) in glyphs.iter().filter(|g| g.0) {
                    assert!(marks.iter().any(|m| on(g, m)), "{text}: the marked glyph {g:?} has no background: {marks:?}");
                }
            }
        });
    }

    /// Painting the same three rows, the fastest of fifteen: from a paragraph four times as long
    /// it takes under twice as long (the unpatched paint walked every glyph: four times as
    /// long). The fastest run and a 2x margin keep a loaded machine from failing it.
    #[test]
    fn three_rows_paint_in_the_same_time_from_any_paragraph() {
        with_canvas(async |window, paint, cx| {
            let time = |text: String, cx: &mut AsyncApp| -> Duration {
                let took = Rc::new(RefCell::new(Vec::new()));
                let into = took.clone();
                *paint.borrow_mut() = Box::new(move |window, cx| {
                    let line = shape(window, &text, 300.);
                    let clip = Bounds::new(point(px(0.), px(600.)), size(px(800.), px(66.)));
                    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                        let started = Instant::now();
                        line.paint(point(px(0.), px(0.)), px(22.), TextAlign::Left, None, window, cx).unwrap();
                        into.borrow_mut().push(started.elapsed());
                    });
                });
                for _ in 0..15 {
                    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
                }
                took.borrow().iter().copied().min().unwrap_or_default()
            };
            let small = time(TEXT.repeat(40), cx);
            let large = time(TEXT.repeat(160), cx);
            eprintln!("40 paragraphs' worth: {small:?}, 160: {large:?}");
            assert!(large < small * 2, "40: {small:?}, 160: {large:?}");
        });
    }
}

#[cfg(test)]
mod truncation {
    //! A one-line truncating box keeps the text's logical start (or end, truncating from the
    //! start), cut at a grapheme boundary where the shaped text with the ellipsis still fits,
    //! and puts the ellipsis on the cut side: the left of a right-to-left line's end
    //! (vendor/PATCHES.md, "Truncating right-to-left text"). Asked for by loom: a Persian
    //! sidebar title showed the ellipsis between words, with a cut word at the far left.
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        AppContext, Bounds, Context, IntoElement, ParentElement, Render, SharedString, Styled, StyledText, TextLayout,
        Window, WindowBounds, WindowOptions, div, point, px, size,
    };
    use unicode_segmentation::UnicodeSegmentation;

    const ROW: f32 = 24.;

    /// One truncating box: its title, its width and whether it truncates from the start.
    #[derive(Clone, Copy)]
    struct Case {
        title: &'static str,
        width: f32,
        start: bool,
    }

    fn end(title: &'static str, width: f32) -> Case {
        Case { title, width, start: false }
    }

    /// One box per case, a row each, in Onest falling back to Vazirmatn (as a host's UI font
    /// does); `layouts` gets each text element's layout.
    struct Titles {
        cases: Vec<Case>,
        layouts: Rc<RefCell<Vec<TextLayout>>>,
    }

    impl Render for Titles {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut layouts = self.layouts.borrow_mut();
            layouts.clear();
            div().flex().flex_col().children(self.cases.iter().map(|case| {
                let text = StyledText::new(case.title);
                layouts.push(text.layout().clone());
                let row = div()
                    .h(px(ROW))
                    .w(px(case.width))
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font(crate::fonts::font("Onest".into(), gpui::FontWeight::NORMAL))
                    .text_size(px(14.));
                let row = if case.start { row.text_ellipsis_start() } else { row.text_ellipsis() };
                div().flex().child(row.child(text))
            }))
        }
    }

    /// What a box shows.
    struct Shown {
        text: String,
        /// Its glyphs as (byte index, x), left to right.
        glyphs: Vec<(usize, f32)>,
        /// The left and right edges of the glyph sprites drawn in its row.
        sprites: (f32, f32),
        /// The kept text with one more grapheme of the title and the ellipsis, shaped as the
        /// box shapes it: how wide it is.
        longer: f32,
    }

    /// Truncating drops these before an ellipsis at the end.
    fn dropped(c: char) -> bool {
        c.is_whitespace() || c.is_ascii_punctuation() || matches!(c, '،' | '؛' | '؟')
    }

    /// The title with one more grapheme kept than in `text`, and the ellipsis.
    fn one_more(case: Case, text: &str) -> String {
        if case.start {
            let kept = text.strip_prefix('…').unwrap_or(text).len();
            let cut = case.title.len() - kept;
            let more = case.title[..cut].graphemes(true).next_back().map_or(0, str::len);
            format!("…{}", &case.title[cut - more..])
        } else {
            let kept = text.strip_suffix('…').unwrap_or(text).len();
            let rest = case.title[kept..].trim_start_matches(dropped);
            let next = case.title.len() - rest.len() + rest.graphemes(true).next().map_or(0, str::len);
            format!("{}…", &case.title[..next])
        }
    }

    fn shown(cases: Vec<Case>) -> Vec<Shown> {
        let out = Rc::new(RefCell::new(Vec::new()));
        let into = out.clone();
        let open = move |cx: &mut gpui::App| {
            let onest: &[u8] = include_bytes!("../fonts/onest.ttf");
            cx.text_system().add_fonts(vec![onest.into()]).unwrap();
            crate::fonts::load(cx);
            let height = ROW * cases.len() as f32 + 10.;
            let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(600.), px(height)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            let layouts = Rc::new(RefCell::new(Vec::new()));
            let view = Titles { cases: cases.clone(), layouts: layouts.clone() };
            (cx.open_window(options, |_, cx| cx.new(|_| view)).unwrap(), layouts, cases)
        };
        crate::headless(open, async move |(window, layouts, cases), cx| {
            let sprites = cx
                .update_window(window.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                    let scene = window.rendered_scene();
                    let scale = window.scale_factor();
                    let mut rows = vec![(f32::MAX, f32::MIN); cases.len()];
                    for b in scene.monochrome_sprites.iter().map(|s| s.bounds).chain(scene.subpixel_sprites.iter().map(|s| s.bounds)) {
                        let row = ((b.origin.y.0 + b.size.height.0 / 2.) / scale / ROW) as usize;
                        let (l, r) = &mut rows[row];
                        (*l, *r) = (l.min(b.left().0 / scale), r.max(b.right().0 / scale));
                    }
                    rows
                })
                .unwrap();
            let layouts = layouts.borrow().clone();
            for ((case, layout), sprites) in cases.into_iter().zip(layouts).zip(sprites) {
                let mut glyphs: Vec<(usize, f32)> = layout.line_layouts()[0]
                    .unwrapped_layout
                    .runs
                    .iter()
                    .flat_map(|r| &r.glyphs)
                    .map(|g| (g.index, g.position.x.as_f32()))
                    .collect();
                glyphs.sort_by(|a, b| a.1.total_cmp(&b.1));
                let text = layout.text();
                let longer = SharedString::from(one_more(case, &text));
                let run = gpui::TextRun {
                    len: longer.len(),
                    font: crate::fonts::font("Onest".into(), gpui::FontWeight::NORMAL),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let longer = cx
                    .update_window(window.into(), |_, window, _| window.text_system().shape_line(longer, px(14.), &[run], None).width.as_f32())
                    .unwrap();
                into.borrow_mut().push(Shown { text, glyphs, sprites, longer });
            }
        });
        out.take()
    }

    /// The box shows a grapheme-cut part of the title with the ellipsis on the cut side, drawn
    /// inside the box, and one more grapheme would not fit. Returns the ellipsis's glyph x.
    fn assert_truncated(case: Case, shown: &Shown) -> f32 {
        let Shown { text, glyphs, sprites, longer } = shown;
        let at = format!("{text:?} at {}", case.width);
        let (kept, cut, ellipsis) = if case.start {
            let kept = text.strip_prefix('…').unwrap_or_else(|| panic!("{at}: no ellipsis at the start"));
            assert!(case.title.ends_with(kept), "{at}: does not keep the end of {:?}", case.title);
            (kept, case.title.len() - kept.len(), 0)
        } else {
            let kept = text.strip_suffix('…').unwrap_or_else(|| panic!("{at}: no ellipsis at the end"));
            assert!(case.title.starts_with(kept), "{at}: does not keep the start of {:?}", case.title);
            assert!(!kept.ends_with(dropped), "{at}: a space or punctuation before the ellipsis");
            (kept, kept.len(), kept.len())
        };
        assert!(!kept.is_empty(), "{at}: nothing kept");
        assert!(case.title.grapheme_indices(true).any(|(i, _)| i == cut), "{at}: cuts a grapheme");
        assert!(sprites.0 >= -0.5 && sprites.1 <= case.width + 0.5, "{at}: glyphs drawn over {sprites:?}");
        assert!(*longer > case.width, "{at}: one more grapheme fits too ({longer} px)");
        glyphs.iter().find(|g| g.0 == ellipsis).unwrap_or_else(|| panic!("{at}: no ellipsis glyph")).1
    }

    /// Asserts each case truncated, its ellipsis left (`left`) or right of every other glyph.
    fn assert_all(cases: Vec<Case>, left: bool) -> Vec<String> {
        let shown = shown(cases.clone());
        for (case, shown) in cases.into_iter().zip(&shown) {
            let x = assert_truncated(case, shown);
            let ellipsis = if case.start { 0 } else { shown.text.len() - '…'.len_utf8() };
            let others = shown.glyphs.iter().filter(|g| g.0 != ellipsis);
            let outside = others.clone().all(|g| if left { g.1 > x } else { g.1 < x });
            assert!(outside, "{:?} at {}: the ellipsis is not at the {}: {:?}", shown.text, case.width, if left { "left" } else { "right" }, shown.glyphs);
        }
        shown.into_iter().map(|s| s.text).collect()
    }

    const PERSIAN: &str = "بررسی مستندات و رفع اشکال‌های نسخهٔ تازه";

    #[test]
    fn a_persian_title_ends_in_an_ellipsis_at_its_left() {
        assert_all([90., 120., 150., 200.].map(|w| end(PERSIAN, w)).to_vec(), true);
    }

    /// Digits inside a right-to-left line run left to right in it; the ellipsis still ends
    /// the line at its left.
    #[test]
    fn a_persian_title_with_digits_ends_in_an_ellipsis_at_its_left() {
        let title = "گزارش ۱۴۰۳ و 2025 برای بررسی مستندات تازه";
        assert_all([70., 95., 120., 160., 200.].map(|w| end(title, w)).to_vec(), true);
    }

    /// Every width from 30 to 200 px (it fits whole at 208): never a cut grapheme, a space or
    /// Persian punctuation ("،", "؛", "؟") before the ellipsis, never the ellipsis inside the
    /// line, and always as much as fits.
    #[test]
    fn a_persian_title_truncates_well_at_every_width() {
        let title = "بررسی، مستندات؛ و رفع اشکال‌ها؟ بله";
        let cases: Vec<Case> = (30..200).step_by(2).map(|w| end(title, w as f32)).collect();
        let texts = assert_all(cases, true);
        assert!(texts.iter().any(|t| t.starts_with("بررسی…")), "{texts:?}");
    }

    /// Truncated from the start, a Persian title keeps its end and the ellipsis goes at its
    /// right, where the line starts.
    #[test]
    fn a_persian_title_truncated_from_the_start_has_the_ellipsis_at_its_right() {
        assert_all([90., 150.].map(|width| Case { title: PERSIAN, width, start: true }).to_vec(), false);
    }

    /// "Fix:" makes it a left-to-right paragraph (UAX #9: its first strong letter is Latin), so
    /// the ellipsis after the cut Persian words resolves to the paragraph's direction and ends
    /// the line at its right.
    #[test]
    fn a_mixed_title_in_a_left_to_right_line_ends_in_an_ellipsis_at_its_right() {
        let title = "Fix: بررسی مستندات و رفع اشکال‌های نسخهٔ تازه";
        assert_all([90., 130., 180.].map(|w| end(title, w)).to_vec(), false);
    }

    /// A box narrower than the ellipsis shows nothing rather than an ellipsis past its edges.
    #[test]
    fn a_persian_title_in_a_box_narrower_than_the_ellipsis_shows_nothing() {
        let shown = shown(vec![end(PERSIAN, 5.), Case { title: PERSIAN, width: 5., start: true }]);
        for s in shown {
            assert_eq!(s.text, "");
        }
    }

    #[test]
    fn an_english_title_ends_in_an_ellipsis_at_its_right() {
        let title = "Review the documents and fix the findings";
        // Recorded before right-to-left lines were measured shaped: left-to-right is unchanged.
        let expected = ["Review the…", "Review the docu…", "Review the documen…", "Review the documents and fi…"];
        let texts = assert_all([90., 120., 150., 200.].map(|w| end(title, w)).to_vec(), false);
        assert_eq!(texts, expected);
        // Narrower than the ellipsis: still the ellipsis alone, as before.
        assert_eq!(shown(vec![end(title, 5.)])[0].text, "…");
    }
}
