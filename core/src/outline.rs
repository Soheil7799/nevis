//! A note's headings, as the outline (Ctrl+R) lists them and `#heading` links find them.

use pulldown_cmark::{Event, Tag, TagEnd};

use crate::markdown;

/// A heading in a note: its level (1 for `#`), its text, and the line it starts on.
#[derive(Debug, PartialEq)]
pub struct Heading {
    /// 1 for `#`, up to 6.
    pub level: u8,
    /// Its text, without its markup.
    pub text: String,
    /// The line it starts on, counting from 0.
    pub line: usize,
}

/// The note's headings, in order: the same ones, in the same order, as the rendered view shows.
pub fn headings(markdown: &str) -> Vec<Heading> {
    let mut found = Vec::new();
    let mut current: Option<Heading> = None;
    for (event, range) in markdown::events(markdown) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let line = markdown[..range.start].matches('\n').count();
                current = Some(Heading { level: level as u8, text: String::new(), line });
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some(heading) = &mut current {
                    heading.text.push_str(&text);
                }
            }
            Event::End(TagEnd::Heading(_)) => found.extend(current.take()),
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading(level: u8, text: &str, line: usize) -> Heading {
        Heading { level, text: text.to_owned(), line }
    }

    #[test]
    fn lists_headings_with_their_level_and_line() {
        let note = "# Plans\n\nSome text.\n\n## This week\n- one\n### Monday\n";
        assert_eq!(headings(note), vec![heading(1, "Plans", 0), heading(2, "This week", 4), heading(3, "Monday", 6)]);
    }

    #[test]
    fn a_rule_under_the_first_lines_does_not_hide_the_headings_after_it() {
        let note = "*2025-08-09 20:37*\n**tags** : [[algorithm]]\n\n---\n# Progress\n\n## u01\n- [x] one\n---\n";
        assert_eq!(headings(note), vec![heading(1, "Progress", 4), heading(2, "u01", 6)]);
    }

    #[test]
    fn code_is_not_a_heading_underlined_titles_are_and_markup_is_dropped() {
        let note = "Title\n=====\n\n```sh\n# a comment\n```\n\n## **Bold** `code` [link](x.md)\n\n### فهرست کارها\n";
        assert_eq!(
            headings(note),
            vec![heading(1, "Title", 0), heading(2, "Bold code link", 7), heading(3, "فهرست کارها", 9)]
        );
    }
}
