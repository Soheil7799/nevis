//! Flowcharts (and state diagrams, read as flowcharts) drawn as GTK nevis's `flowchart.rs`
//! draws them: subgraphs' boxes, then the edges, the nodes, and the edges' labels on top.

use gpui::{Bounds, Hsla, Pixels, Point, point, px, size};
use nevis_core::flowchart::{Chart, Direction, Edge, End, Layout, Line, Shape, layout};

use super::{Canvas, Ink, Op, Pen, circle, cross, distance, head, p, polygon, rect, towards};

/// Room inside a node around its label.
const PAD_X: f64 = 14.0;
const PAD_Y: f64 = 9.0;
/// Labels wider than this wrap.
const WRAP: f32 = 220.0;
/// Arrowhead length; slant of `[/ /]` sides; height of a cylinder's top and bottom.
const ARROW: f32 = 9.0;
const SLANT: f64 = 12.0;
const CAP: f64 = 6.0;
/// Room round a subgraph's nodes in its box, and above them for its name.
const GROUP_PAD: f32 = 12.0;
const GROUP_NAME: f32 = 20.0;

pub fn draw(chart: &Chart, pen: &Pen) -> Canvas {
    let ink = pen.color(|c| c.text, 1.);
    let labelled = |text: &str| pen.label(text, ink, true, Some(WRAP));
    let nodes: Vec<_> = chart.nodes.iter().map(|node| labelled(&node.label)).collect();
    let quote = pen.color(|c| c.quote, 1.);
    let words: Vec<_> = chart
        .edges
        .iter()
        .map(|edge| (!edge.label.is_empty()).then(|| pen.label(&edge.label, quote, true, Some(WRAP))))
        .collect();
    // A bar lies across the way the arrows run.
    let across = matches!(chart.direction, Direction::Right | Direction::Left);
    let sizes: Vec<(f64, f64)> = chart
        .nodes
        .iter()
        .zip(&nodes)
        .map(|(node, label)| {
            let (w, h) = label.wh();
            let (width, height) = outer_size(node.shape, w, h);
            if node.shape == Shape::Bar && across { (height, width) } else { (width, height) }
        })
        .collect();
    let label_sizes: Vec<(f64, f64)> =
        words.iter().map(|label| label.as_ref().map_or((0.0, 0.0), |l| (l.wh().0 + 10.0, l.wh().1 + 4.0))).collect();
    let laid = layout(chart, &sizes, &label_sizes);

    let mut canvas = Canvas::new(laid.width, laid.height);
    draw_groups(&mut canvas, chart, &laid, pen);
    // Edges first, under the nodes they join.
    let line = pen.color(|c| c.dim, 1.);
    for (edge, route) in chart.edges.iter().zip(&laid.edges) {
        if edge.line != Line::Hidden {
            draw_edge(&mut canvas, edge, &route.points, line);
        }
    }
    let (border, fill) = (pen.color(|c| c.marker, 1.), pen.color(|c| c.quote_background, 1.));
    for ((node, r), label) in chart.nodes.iter().zip(&laid.nodes).zip(&nodes) {
        let b = rect(r);
        let centre = b.center();
        let round = |radius: f32| (b, radius);
        match node.shape {
            // A state diagram's start, and a fork or a join: solid.
            Shape::Start => canvas.boxed(b, f32::from(b.size.width.min(b.size.height)) / 2., Some(ink), None),
            Shape::Bar => canvas.boxed(b, 2., Some(ink), None),
            // Its end: a ring round a dot.
            Shape::End => {
                let r = f32::from(b.size.width.min(b.size.height)) / 2.;
                canvas.boxed(b, r, None, Some((1.4, ink)));
                canvas.path(circle(centre, r - 4.), Ink::Fill, ink);
            }
            Shape::Box | Shape::Round | Shape::Stadium | Shape::Subroutine | Shape::Circle => {
                let (b, radius) = match node.shape {
                    Shape::Round => round(10.),
                    Shape::Stadium => round(f32::from(b.size.height) / 2.),
                    Shape::Circle => {
                        let d = b.size.width.min(b.size.height);
                        (Bounds::new(centre - point(d / 2., d / 2.), size(d, d)), f32::from(d) / 2.)
                    }
                    _ => round(3.),
                };
                canvas.boxed(b, radius, Some(fill), Some((1.2, border)));
                if node.shape == Shape::Subroutine {
                    let mut sides = Vec::new();
                    for x in [b.left() + px(8.), b.right() - px(8.)] {
                        sides.extend([Op::Move(point(x, b.top())), Op::Line(point(x, b.bottom()))]);
                    }
                    canvas.path(sides, Ink::Stroke(1.2, false), border);
                }
                canvas.centred(label, centre);
            }
            _ => {
                let (body, front) = outline(node.shape, b);
                canvas.path(body.clone(), Ink::Fill, fill);
                canvas.path([body, front].concat(), Ink::Stroke(1.2, false), border);
                canvas.centred(label, centre + point(px(0.), px(cylinder_drop(node.shape) as f32)));
            }
        }
    }
    // Edge labels last, on a patch of the background.
    let ground = pen.color(|c| c.background, 1.);
    for ((edge, route), label) in chart.edges.iter().zip(&laid.edges).zip(&words) {
        if let (Some(label), false) = (label, edge.line == Line::Hidden) {
            let s = label.size;
            let (w, h) = (s.width + px(10.), s.height + px(4.));
            let at = p(route.label.0, route.label.1);
            canvas.boxed(Bounds::new(at - point(w / 2., h / 2.), size(w, h)), 4., Some(ground), None);
            canvas.centred(label, at);
        }
    }
    canvas
}

/// Subgraphs: a box round each one's nodes and the boxes inside it, its name at its top.
pub fn draw_groups(canvas: &mut Canvas, chart: &Chart, laid: &Layout, pen: &Pen) {
    let (fill, border, dim) = (pen.color(|c| c.quote_background, 0.5), pen.color(|c| c.marker, 1.), pen.color(|c| c.dim, 1.));
    for (b, group) in group_boxes(chart, laid) {
        canvas.cover(b);
        canvas.boxed(b, 8., Some(fill), Some((1., border)));
        let name = pen.label(&chart.groups[group].label, dim, false, None);
        canvas.text(&name, b.origin + point(px(10.), px(4.)));
    }
}

/// Each subgraph's box (and its index), outer ones first: round its nodes and the boxes of
/// the subgraphs inside it.
fn group_boxes(chart: &Chart, laid: &Layout) -> Vec<(Bounds<Pixels>, usize)> {
    // Inner ones first: an outer box holds them.
    let mut order: Vec<usize> = (0..chart.groups.len()).filter(|&g| !chart.groups[g].members.is_empty()).collect();
    order.sort_by_key(|&g| chart.groups[g].members.len());
    let mut boxes: Vec<(Bounds<Pixels>, usize)> = Vec::new();
    for group in order {
        let members = &chart.groups[group].members;
        let inside = boxes
            .iter()
            .filter(|(_, other)| chart.groups[*other].members.iter().all(|m| members.contains(m)))
            .map(|(b, _)| *b);
        let nodes = members.iter().filter_map(|&m| laid.nodes.get(m)).map(rect);
        let Some(round) = nodes.chain(inside).reduce(|a, b| a.union(&b)) else { continue };
        let (pad, name) = (px(GROUP_PAD), px(GROUP_NAME));
        let b = Bounds::new(
            round.origin - point(pad, pad + name),
            size(round.size.width + pad * 2., round.size.height + pad * 2. + name),
        );
        boxes.push((b, group));
    }
    boxes.reverse();
    boxes
}

/// A node's size around a label `width` × `height` (GTK nevis's).
fn outer_size(shape: Shape, width: f64, height: f64) -> (f64, f64) {
    let (w, h) = (width + 2.0 * PAD_X, height + 2.0 * PAD_Y);
    match shape {
        Shape::Box | Shape::Round => (w, h),
        Shape::Stadium => (w + h / 2.0, h),
        Shape::Subroutine => (w + 16.0, h),
        Shape::Cylinder => (w, h + 2.0 * CAP),
        Shape::Slanted => (w + 2.0 * SLANT, h),
        Shape::Flag => (w + 14.0, h),
        Shape::Hexagon => (w + h, h),
        // No label: a dot, a ring, a bar (across the way the arrows run; see `draw`).
        Shape::Start => (16.0, 16.0),
        Shape::End => (20.0, 20.0),
        Shape::Bar => (70.0, 7.0),
        // Round the label's box.
        Shape::Circle => {
            let diameter = width.hypot(height) + 2.0 * PAD_Y;
            (diameter.max(h), diameter.max(h))
        }
        // A rhombus whose half-diagonals a and b hold the label: w/2a + h/2b ≤ 1.
        Shape::Diamond => {
            let a = width / 2.0 + height + PAD_X;
            let b = (height * a / (2.0 * a - width)).max(height) + PAD_Y / 2.0;
            (2.0 * a, 2.0 * b)
        }
    }
}

/// How far a cylinder's label sits below its middle, under the top's ellipse.
fn cylinder_drop(shape: Shape) -> f64 {
    if shape == Shape::Cylinder { CAP / 2.0 } else { 0.0 }
}

/// The outline of a node drawn as a path, and what is stroked on it besides (a cylinder's
/// front of the top).
fn outline(shape: Shape, b: Bounds<Pixels>) -> (Vec<Op>, Vec<Op>) {
    let (x, y, w, h) = (b.left(), b.top(), b.size.width, b.size.height);
    let (cx, cy) = (x + w / 2., y + h / 2.);
    let at = |x: Pixels, y: Pixels| point(x, y);
    match shape {
        Shape::Diamond => (polygon(&[at(cx, y), at(x + w, cy), at(cx, y + h), at(x, cy)]), vec![]),
        Shape::Hexagon => {
            let inset = h / 2.;
            (polygon(&[at(x + inset, y), at(x + w - inset, y), at(x + w, cy), at(x + w - inset, y + h), at(x + inset, y + h), at(x, cy)]), vec![])
        }
        Shape::Slanted => {
            let slant = px(SLANT as f32);
            (polygon(&[at(x + slant, y), at(x + w, y), at(x + w - slant, y + h), at(x, y + h)]), vec![])
        }
        Shape::Flag => (polygon(&[at(x, y), at(x + w, y), at(x + w, y + h), at(x, y + h), at(x + px(12.), cy)]), vec![]),
        // A cylinder: its sides and bottom, the back of its top; then the front of the top.
        _ => {
            let cap = px(CAP as f32);
            let radii = point(w / 2., cap);
            let body = vec![
                Op::Move(at(x, y + cap)),
                Op::Line(at(x, y + h - cap)),
                Op::Arc(radii, false, at(x + w, y + h - cap)),
                Op::Line(at(x + w, y + cap)),
                Op::Arc(radii, false, at(x, y + cap)),
                Op::Close,
            ];
            let front = vec![Op::Move(at(x, y + cap)), Op::Arc(radii, false, at(x + w, y + cap))];
            (body, front)
        }
    }
}

/// An edge along `points`: rounded at its bends, stopping short of its ends' marks.
pub fn draw_edge(canvas: &mut Canvas, edge: &Edge, points: &[(f64, f64)], color: Hsla) {
    let mut points: Vec<Point<Pixels>> = points.iter().map(|&(x, y)| p(x, y)).collect();
    let n = points.len();
    if n < 2 {
        return;
    }
    let (tip, tail) = ((points[n - 1], points[n - 2]), (points[0], points[1]));
    // The line stops where an end's mark starts.
    if end_length(edge.head) > 0.0 {
        points[n - 1] = towards(tip.0, tip.1, end_length(edge.head));
    }
    if end_length(edge.tail) > 0.0 {
        points[0] = towards(tail.0, tail.1, end_length(edge.tail));
    }
    canvas.path(rounded(&points), Ink::Stroke(if edge.line == Line::Thick { 3.0 } else { 1.4 }, edge.line == Line::Dotted), color);
    draw_end(canvas, edge.head, tip.0, tip.1, color);
    draw_end(canvas, edge.tail, tail.0, tail.1, color);
}

/// A line through `points`, its bends rounded (10 px, less on short legs).
pub fn rounded(points: &[Point<Pixels>]) -> Vec<Op> {
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else { return Vec::new() };
    let mut ops = vec![Op::Move(first)];
    for bend in points.windows(3) {
        let (before, at, after) = (bend[0], bend[1], bend[2]);
        let radius = 10f32.min(distance(before, at) / 2.).min(distance(at, after) / 2.);
        ops.push(Op::Line(towards(at, before, radius)));
        ops.push(Op::Curve(at, towards(at, after, radius)));
    }
    ops.push(Op::Line(last));
    ops
}

/// How far an end's mark reaches back along its edge.
pub fn end_length(end: End) -> f32 {
    match end {
        End::Arrow => ARROW,
        End::Triangle => ARROW * 1.3,
        End::Diamond | End::HollowDiamond => ARROW * 2.0,
        End::Plain | End::Circle | End::Cross => 0.0,
    }
}

/// The mark at an edge's end `tip`, coming from `from`.
pub fn draw_end(canvas: &mut Canvas, end: End, tip: Point<Pixels>, from: Point<Pixels>, color: Hsla) {
    let back = |by: f32| towards(tip, from, by);
    match end {
        End::Plain => {}
        End::Arrow => canvas.path(polygon(&head(tip, from, ARROW, ARROW / 2.)), Ink::Fill, color),
        End::Circle => canvas.path(circle(back(4.), 4.), Ink::Fill, color),
        End::Cross => canvas.path(cross(back(5.), 4.), Ink::Stroke(1.6, false), color),
        End::Triangle => {
            let length = end_length(end);
            canvas.path(polygon(&head(tip, from, length, length * 0.55)), Ink::Stroke(1.4, false), color);
        }
        End::Diamond | End::HollowDiamond => {
            let length = end_length(end);
            let [_, a, b] = head(tip, from, length / 2., length * 0.3);
            let ops = polygon(&[tip, a, back(length), b]);
            let ink = if end == End::Diamond { Ink::Fill } else { Ink::Stroke(1.4, false) };
            canvas.path(ops, ink, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diamond_holds_its_label() {
        // The label's corner (w/2, h/2 from the centre) is inside the rhombus: w/2a + h/2b ≤ 1.
        for (w, h) in [(40., 18.), (200., 18.), (60., 60.)] {
            let (dw, dh) = outer_size(Shape::Diamond, w, h);
            assert!(w / dw + h / dh <= 1.0, "{w}×{h} in {dw}×{dh}");
        }
        // Shapes without a label keep their size.
        assert_eq!(outer_size(Shape::Start, 300., 300.), (16., 16.));
    }

    #[test]
    fn edges_stop_short_of_their_heads_and_round_their_bends() {
        assert_eq!(end_length(End::Arrow), ARROW);
        assert_eq!(end_length(End::Plain), 0.);
        let ops = rounded(&[p(0., 0.), p(0., 100.), p(100., 100.)]);
        // In, a curve round the bend (its control point the corner), out.
        assert_eq!(ops.len(), 4);
        assert_eq!(ops[1], Op::Line(p(0., 90.)));
        assert_eq!(ops[2], Op::Curve(p(0., 100.), p(10., 100.)));
        assert!(rounded(&[]).is_empty());
    }
}
