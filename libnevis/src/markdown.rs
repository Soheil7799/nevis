//! Live Preview of a Markdown note, worked out by `nevis_core::style` (the parser GTK nevis
//! uses): each kind's character ranges in the whole note, the markup hidden away from the lines
//! being edited (`style::hidden`) and the code fences shrunk (`style::fences`); and one
//! paragraph as drawn, cut from them, with its offset mapping. Also what Live Preview draws
//! (`blocks.rs` draws it): marks over the text, whole blocks, pictures under their lines and the
//! panels behind quotes, callouts and code.

use std::ops::{Range, RangeInclusive};

use nevis_core::style::{self, Block, KINDS, Kind, Mark, Spans};

/// A set of kinds: bit `1 << kind as usize`, and `CLEAR`.
pub type Kinds = u32;

/// Not a kind: text drawn over (a bullet's "-", a checkbox's "[ ]"), so drawn unseen.
pub const CLEAR: Kinds = 1 << 31;

/// A panel behind a block (GTK nevis's `render::Look`): a callout's box (its kind), a bar down a
/// quote's side, a code block's box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Panel {
    /// A callout's box, of this kind.
    Callout(&'static str),
    /// A bar down a quote's side.
    Quote,
    /// A code block's box.
    Code,
}

/// `kinds` includes `kind`.
pub fn has(kinds: Kinds, kind: Kind) -> bool {
    kinds & (1 << kind as usize) != 0
}

/// A note's styling, as parsed from one version of its text and moved along by later edits.
pub struct Styling {
    /// Character ranges by kind, in `Kind` order, sorted and apart (as `Spans::of`).
    kinds: Vec<Vec<Range<usize>>>,
    /// What Live Preview hides, and the hidden fence lines (with their ends): character
    /// ranges, sorted and apart.
    hidden: Vec<Range<usize>>,
    fences: Vec<Range<usize>>,
    /// What is drawn away from the lines being edited (`style::drawn`, `style::blocks` and
    /// `style::pictures`, each line with its pictures), and the panels behind blocks (whatever is
    /// edited): character ranges, sorted by their start.
    pub marks: Vec<(Range<usize>, Mark)>,
    /// Blocks drawn in place of their lines, by character range.
    pub blocks: Vec<(Range<usize>, Block)>,
    /// Table rows: each row's range and its cells' ranges.
    pub rows: Vec<(Range<usize>, Vec<Range<usize>>)>,
    /// The panels behind blocks.
    pub panels: Vec<(Range<usize>, Panel)>,
    /// The lines being edited when `hidden` was worked out.
    pub editing: RangeInclusive<usize>,
    live: bool,
    /// The text parsed and its spans, to work `hidden` out again for other lines (only while
    /// the editor's text is still `version`).
    text: String,
    spans: Spans,
    /// The editor's text version this was parsed from.
    pub version: u64,
}

impl Styling {
    /// Parses `text`, the editor's `version`: markup hidden (when `live`) except on the lines
    /// `editing`.
    pub fn parse(text: String, editing: RangeInclusive<usize>, live: bool, version: u64) -> Self {
        let spans = style::spans(&text);
        let mut styled = Styling {
            kinds: style::ALL
                .iter()
                .map(|&kind| spans.of(kind).to_vec())
                .collect(),
            hidden: Vec::new(),
            fences: Vec::new(),
            marks: Vec::new(),
            blocks: Vec::new(),
            rows: Vec::new(),
            panels: Vec::new(),
            editing: editing.clone(),
            live,
            text,
            spans,
            version,
        };
        if live {
            styled.panels = panels(&styled.text, &styled.spans);
        }
        styled.rehide(editing);
        styled
    }

    /// What is hidden while the lines `editing` are edited (the text must still be the one
    /// parsed). Returns the character ranges drawn differently now (hidden or shown, drawn or
    /// written), so only their lines need shaping again.
    pub fn rehide(&mut self, editing: RangeInclusive<usize>) -> Vec<Range<usize>> {
        self.editing = editing.clone();
        if !self.live {
            return Vec::new();
        }
        let hidden = merged(style::hidden(&self.text, &self.spans, editing.clone()));
        let fences = merged(style::fences(&self.text, &self.spans, editing.clone()));
        let marks = style::drawn(&self.text, &self.spans, editing.clone());
        let blocks = style::blocks(&self.text, &self.spans, editing.clone());
        let rows = style::pictures(&self.text, &self.spans, editing);
        let mut changed = Vec::new();
        differ(&mut changed, self.hidden.iter(), hidden.iter());
        differ(&mut changed, self.fences.iter(), fences.iter());
        differ(&mut changed, self.marks.iter().map(|(r, _)| r), marks.iter().map(|(r, _)| r));
        differ(&mut changed, self.blocks.iter().map(|(r, _)| r), blocks.iter().map(|(r, _)| r));
        differ(&mut changed, self.rows.iter().map(|(r, _)| r), rows.iter().map(|(r, _)| r));
        (self.hidden, self.fences) = (hidden, fences);
        (self.marks, self.blocks, self.rows) = (marks, blocks, rows);
        changed
    }

    /// Moves every range along an edit: `removed` characters at `at` replaced by `added`.
    /// Until the next parse, typed text takes the look of what it was typed into.
    pub fn edited(&mut self, at: usize, removed: usize, added: usize) {
        let moved = |p: usize, end: bool| {
            if p < at || (end && p == at) {
                p
            } else if p >= at + removed {
                p + added - removed
            } else if end {
                at
            } else {
                at + added
            }
        };
        for ranges in self
            .kinds
            .iter_mut()
            .chain([&mut self.hidden, &mut self.fences])
        {
            for r in ranges.iter_mut() {
                *r = moved(r.start, false)..moved(r.end, true);
            }
            ranges.retain(|r| r.start < r.end);
        }
        let moved = |r: &Range<usize>| moved(r.start, false)..moved(r.end, true);
        // A callout's title stands at an empty range; anything else emptied is gone.
        self.marks.retain_mut(|(r, mark)| {
            *r = moved(r);
            r.start < r.end || (r.start == r.end && matches!(mark, Mark::Title(..)))
        });
        for (r, _) in &mut self.blocks {
            *r = moved(r);
        }
        self.blocks.retain(|(r, _)| r.start < r.end);
        for (r, pictures) in &mut self.rows {
            *r = moved(r);
            pictures.iter_mut().for_each(|p| *p = moved(p));
            pictures.retain(|p| p.start < p.end);
        }
        self.rows.retain(|(r, pictures)| r.start < r.end && !pictures.is_empty());
        for (r, _) in &mut self.panels {
            *r = moved(r);
        }
        self.panels.retain(|(r, _)| r.start < r.end);
    }

    /// The drawn block whose lines hold character `offset`.
    pub fn block_at(&self, offset: usize) -> Option<&(Range<usize>, Block)> {
        let after = self.blocks.partition_point(|(r, _)| r.end < offset);
        self.blocks.get(after).filter(|(r, _)| r.start <= offset)
    }

    /// The pictures drawn under the line starting at character `first`.
    pub fn row_at(&self, first: usize) -> Option<&[Range<usize>]> {
        let at = self.rows.partition_point(|(r, _)| r.start < first);
        self.rows.get(at).filter(|(r, _)| r.start == first).map(|(_, p)| &p[..])
    }

    /// The marks drawn in the character range `span`.
    pub fn marks_in(&self, span: Range<usize>) -> impl Iterator<Item = &(Range<usize>, Mark)> {
        let from = self.marks.partition_point(|(r, _)| r.end < span.start);
        self.marks[from..].iter().take_while(move |(r, _)| r.start <= span.end)
    }

    /// The span of one of `kinds` holding character `offset`.
    pub fn span_at(&self, kinds: &[Kind], offset: usize) -> Option<Range<usize>> {
        kinds.iter().find_map(|&kind| {
            let ranges = &self.kinds[kind as usize];
            let after = ranges.partition_point(|r| r.end <= offset);
            ranges.get(after).filter(|r| r.start <= offset).cloned()
        })
    }

    /// What is hidden of the characters `span` (markup, fence lines), cut to it: sorted and
    /// apart. The rendered view copies the text without it.
    pub fn hidden_in(&self, span: Range<usize>) -> Vec<Range<usize>> {
        merged(
            overlapping(&self.hidden, span.clone())
                .chain(overlapping(&self.fences, span.clone()))
                .map(|r| r.start.max(span.start)..r.end.min(span.end))
                .collect(),
        )
    }

    /// The character ranges of `kinds` inside `span` (characters of the note), cut to it.
    pub fn kinds_in(&self, kinds: &[Kind], span: Range<usize>) -> Vec<Range<usize>> {
        kinds
            .iter()
            .flat_map(|&kind| overlapping(&self.kinds[kind as usize], span.clone()))
            .map(|r| r.start.max(span.start)..r.end.min(span.end))
            .collect()
    }

    /// Paragraph `line` (without its '\n'), starting at character `first` of the note, as drawn:
    /// of a formula drawn over its source, only as many characters as `keep` says for its LaTeX
    /// (so the line closes up round the drawing, as GTK nevis's `squeeze_formulas`).
    pub fn view(&self, line: &str, first: usize, keep: &dyn Fn(&str) -> usize) -> View {
        let n = line.chars().count();
        let end = first + n;
        let mut kinds = vec![0 as Kinds; n];
        for (k, ranges) in self.kinds.iter().enumerate() {
            for r in overlapping(ranges, first..end) {
                for m in &mut kinds[r.start.max(first) - first..r.end.min(end) - first] {
                    *m |= 1 << k;
                }
            }
        }
        let mut cut = vec![false; n];
        for r in overlapping(&self.hidden, first..end) {
            cut[r.start.max(first) - first..r.end.min(end) - first].fill(true);
        }
        // Under a drawing the text stays, unseen (a title's line is hidden instead).
        for (r, mark) in self.marks_in(first..end) {
            let (lo, hi) = (r.start.max(first) - first, r.end.min(end) - first);
            let clear = match mark {
                Mark::Title(..) => continue,
                Mark::Math(latex) => {
                    let kept = r.start.saturating_add(keep(latex).max(1)).clamp(first, end) - first;
                    if kept < hi {
                        cut[kept.max(lo)..hi].fill(true);
                    }
                    lo..kept.max(lo)
                }
                _ => lo..hi,
            };
            for k in &mut kinds[clear] {
                *k |= CLEAR;
            }
        }
        let fence = n > 0
            && overlapping(&self.fences, first..end).any(|r| r.start <= first && r.end >= end);
        // Code reads left to right whatever it holds, as GTK nevis's code tag: a left-to-right
        // mark first (none on a hidden fence line, which shows nothing).
        let code = !fence && kinds.first().is_some_and(|&k| has(k, Kind::CodeBlock));
        let mut view = View {
            text: String::with_capacity(line.len() + 3),
            runs: Vec::new(),
            heading: 0,
            fence,
            hidden: Vec::new(),
            lead: 0,
        };
        if code {
            view.text.push(LRM);
            view.lead = LRM.len_utf8();
            view.runs.push((view.lead, 1 << Kind::CodeBlock as usize));
        }
        let headings = [Kind::H1, Kind::H2, Kind::H3, Kind::H4, Kind::H5, Kind::H6];
        for (i, ((byte, c), &kinds)) in line.char_indices().zip(&kinds).enumerate() {
            if view.heading == 0
                && let Some(level) = headings.iter().position(|&h| has(kinds, h))
            {
                view.heading = level as u8 + 1;
            }
            if cut[i] {
                match view.hidden.last_mut() {
                    Some(h) if h.end == byte => h.end += c.len_utf8(),
                    _ => view.hidden.push(byte..byte + c.len_utf8()),
                }
                continue;
            }
            view.text.push(c);
            match view.runs.last_mut() {
                Some((len, k)) if *k == kinds => *len += c.len_utf8(),
                _ => view.runs.push((c.len_utf8(), kinds)),
            }
        }
        view
    }
}

/// The ranges of `sorted` (sorted and apart) that overlap `span`.
fn overlapping(sorted: &[Range<usize>], span: Range<usize>) -> impl Iterator<Item = &Range<usize>> {
    sorted[sorted.partition_point(|r| r.end <= span.start)..]
        .iter()
        .take_while(move |r| r.start < span.end)
}

/// Pushes onto `changed` the ranges in only one of `old` and `new`.
fn differ<'a>(changed: &mut Vec<Range<usize>>, old: impl Iterator<Item = &'a Range<usize>>, new: impl Iterator<Item = &'a Range<usize>>) {
    let old: std::collections::HashSet<&Range<usize>> = old.collect();
    let new: std::collections::HashSet<&Range<usize>> = new.collect();
    changed.extend(old.symmetric_difference(&new).map(|r| (*r).clone()));
}

/// `ranges` sorted, with overlapping or touching ones joined.
fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// A paragraph's text as drawn, with its source offsets.
#[derive(Debug, PartialEq)]
pub struct View {
    /// The text drawn.
    pub text: String,
    /// (byte length, kinds), covering `text`.
    pub runs: Vec<(usize, Kinds)>,
    /// 0 for a paragraph, 1..=6 for a heading.
    pub heading: u8,
    /// A code fence's line, hidden whole: drawn with (nearly) no height.
    pub fence: bool,
    /// Source byte ranges left out of `text`, sorted.
    hidden: Vec<Range<usize>>,
    /// Bytes put before the source in `text` (a left-to-right mark).
    lead: usize,
}

const LRM: char = '\u{200E}';

impl View {
    /// A paragraph as written, unstyled.
    pub fn plain(line: &str) -> Self {
        View {
            text: line.to_owned(),
            runs: vec![(line.len(), 0)],
            heading: 0,
            fence: false,
            hidden: Vec::new(),
            lead: 0,
        }
    }

    /// The drawn offset of source byte `src` (inside hidden markup: where it was cut).
    pub fn to_view(&self, src: usize) -> usize {
        let mut cut = 0;
        for h in &self.hidden {
            if src <= h.start {
                break;
            }
            cut += src.min(h.end) - h.start;
        }
        src - cut + self.lead
    }

    /// The source byte of drawn offset `view` (at a cut: after the hidden markup).
    pub fn to_source(&self, view: usize) -> usize {
        let mut src = view.saturating_sub(self.lead);
        for h in &self.hidden {
            if h.start <= src {
                src += h.len();
            } else {
                break;
            }
        }
        src
    }

    /// The drawn byte ranges of the runs with `kind`, each stretch joined.
    pub fn stretches(&self, kind: Kind) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        let mut at = 0;
        for &(len, kinds) in &self.runs {
            if has(kinds, kind) {
                match out.last_mut() {
                    Some(r) if r.end == at => r.end += len,
                    _ => out.push(at..at + len),
                }
            }
            at += len;
        }
        out
    }
}

const _: () = assert!(KINDS < Kinds::BITS as usize);

/// The panels behind `text`'s blocks (as GTK nevis's `Styler::update_panels`): a box behind each
/// callout, a bar beside each quote, and a box behind each code block's code (its fence lines
/// outside it). Sorted by their start.
fn panels(text: &str, spans: &Spans) -> Vec<(Range<usize>, Panel)> {
    let fences = style::fences(text, spans, crate::blocks::NOWHERE);
    let mut out: Vec<(Range<usize>, Panel)> = style::panels(text, spans)
        .into_iter()
        .map(|(range, kind)| (range, kind.map_or(Panel::Quote, Panel::Callout)))
        .collect();
    for block in spans.of(Kind::CodeBlock) {
        let mut block = block.clone();
        if let Some(open) = fences.iter().find(|f| f.start == block.start) {
            block.start = open.end;
        }
        if let Some(close) = fences.iter().find(|f| f.start > block.start && f.start <= block.end) {
            block.end = close.start.saturating_sub(1);
        }
        if block.start < block.end {
            out.push((block, Panel::Code));
        }
    }
    out.sort_by_key(|(r, _)| r.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text`'s paragraph `line` as drawn, with the lines `editing` being edited.
    fn view_of(text: &str, line: usize, editing: RangeInclusive<usize>) -> View {
        let styled = Styling::parse(text.to_owned(), editing, true, 0);
        let first: usize = text
            .split('\n')
            .take(line)
            .map(|l| l.chars().count() + 1)
            .sum();
        styled.view(text.split('\n').nth(line).unwrap(), first, &|_| usize::MAX)
    }

    const NOTE: &str =
        "# Hi **سلام** there\nplain *it* and `code` and [link](https://x.org) #tag ==mark==\n";

    #[test]
    fn the_rendered_view_hides_markup_on_every_line() {
        let styled = Styling::parse(NOTE.to_owned(), crate::blocks::NOWHERE, true, 0);
        let chars: Vec<char> = NOTE.chars().collect();
        let shown = |span: Range<usize>| {
            let mut out = String::new();
            let mut at = span.start;
            for r in styled.hidden_in(span.clone()) {
                out.extend(&chars[at..r.start]);
                at = r.end;
            }
            out.extend(&chars[at..span.end]);
            out
        };
        assert_eq!(shown(0..chars.len()), "Hi سلام there\nplain it and code and link #tag mark\n");
        // Cut to the span asked for.
        assert_eq!(shown(5..15), "سلام t");
    }

    #[test]
    fn hides_markup_off_the_lines_being_edited() {
        let v = view_of(NOTE, 0, 1..=1);
        assert_eq!(v.text, "Hi سلام there");
        assert_eq!(v.heading, 1);
        let bold = v.stretches(Kind::Strong);
        assert_eq!(&v.text[bold[0].clone()], "سلام");
        // Round trips outside the markup; a cut maps after the hidden markup.
        for src in [2, 5, 7 + "سلام".len()] {
            let back = v.to_source(v.to_view(src));
            assert!(back >= src, "{src} -> {back}");
        }
        assert_eq!(v.to_source(0), 2);
        assert_eq!(v.to_view(2), 0);
        assert_eq!(v.to_view(v.to_source(3)), 3);

        let v = view_of(NOTE, 1, 0..=0);
        assert_eq!(v.text, "plain it and code and link #tag mark");
        let text = |kind| {
            v.stretches(kind)
                .iter()
                .map(|r| v.text[r.clone()].to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(text(Kind::Emphasis), ["it"]);
        assert_eq!(text(Kind::Code), ["code"]);
        assert_eq!(text(Kind::LinkText), ["link"]);
        assert_eq!(text(Kind::Tag), ["#tag"]);
        assert_eq!(text(Kind::Highlight), ["mark"]);
    }

    #[test]
    fn the_lines_being_edited_show_their_markup() {
        let v = view_of(NOTE, 0, 0..=0);
        assert_eq!(v.text, "# Hi **سلام** there");
        assert_eq!(v.to_view(5), 5);
        assert_eq!(v.to_source(5), 5);
        // A selection over both lines shows both.
        let line = NOTE.split('\n').nth(1).unwrap();
        assert_eq!(view_of(NOTE, 1, 0..=1).text, line);
        assert_eq!(view_of("**\n", 0, 5..=5).text, "**");
        assert_eq!(view_of("#no heading\n", 0, 5..=5).heading, 0);
        assert_eq!(view_of("####### seven\n", 0, 5..=5).heading, 0);
    }

    #[test]
    fn a_code_block_being_edited_shows_whole() {
        let note = "```rust\nlet a = 1;\n```\nafter\n";
        assert!(view_of(note, 0, 4..=4).fence);
        assert_eq!(view_of(note, 0, 4..=4).text, "");
        // The caret inside the block: its fences show, as written (after the left-to-right mark).
        let v = view_of(note, 0, 1..=1);
        assert!(!v.fence);
        assert_eq!(v.text, "\u{200E}```rust");
    }

    #[test]
    fn edits_move_the_styling_along() {
        let note = "a **b** c\n";
        let mut styled = Styling::parse(note.to_owned(), 5..=5, true, 0);
        // "xy" typed into the bold word: bold, the markup still hidden around it.
        styled.edited(4, 0, 2);
        let v = styled.view("a **bxy** c", 0, &|_| usize::MAX);
        assert_eq!(v.text, "a bxy c");
        assert_eq!(&v.text[v.stretches(Kind::Strong)[0].clone()], "bxy");
        // The whole bold word deleted: nothing left of it.
        styled.edited(2, 7, 0);
        assert_eq!(styled.view("a  c", 0, &|_| usize::MAX).text, "a  c");
        assert_eq!(styled.span_at(&[Kind::Strong], 2), None);
    }

    #[test]
    fn front_matter_stays_as_written() {
        let note = "---\ntitle: **x**\n---\nbody **b**\n";
        let v = view_of(note, 1, 9..=9);
        assert_eq!(v.text, "title: **x**");
        assert!(
            v.runs
                .iter()
                .all(|&(_, kinds)| has(kinds, Kind::Frontmatter))
        );
        assert_eq!(view_of(note, 3, 9..=9).text, "body b");
    }

    #[test]
    fn drawn_marks_leave_their_text_unseen_and_code_reads_left_to_right() {
        let note = "- [ ] کار\n\n```\nسلام\n```\n\n| a |\n|---|\n\nend\n";
        // The task's "- " hidden; its "[ ]" there (the caret goes through it), but unseen.
        let v = view_of(note, 0, 10..=10);
        assert_eq!(v.text, "[ ] کار");
        assert_eq!(v.runs[0].0, 3);
        assert_ne!(v.runs[0].1 & CLEAR, 0);
        assert!(v.runs[1..].iter().all(|&(_, k)| k & CLEAR == 0));
        // Edited, it shows as written, nothing drawn over it.
        let v = view_of(note, 0, 0..=0);
        assert_eq!(v.text, "- [ ] کار");
        assert!(v.runs.iter().all(|&(_, k)| k & CLEAR == 0));
        // A code line starts with a left-to-right mark, which offsets map past.
        let v = view_of(note, 3, 10..=10);
        assert_eq!(v.text, "\u{200E}سلام");
        assert!(!crate::bidi::first_strong_rtl(&v.text));
        assert_eq!((v.to_view(0), v.to_source(3), v.to_source(0)), (3, 0, 0));
        assert_eq!(v.to_source(v.to_view(2)), 2);
    }

    #[test]
    fn drawn_blocks_go_while_edited_and_move_with_edits() {
        let note = "a\n\n| a |\n|---|\n| 1 |\n\nb\n";
        let table = note.find('|').unwrap();
        let styled = Styling::parse(note.to_owned(), 0..=0, true, 0);
        let (range, block) = styled.block_at(table + 6).cloned().unwrap();
        assert_eq!((range.start, block), (table, Block::Table));
        assert!(styled.block_at(0).is_none());
        // The caret on any of its lines: drawn no more.
        for line in 2..=4 {
            assert!(Styling::parse(note.to_owned(), line..=line, true, 0).blocks.is_empty());
        }
        // Text typed above it moves it along until the next parse.
        let mut styled = styled;
        styled.edited(0, 0, 3);
        assert_eq!(styled.block_at(table + 3).unwrap().0.start, table + 3);
        // A callout's title stays at its empty range.
        let mut styled = Styling::parse("> [!tip] Hi\n> body\n\nx\n".to_owned(), 3..=3, true, 0);
        styled.edited(0, 0, 1);
        assert!(matches!(&styled.marks[..], [(r, Mark::Title(..))] if r.is_empty()));
    }

    #[test]
    fn plain_text_is_one_run() {
        let v = View::plain("**not** styled");
        assert_eq!(v.text, "**not** styled");
        assert_eq!(v.runs, [(14, 0)]);
        assert_eq!(v.to_source(3), 3);
    }

    #[test]
    fn caret_and_clicks_through_hidden_markup_in_a_persian_paragraph() {
        use gpui::{TextAlign, WrappedLineLayout, point, px};
        let note = "سلام **دنیا** و [پیوند](https://x.org) آخر\n";
        let line = note.trim_end();
        let v = view_of(note, 0, 5..=5);
        assert_eq!(v.text, "سلام دنیا و پیوند آخر");
        let layout = WrappedLineLayout {
            unwrapped_layout: std::sync::Arc::new(crate::bidi::tests::shape(&v.text)),
            wrap_boundaries: Default::default(),
            wrap_width: None,
        };
        let lines = crate::lines::Lines::new(&v.text, [&layout], px(1000.), px(20.));
        assert_eq!(lines.paras[0].align, TextAlign::Right);
        let boundaries: Vec<usize> = line
            .char_indices()
            .map(|(i, _)| i)
            .chain([line.len()])
            .collect();
        // In logical order the caret runs right to left, standing still over hidden markup.
        let xs: Vec<_> = boundaries
            .iter()
            .map(|&src| lines.caret(v.to_view(src)).x)
            .collect();
        assert!(xs.windows(2).all(|w| w[0] >= w[1]), "{xs:?}");
        assert!(xs[0] > xs[xs.len() - 1]);
        // A click where the caret is lands on a source offset drawn at the same place.
        for &src in &boundaries {
            let at = lines.caret(v.to_view(src));
            let back = v.to_source(lines.index_at(point(at.x, px(5.))));
            assert!(back <= line.len() && line.is_char_boundary(back));
            let x = lines.caret(v.to_view(back)).x;
            assert!((x - at.x).abs() < px(0.5), "{src} came back as {back}");
        }
        // Past hidden markup a click lands after it: the bold word's start, not its "**".
        let start = "سلام ".len();
        assert_eq!(v.to_source(v.to_view(start)), start + 2);
    }
}
