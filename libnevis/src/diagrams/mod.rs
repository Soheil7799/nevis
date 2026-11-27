//! Mermaid diagrams Live Preview draws in place of their fences, as GTK nevis's `flowchart.rs`,
//! `sequence.rs`, `gantt.rs` and `classes.rs`: read and laid out by nevis-core, painted here.
//!
//! Each kind records what it draws on a `Canvas`, in the diagram's own pixels (as the GTK
//! snapshot); `Canvas::finish` moves it to the top left and shrinks it to the room there is,
//! shaping its words again at the smaller size. A `Diagram` then paints at any origin.

mod classes;
mod flowchart;
mod gantt;
mod sequence;

use gpui::{
    App, Bounds, FontWeight, Hsla, PathBuilder, Pixels, Point, SharedString, Size, TextAlign, TextRun, Window,
    WrappedLine, fill, point, px, size,
};
use gpui::{LineJoin, PathStyle, StrokeOptions};

use crate::lines::line_align;
use crate::theme::{Style, hsla};
use nevis_core::color::Rgb;

/// The diagram a Mermaid block's `source` (its fences included) is, drawn at most `room` wide
/// in text `font_size` big; `None` for a kind nevis doesn't draw (it shows as written, as in
/// GTK nevis): flowcharts, state, class, Gantt and sequence diagrams, tried in that order.
pub fn make(source: &str, room: Pixels, font_size: Pixels, theme: &Style, window: &Window) -> Option<Diagram> {
    let code = code(source);
    let pen = Pen { theme, font_size, window };
    let canvas = if let Some(chart) = nevis_core::flowchart::parse(&code).or_else(|| nevis_core::state::parse(&code)) {
        flowchart::draw(&chart, &pen)
    } else if let Some(diagram) = nevis_core::classes::parse(&code) {
        classes::draw(&diagram, &pen)
    } else if let Some(gantt) = nevis_core::gantt::parse(&code) {
        gantt::draw(&gantt, &pen)
    } else {
        sequence::draw(&nevis_core::sequence::parse(&code)?, &pen)
    };
    Some(canvas.finish(room, &pen))
}

/// The lines between a fenced block's fences.
fn code(source: &str) -> String {
    let fence = |line: &&str| line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
    source.lines().skip(1).take_while(|line| !fence(line)).collect::<Vec<_>>().join("\n")
}

/// How much a diagram `width` wide is shrunk to fit `room` (never grown).
pub fn fit(width: f32, room: f32) -> f32 {
    if width > room && width > 0. { (room / width).max(0.05) } else { 1. }
}

/// Where text goes and how it looks: the theme, the body font's size, the window to shape in.
pub struct Pen<'a> {
    /// The colours.
    pub theme: &'a Style,
    /// The body text's size.
    pub font_size: Pixels,
    window: &'a Window,
}

impl Pen<'_> {
    /// The colour `pick` takes from the theme, at `alpha` of its opacity.
    pub fn color(&self, pick: fn(&nevis_core::palettes::Colors) -> Rgb, alpha: f32) -> Hsla {
        let c = pick(&self.theme.colors);
        hsla(Rgb { a: c.a * f64::from(alpha), ..c })
    }

    /// `text` in `color`, its rows centred (or each to its own side), wrapped at `wrap` when it
    /// is wider.
    pub fn label(&self, text: &str, color: Hsla, centred: bool, wrap: Option<f32>) -> Label {
        self.styled(&[(text, FontWeight::NORMAL)], color, 1., centred, wrap)
    }

    /// Pieces of text at their weights, `scale` times the body size.
    pub fn styled(&self, pieces: &[(&str, FontWeight)], color: Hsla, scale: f32, centred: bool, wrap: Option<f32>) -> Label {
        let mut text = String::new();
        let mut runs = Vec::new();
        for (piece, weight) in pieces {
            for (len, persian) in crate::fonts::by_script(piece) {
                // Persian named per run: a fallback font loses bold (see `fonts::by_script`).
                let family = if persian { crate::fonts::PERSIAN.into() } else { self.theme.body.clone() };
                runs.push(TextRun {
                    len,
                    font: crate::fonts::font(family, *weight),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            text.push_str(piece);
        }
        let mut label = Label {
            text: text.into(),
            runs,
            font_size: self.font_size * scale,
            centred,
            wrap: None,
            lines: std::rc::Rc::from(Vec::new()),
            line_height: px(0.),
            size: Size::default(),
        };
        label.shape(self.window);
        if let Some(wrap) = wrap.filter(|&w| label.size.width > px(w)) {
            label.wrap = Some(px(wrap));
            label.shape(self.window);
        }
        label
    }
}

/// Words on a diagram, shaped: one `WrappedLine` per hard line.
#[derive(Clone)]
pub struct Label {
    text: SharedString,
    runs: Vec<TextRun>,
    font_size: Pixels,
    centred: bool,
    wrap: Option<Pixels>,
    lines: std::rc::Rc<[WrappedLine]>,
    line_height: Pixels,
    /// Its size, laid out.
    pub size: Size<Pixels>,
}

impl Label {
    fn shape(&mut self, window: &Window) {
        let text = window.text_system();
        self.lines = text
            .shape_text(self.text.clone(), self.font_size, &self.runs, self.wrap, None)
            .map(|lines| lines.into_vec())
            .unwrap_or_default()
            .into();
        self.line_height = (self.font_size * 1.3).round();
        let rows = self.lines.iter().map(|line| line.wrap_boundaries.len() + 1).sum::<usize>();
        let width = self
            .lines
            .iter()
            .zip(self.text.split('\n'))
            .map(|(line, text)| widest_row(line, text))
            .fold(px(0.), Pixels::max);
        self.size = size(width, self.line_height * rows.max(1));
    }

    /// Width and height in the diagram's pixels, as nevis-core's layouts take them.
    pub fn wh(&self) -> (f64, f64) {
        (f64::from(self.size.width), f64::from(self.size.height))
    }

    fn scaled(&self, scale: f32, window: &Window) -> Label {
        let mut label = self.clone();
        if scale != 1. {
            label.font_size = self.font_size * scale;
            label.wrap = self.wrap.map(|w| w * scale);
            label.shape(window);
        }
        label
    }

    fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) -> gpui::Result<()> {
        let mut y = origin.y;
        for (line, text) in self.lines.iter().zip(self.text.split('\n')) {
            let height = line.size(self.line_height).height;
            let align = align(text, self.centred);
            let bounds = Bounds::new(point(origin.x, y), size(self.size.width, height));
            line.paint(point(origin.x, y), self.line_height, align, Some(bounds), window, cx)?;
            y += height;
        }
        Ok(())
    }
}

/// How a row of a label sits: centred, or (left aligned) to the side its own words start on, as
/// Pango sets a right-to-left paragraph.
pub fn align(text: &str, centred: bool) -> TextAlign {
    if centred { TextAlign::Center } else { line_align(text) }
}

/// The widest drawn row of a hard line (its wrap width is often wider than what fits in it).
pub fn widest_row(line: &gpui::WrappedLineLayout, text: &str) -> Pixels {
    crate::bidi::wrapped_rows(line, text).iter().map(|row| row.width).fold(px(0.), Pixels::max)
}

/// A piece of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    /// Starts a new piece here.
    Move(Point<Pixels>),
    /// A straight line to here.
    Line(Point<Pixels>),
    /// A quadratic curve: its control point, then where it ends.
    Curve(Point<Pixels>, Point<Pixels>),
    /// An elliptical arc with these radii, the short way round clockwise (`sweep`) or not, to.
    Arc(Point<Pixels>, bool, Point<Pixels>),
    /// Back to the piece's start.
    Close,
}

/// How a path is drawn: filled, or stroked this wide (dashed 3, 4 or not).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    /// Filled.
    Fill,
    /// Stroked this wide, dashed when `true`.
    Stroke(f32, bool),
}

enum Item {
    /// A box: its corners' radius, its fill, its border (width and colour).
    Box(Bounds<Pixels>, Pixels, Option<Hsla>, Option<(Pixels, Hsla)>),
    Path(Vec<Op>, Ink, Hsla),
    /// Words with their top left corner here.
    Text(Label, Point<Pixels>),
}

/// What a diagram draws, in its own pixels, in order (later over earlier).
#[derive(Default)]
pub struct Canvas {
    items: Vec<Item>,
    /// What it covers: (left, top), (right, bottom).
    min: Point<Pixels>,
    max: Point<Pixels>,
}

/// A point from a layout's coordinates.
pub fn p(x: f64, y: f64) -> Point<Pixels> {
    point(px(x as f32), px(y as f32))
}

/// Bounds from a layout's rectangle.
pub fn rect(r: &nevis_core::flowchart::Rect) -> Bounds<Pixels> {
    Bounds::new(p(r.x, r.y), size(px(r.width as f32), px(r.height as f32)))
}

impl Canvas {
    /// One that covers (0, 0) to `width` × `height` at least.
    pub fn new(width: f64, height: f64) -> Canvas {
        Canvas { items: Vec::new(), min: point(px(0.), px(0.)), max: p(width, height) }
    }

    /// Grows what it covers to hold `bounds`.
    pub fn cover(&mut self, bounds: Bounds<Pixels>) {
        self.min = point(self.min.x.min(bounds.left()), self.min.y.min(bounds.top()));
        self.max = point(self.max.x.max(bounds.right()), self.max.y.max(bounds.bottom()));
    }

    /// A box: its corners' radius, its fill, its border (width and colour).
    pub fn boxed(&mut self, bounds: Bounds<Pixels>, radius: f32, fill: Option<Hsla>, border: Option<(f32, Hsla)>) {
        self.items.push(Item::Box(bounds, px(radius), fill, border.map(|(w, c)| (px(w), c))));
    }

    /// A path, filled or stroked (nothing for no ops).
    pub fn path(&mut self, ops: Vec<Op>, ink: Ink, color: Hsla) {
        if !ops.is_empty() {
            self.items.push(Item::Path(ops, ink, color));
        }
    }

    /// Words with their top-left corner at `top_left`.
    pub fn text(&mut self, label: &Label, top_left: Point<Pixels>) {
        self.items.push(Item::Text(label.clone(), top_left));
    }

    /// Words centred on `centre`.
    pub fn centred(&mut self, label: &Label, centre: Point<Pixels>) {
        let s = label.size;
        self.text(label, point(centre.x - s.width / 2., centre.y - s.height / 2.));
    }

    /// Moved to the top left of what it covers and shrunk to fit `room`.
    fn finish(self, room: Pixels, pen: &Pen) -> Diagram {
        let wide = self.max - self.min;
        let scale = fit(f32::from(wide.x), f32::from(room));
        let at = |q: Point<Pixels>| point((q.x - self.min.x) * scale, (q.y - self.min.y) * scale);
        let items = self
            .items
            .into_iter()
            .map(|item| match item {
                Item::Box(b, r, f, border) => Item::Box(
                    Bounds::new(at(b.origin), size(b.size.width * scale, b.size.height * scale)),
                    r * scale,
                    f,
                    border,
                ),
                Item::Path(ops, ink, color) => {
                    let ops = ops
                        .into_iter()
                        .map(|op| match op {
                            Op::Move(q) => Op::Move(at(q)),
                            Op::Line(q) => Op::Line(at(q)),
                            Op::Curve(c, q) => Op::Curve(at(c), at(q)),
                            Op::Arc(r, sweep, q) => Op::Arc(point(r.x * scale, r.y * scale), sweep, at(q)),
                            Op::Close => Op::Close,
                        })
                        .collect();
                    Item::Path(ops, ink, color)
                }
                Item::Text(label, q) => Item::Text(label.scaled(scale, pen.window), at(q)),
            })
            .collect();
        Diagram { items, size: size(wide.x * scale, wide.y * scale) }
    }
}

/// A diagram ready to paint: what it draws from its top left corner, and how big it is.
pub struct Diagram {
    items: Vec<Item>,
    /// Its size.
    pub size: Size<Pixels>,
}

impl Diagram {
    /// Painted with its top left corner at `origin`.
    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) -> gpui::Result<()> {
        // Whole pixels, so lines stay sharp as it scrolls.
        let origin = point(origin.x.round(), origin.y.round());
        for item in &self.items {
            match item {
                Item::Box(b, radius, background, border) => {
                    let bounds = Bounds::new(origin + b.origin, b.size);
                    let mut quad = fill(bounds, background.unwrap_or(gpui::transparent_black())).corner_radii(*radius);
                    if let Some((width, color)) = border {
                        quad = quad.border_widths(*width).border_color(*color);
                    }
                    window.paint_quad(quad);
                }
                Item::Path(ops, ink, color) => {
                    let mut path = match ink {
                        Ink::Fill => PathBuilder::fill(),
                        Ink::Stroke(width, dashed) => {
                            let path = PathBuilder::stroke(px(*width)).with_style(PathStyle::Stroke(StrokeOptions {
                                line_width: *width,
                                line_join: LineJoin::Round,
                                ..Default::default()
                            }));
                            if *dashed { path.dash_array(&[px(3.), px(4.)]) } else { path }
                        }
                    };
                    for op in ops {
                        match *op {
                            Op::Move(q) => path.move_to(origin + q),
                            Op::Line(q) => path.line_to(origin + q),
                            Op::Curve(c, q) => path.curve_to(origin + q, origin + c),
                            Op::Arc(r, sweep, q) => path.arc_to(r, px(0.), false, sweep, origin + q),
                            Op::Close => path.close(),
                        }
                    }
                    window.paint_path(path.build()?, *color);
                }
                Item::Text(label, q) => label.paint(origin + *q, window, cx)?,
            }
        }
        Ok(())
    }
}

/// A circle round `centre`, as a path (two half arcs).
pub fn circle(centre: Point<Pixels>, radius: f32) -> Vec<Op> {
    let r = px(radius);
    vec![
        Op::Move(point(centre.x - r, centre.y)),
        Op::Arc(point(r, r), true, point(centre.x + r, centre.y)),
        Op::Arc(point(r, r), true, point(centre.x - r, centre.y)),
        Op::Close,
    ]
}

/// A closed polygon through `points`.
pub fn polygon(points: &[Point<Pixels>]) -> Vec<Op> {
    let mut ops: Vec<Op> = points.iter().enumerate().map(|(i, &q)| if i == 0 { Op::Move(q) } else { Op::Line(q) }).collect();
    ops.push(Op::Close);
    ops
}

/// The straight distance from `a` to `b`.
pub fn distance(a: Point<Pixels>, b: Point<Pixels>) -> f32 {
    f32::from(a.x - b.x).hypot(f32::from(a.y - b.y))
}

/// The point `by` from `from` on the way to `to`.
pub fn towards(from: Point<Pixels>, to: Point<Pixels>, by: f32) -> Point<Pixels> {
    let length = distance(from, to).max(0.001);
    point(from.x + (to.x - from.x) * (by / length), from.y + (to.y - from.y) * (by / length))
}

/// An arrowhead's three corners at `tip`, coming from `from`: `length` long, `half` of its
/// base's width each side.
pub fn head(tip: Point<Pixels>, from: Point<Pixels>, length: f32, half: f32) -> [Point<Pixels>; 3] {
    let d = distance(tip, from).max(0.001);
    let (dx, dy) = (f32::from(tip.x - from.x) / d, f32::from(tip.y - from.y) / d);
    let base = point(tip.x - px(dx * length), tip.y - px(dy * length));
    let side = point(px(-dy * half), px(dx * half));
    [tip, base + side, base - side]
}

/// An × of `radius` round `centre`, as a path.
pub fn cross(centre: Point<Pixels>, radius: f32) -> Vec<Op> {
    let r = px(radius);
    vec![
        Op::Move(point(centre.x - r, centre.y - r)),
        Op::Line(point(centre.x + r, centre.y + r)),
        Op::Move(point(centre.x + r, centre.y - r)),
        Op::Line(point(centre.x - r, centre.y + r)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::WrappedLineLayout;
    use std::sync::Arc;

    fn near(a: Point<Pixels>, x: f32, y: f32) -> bool {
        (f32::from(a.x) - x).abs() < 0.01 && (f32::from(a.y) - y).abs() < 0.01
    }

    #[test]
    fn an_arrowhead_points_along_its_line() {
        // Coming down to (10, 20): its base 9 above, 4.5 each side.
        let [tip, a, b] = head(p(10., 20.), p(10., 0.), 9., 4.5);
        assert!(near(tip, 10., 20.) && near(a, 5.5, 11.) && near(b, 14.5, 11.));
        // Coming in from the right, to the left.
        let [_, a, b] = head(p(0., 0.), p(30., 0.), 9., 4.5);
        assert!(near(a, 9., -4.5) && near(b, 9., 4.5));
        // A line of no length still makes a head (not NaN).
        assert!(head(p(1., 1.), p(1., 1.), 9., 4.5).iter().all(|q| f32::from(q.x).is_finite()));
        assert!(near(towards(p(0., 0.), p(3., 4.), 5.), 3., 4.));
    }

    #[test]
    fn wide_diagrams_shrink_to_fit_and_small_ones_keep_their_size() {
        assert_eq!(fit(400., 600.), 1.);
        assert_eq!(fit(1200., 600.), 0.5);
        assert!(fit(1e9, 1.) >= 0.05);
        assert_eq!(fit(0., 0.), 1.);
    }

    #[test]
    fn the_code_is_what_is_between_the_fences() {
        assert_eq!(code("```mermaid\ngraph TD\nA-->B\n```"), "graph TD\nA-->B");
        assert_eq!(code("~~~mermaid\npie\n~~~\n"), "pie");
    }

    #[test]
    fn persian_labels_sit_right_and_measure_their_rows() {
        assert_eq!(align("سلام دنیا", false), TextAlign::Right);
        assert_eq!(align("hello سلام", false), TextAlign::Left);
        assert_eq!(align("سلام", true), TextAlign::Center);
        for text in ["پایگاه داده", "Read the logs"] {
            let layout = crate::bidi::tests::shape(text);
            let width = layout.width;
            let line = WrappedLineLayout { unwrapped_layout: Arc::new(layout), wrap_boundaries: Default::default(), wrap_width: Some(px(500.)) };
            // The row's width, not the (wider) wrap width.
            assert!(widest_row(&line, text) > px(10.) && (widest_row(&line, text) - width).abs() < px(0.5), "{text}");
        }
    }
}
