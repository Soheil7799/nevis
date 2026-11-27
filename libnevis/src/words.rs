//! Word boundaries in one paragraph, for Ctrl+arrows, Ctrl+Backspace/Delete and double-click.
//! Words are Unicode word segments (UAX #29) holding a letter or digit, so a Persian word
//! written with a zero-width non-joiner (می‌خواهم) is one word, and punctuation is not one.
//! Offsets are bytes, in logical (reading) order.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

fn words(text: &str) -> impl DoubleEndedIterator<Item = Range<usize>> + '_ {
    text.split_word_bound_indices()
        .filter(|(_, w)| w.chars().any(char::is_alphanumeric))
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

/// The word under `at` (a double-click), or the run of other characters there.
pub fn around(text: &str, at: usize) -> Range<usize> {
    text.split_word_bound_indices()
        .map(|(i, w)| i..i + w.len())
        .find(|w| w.contains(&at))
        .unwrap_or(at..at)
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
        assert_eq!(around(t, 3), 3..5);
        assert_eq!(around(t, 6), 5..8);
    }
}
