//! Line numbers beside the text (Settings → Line numbers, Ctrl+Shift+L), as GtkSourceView draws
//! them in the GTK app: one per line on its first row, right-aligned, in the palette's marker
//! colour, the caret's line in the text colour. They show for every file, Markdown too, as there.

use gpui::{Pixels, Point, ShapedLine, SharedString, TextRun, Window, point, px};

use crate::fonts;
use crate::theme::{Theme, hsla};

/// Space between the numbers and the text.
const GAP: Pixels = px(16.);

/// The width the numbers of `line_count` lines take, the gap included.
pub fn width(
    line_count: usize,
    family: &SharedString,
    font_size: Pixels,
    window: &Window,
) -> Pixels {
    let digits = line_count.to_string().len().max(2);
    let widest = "0".repeat(digits);
    let run = run(widest.len(), family, gpui::Hsla::default());
    window
        .text_system()
        .shape_line(widest.into(), font_size, &[run], None)
        .width
        + GAP
}

fn run(len: usize, family: &SharedString, color: gpui::Hsla) -> TextRun {
    TextRun {
        len,
        font: fonts::font(family.clone(), gpui::FontWeight::NORMAL),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// Line `ix`'s number (counted from 1), right-aligned to end a gap left of `text_left`, on the
/// row at `top`.
pub fn number(
    ix: usize,
    current: bool,
    text_left: Pixels,
    top: Pixels,
    font: (&SharedString, Pixels),
    theme: &Theme,
    window: &Window,
) -> (ShapedLine, Point<Pixels>) {
    let (family, font_size) = font;
    let text = (ix + 1).to_string();
    let c = &theme.colors;
    let color = hsla(if current { c.text } else { c.marker });
    let line = window.text_system().shape_line(
        text.clone().into(),
        font_size,
        &[run(text.len(), family, color)],
        None,
    );
    let x = text_left - GAP - line.width;
    (line, point(x, top))
}
