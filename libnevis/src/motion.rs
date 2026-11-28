//! Caret motion that needs no layout: the goal column ↑ ↓ and Page Up/Down keep, as
//! gpui-kit's `column_anchor` (`crates/base/src/input/base/movement.rs:19-60`, `:103-180`),
//! for a paragraph that is not laid out.
//!
//! Columns count grapheme clusters, so a caret never lands inside one (a Persian letter with
//! its diacritic, an emoji); gpui-kit counts bytes and snaps after.

use gpui::Pixels;
use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

/// Where ↑ ↓ and Page Up/Down aim until another move: the x on screen (unknown while the
/// caret started off screen) and the column, for a paragraph not laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Goal {
    pub x: Option<Pixels>,
    pub column: usize,
}

/// The column of `offset` in its paragraph.
pub(crate) fn column(rope: &Rope, offset: usize) -> usize {
    let start = rope.line_to_byte(rope.byte_to_line(offset));
    rope.byte_slice(start..offset).to_string().graphemes(true).count()
}

/// The offset at `column` in paragraph `line`, or the paragraph's end when it is shorter.
pub(crate) fn at_column(rope: &Rope, line: usize, column: usize) -> usize {
    let start = rope.line_to_byte(line);
    let text = rope.line(line).to_string();
    let text = text.strip_suffix('\n').unwrap_or(&text);
    start + text.grapheme_indices(true).nth(column).map_or(text.len(), |(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_lands_on_a_grapheme_or_the_paragraphs_end() {
        // "سَلام": the fatha joins the sin, one column.
        let rope = Rope::from_str("abcdef\nسَلام\nxy");
        assert_eq!(column(&rope, 3), 3);
        let persian = rope.line_to_byte(1);
        assert_eq!(column(&rope, persian + "سَ".len()), 1);
        assert_eq!(at_column(&rope, 1, 1), persian + "سَ".len());
        // Shorter than the column: its end, before the line break.
        assert_eq!(at_column(&rope, 2, 5), rope.len_bytes());
        assert_eq!(at_column(&rope, 1, 9), persian + "سَلام".len());
    }
}
