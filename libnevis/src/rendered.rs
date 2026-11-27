//! The rendered view of a Markdown note (GTK nevis's `render.rs`), drawn by the editor's Live
//! Preview with no line being edited (`editor/reading.rs`). This module holds what it adds:
//! the notes linking to it (as the host's `Vault` finds them), listed under it (`Backlinks`);
//! and where the caret goes on leaving it.

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{Bounds, FontWeight, Pixels, Point, UnderlineStyle, Window, WrappedLine, fill, point, px, size};

use crate::blocks::Paint;
use crate::markdown::View;
use crate::theme::{Style, hsla};
use crate::vault::Linked;

/// Space above the list, between a note's name and the note before, and the indent of its lines.
const ABOVE: Pixels = px(28.);
const NOTE_GAP: Pixels = px(8.);
const INDENT: Pixels = px(18.);

/// A line of the list: its text, where it sits (from the list's top-left), its row height, and
/// the note a click on it opens.
type Line = (Rc<WrappedLine>, Point<Pixels>, Pixels, Option<PathBuf>);

/// The notes linking here as drawn under the rendered note: a hairline, "Linked from N notes",
/// then each note's name (a link) and its lines, dim and smaller, as GTK nevis's
/// `show_backlinks`. Right-to-left lines sit at the left too, under their note, as there.
pub struct Backlinks {
    /// Its lines, top to bottom.
    lines: Vec<Line>,
    /// Their height.
    pub height: Pixels,
    /// Their width.
    pub width: Pixels,
}

impl Backlinks {
    /// The list for `found`, laid out to `width`.
    pub fn new(found: &[Linked], width: Pixels, font_size: Pixels, theme: &Style, window: &Window) -> Backlinks {
        let c = &theme.colors;
        let small = font_size * 0.9;
        let row = |size: Pixels| (size * 1.5).round();
        let shape = |text: &str, size: Pixels, weight: FontWeight, color, underline: bool, room: Pixels| {
            let mut runs = crate::editor::runs_for(&View::plain(text), None, theme, true);
            for run in &mut runs {
                run.font.weight = weight;
                run.color = hsla(color);
                run.underline = underline.then(|| UnderlineStyle { color: Some(hsla(color)), thickness: px(1.), wavy: false });
            }
            Rc::new(window
                .text_system()
                .shape_text(text.to_owned().into(), size, &runs, Some(room.max(px(40.))), None)
                .ok()
                .and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0)))
                .unwrap_or_default())
        };
        let mut lines = Vec::new();
        let mut y = ABOVE;
        let count = found.len();
        let title = if count == 1 { "Linked from 1 note".to_owned() } else { format!("Linked from {count} notes") };
        let line = shape(&title, small, FontWeight::SEMIBOLD, c.dim, false, width);
        let h = line.size(row(small)).height;
        lines.push((line, point(px(0.), y), row(small), None));
        y += h + NOTE_GAP / 2.;
        for note in found {
            y += NOTE_GAP;
            let line = shape(&note.name, font_size, FontWeight::NORMAL, c.link, true, width);
            let h = line.size(row(font_size)).height;
            lines.push((line, point(px(0.), y), row(font_size), Some(note.path.clone())));
            y += h;
            for text in &note.lines {
                let line = shape(text, small, FontWeight::NORMAL, c.dim, false, width - INDENT);
                let h = line.size(row(small)).height;
                lines.push((line, point(INDENT, y), row(small), None));
                y += h;
            }
        }
        Backlinks { lines, height: y + NOTE_GAP, width }
    }

    /// What to paint with the list's top-left at `origin`, and where its notes' names are, for
    /// clicks.
    pub fn paint(&self, origin: Point<Pixels>, theme: &Style) -> (Vec<Paint>, Vec<(Bounds<Pixels>, PathBuf)>) {
        let rule = (origin.y + ABOVE / 2.).round();
        let mut paints = vec![Paint::Quad(fill(Bounds::new(point(origin.x, rule), size(self.width, px(1.))), hsla(theme.colors.rule)))];
        let mut names = Vec::new();
        for (line, at, height, path) in &self.lines {
            let at = origin + *at;
            if let Some(path) = path {
                names.push((Bounds::new(at, line.size(*height)), path.clone()));
            }
            paints.push(Paint::Wrapped(line.clone(), at, *height));
        }
        (paints, names)
    }
}

/// Leaving the rendered view, the line the caret goes to so the source opens where the reader
/// was: none when the caret's line (`caret`) is among those in view (`shown`), else the first
/// line in view whole (the top one when it starts at the top).
pub fn caret_line_on_leaving(caret: usize, shown: Range<usize>, top_cut: bool) -> Option<usize> {
    if shown.contains(&caret) || shown.is_empty() {
        return None;
    }
    let first = if top_cut { shown.start + 1 } else { shown.start };
    Some(first.min(shown.end - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_keeps_the_caret_in_view_or_brings_it_to_the_top_line() {
        // The caret on screen stays where it is.
        assert_eq!(caret_line_on_leaving(12, 10..20, false), None);
        // Scrolled away from it: the first line in view whole.
        assert_eq!(caret_line_on_leaving(0, 10..20, false), Some(10));
        assert_eq!(caret_line_on_leaving(0, 10..20, true), Some(11));
        assert_eq!(caret_line_on_leaving(50, 10..11, true), Some(10));
        assert_eq!(caret_line_on_leaving(3, 0..0, false), None);
    }
}
