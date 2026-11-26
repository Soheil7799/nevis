//! Mermaid flowcharts drawn: the chart read and laid out by `nevis_core::flowchart`, its
//! nodes, edges and subgraphs painted here.

use gtk::{gdk, graphene, gsk, pango, prelude::*};

use crate::theme;
pub use nevis_core::flowchart::*;

/// Room inside a node around its label, and around an edge's label.
const PAD_X: f64 = 14.0;
const PAD_Y: f64 = 9.0;
/// Labels wider than this wrap.
const WRAP: i32 = 220;
/// Arrowhead length; slant of `[/ /]` sides; height of a cylinder's top and bottom.
const ARROW: f32 = 9.0;
const SLANT: f64 = 12.0;
const CAP: f32 = 6.0;
/// Wider charts are shown smaller.
const WIDEST: f64 = 900.0;

/// The chart drawn as a picture; `text` lays out a label in the read view's font.
pub fn picture(chart: &Chart, text: &dyn Fn(&str) -> pango::Layout) -> gtk::Picture {
    let labelled = |label: &str| {
        let layout = text(label);
        layout.set_alignment(pango::Alignment::Center);
        if layout.pixel_size().0 > WRAP {
            layout.set_wrap(pango::WrapMode::WordChar);
            layout.set_width(WRAP * pango::SCALE);
        }
        let (_, extents) = layout.pixel_extents();
        (layout, extents)
    };
    let nodes: Vec<_> = chart.nodes.iter().map(|node| labelled(&node.label)).collect();
    let edges: Vec<_> = chart.edges.iter().map(|edge| (!edge.label.is_empty()).then(|| labelled(&edge.label))).collect();
    // A bar lies across the way the arrows run.
    let across = matches!(chart.direction, Direction::Right | Direction::Left);
    let sizes: Vec<(f64, f64)> = chart
        .nodes
        .iter()
        .zip(&nodes)
        .map(|(node, (_, extents))| {
            let (width, height) = outer_size(node.shape, extents.width() as f64, extents.height() as f64);
            if node.shape == Shape::Bar && across { (height, width) } else { (width, height) }
        })
        .collect();
    let label_sizes: Vec<(f64, f64)> = edges
        .iter()
        .map(|label| label.as_ref().map_or((0.0, 0.0), |(_, e)| (e.width() as f64 + 10.0, e.height() as f64 + 4.0)))
        .collect();
    let laid = layout(chart, &sizes, &label_sizes);

    let color = |hex: &str| gdk::RGBA::parse(hex).unwrap_or(gdk::RGBA::WHITE);
    let (line, border, fill, ink, ground) =
        (color(&theme::colors().dim.to_hex()), color(&theme::colors().marker.to_hex()), color(&theme::colors().quote_background.to_hex()), color(&theme::colors().text.to_hex()), color(&theme::colors().background.to_hex()));
    let snapshot = gtk::Snapshot::new();
    let (left, top, right, bottom) = draw_groups(&snapshot, chart, &laid, text);
    let write = |layout: &pango::Layout, extents: &pango::Rectangle, (x, y): (f64, f64), ink: &gdk::RGBA| {
        snapshot.save();
        let left = x - extents.width() as f64 / 2.0 - extents.x() as f64;
        let top = y - extents.height() as f64 / 2.0 - extents.y() as f64;
        snapshot.translate(&graphene::Point::new(left as f32, top as f32));
        snapshot.append_layout(layout, ink);
        snapshot.restore();
    };
    // Edges first, under the nodes they join.
    for (edge, route) in chart.edges.iter().zip(&laid.edges) {
        if edge.line != Line::Hidden {
            draw_edge(&snapshot, edge, &route.points, &line);
        }
    }
    for ((node, rect), (layout, extents)) in chart.nodes.iter().zip(&laid.nodes).zip(&nodes) {
        let outline = outline(node.shape, *rect);
        match node.shape {
            // A state diagram's start, and a fork or a join: solid.
            Shape::Start | Shape::Bar => snapshot.append_fill(&outline, gsk::FillRule::Winding, &ink),
            // Its end: a ring round a dot.
            Shape::End => {
                snapshot.append_stroke(&outline, &gsk::Stroke::new(1.4), &ink);
                let dot = gsk::PathBuilder::new();
                let centre = graphene::Point::new((rect.x + rect.width / 2.0) as f32, (rect.y + rect.height / 2.0) as f32);
                dot.add_circle(&centre, (rect.width.min(rect.height) / 2.0 - 4.0) as f32);
                snapshot.append_fill(&dot.to_path(), gsk::FillRule::Winding, &ink);
            }
            _ => {
                snapshot.append_fill(&outline, gsk::FillRule::Winding, &fill);
                snapshot.append_stroke(&outline, &gsk::Stroke::new(1.2), &border);
                write(layout, extents, (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0 + cylinder_drop(node.shape)), &ink);
            }
        }
    }
    // Edge labels last, on a patch of the background.
    for ((edge, route), label) in chart.edges.iter().zip(&laid.edges).zip(&edges) {
        if let (Some((layout, extents)), false) = (label, edge.line == Line::Hidden) {
            let (w, h) = (extents.width() as f32 + 10.0, extents.height() as f32 + 4.0);
            let (x, y) = (route.label.0 as f32, route.label.1 as f32);
            let patch = gsk::RoundedRect::from_rect(graphene::Rect::new(x - w / 2.0, y - h / 2.0, w, h), 4.0);
            snapshot.push_rounded_clip(&patch);
            snapshot.append_color(&ground, patch.bounds());
            snapshot.pop();
            write(layout, extents, route.label, &color(&theme::colors().quote.to_hex()));
        }
    }

    let (wide, tall) = (f64::from(right - left), f64::from(bottom - top));
    let picture = match snapshot.to_paintable(Some(&graphene::Size::new(wide as f32, tall as f32))) {
        Some(paintable) => gtk::Picture::for_paintable(&paintable),
        None => gtk::Picture::new(),
    };
    picture.set_can_shrink(true);
    let width = wide.min(WIDEST);
    picture.set_size_request(width as i32, (tall * width / wide.max(1.0)) as i32);
    picture.set_alternative_text(Some("Flowchart"));
    picture
}

/// Subgraphs: a box round each one's nodes and the boxes inside it, its name at its top. The
/// snapshot is moved so that they fit; the picture's bounds (left, top, right, bottom).
pub fn draw_groups(snapshot: &gtk::Snapshot, chart: &Chart, laid: &Layout, text: &dyn Fn(&str) -> pango::Layout) -> (f32, f32, f32, f32) {
    let boxes = group_boxes(chart, laid);
    let (left, top) = boxes.iter().fold((0.0f32, 0.0f32), |(x, y), (rect, _)| (x.min(rect.x()), y.min(rect.y())));
    let (right, bottom) = boxes
        .iter()
        .fold((laid.width as f32, laid.height as f32), |(x, y), (rect, _)| (x.max(rect.x() + rect.width()), y.max(rect.y() + rect.height())));
    snapshot.translate(&graphene::Point::new(-left, -top));
    let colors = theme::colors();
    let (fill, border, dim) = (crate::render::rgba(colors.quote_background, 0.5), crate::render::rgba(colors.marker, 1.0), crate::render::rgba(colors.dim, 1.0));
    for (rect, group) in &boxes {
        let outline = gsk::RoundedRect::from_rect(*rect, 8.0);
        snapshot.push_rounded_clip(&outline);
        snapshot.append_color(&fill, rect);
        snapshot.pop();
        snapshot.append_border(&outline, &[1.0; 4], &[border; 4]);
        let name = text(&chart.groups[*group].label);
        snapshot.save();
        snapshot.translate(&graphene::Point::new(rect.x() + 10.0, rect.y() + 4.0));
        snapshot.append_layout(&name, &dim);
        snapshot.restore();
    }
    (left, top, right, bottom)
}

/// Room round a subgraph's nodes in its box, and above them for its name.
const GROUP_PAD: f32 = 12.0;
const GROUP_NAME: f32 = 20.0;

/// Each subgraph's box (and its index), outer ones first: round its nodes and the boxes of
/// the subgraphs inside it.
fn group_boxes(chart: &Chart, laid: &Layout) -> Vec<(graphene::Rect, usize)> {
    // Inner ones first: an outer box holds them.
    let mut order: Vec<usize> = (0..chart.groups.len()).filter(|&group| !chart.groups[group].members.is_empty()).collect();
    order.sort_by_key(|&group| chart.groups[group].members.len());
    let mut boxes: Vec<(graphene::Rect, usize)> = Vec::new();
    for group in order {
        let members = &chart.groups[group].members;
        let inside = boxes.iter().filter(|(_, other)| chart.groups[*other].members.iter().all(|member| members.contains(member))).map(|(rect, _)| *rect);
        let nodes = members.iter().filter_map(|&member| laid.nodes.get(member)).map(|rect| graphene::Rect::new(rect.x as f32, rect.y as f32, rect.width as f32, rect.height as f32));
        let Some(round) = nodes.chain(inside).reduce(|a, b| a.union(&b)) else { continue };
        let rect = graphene::Rect::new(round.x() - GROUP_PAD, round.y() - GROUP_PAD - GROUP_NAME, round.width() + 2.0 * GROUP_PAD, round.height() + 2.0 * GROUP_PAD + GROUP_NAME);
        boxes.push((rect, group));
    }
    boxes.reverse();
    boxes
}

/// A node's size around a label `width` × `height`.
fn outer_size(shape: Shape, width: f64, height: f64) -> (f64, f64) {
    let (w, h) = (width + 2.0 * PAD_X, height + 2.0 * PAD_Y);
    match shape {
        Shape::Box | Shape::Round => (w, h),
        Shape::Stadium => (w + h / 2.0, h),
        Shape::Subroutine => (w + 16.0, h),
        Shape::Cylinder => (w, h + 2.0 * f64::from(CAP)),
        Shape::Slanted => (w + 2.0 * SLANT, h),
        Shape::Flag => (w + 14.0, h),
        Shape::Hexagon => (w + h, h),
        // No label: a dot, a ring, a bar (across the way the arrows run; see `picture`).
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
    if shape == Shape::Cylinder { f64::from(CAP) / 2.0 } else { 0.0 }
}

/// A node's outline.
fn outline(shape: Shape, rect: Rect) -> gsk::Path {
    let (x, y, w, h) = (rect.x as f32, rect.y as f32, rect.width as f32, rect.height as f32);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let path = gsk::PathBuilder::new();
    let rounded = |radius: f32| gsk::RoundedRect::from_rect(graphene::Rect::new(x, y, w, h), radius);
    let polygon = |points: &[(f32, f32)]| {
        path.move_to(points[0].0, points[0].1);
        for &(px, py) in &points[1..] {
            path.line_to(px, py);
        }
        path.close();
    };
    match shape {
        Shape::Box => path.add_rounded_rect(&rounded(3.0)),
        Shape::Round => path.add_rounded_rect(&rounded(10.0)),
        Shape::Stadium => path.add_rounded_rect(&rounded(h / 2.0)),
        Shape::Subroutine => {
            path.add_rounded_rect(&rounded(3.0));
            for side in [x + 8.0, x + w - 8.0] {
                path.move_to(side, y);
                path.line_to(side, y + h);
            }
        }
        Shape::Circle | Shape::Start | Shape::End => path.add_circle(&graphene::Point::new(cx, cy), w.min(h) / 2.0),
        Shape::Bar => path.add_rounded_rect(&rounded(2.0)),
        Shape::Diamond => polygon(&[(cx, y), (x + w, cy), (cx, y + h), (x, cy)]),
        Shape::Hexagon => {
            let inset = h / 2.0;
            polygon(&[(x + inset, y), (x + w - inset, y), (x + w, cy), (x + w - inset, y + h), (x + inset, y + h), (x, cy)]);
        }
        Shape::Slanted => {
            let slant = SLANT as f32;
            polygon(&[(x + slant, y), (x + w, y), (x + w - slant, y + h), (x, y + h)]);
        }
        Shape::Flag => polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x + 12.0, cy)]),
        Shape::Cylinder => {
            // Sides and bottom, the back of the top; then the front of the top.
            let quarter = std::f32::consts::FRAC_1_SQRT_2;
            path.move_to(x, y + CAP);
            path.line_to(x, y + h - CAP);
            path.conic_to(x, y + h, cx, y + h, quarter);
            path.conic_to(x + w, y + h, x + w, y + h - CAP, quarter);
            path.line_to(x + w, y + CAP);
            path.conic_to(x + w, y, cx, y, quarter);
            path.conic_to(x, y, x, y + CAP, quarter);
            path.close();
            path.move_to(x, y + CAP);
            path.conic_to(x, y + 2.0 * CAP, cx, y + 2.0 * CAP, quarter);
            path.conic_to(x + w, y + 2.0 * CAP, x + w, y + CAP, quarter);
        }
    }
    path.to_path()
}

/// An edge along `points`: rounded at its bends, stopping short of its arrowheads.
pub fn draw_edge(snapshot: &gtk::Snapshot, edge: &Edge, points: &[(f64, f64)], color: &gdk::RGBA) {
    let mut points: Vec<(f32, f32)> = points.iter().map(|&(x, y)| (x as f32, y as f32)).collect();
    let n = points.len();
    if n < 2 {
        return;
    }
    let (head, tail) = ((points[n - 1], points[n - 2]), (points[0], points[1]));
    // The line stops where an end's mark starts.
    if end_length(edge.head) > 0.0 {
        points[n - 1] = towards(head.0, head.1, end_length(edge.head));
    }
    if end_length(edge.tail) > 0.0 {
        points[0] = towards(tail.0, tail.1, end_length(edge.tail));
    }
    let path = gsk::PathBuilder::new();
    path.move_to(points[0].0, points[0].1);
    for bend in points.windows(3) {
        let (before, at, after) = (bend[0], bend[1], bend[2]);
        let radius = 10.0f32.min(distance(before, at) / 2.0).min(distance(at, after) / 2.0);
        let (enter, leave) = (towards(at, before, radius), towards(at, after, radius));
        path.line_to(enter.0, enter.1);
        path.quad_to(at.0, at.1, leave.0, leave.1);
    }
    path.line_to(points[n - 1].0, points[n - 1].1);
    let stroke = gsk::Stroke::new(if edge.line == Line::Thick { 3.0 } else { 1.4 });
    stroke.set_line_join(gsk::LineJoin::Round);
    if edge.line == Line::Dotted {
        stroke.set_dash(&[3.0, 4.0]);
    }
    snapshot.append_stroke(&path.to_path(), &stroke, color);
    draw_end(snapshot, edge.head, head.0, head.1, color);
    draw_end(snapshot, edge.tail, tail.0, tail.1, color);
}

/// How far an end's mark reaches back along its edge.
fn end_length(end: End) -> f32 {
    match end {
        End::Arrow => ARROW,
        End::Triangle => ARROW * 1.3,
        End::Diamond | End::HollowDiamond => ARROW * 2.0,
        End::Plain | End::Circle | End::Cross => 0.0,
    }
}

/// The mark at an edge's end `tip`, coming from `from`.
pub fn draw_end(snapshot: &gtk::Snapshot, end: End, tip: (f32, f32), from: (f32, f32), color: &gdk::RGBA) {
    let length = distance(tip, from).max(0.001);
    let (dx, dy) = ((tip.0 - from.0) / length, (tip.1 - from.1) / length);
    let path = gsk::PathBuilder::new();
    match end {
        End::Plain => {}
        End::Arrow => {
            let base = (tip.0 - dx * ARROW, tip.1 - dy * ARROW);
            let side = (-dy * ARROW / 2.0, dx * ARROW / 2.0);
            path.move_to(tip.0, tip.1);
            path.line_to(base.0 + side.0, base.1 + side.1);
            path.line_to(base.0 - side.0, base.1 - side.1);
            path.close();
            snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, color);
        }
        End::Circle => {
            path.add_circle(&graphene::Point::new(tip.0 - dx * 4.0, tip.1 - dy * 4.0), 4.0);
            snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, color);
        }
        End::Cross => {
            let (cx, cy, r) = (tip.0 - dx * 5.0, tip.1 - dy * 5.0, 4.0);
            path.move_to(cx - r, cy - r);
            path.line_to(cx + r, cy + r);
            path.move_to(cx + r, cy - r);
            path.line_to(cx - r, cy + r);
            snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(1.6), color);
        }
        End::Triangle => {
            let length = end_length(end);
            let base = (tip.0 - dx * length, tip.1 - dy * length);
            let side = (-dy * length * 0.55, dx * length * 0.55);
            path.move_to(tip.0, tip.1);
            path.line_to(base.0 + side.0, base.1 + side.1);
            path.line_to(base.0 - side.0, base.1 - side.1);
            path.close();
            snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(1.4), color);
        }
        End::Diamond | End::HollowDiamond => {
            let length = end_length(end);
            let middle = (tip.0 - dx * length / 2.0, tip.1 - dy * length / 2.0);
            let side = (-dy * length * 0.3, dx * length * 0.3);
            path.move_to(tip.0, tip.1);
            path.line_to(middle.0 + side.0, middle.1 + side.1);
            path.line_to(tip.0 - dx * length, tip.1 - dy * length);
            path.line_to(middle.0 - side.0, middle.1 - side.1);
            path.close();
            if end == End::Diamond {
                snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, color);
            } else {
                snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(1.4), color);
            }
        }
    }
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The point `by` from `from` on the way to `to`.
pub fn towards(from: (f32, f32), to: (f32, f32), by: f32) -> (f32, f32) {
    let length = distance(from, to).max(0.001);
    (from.0 + (to.0 - from.0) * by / length, from.1 + (to.1 - from.1) * by / length)
}
