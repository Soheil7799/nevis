//! Markdown as nevis reads it: pulldown-cmark's events with Obsidian's front matter rule,
//! and the small parsing helpers the rendered view and Live Preview share.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser};

use crate::obsidian;

/// Markdown features nevis understands, shared by the read view and the source styling.
pub const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_GFM)
    .union(Options::ENABLE_WIKILINKS)
    .union(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS)
    .union(Options::ENABLE_MATH);

/// The Markdown's events, with where each is in `source`. Front matter counts only at the very
/// top of a note, as in Obsidian: pulldown-cmark takes any `---` line after a blank one, with
/// text right under it, for the start of some, and the rest of the note goes with it.
pub fn events(source: &str) -> impl Iterator<Item = (Event<'_>, Range<usize>)> {
    let top = front_matter(source);
    let rest = OPTIONS.difference(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    Parser::new_ext(&source[..top], OPTIONS).into_offset_iter().chain(
        Parser::new_ext(&source[top..], rest)
            .into_offset_iter()
            .map(move |(event, range)| (event, range.start + top..range.end + top)),
    )
}

/// How long the note's front matter is, in bytes: from a first line of `---` through the `---`
/// or `...` line that closes it; 0 when the note has none.
pub fn front_matter(source: &str) -> usize {
    let mut lines = source.split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| line.trim_end() == "---") else { return 0 };
    let mut length = first.len();
    for line in lines {
        length += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return length;
        }
    }
    0
}

/// A note as it is drawn: Obsidian's %%comments%% and ^block ids blanked with spaces (so
/// everything else stays where it is in the note, and a checkbox click finds its place), and
/// Obsidian's additions in it.
pub fn prepare(source: &str) -> (String, obsidian::Additions) {
    let additions = obsidian::additions(source);
    let mut shown = source.to_owned();
    for range in additions.comments.iter().chain(&additions.block_ids) {
        shown.replace_range(range.clone(), &" ".repeat(range.len()));
    }
    (shown, additions)
}

/// The part of `text` under `heading` (as a `#heading` link names it): from that heading to
/// the next one as big or bigger; all of it when there's no such heading.
pub fn section(text: &str, heading: &str) -> String {
    // `#^id`: the block the id names.
    if let Some(id) = heading.strip_prefix('^') {
        return obsidian::block(text, id).map_or_else(|| text.to_owned(), |block| text[block].to_owned());
    }
    let headings = crate::outline::headings(text);
    let Some(at) = headings.iter().position(|h| crate::anchors::points_at(heading, &h.text)) else { return text.to_owned() };
    let level = headings[at].level;
    let end = headings[at + 1..].iter().find(|h| h.level <= level).map(|h| h.line);
    let lines: Vec<&str> = text.lines().collect();
    lines[headings[at].line..end.unwrap_or(lines.len())].join("\n")
}
/// Obsidian's sizes: `![[pic.png|300]]` (the text after `|` comes as the alt) and
/// `![caption|300x200](pic.png)`: the caption, and the size if one is given.
pub fn caption_and_size(alt: &str) -> (&str, Option<(i32, Option<i32>)>) {
    match alt.rsplit_once('|') {
        Some((caption, size)) if picture_size(size).is_some() => (caption, picture_size(size)),
        _ => match picture_size(alt) {
            Some(size) => ("", Some(size)),
            None => (alt, None),
        },
    }
}

/// An Obsidian picture size: "300" (the width) or "300x200".
pub fn picture_size(text: &str) -> Option<(i32, Option<i32>)> {
    let number = |text: &str| text.trim().parse::<i32>().ok().filter(|&n| n > 0 && n <= 4000);
    match text.split_once('x') {
        Some((width, height)) => Some((number(width)?, Some(number(height)?))),
        None => Some((number(text)?, None)),
    }
}

/// Width in columns: CJK and other full-width characters count twice.
pub fn display_width(text: &str) -> usize {
    text.chars()
        .map(|c| match c as u32 {
            0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 => 2,
            _ => 1,
        })
        .sum()
}
