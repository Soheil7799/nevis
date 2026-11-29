//! Word boundaries in one paragraph, for Ctrl+arrows, Ctrl+Backspace/Delete and double-click.
//! Words are Unicode word segments (UAX #29) holding a letter or digit, so a Persian word
//! written with a zero-width non-joiner (می‌خواهم) is one word, and punctuation is not one.
//! Offsets are bytes, in logical (reading) order.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// A word segment holding a letter or digit: a word, not a blank or punctuation.
fn is_word(w: &str) -> bool {
    w.chars().any(char::is_alphanumeric)
}

fn words(text: &str) -> impl DoubleEndedIterator<Item = Range<usize>> + '_ {
    text.split_word_bound_indices()
        .filter(|(_, w)| is_word(w))
        .map(|(i, w)| i..i + w.len())
}

/// The end of the word at or after `at`; the text's end if none follows.
pub fn next_end(text: &str, at: usize) -> usize {
    words(text).find(|w| w.end > at).map_or(text.len(), |w| w.end)
}

/// The start of the word before or at `at`; 0 if none comes before.
pub fn prev_start(text: &str, at: usize) -> usize {
    words(text).rev().find(|w| w.start < at).map_or(0, |w| w.start)
}

/// The word a double click at caret position `at` takes, or the run of other characters there.
/// A caret at a word's end (the click was on its last letter's far half) takes the word when a
/// blank or closing punctuation follows ("foo.", "loom،", "one  two"); past the end, the last
/// word. Opening brackets, dashes and symbols after a word keep their own segment.
// shortcut: the caret loses which glyph was hit, so the near half of a "." or "،" right after
// a word takes the word too; upgrade by hit-testing the glyph (`Lines::index_at` with a side).
pub fn around(text: &str, at: usize) -> Range<usize> {
    let closes = |w: &str| {
        w.trim().is_empty() || w.chars().all(|c| ".,;:!?)]}»\"'…،؛؟".contains(c))
    };
    let mut before: Option<(Range<usize>, &str)> = None;
    for (i, w) in text.split_word_bound_indices() {
        let r = i..i + w.len();
        if r.contains(&at) {
            return match before {
                Some((b, prev)) if at == i && !is_word(w) && closes(w) && is_word(prev) => b,
                _ => r,
            };
        }
        before = Some((r, w));
    }
    // Past the end: the last word, else the last segment.
    words(text).next_back().or(before.map(|(r, _)| r)).unwrap_or(at..at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_words_skip_spaces_and_punctuation() {
        let t = "Hello, big world.";
        assert_eq!(next_end(t, 0), 5);
        assert_eq!(next_end(t, 5), 10);
        assert_eq!(next_end(t, 10), 16);
        assert_eq!(next_end(t, 16), t.len());
        assert_eq!(prev_start(t, t.len()), 11);
        assert_eq!(prev_start(t, 11), 7);
        assert_eq!(prev_start(t, 7), 0);
        assert_eq!(prev_start(t, 0), 0);
    }

    #[test]
    fn a_persian_word_with_a_zero_width_non_joiner_is_one_word() {
        let t = "می‌خواهم بروم، فردا";
        let first = "می‌خواهم".len();
        assert_eq!(next_end(t, 0), first);
        let second = t.find('ب').unwrap();
        assert_eq!(next_end(t, first), second + "بروم".len());
        assert_eq!(prev_start(t, t.len()), t.find('ف').unwrap());
        assert_eq!(prev_start(t, second), 0);
        assert_eq!(around(t, 3), 0..first);
    }

    #[test]
    fn double_click_takes_the_word_or_the_gap() {
        let t = "one  two";
        assert_eq!(around(t, 1), 0..3);
        // At "one"'s end (its last letter's far half): "one"; inside the gap: the gap.
        assert_eq!(around(t, 3), 0..3);
        assert_eq!(around(t, 4), 3..5);
        assert_eq!(around(t, 6), 5..8);
    }

    #[test]
    fn a_word_end_before_closing_punctuation_takes_the_word() {
        let t = "see foo.";
        assert_eq!(&t[around(t, 7)], "foo");
        let fa = "سلام loom، دنیا";
        assert_eq!(&fa[around(fa, fa.find('،').unwrap())], "loom");
        let zw = "می‌خواهم، فردا";
        assert_eq!(&zw[around(zw, zw.find('،').unwrap())], "می‌خواهم");
        assert_eq!(&"12, 34"[around("12, 34", 2)], "12");
        // Opening brackets, dashes and emoji keep their own segment.
        assert_eq!(&"foo(bar)"[around("foo(bar)", 3)], "(");
        assert_eq!(&"foo—bar"[around("foo—bar", 3)], "—");
        // Past the end: the last word, not the trailing "." or blank.
        assert_eq!(&t[around(t, t.len())], "foo");
        assert_eq!(&t[around(t, usize::MAX)], "foo");
        assert_eq!(around("foo ", 4), 0..3);
        assert_eq!(around("...", 3), 2..3, "no word: the last segment");
        assert_eq!(around("", 0), 0..0);
        // A blank after punctuation, at the punctuation's end: the punctuation's own run.
        assert_eq!(&"foo. bar"[around("foo. bar", 4)], " ");
    }
}
