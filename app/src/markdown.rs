//! One paragraph as Live Preview draws it: `# heading` large, `**bold**` bold, and the markup
//! characters hidden unless the caret is on the paragraph (`raw`), where they show dimmed.
//!
//! shortcut: only ATX headings and `**bold**`; nevis's `style::spans` (the GTK app's full
//! Markdown styling) replaces this in ticket 04 once it moves to `nevis-core`.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Plain,
    Bold,
    /// Markup shown on the caret's paragraph.
    Markup,
}

/// A paragraph's text as drawn, with its source offsets.
#[derive(Debug, PartialEq)]
pub struct View {
    pub text: String,
    /// (byte length, look), covering `text`.
    pub runs: Vec<(usize, Look)>,
    /// 0 for a paragraph, 1..=6 for a heading.
    pub heading: u8,
    /// Source byte ranges left out of `text`, sorted.
    hidden: Vec<Range<usize>>,
}

impl View {
    /// The drawn offset of source byte `src` (inside hidden markup: where it was cut).
    pub fn to_view(&self, src: usize) -> usize {
        let mut cut = 0;
        for h in &self.hidden {
            if src <= h.start {
                break;
            }
            cut += src.min(h.end) - h.start;
        }
        src - cut
    }

    /// The source byte of drawn offset `view` (at a cut: after the hidden markup).
    pub fn to_source(&self, view: usize) -> usize {
        let mut src = view;
        for h in &self.hidden {
            if h.start <= src {
                src += h.len();
            } else {
                break;
            }
        }
        src
    }
}

fn heading_marker(line: &str) -> Option<(u8, usize)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    let rest = &line[hashes..];
    ((1..=6).contains(&hashes) && (rest.starts_with(' ') || rest.is_empty()))
        .then(|| (hashes as u8, (hashes + 1).min(line.len())))
}

/// The `**…**` pairs in `line`: (opening marker start, closing marker start).
fn bold_pairs(line: &str, from: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = from;
    while let Some(open) = line[at..].find("**").map(|i| at + i) {
        let Some(close) = line[open + 2..].find("**").map(|i| open + 2 + i) else {
            break;
        };
        if close > open + 2 {
            out.push((open, close));
        }
        at = close + 2;
    }
    out
}

pub fn view(line: &str, raw: bool) -> View {
    let mut marks: Vec<(Range<usize>, Look)> = Vec::new();
    let mut heading = 0;
    let mut body = 0;
    if let Some((level, len)) = heading_marker(line) {
        heading = level;
        body = len;
        marks.push((0..len, Look::Markup));
    }
    for (open, close) in bold_pairs(line, body) {
        marks.push((open..open + 2, Look::Markup));
        marks.push((open + 2..close, Look::Bold));
        marks.push((close..close + 2, Look::Markup));
    }
    let mut text = String::with_capacity(line.len());
    let mut runs = Vec::new();
    let mut hidden = Vec::new();
    let mut at = 0;
    let mut push = |text: &mut String, range: Range<usize>, look: Look| {
        if !range.is_empty() {
            text.push_str(&line[range.clone()]);
            runs.push((range.len(), look));
        }
    };
    for (range, look) in marks {
        push(&mut text, at..range.start, Look::Plain);
        if look == Look::Markup && !raw {
            hidden.push(range.clone());
        } else {
            push(&mut text, range.clone(), look);
        }
        at = range.end;
    }
    push(&mut text, at..line.len(), Look::Plain);
    View {
        text,
        runs,
        heading,
        hidden,
    }
}

/// A line of a file that isn't Markdown: its text as is.
pub fn plain(line: &str) -> View {
    View {
        text: line.to_owned(),
        runs: vec![(line.len(), Look::Plain)],
        heading: 0,
        hidden: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_markup_off_the_caret_line() {
        let v = view("# Hi **سلام** there", false);
        assert_eq!(v.text, "Hi سلام there");
        assert_eq!(v.heading, 1);
        assert_eq!(
            v.runs,
            [
                (3, Look::Plain),
                ("سلام".len(), Look::Bold),
                (6, Look::Plain)
            ]
        );
        // Round trips outside the markup; a cut maps after the hidden markup.
        for src in [2, 5, 7 + "سلام".len()] {
            let back = v.to_source(v.to_view(src));
            assert!(back >= src, "{src} -> {back}");
        }
        assert_eq!(v.to_source(0), 2);
        assert_eq!(v.to_view(2), 0);
        assert_eq!(v.to_view(v.to_source(3)), 3);
    }

    #[test]
    fn caret_line_shows_markup() {
        let line = "a **b** c";
        let v = view(line, true);
        assert_eq!(v.text, line);
        assert_eq!(v.to_view(5), 5);
        assert_eq!(v.to_source(5), 5);
        assert_eq!(view("**", false).text, "**");
        assert_eq!(view("#no heading", false).heading, 0);
        assert_eq!(view("####### seven", false).heading, 0);
    }
}
