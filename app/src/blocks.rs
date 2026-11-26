//! What Live Preview draws behind and over a Markdown note's text, as GTK nevis's `paper.rs`.
//! Behind it, each block's panel: a callout's box, a bar down a quote's side, a code block's box.
//! Over the text: dots, checkboxes, rules, callout titles and formulas where the markup under
//! them is (that text drawn unseen, `markdown::CLEAR`). And whole blocks (tables, formulas,
//! pictures, embedded notes, Mermaid diagrams) drawn in place of their lines, which stay in the
//! note: the caret enters them as any, and then they show as written (`style::blocks` leaves
//! them out).
//!
//! The editor finds what to draw (`markdown::Styling`) and where; this module measures, lays out
//! and paints it.

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Hsla, PaintQuad, PathBuilder,
    Pixels, Point, RenderImage, ShapedLine, Size, TextAlign, TextRun, Window, WrappedLine, fill, outline,
    point, px, size,
};

use crate::lines::{Lines, line_align};
use crate::markdown::{Styling, View};
use crate::theme::{Theme, hsla};
use crate::{bidi, editor};
use nevis_core::color::Rgb;
use nevis_core::markdown::{caption_and_size, display_width, events};
use nevis_core::style::{Block, Mark};
use nevis_core::{links, tables};

/// How far a callout's or code block's box reaches past its text, above and below; how far a
/// panel reaches out into the margins.
pub const PANEL_PAD: Pixels = px(10.);
pub const PANEL_OUT: Pixels = px(8.);
/// Room above and below a drawn block; a table's padding, inside its border, and the space
/// between its columns and rows (as the rendered view's).
pub const ABOVE: Pixels = px(4.);
pub const BELOW: Pixels = px(10.);
const CELL_SIDE: Pixels = px(10.);
const CELL_TOP: Pixels = px(6.);
const COLUMN_GAP: Pixels = px(18.);
const ROW_GAP: Pixels = px(6.);
/// An embedded note's text, in from its bar, and below its name.
const EMBED_INSET: Pixels = px(16.);
const NAME_GAP: Pixels = px(6.);
/// Between pictures in a row under their line.
pub const PICTURE_GAP: Pixels = px(8.);
/// Pictures no size is given for are shown at most this wide, as in GTK nevis.
const PICTURE_WIDTH: f32 = 720.;
/// GTK nevis's formula fonts (`theme::fonts::MATH`), the first as the family.
const MATH_FONTS: [&str; 3] = ["DejaVu Math TeX Gyre", "Noto Sans Math", "DejaVu Serif"];
/// Each level of sub- or superscript is this much smaller (Pango's `<small>`).
const SCRIPT_SCALE: f32 = 1. / 1.2;

/// A row's height for text `font_size` big, outside the editor (table cells, embeds).
fn row_height(font_size: Pixels) -> Pixels {
    (font_size * 1.35).round()
}

/// A callout kind's colour, from the theme (GTK nevis's `render::callout_color`).
pub fn callout_color(kind: &str, theme: &Theme) -> Rgb {
    let c = &theme.colors;
    match kind {
        "abstract" | "tip" => c.function,
        "success" => c.added,
        "question" => c.changed,
        "warning" => c.number,
        "failure" | "danger" | "bug" => c.removed,
        "example" => c.keyword,
        "quote" => c.dim,
        _ => c.link,
    }
}

/// Something painted over the text or behind it.
#[allow(clippy::large_enum_variant, reason = "a frame's worth, made and painted once")]
pub enum Paint {
    Quad(PaintQuad),
    /// A ticked checkbox's tick, inside this square.
    Tick(Bounds<Pixels>, Hsla),
    /// A line of text with its baseline row's top-left and height.
    Text(ShapedLine, Point<Pixels>, Pixels),
    Formula(Rc<Formula>, Point<Pixels>),
    Picture(Arc<RenderImage>, Bounds<Pixels>),
    /// A block drawn at this top-left corner, in a column this wide.
    Drawing(Rc<Drawing>, Point<Pixels>, Pixels),
}

impl Paint {
    pub fn paint(&self, window: &mut Window, cx: &mut App) {
        let done = match self {
            Paint::Quad(quad) => {
                window.paint_quad(quad.clone());
                Ok(())
            }
            Paint::Tick(square, color) => {
                let (o, side) = (square.origin, square.size.width);
                let mut tick = PathBuilder::stroke(side * 0.13);
                tick.move_to(o + point(side * 0.25, side * 0.52));
                tick.line_to(o + point(side * 0.43, side * 0.70));
                tick.line_to(o + point(side * 0.76, side * 0.32));
                tick.build().map(|path| window.paint_path(path, *color))
            }
            Paint::Text(line, origin, height) => line.paint(*origin, *height, TextAlign::Left, None, window, cx),
            Paint::Formula(formula, origin) => formula.paint(*origin, window, cx),
            Paint::Picture(image, bounds) => {
                window.paint_image(*bounds, *bounds, Default::default(), image.clone(), 0, false)
            }
            Paint::Drawing(drawing, origin, room) => drawing.paint(*origin, *room, window, cx),
        };
        if let Err(err) = done {
            eprintln!("nevis-gpui: paint: {err}");
        }
    }
}

/// The text font at `weight`, as the editor sets it.
fn body(theme: &Theme, weight: FontWeight) -> Font {
    crate::fonts::font(theme.body.clone(), weight)
}

/// A piece of a formula's row: its text, its x, how far its baseline is lowered.
type Piece = (ShapedLine, Pixels, Pixels);

/// A formula (what is between the dollar signs) laid out as GTK nevis's `render::math_markup`
/// writes it: Unicode text in a maths font, each run raised or lowered, smaller in scripts.
pub struct Formula {
    /// Each row: its pieces (the text, its x, how far its baseline is lowered), its width.
    rows: Vec<(Vec<Piece>, Pixels)>,
    row_height: Pixels,
    ascent: Pixels,
    /// Rows centred in the widest (a formula block) or left aligned.
    centred: bool,
}

impl Formula {
    /// `latex` at `font_size`; on `one_line`, its rows joined by semicolons.
    pub fn new(latex: &str, one_line: bool, font_size: Pixels, color: Hsla, window: &Window) -> Formula {
        let font = Font {
            family: MATH_FONTS[0].into(),
            features: FontFeatures::default(),
            fallbacks: Some(FontFallbacks::from_fonts(
                MATH_FONTS[1..].iter().map(|f| f.to_string()).chain([crate::fonts::PERSIAN.to_owned()]).collect(),
            )),
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let mut rows = vec![(Vec::new(), px(0.))];
        for run in nevis_core::math::runs(latex) {
            let text = if one_line { run.text.replace('\n', "; ") } else { run.text };
            let size = font_size * SCRIPT_SCALE.powi(run.depth.into());
            // Rise in fifths of an em.
            let lower = -font_size * (f32::from(run.rise) / 5.);
            for (i, piece) in text.split('\n').enumerate() {
                if i > 0 {
                    rows.push((Vec::new(), px(0.)));
                }
                if piece.is_empty() {
                    continue;
                }
                let runs = [TextRun {
                    len: piece.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }];
                let line = window.text_system().shape_line(piece.to_owned().into(), size, &runs, None);
                if let Some((pieces, width)) = rows.last_mut() {
                    let w = line.width;
                    pieces.push((line, *width, lower));
                    *width += w;
                }
            }
        }
        Formula {
            rows,
            row_height: (font_size * 1.45).round(),
            ascent: font_size * 1.05,
            centred: !one_line,
        }
    }

    pub fn size(&self) -> Size<Pixels> {
        let wide = self.rows.iter().map(|(_, w)| *w).fold(px(0.), Pixels::max);
        size(wide, self.row_height * self.rows.len())
    }

    fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) -> gpui::Result<()> {
        let wide = self.size().width;
        for (r, (pieces, width)) in self.rows.iter().enumerate() {
            let left = if self.centred { (wide - *width) / 2. } else { px(0.) };
            let baseline = origin.y + self.row_height * r + self.ascent;
            for (line, x, lower) in pieces {
                let at = point(origin.x + left + *x, baseline + *lower - line.ascent);
                line.paint(at, line.ascent + line.descent, TextAlign::Left, None, window, cx)?;
            }
        }
        Ok(())
    }
}

/// A table laid out: each cell's text, size and where in its column it goes; the columns'
/// widths and the rows' heights.
pub struct Table {
    cells: Vec<Vec<Cell>>,
    columns: Vec<Pixels>,
    rows: Vec<Pixels>,
    row_height: Pixels,
}

struct Cell {
    line: WrappedLine,
    size: Size<Pixels>,
    xalign: f32,
    align: TextAlign,
}

/// A table's columns' widths, rows' heights and each cell's place in its column (0 left, 0.5
/// centred, 1 right), from its cells' sizes and directions (right to left?), as GTK nevis: a
/// column's alignment if it has one, else a right-to-left cell to the right. The columns run
/// left to right in a right-to-left table too, as there.
pub fn place(aligns: &[tables::Align], cells: &[Vec<(Size<Pixels>, bool)>]) -> (Vec<Pixels>, Vec<Pixels>, Vec<Vec<f32>>) {
    let mut columns: Vec<Pixels> = Vec::new();
    let mut rows = Vec::new();
    let mut xaligns = Vec::new();
    for row in cells {
        let mut tallest = px(0.);
        let mut places = Vec::new();
        for (column, &(size, rtl)) in row.iter().enumerate() {
            places.push(match aligns.get(column) {
                Some(tables::Align::Center) => 0.5,
                Some(tables::Align::Right) => 1.,
                Some(tables::Align::Left) => 0.,
                _ if rtl => 1.,
                _ => 0.,
            });
            if columns.len() <= column {
                columns.push(px(0.));
            }
            columns[column] = columns[column].max(size.width);
            tallest = tallest.max(size.height);
        }
        rows.push(tallest);
        xaligns.push(places);
    }
    (columns, rows, xaligns)
}

impl Table {
    /// The table `source` is, its cells' Markdown styled as Live Preview styles it (markup
    /// hidden), the header bold; long cells wrap, as in the rendered view.
    /// shortcut: cells show formulas and pictures as written; draw them with the rendered view
    /// (ticket 11).
    fn new(source: &str, font_size: Pixels, theme: &Theme, window: &Window) -> Option<Table> {
        let lines: Vec<&str> = source.lines().collect();
        let table = tables::Table::parse(&lines)?;
        let digit = window
            .text_system()
            .shape_line("0".into(), font_size, &[run(1, body(theme, FontWeight::NORMAL), hsla(theme.colors.text))], None)
            .width;
        let row_height = row_height(font_size);
        let mut cells = Vec::new();
        for (r, row) in table.rows().iter().enumerate() {
            let mut laid = Vec::new();
            for cell in row {
                let cell = cell.replace("\\|", "|");
                let view = styled_view(&cell);
                let mut runs = editor::runs_for(&view, None, theme, true);
                if r == 0 {
                    for run in &mut runs {
                        run.font.weight = FontWeight::BOLD;
                    }
                }
                let wrap = (display_width(&cell) > 30).then_some(digit * 30.);
                let line = window
                    .text_system()
                    .shape_text(view.text.clone().into(), font_size, &runs, wrap, None)
                    .ok()
                    .and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0)))
                    .unwrap_or_default();
                let mut size = line.size(row_height);
                if let Some(wrap) = wrap {
                    size.width = size.width.min(wrap);
                }
                laid.push(Cell {
                    line,
                    size,
                    xalign: 0.,
                    align: line_align(&view.text),
                });
            }
            cells.push(laid);
        }
        let sizes: Vec<Vec<_>> = cells
            .iter()
            .map(|row| row.iter().map(|c| (c.size, c.align == TextAlign::Right)).collect())
            .collect();
        let (columns, rows, xaligns) = place(table.aligns(), &sizes);
        for (row, places) in cells.iter_mut().zip(xaligns) {
            for (cell, xalign) in row.iter_mut().zip(places) {
                cell.xalign = xalign;
            }
        }
        Some(Table {
            cells,
            columns,
            rows,
            row_height,
        })
    }

    fn size(&self) -> Size<Pixels> {
        let gaps = |n: usize, gap: Pixels| gap * n.saturating_sub(1);
        size(
            px(2.) + CELL_SIDE * 2. + self.columns.iter().copied().sum::<Pixels>() + gaps(self.columns.len(), COLUMN_GAP),
            px(2.) + CELL_TOP * 2. + self.rows.iter().copied().sum::<Pixels>() + gaps(self.rows.len(), ROW_GAP),
        )
    }

    /// As the rendered view draws one: a rule under the header (in dim) and between the rows, no
    /// box; the header dim.
    fn paint(&self, origin: Point<Pixels>, room: Pixels, theme: &Theme, window: &mut Window, cx: &mut App) -> gpui::Result<()> {
        let c = &theme.colors;
        let frame = Bounds::new(origin, size(self.size().width.min(room), self.size().height));
        let mut result = Ok(());
        window.with_content_mask(Some(gpui::ContentMask { bounds: frame }), |window| {
            let mut row_top = origin.y + px(1.) + CELL_TOP;
            for (r, row) in self.cells.iter().enumerate() {
                let mut column_left = origin.x;
                for (cell, &column) in row.iter().zip(&self.columns) {
                    let x = (column_left + (column - cell.size.width) * cell.xalign).round();
                    let at = point(x, row_top.round());
                    let bounds = Bounds::new(at, cell.size);
                    if let Err(err) = cell.line.paint(at, self.row_height, cell.align, Some(bounds), window, cx) {
                        result = Err(err);
                    }
                    column_left += column + COLUMN_GAP;
                }
                row_top += self.rows[r] + ROW_GAP;
                if r + 1 < self.cells.len() {
                    let rule = (row_top - ROW_GAP / 2.).round();
                    let color = if r == 0 { Rgb { a: 0.5, ..c.dim } } else { c.border };
                    let width = column_left - COLUMN_GAP - origin.x;
                    window.paint_quad(fill(Bounds::new(point(origin.x, rule), size(width, px(1.))), hsla(color)));
                }
            }
        });
        result
    }
}

/// `text` as Live Preview shows a line nobody edits: markup hidden, nothing drawn over it.
fn styled_view(text: &str) -> View {
    let mut styled = Styling::parse(text.to_owned(), NOWHERE, true, 0);
    styled.marks.clear();
    styled.view(text, 0, &|_| usize::MAX)
}

/// No line is being edited.
pub const NOWHERE: std::ops::RangeInclusive<usize> = usize::MAX..=usize::MAX;

fn run(len: usize, font: Font, color: Hsla) -> TextRun {
    TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// An embedded note as drawn: a bar, its name, its paragraphs.
pub struct Embed {
    name: ShapedLine,
    paras: Vec<(WrappedLine, Pixels, TextAlign)>,
}

impl Embed {
    /// shortcut: its paragraphs styled as Live Preview styles them, but no blocks drawn in it;
    /// show it as the rendered view does once that is ported (ticket 11).
    fn new(title: &str, text: &str, room: Pixels, font_size: Pixels, theme: &Theme, window: &Window) -> Embed {
        let link = hsla(theme.colors.link);
        let name = window
            .text_system()
            .shape_line(title.to_owned().into(), font_size, &[run(title.len(), body(theme, FontWeight::BOLD), link)], None);
        let mut styled = Styling::parse(text.to_owned(), NOWHERE, true, 0);
        styled.marks.clear();
        let mut first = 0;
        let mut paras = Vec::new();
        for line in text.split('\n') {
            let view = styled.view(line, first, &|_| usize::MAX);
            first += line.chars().count() + 1;
            if view.fence {
                continue;
            }
            let size = font_size * editor::HEADING_SCALE[view.heading as usize];
            let runs = editor::runs_for(&view, None, theme, true);
            let shaped = window
                .text_system()
                .shape_text(view.text.clone().into(), size, &runs, Some((room - EMBED_INSET).max(px(40.))), None)
                .ok()
                .and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0)))
                .unwrap_or_default();
            paras.push((shaped, row_height(size), line_align(&view.text)));
        }
        Embed { name, paras }
    }

    fn height(&self) -> Pixels {
        let name = self.name.ascent + self.name.descent;
        name + NAME_GAP + self.paras.iter().map(|(line, h, _)| line.size(*h).height).sum::<Pixels>()
    }
}

/// What Live Preview draws for a block (see `style::blocks`).
#[allow(clippy::large_enum_variant, reason = "kept behind an `Rc`, one per block")]
pub enum Drawing {
    /// A picture, this big (smaller to fit).
    Picture(Arc<RenderImage>, Size<Pixels>),
    /// A formula block, centred.
    Math(Formula),
    Table(Table, Theme),
    Embed(Embed, Theme),
    /// A Mermaid diagram, centred (`diagrams`).
    Diagram(crate::diagrams::Diagram),
}

impl Drawing {
    /// How big it is drawn `room` pixels wide.
    pub fn size(&self, room: Pixels) -> Size<Pixels> {
        match self {
            Drawing::Picture(_, s) if s.width > room => size(room, s.height * (room / s.width)),
            Drawing::Picture(_, s) => *s,
            Drawing::Math(formula) => formula.size(),
            Drawing::Table(table, _) => table.size(),
            Drawing::Embed(embed, _) => size(room, embed.height()),
            Drawing::Diagram(diagram) => diagram.size,
        }
    }

    /// Drawn with its top at `origin.y`, in a column `room` wide from `origin.x`.
    fn paint(&self, origin: Point<Pixels>, room: Pixels, window: &mut Window, cx: &mut App) -> gpui::Result<()> {
        let s = self.size(room);
        match self {
            Drawing::Picture(image, _) => {
                let bounds = Bounds::new(point(origin.x.round(), origin.y), s);
                window.paint_image(bounds, bounds, Default::default(), image.clone(), 0, false)
            }
            Drawing::Math(formula) => formula.paint(point((origin.x + (room - s.width) / 2.).round(), origin.y), window, cx),
            Drawing::Diagram(diagram) => diagram.paint(point(origin.x + (room - s.width) / 2., origin.y), window, cx),
            Drawing::Table(table, theme) => table.paint(origin, room, theme, window, cx),
            Drawing::Embed(embed, theme) => {
                // A bar down its side and its name, as the rendered view shows an embedded note.
                let link = theme.colors.link;
                window.paint_quad(fill(Bounds::new(origin, size(px(3.), s.height)), hsla(Rgb { a: 0.9, ..link })));
                let left = origin.x + EMBED_INSET;
                let name_height = embed.name.ascent + embed.name.descent;
                embed.name.paint(point(left, origin.y), name_height, TextAlign::Left, None, window, cx)?;
                let mut y = origin.y + name_height + NAME_GAP;
                let width = room - EMBED_INSET;
                for (line, height, align) in &embed.paras {
                    let h = line.size(*height).height;
                    line.paint(point(left, y), *height, *align, Some(Bounds::new(point(left, y), size(width, h))), window, cx)?;
                    y += h;
                }
                Ok(())
            }
        }
    }
}

/// The local file a picture's or an embed's `target` names: beside the note (`folder`).
/// shortcut: not looked for through the vault as GTK nevis does; upgrade with the folder
/// sidebar (ticket 13).
fn local(target: &str, folder: &Path) -> Option<std::path::PathBuf> {
    (!links::has_scheme(target)).then(|| folder.join(links::decode(target)))
}

/// The size asked for a picture: its width, and maybe its height.
pub type Asked = Option<(i32, Option<i32>)>;

/// A picture's file and the size asked for (Obsidian's `|300`, `|300x200`), from its Markdown
/// (`![…](…)`, `![[…]]`); none for one on the web, as GTK nevis.
pub fn picture_source(source: &str, folder: &Path) -> Option<(std::path::PathBuf, Asked)> {
    use pulldown_cmark::{Event, Tag, TagEnd};
    let (mut url, mut alt) = (None, String::new());
    for (event, _) in events(source) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => url = Some(dest_url.to_string()),
            Event::Text(text) if url.is_some() => alt.push_str(&text),
            Event::End(TagEnd::Image) => break,
            _ => {}
        }
    }
    Some((local(&url?, folder)?, caption_and_size(&alt).1))
}

/// How big a picture `pixels` big is shown: at most 720 px wide unless a size is given, keeping
/// its shape unless both sides are (GTK nevis's `picture_box`).
pub fn picture_size(pixels: Size<f32>, asked: Asked) -> Size<Pixels> {
    let (w, h) = (pixels.width.max(1.), pixels.height.max(1.));
    let (width, height) = match asked {
        Some((width, Some(height))) => (width as f32, height as f32),
        Some((width, None)) => (width as f32, h * width as f32 / w),
        None => (w.min(PICTURE_WIDTH), h * w.min(PICTURE_WIDTH) / w),
    };
    size(px(width), px(height))
}

/// The pictures in a row under their line, each `(width, height)`: shrunk alike to fit `room`.
pub fn row(pictures: &[Size<Pixels>], room: Pixels) -> Vec<Size<Pixels>> {
    let gaps = PICTURE_GAP * pictures.len().saturating_sub(1);
    let wide: Pixels = pictures.iter().map(|s| s.width).sum();
    let shrink = if wide + gaps > room && wide > px(0.) { ((room - gaps) / wide).max(0.05) } else { 1. };
    pictures.iter().map(|s| size(s.width * shrink, s.height * shrink)).collect()
}

/// A block that is not a picture (pictures load in the background: `Editor::picture`), made
/// from its Markdown `source`; `None` when it can't be drawn, and then it shows as written.
pub fn make(block: Block, source: &str, folder: &Path, room: Pixels, font_size: Pixels, theme: &Theme, window: &Window) -> Option<Drawing> {
    match block {
        Block::Table => Table::new(source, font_size, theme, window).map(|t| Drawing::Table(t, theme.clone())),
        Block::Math => {
            let latex = source.trim().strip_prefix("$$")?.strip_suffix("$$")?.trim();
            Some(Drawing::Math(Formula::new(latex, false, font_size * 1.15, hsla(theme.colors.text), window)))
        }
        Block::Embed => {
            let (title, text) = embedded(source, folder)?;
            Some(Drawing::Embed(Embed::new(&title, &text, room, font_size, theme, window), theme.clone()))
        }
        Block::Chart => crate::diagrams::make(source, room, font_size, theme, window).map(Drawing::Diagram),
        Block::Image => None,
    }
}

/// The note an embed (`![[Note]]`, `![[Note#Heading]]`, `![](Note.md)`) shows: its title (its
/// name, and the heading) and its text (that part of it); none when it isn't a note there.
/// shortcut: read on the UI thread, once per drawing (notes are small); move it to the
/// background if a slow disk shows.
fn embedded(source: &str, folder: &Path) -> Option<(String, String)> {
    use pulldown_cmark::{Event, Tag};
    let url = events(source).find_map(|(event, _)| match event {
        Event::Start(Tag::Image { dest_url, .. }) => Some(dest_url.to_string()),
        _ => None,
    })?;
    let target = links::split(&url);
    let mut path = local(&target.path, folder)?;
    if path.extension().is_none() {
        path.set_extension("md");
    }
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")) {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let name = path.file_stem()?.to_string_lossy().into_owned();
    Some(match &target.heading {
        Some(heading) => (format!("{name} \u{203A} {heading}"), nevis_core::markdown::section(&text, heading)),
        None => (name, text),
    })
}

/// Where a mark covering drawn bytes `range` of a paragraph laid out as `lines` sits (relative
/// to the paragraph): its first piece on screen, or the caret's place (empty) when it covers
/// nothing.
fn span(lines: &Lines, range: Range<usize>) -> Bounds<Pixels> {
    lines.spans(range.start, range.end).into_iter().next().unwrap_or_else(|| {
        let at = lines.caret(range.start);
        Bounds::new(at, size(px(0.), lines.line_height))
    })
}

/// The square of a checkbox over a task's "[ ]" (drawn bytes `range`), as GTK nevis: 0.7 of the
/// row high (never wider than the "[ ]"), centred on it.
pub fn task_box(lines: &Lines, range: Range<usize>) -> Bounds<Pixels> {
    let b = span(lines, range);
    let side = (b.size.height * 0.7).min(b.size.width).round();
    let left = (b.origin.x + (b.size.width - side) / 2.).round();
    let top = (b.origin.y + (b.size.height - side) / 2.).round();
    Bounds::new(point(left, top), size(side, side))
}

/// Checkboxes drawn: each one's square on screen, with its "[ ]"'s bytes.
pub type Tasks = Vec<(Bounds<Pixels>, Range<usize>)>;

/// The task whose checkbox (2 px round it, the whole row high) is at `p`: its "[ ]"'s bytes.
pub fn task_at(tasks: &[(Bounds<Pixels>, Range<usize>)], p: Point<Pixels>) -> Option<Range<usize>> {
    tasks
        .iter()
        .find(|(b, _)| p.x >= b.left() - px(2.) && p.x <= b.right() + px(2.) && p.y >= b.top() && p.y < b.bottom())
        .map(|(_, range)| range.clone())
}

/// What a click on a task's box writes over the mark in its "[ ]" (`mark`, its bytes `at`):
/// a tick in an empty box, a space in a ticked one, as GTK nevis's `tick`.
pub fn tick(mark: char, at: usize) -> (Range<usize>, &'static str) {
    (at..at + mark.len_utf8(), if mark == ' ' { "x" } else { " " })
}

/// Everything about one paragraph that the marks over it need.
pub struct Para<'a> {
    pub view: &'a View,
    pub lines: &'a Lines,
    /// Its top-left corner on screen, and the text column's width.
    pub origin: Point<Pixels>,
    pub width: Pixels,
    pub font_size: Pixels,
}

/// The marks drawn over a paragraph (`found`: each with the drawn bytes it covers), as GTK
/// nevis's `draw_marks`; and each checkbox's square on screen with its source bytes `[ ]`
/// (`sources`, in the same order as the tasks in `found`).
pub fn marks(
    para: &Para,
    found: &[(Range<usize>, &Mark)],
    theme: &Theme,
    formula: &dyn Fn(&str, Pixels) -> Rc<Formula>,
    window: &Window,
) -> (Vec<Paint>, Vec<Bounds<Pixels>>) {
    let c = &theme.colors;
    let mut out = Vec::new();
    let mut tasks = Vec::new();
    let at = |b: Bounds<Pixels>| Bounds::new(para.origin + b.origin, b.size);
    for (range, mark) in found {
        match mark {
            Mark::Bullet => {
                let b = at(span(para.lines, range.clone()));
                let r = (b.size.height * 0.12).max(px(2.5));
                let centre = b.center();
                let dot = Bounds::new(centre - point(r, r), size(r * 2., r * 2.));
                out.push(Paint::Quad(fill(dot, hsla(c.bullet)).corner_radii(r)));
            }
            Mark::Task(done) => {
                let square = at(task_box(para.lines, range.clone()));
                tasks.push(square);
                if *done {
                    out.push(Paint::Quad(fill(square, hsla(c.accent)).corner_radii(px(3.))));
                    out.push(Paint::Tick(square, hsla(c.background)));
                } else {
                    out.push(Paint::Quad(outline(square, hsla(c.dim), gpui::BorderStyle::Solid).corner_radii(px(3.)).border_widths(px(1.5))));
                }
            }
            Mark::Rule => {
                let b = at(span(para.lines, range.clone()));
                let y = (b.origin.y + b.size.height / 2.).round();
                out.push(Paint::Quad(fill(
                    Bounds::new(point(para.origin.x, y), size(para.width, px(1.))),
                    hsla(c.rule),
                )));
            }
            Mark::Title(title, kind) => {
                let b = at(span(para.lines, range.clone()));
                let view = styled_view(title);
                let color = hsla(callout_color(kind, theme));
                let mut runs = editor::runs_for(&view, None, theme, true);
                for run in &mut runs {
                    run.font.weight = FontWeight::BOLD;
                    run.color = color;
                }
                let line = window.text_system().shape_line(view.text.clone().into(), para.font_size, &runs, None);
                // A right-to-left title starts at the right edge, as its paragraph would.
                let x = if bidi::first_strong_rtl(&view.text) {
                    para.origin.x + para.width - line.width
                } else {
                    b.origin.x
                };
                out.push(Paint::Text(line, point(x, b.origin.y), b.size.height));
            }
            Mark::Math(latex) => {
                // Over what is kept of its source: as wide as it is, or shrunk to fit.
                let b = at(span(para.lines, range.clone()));
                let mut drawn = formula(latex, para.font_size);
                let wide = drawn.size().width;
                if wide > b.size.width && b.size.width > px(0.) {
                    drawn = formula(latex, para.font_size * (b.size.width / wide));
                }
                let tall = drawn.size().height;
                out.push(Paint::Formula(drawn, point(b.origin.x, b.origin.y + (b.size.height - tall) / 2.)));
            }
        }
    }
    (out, tasks)
}

/// A panel behind lines `top..bottom` (on screen) of a text column from `left`, `width` wide:
/// a callout's or code block's rounded box, or a quote's bar (down the right side in a
/// right-to-left quote), as GTK nevis's `draw_panels`.
pub fn panel(look: crate::markdown::Panel, rtl: bool, top: Pixels, bottom: Pixels, left: Pixels, width: Pixels, theme: &Theme) -> PaintQuad {
    use crate::markdown::Panel;
    let c = &theme.colors;
    let (start, end) = (left - PANEL_OUT, left + width + PANEL_OUT);
    match look {
        Panel::Quote => {
            let x = if rtl { end - px(3.) } else { start };
            fill(Bounds::from_corners(point(x, top - px(1.)), point(x + px(3.), bottom + px(1.))), hsla(Rgb { a: 0.7, ..c.accent }))
        }
        Panel::Callout(kind) => {
            let color = Rgb { a: 0.10, ..callout_color(kind, theme) };
            fill(Bounds::from_corners(point(start, top - PANEL_PAD), point(end, bottom + PANEL_PAD)), hsla(color)).corner_radii(px(8.))
        }
        // shortcut: the code in it is one colour; `syntax.rs` colours whole code files only.
        // Colour each fence by its language with it (GTK nevis's `render::code_colours`).
        Panel::Code => fill(
            Bounds::from_corners(point(start, top - PANEL_PAD), point(end, bottom + PANEL_PAD)),
            hsla(c.code_background),
        )
        .corner_radii(px(8.)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::WrappedLineLayout;

    fn laid(text: &str) -> Lines {
        let layout = WrappedLineLayout {
            unwrapped_layout: Arc::new(crate::bidi::tests::shape(text)),
            wrap_boundaries: Default::default(),
            wrap_width: None,
        };
        Lines::new(text, [&layout], px(600.), px(24.))
    }

    #[test]
    fn a_checkbox_sits_on_its_brackets_in_either_direction() {
        for text in ["[ ] buy milk", "[ ] شیر بخر"] {
            let lines = laid(text);
            let square = task_box(&lines, 0..3);
            let brackets = span(&lines, 0..3);
            // Never wider than the brackets (but for the rounding to whole pixels).
            assert!(square.size.width > px(0.) && square.size.width <= brackets.size.width + px(0.5), "{text}");
            assert!((square.center().x - brackets.center().x).abs() <= px(1.), "{text}");
            assert!(square.top() >= px(0.) && square.bottom() <= px(24.));
            // Clicks on it (and 2 px round it) find it, clicks beside it don't.
            let tasks = [(square, 10..13)];
            assert_eq!(task_at(&tasks, square.center()), Some(10..13));
            assert_eq!(task_at(&tasks, point(square.right() + px(1.), square.top())), Some(10..13));
            assert_eq!(task_at(&tasks, point(square.right() + px(5.), square.top())), None);
            assert_eq!(task_at(&tasks, point(square.left(), square.bottom())), None);
        }
        // A Persian task's box is at the right end of its line, an English one at the left.
        assert!(task_box(&laid("[ ] شیر بخر"), 0..3).left() > px(300.));
        assert!(task_box(&laid("[ ] buy milk"), 0..3).left() < px(50.));
    }

    #[test]
    fn a_tick_flips_the_mark_only() {
        let note = "- [ ] a\n- [x] b\n- [X] c";
        let (at, mark) = (3, ' ');
        assert_eq!(tick(mark, at), (3..4, "x"));
        let (range, text) = tick('x', 11);
        assert_eq!((&note[range.clone()], text), ("x", " "));
        assert_eq!(tick('X', 19).1, " ");
        // A wide mark is replaced whole.
        assert_eq!(tick('✓', 3), (3..6, " "));
    }

    #[test]
    fn table_columns_fit_their_widest_cell_and_rtl_cells_go_right() {
        let s = |w: f32, h: f32| size(px(w), px(h));
        let cells = vec![
            vec![(s(40., 20.), false), (s(30., 20.), true), (s(10., 20.), false)],
            vec![(s(90., 20.), false), (s(50., 40.), true), (s(70., 20.), false)],
        ];
        let aligns = [tables::Align::None, tables::Align::None, tables::Align::Center];
        let (columns, rows, places) = place(&aligns, &cells);
        assert_eq!(columns, [px(90.), px(50.), px(70.)]);
        assert_eq!(rows, [px(20.), px(40.)]);
        // Persian cells to the right of their column, others left; a column's own alignment wins.
        assert_eq!(places, [vec![0., 1., 0.5], vec![0., 1., 0.5]]);
        let right = [tables::Align::Left, tables::Align::Left, tables::Align::Right];
        assert_eq!(place(&right, &cells).2[0], [0., 0., 1.]);
    }

    #[test]
    fn pictures_keep_their_shape_and_shrink_to_fit() {
        let s = |w: f32, h: f32| Size { width: w, height: h };
        assert_eq!(picture_size(s(1000., 500.), None), size(px(720.), px(360.)));
        assert_eq!(picture_size(s(100., 50.), None), size(px(100.), px(50.)));
        assert_eq!(picture_size(s(100., 50.), Some((300, None))), size(px(300.), px(150.)));
        assert_eq!(picture_size(s(100., 50.), Some((30, Some(70)))), size(px(30.), px(70.)));
        let shrunk = row(&[size(px(300.), px(100.)), size(px(300.), px(200.))], px(308.));
        assert_eq!(shrunk, [size(px(150.), px(50.)), size(px(150.), px(100.))]);
        let folder = Path::new("/notes");
        let (path, asked) = picture_source("![[cat.png|300]]", folder).unwrap();
        assert_eq!((path, asked), (folder.join("cat.png"), Some((300, None))));
        assert_eq!(picture_source("![a|20x30](my%20cat.png)", folder).unwrap(), (folder.join("my cat.png"), Some((20, Some(30)))));
        assert_eq!(picture_source("![](https://x.org/cat.png)", folder), None);
    }
}
