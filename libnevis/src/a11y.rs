//! A text view's text as AccessKit text runs, for screen readers.
//!
//! AccessKit gives an assistive client a field's text, caret and selection only when the
//! field's node has `Role::TextRun` children: the AT-SPI adapter then offers the Text
//! interface (Orca reads what was typed, the caret's line and word, the selection), the macOS
//! and UIA adapters their own. Without runs a screen reader cannot read the text.
//!
//! `TextRuns` builds them: one run per line (keeping its line break; a line longer than 255
//! characters continues over several), a character being a grapheme cluster (or, for a cluster
//! longer than AccessKit's 255 bytes, each of its `char`s), word starts as
//! `words.rs` finds words (Unicode word segments holding a letter or digit, so a Persian word
//! with a zero-width non-joiner is one word), and a right-to-left line's runs marked so. Build
//! them in `render` only while `Window::is_a11y_active`, and hand them to the view's element
//! with `a11y_synthetic_children`; the element needs an id and a text role:
//!
//! ```no_run
//! use gpui::{Window, div, prelude::*};
//! use libnevis::a11y::TextRuns;
//!
//! fn field(text: &str, caret: usize, window: &Window) -> impl IntoElement {
//!     let runs = window.is_a11y_active().then(|| TextRuns::new(text, Some((caret, caret))));
//!     div()
//!         .id("field")
//!         .role(gpui::Role::TextInput)
//!         .aria_label("Name")
//!         .when_some(runs, |this, runs| this.a11y_synthetic_children(move |b| runs.push(b)))
//! }
//! ```
//!
//! shortcut: runs carry no character positions or bounds (Orca's flat review and mouse review
//! need them; reading does not). gpui-kit gives them for a one-line field; add them from the
//! field's layout if that matters.
//!
//! Adapted from gpui-kit (Longbridge, https://github.com/longbridge/gpui-component), commit
//! 1c59d66, crates/base/src/input/base/a11y_text.rs. Licensed under the Apache License,
//! Version 2.0.

use gpui::{A11ySubtreeBuilder, accesskit};
use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

use crate::bidi;

/// The default `limit` of `TextRuns::from_rope`: a text above this many bytes gives only an
/// excerpt around the caret, so a screen reader is not handed a multi-megabyte note.
pub const FULL_TEXT_LIMIT: usize = 1024 * 1024;

/// The excerpt's size, for a text above the limit (never more than the limit).
const EXCERPT_BYTES: usize = 4 * 1024;

/// AccessKit's per-run lists hold `u8`s, so a run holds at most this many characters.
const RUN_CHARACTERS: usize = u8::MAX as usize;

/// One run's share of the text.
#[derive(Debug)]
struct Run {
    text: String,
    character_lengths: Vec<u8>,
    word_starts: Vec<u8>,
    rtl: bool,
    /// The index of this run's first character in the whole text.
    start: usize,
    /// The next run goes on with this run's line (a line longer than one run).
    continues: bool,
}

/// A text's runs and its selection, as character positions in them.
#[derive(Debug)]
pub struct TextRuns {
    runs: Vec<Run>,
    /// The (anchor, focus) character indices, or `None`: nothing selected and no caret, as in
    /// read-only text.
    selection: Option<(usize, usize)>,
}

impl TextRuns {
    /// The runs of `text`, with `selection` as byte offsets (anchor, focus; equal for a caret),
    /// or `None` for text without a caret.
    pub fn new(text: &str, selection: Option<(usize, usize)>) -> Self {
        let mut words = text
            .split_word_bound_indices()
            .filter(|(_, w)| w.chars().any(char::is_alphanumeric))
            .map(|(i, _)| i)
            .peekable();
        let mut runs = Vec::new();
        let mut start = 0;
        for line in text.split_inclusive('\n') {
            let base = line.as_ptr() as usize - text.as_ptr() as usize;
            let rtl = bidi::first_strong_rtl(line);
            let graphemes: Vec<(usize, &str)> = characters(line).collect();
            let count = graphemes.len().div_ceil(RUN_CHARACTERS);
            for (index, chunk) in graphemes.chunks(RUN_CHARACTERS).enumerate() {
                let mut run = Run {
                    text: String::new(),
                    character_lengths: Vec::with_capacity(chunk.len()),
                    word_starts: Vec::new(),
                    rtl,
                    start,
                    continues: index + 1 < count,
                };
                for (i, &(offset, grapheme)) in chunk.iter().enumerate() {
                    let at = base + offset;
                    // Word starts and grapheme starts both ascend; a word starts on a grapheme.
                    while words.next_if(|&w| w < at).is_some() {}
                    // The text's first word is implied (AccessKit's convention, as gpui-kit).
                    if at != 0 && words.next_if_eq(&at).is_some() {
                        run.word_starts.push(i as u8);
                    }
                    // `characters` gives at most 255 bytes.
                    run.character_lengths.push(grapheme.len() as u8);
                    run.text.push_str(grapheme);
                }
                start += chunk.len();
                runs.push(run);
            }
        }
        if runs.last().is_none_or(Run::ends_line) {
            // An empty text, or one ending in a line break, still has a caret after its last
            // character, and a caret needs a run to sit in.
            let rtl = runs.last().is_some_and(|r| r.rtl);
            runs.push(Run {
                text: String::new(),
                character_lengths: Vec::new(),
                word_starts: Vec::new(),
                rtl,
                start,
                continues: false,
            });
        }
        let selection = selection.map(|(anchor, focus)| (character_index(text, anchor), character_index(text, focus)));
        TextRuns { runs, selection }
    }

    /// The runs of `rope` (as `new`), or when it is longer than `limit` bytes
    /// ([`FULL_TEXT_LIMIT`] is a default) of an excerpt around the selection's focus, 4 KB or
    /// `limit` if less.
    pub fn from_rope(rope: &Rope, selection: Option<(usize, usize)>, limit: usize) -> Self {
        if rope.len_bytes() <= limit {
            return Self::new(&rope.to_string(), selection);
        }
        let half = EXCERPT_BYTES.min(limit) / 2;
        let focus = selection.map_or(0, |(_, focus)| focus.min(rope.len_bytes()));
        // On character boundaries: back to the start of the character an offset falls in.
        let clip = |at: usize| rope.char_to_byte(rope.byte_to_char(at.min(rope.len_bytes())));
        let start = clip(focus.saturating_sub(half));
        let end = clip(focus + half);
        let excerpt = rope.byte_slice(start..end).to_string();
        let selection = selection.map(|(anchor, focus)| (anchor.clamp(start, end) - start, focus.clamp(start, end) - start));
        Self::new(&excerpt, selection)
    }

    /// The whole text, as the runs hold it.
    pub fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    /// The (anchor, focus) character indices of the selection, if any.
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.selection
    }

    /// Adds the runs as the element's children, and the selection to the element's node.
    pub fn push(&self, builder: &mut A11ySubtreeBuilder) {
        let ids: Vec<_> = (0..self.runs.len()).map(|index| builder.synthetic_node_id(("text-run", index))).collect();
        let mut previous_continues = false;
        for (index, run) in self.runs.iter().enumerate() {
            let mut node = accesskit::Node::new(accesskit::Role::TextRun);
            if run.continues {
                node.set_next_on_line(ids[index + 1]);
            }
            if previous_continues {
                node.set_previous_on_line(ids[index - 1]);
            }
            previous_continues = run.continues;
            node.set_value(run.text.as_str());
            node.set_character_lengths(run.character_lengths.as_slice());
            node.set_word_starts(run.word_starts.as_slice());
            if run.rtl {
                node.set_text_direction(accesskit::TextDirection::RightToLeft);
            }
            builder.push_child(ids[index], node);
        }
        if let Some((anchor, focus)) = self.selection {
            builder.parent_node().set_text_selection(accesskit::TextSelection {
                anchor: self.position(&ids, anchor),
                focus: self.position(&ids, focus),
            });
        }
    }

    /// Where the `index`-th character of the whole text is: its run and its index there. An
    /// index at the end of a run without a line break stays in that run; after a line break it
    /// is at the next line's start.
    fn position(&self, ids: &[accesskit::NodeId], index: usize) -> accesskit::TextPosition {
        let (run, character_index) = self.locate(index);
        accesskit::TextPosition { node: ids[run], character_index }
    }

    fn locate(&self, index: usize) -> (usize, usize) {
        let runs = &self.runs;
        let run = runs
            .iter()
            .position(|run| {
                let end = run.start + run.character_lengths.len();
                index < end || (index == end && !run.ends_line())
            })
            .unwrap_or(runs.len() - 1);
        (run, index.saturating_sub(runs[run].start).min(runs[run].character_lengths.len()))
    }
}

impl Run {
    /// Whether this run ends its line with a line break.
    fn ends_line(&self) -> bool {
        self.text.ends_with('\n')
    }
}

/// `text`'s characters as AccessKit counts them, with their byte offsets: its grapheme
/// clusters, a cluster longer than 255 bytes split into its `char`s.
fn characters(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.grapheme_indices(true).flat_map(|(at, grapheme)| {
        let whole = (grapheme.len() <= usize::from(u8::MAX)).then_some((at, grapheme));
        let split = whole.is_none().then(|| grapheme.char_indices().map(move |(i, c)| (at + i, &grapheme[i..i + c.len_utf8()])));
        whole.into_iter().chain(split.into_iter().flatten())
    })
}

/// The character index at byte `offset`, a character the offset falls inside counting as
/// before it.
fn character_index(text: &str, offset: usize) -> usize {
    characters(text).take_while(|(start, _)| *start < offset).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(text: &str, selection: (usize, usize)) -> TextRuns {
        TextRuns::new(text, Some(selection))
    }

    fn texts(runs: &TextRuns) -> Vec<&str> {
        runs.runs.iter().map(|run| run.text.as_str()).collect()
    }

    fn focus(runs: &TextRuns) -> (usize, usize) {
        runs.locate(runs.selection.unwrap().1)
    }

    fn anchor(runs: &TextRuns) -> (usize, usize) {
        runs.locate(runs.selection.unwrap().0)
    }

    #[test]
    fn english_line_is_one_run_with_its_caret() {
        let runs = capture("Hello, big world.", (7, 7));
        assert_eq!(texts(&runs), ["Hello, big world."]);
        assert_eq!(runs.runs[0].word_starts, [7, 11]);
        assert!(!runs.runs[0].rtl);
        assert_eq!(focus(&runs), (0, 7));
        assert_eq!(runs.locate(17), (0, 17));
    }

    #[test]
    fn persian_line_is_right_to_left_with_its_words() {
        let text = "می‌خواهم بروم، فردا";
        let runs = capture(text, (text.len(), text.len()));
        let run = &runs.runs[0];
        assert!(run.rtl);
        // The word with a zero-width non-joiner is one word: no start inside it.
        let graphemes: Vec<&str> = text.graphemes(true).collect();
        let starts: Vec<&str> = run.word_starts.iter().map(|&i| graphemes[usize::from(i)]).collect();
        assert_eq!(starts, ["ب", "ف"]);
        assert_eq!(run.word_starts[0] as usize, "می‌خواهم ".graphemes(true).count());
        assert_eq!(focus(&runs), (0, graphemes.len()));
    }

    #[test]
    fn each_line_is_a_run_with_its_own_direction() {
        let runs = capture("one two\nسلام دنیا\n", (0, 0));
        assert_eq!(texts(&runs), ["one two\n", "سلام دنیا\n", ""]);
        assert_eq!(runs.runs.iter().map(|r| r.rtl).collect::<Vec<_>>(), [false, true, true]);
        // A line's first word starts at its run's start.
        assert_eq!(runs.runs[1].word_starts, [0, 5]);
        // After a break the caret is at the next line's start.
        assert_eq!(runs.locate(8), (1, 0));
        assert_eq!(runs.locate(7), (0, 7));
        assert_eq!(runs.locate(18), (2, 0));
    }

    #[test]
    fn a_selection_across_lines_maps_both_ends() {
        let text = "one\nدو";
        // Reversed: the anchor after "د", the focus after "o".
        let anchor_at = text.find('و').unwrap();
        let runs = capture(text, (anchor_at, 1));
        assert_eq!(anchor(&runs), (1, 1));
        assert_eq!(focus(&runs), (0, 1));
    }

    #[test]
    fn empty_text_has_a_run_for_the_caret() {
        let runs = capture("", (0, 0));
        assert_eq!(texts(&runs), [""]);
        assert_eq!(focus(&runs), (0, 0));
    }

    #[test]
    fn read_only_text_has_no_caret() {
        let runs = TextRuns::new("ab\ncd", None);
        assert_eq!(texts(&runs), ["ab\n", "cd"]);
        assert!(runs.selection().is_none());
    }

    #[test]
    fn characters_are_grapheme_clusters() {
        let runs = capture("a🎉\nğ", (0, 0));
        assert_eq!(runs.runs[0].character_lengths, [1, 4, 1]);
        assert_eq!(runs.runs[1].character_lengths, [2]);
    }

    #[test]
    fn a_long_line_continues_over_runs() {
        let line = "x".repeat(RUN_CHARACTERS + 3);
        let runs = capture(&format!("{line}\ny"), (0, 0));
        assert_eq!(runs.runs.len(), 3);
        assert!(runs.runs[0].continues && !runs.runs[1].continues);
        assert_eq!(runs.runs[1].text, "xxx\n");
        assert_eq!(runs.locate(RUN_CHARACTERS), (0, RUN_CHARACTERS));
        assert_eq!(runs.locate(RUN_CHARACTERS + 4), (2, 0));
    }

    #[test]
    fn a_large_rope_gives_an_excerpt_around_the_caret() {
        let prefix = "سلام ".repeat(FULL_TEXT_LIMIT / 9 + 1);
        let rope = Rope::from_str(&format!("{prefix}here{}", " end".repeat(2000)));
        let focus = prefix.len();
        let runs = TextRuns::from_rope(&rope, Some((rope.len_bytes(), focus)), FULL_TEXT_LIMIT);
        let excerpt = runs.text();
        assert!(excerpt.len() <= EXCERPT_BYTES);
        let (anchor, focus) = runs.selection().unwrap();
        assert_eq!(excerpt.graphemes(true).nth(focus), Some("h"));
        assert_eq!(anchor, excerpt.graphemes(true).count());
        // Under its limit a rope is whole; a lower limit cuts a smaller one.
        let small = Rope::from_str(&"word ".repeat(2000));
        assert_eq!(TextRuns::from_rope(&small, None, FULL_TEXT_LIMIT).text().len(), small.len_bytes());
        assert!(TextRuns::from_rope(&small, Some((5000, 5000)), 64).text().len() <= 64);
    }

    #[test]
    fn a_cluster_longer_than_255_bytes_is_split_into_its_chars() {
        // "a" and 200 combining acute accents (2 bytes each): one 401-byte cluster.
        let long = format!("a{}", "\u{301}".repeat(200));
        let text = format!("x{long}y");
        let runs = capture(&text, (text.len(), text.len()));
        assert_eq!(runs.text(), text);
        let lengths: Vec<u8> = runs.runs.iter().flat_map(|r| r.character_lengths.iter().copied()).collect();
        assert_eq!(lengths.len(), 1 + 201 + 1);
        assert_eq!(&lengths[..3], [1, 1, 2]);
        assert_eq!(runs.selection(), Some((203, 203)));
    }
}
