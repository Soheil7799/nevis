//! Class diagrams drawn as GTK nevis's `classes.rs` draws them: laid out as a flowchart (classes
//! and notes its nodes, relations its edges), each class a box of compartments.

use gpui::{Bounds, FontWeight, point, px, size};
use nevis_core::classes::Diagram;
use nevis_core::flowchart::{self, Chart, Edge, End, Group, Line, Node, Shape};

use super::flowchart::{draw_edge, draw_groups};
use super::{Canvas, Label, Pen, p, rect, towards};

/// Room round a compartment's text.
const PAD_X: f64 = 12.0;
const PAD_Y: f64 = 6.0;

/// A class as drawn: its annotation and name, attributes and methods; its size.
struct Drawn {
    annotation: Option<Label>,
    name: Label,
    attributes: Option<Label>,
    methods: Option<Label>,
    size: (f64, f64),
}

pub fn draw(diagram: &Diagram, pen: &Pen) -> Canvas {
    let ink = pen.color(|c| c.text, 1.);
    let lines = |lines: &[String]| pen.label(&lines.join("\n"), ink, false, None);
    let classes: Vec<Drawn> = diagram
        .classes
        .iter()
        .map(|class| {
            let annotation = class
                .annotation
                .as_ref()
                .map(|a| pen.styled(&[(&format!("\u{ab}{a}\u{bb}"), FontWeight::NORMAL)], ink, 0.83, true, None));
            let name = pen.styled(&[(&class.label, FontWeight::BOLD)], ink, 1., true, None);
            // A class with members shows both compartments, an empty one thin.
            let members = !class.attributes.is_empty() || !class.methods.is_empty();
            let (attributes, methods) = if members { (Some(lines(&class.attributes)), Some(lines(&class.methods))) } else { (None, None) };
            let head = (
                name.wh().0.max(annotation.as_ref().map_or(0.0, |a| a.wh().0)),
                name.wh().1 + annotation.as_ref().map_or(0.0, |a| a.wh().1),
            );
            let parts = [attributes.as_ref(), methods.as_ref()];
            let width = parts.iter().flatten().map(|l| l.wh().0).fold(head.0, f64::max) + 2.0 * PAD_X;
            let height = head.1 + 2.0 * PAD_Y + parts.iter().flatten().map(|l| compartment(l)).sum::<f64>();
            Drawn { annotation, name, attributes, methods, size: (width.max(80.0), height) }
        })
        .collect();
    let notes: Vec<Label> = diagram.notes.iter().map(|(_, note)| pen.label(note, ink, false, None)).collect();

    // Laid out as a flowchart: classes and notes its nodes, relations its edges, a note beside
    // its class on a dotted line.
    let mut chart = Chart {
        direction: diagram.direction,
        nodes: diagram.classes.iter().map(|class| Node { id: class.name.clone(), label: String::new(), shape: Shape::Box }).collect(),
        edges: diagram
            .relations
            .iter()
            .map(|r| Edge { from: r.from, to: r.to, label: r.label.clone(), line: r.line, tail: r.tail, head: r.head, length: 1 })
            .collect(),
        groups: diagram.namespaces.iter().map(|(name, members)| Group { label: name.clone(), members: members.clone() }).collect(),
    };
    let mut sizes: Vec<(f64, f64)> = classes.iter().map(|class| class.size).collect();
    for ((about, _), note) in diagram.notes.iter().zip(&notes) {
        chart.nodes.push(Node { id: String::new(), label: String::new(), shape: Shape::Box });
        sizes.push((note.wh().0 + 2.0 * PAD_X, note.wh().1 + 2.0 * PAD_Y));
        if let Some(class) = *about {
            let note = chart.nodes.len() - 1;
            chart.edges.push(Edge { from: class, to: note, label: String::new(), line: Line::Dotted, tail: End::Plain, head: End::Plain, length: 0 });
        }
    }
    let quote = pen.color(|c| c.quote, 1.);
    let words: Vec<Option<Label>> = chart.edges.iter().map(|e| (!e.label.is_empty()).then(|| pen.label(&e.label, quote, true, None))).collect();
    let labels: Vec<(f64, f64)> = words.iter().map(|w| w.as_ref().map_or((0.0, 0.0), |w| (w.wh().0 + 10.0, w.wh().1 + 4.0))).collect();
    let laid = flowchart::layout(&chart, &sizes, &labels);

    let (line, border, fill, ground) =
        (pen.color(|c| c.dim, 1.), pen.color(|c| c.marker, 1.), pen.color(|c| c.quote_background, 1.), pen.color(|c| c.background, 1.));
    let mut canvas = Canvas::new(laid.width, laid.height);
    draw_groups(&mut canvas, &chart, &laid, pen);
    // Relations, with their labels on a patch of the page and how many at each end.
    for (index, (edge, route)) in chart.edges.iter().zip(&laid.edges).enumerate() {
        draw_edge(&mut canvas, edge, &route.points, line);
        if let Some(Some(word)) = words.get(index) {
            let at = p(route.label.0, route.label.1);
            let s = word.size;
            canvas.boxed(Bounds::new(at - point(s.width / 2. + px(4.), s.height / 2.), size(s.width + px(8.), s.height)), 0., Some(ground), None);
            canvas.centred(word, at);
        }
        let Some(relation) = diagram.relations.get(index) else { continue };
        let points = &route.points;
        let ends = [
            (&relation.tail_count, points.first(), points.get(1)),
            (&relation.head_count, points.last(), points.len().checked_sub(2).and_then(|i| points.get(i))),
        ];
        for (count, end, next) in ends {
            let (Some(&end), Some(&next), false) = (end, next, count.is_empty()) else { continue };
            let (end, next) = (p(end.0, end.1), p(next.0, next.1));
            let along = towards(end, next, 22.);
            // Beside the line, not on it.
            let (dx, dy) = (f32::from(next.x - end.x), f32::from(next.y - end.y));
            let length = dx.hypot(dy).max(0.001);
            let aside = point(px(-dy / length * 12.), px(dx / length * 12.));
            canvas.centred(&pen.label(count, quote, true, None), along + aside);
        }
    }
    // Classes: a box, its annotation and name on top, then a compartment for attributes and one
    // for methods.
    for (class, r) in classes.iter().zip(&laid.nodes) {
        let b = rect(r);
        canvas.boxed(b, 4., Some(fill), Some((1.2, border)));
        let middle = r.x + r.width / 2.0;
        let mut y = r.y + PAD_Y;
        for label in [class.annotation.as_ref(), Some(&class.name)].into_iter().flatten() {
            canvas.text(label, p(middle - label.wh().0 / 2.0, y));
            y += label.wh().1;
        }
        y += PAD_Y;
        for part in [&class.attributes, &class.methods].into_iter().flatten() {
            canvas.boxed(Bounds::new(p(r.x, y), size(b.size.width, px(1.))), 0., Some(border), None);
            canvas.text(part, p(r.x + PAD_X, y + PAD_Y));
            y += compartment(part);
        }
    }
    // Notes.
    for (note, r) in notes.iter().zip(&laid.nodes[classes.len().min(laid.nodes.len())..]) {
        let b = rect(r);
        canvas.boxed(b, 3., Some(ground), None);
        canvas.boxed(b, 3., Some(pen.color(|c| c.changed, 0.16)), Some((1., border)));
        canvas.text(note, p(r.x + PAD_X, r.y + PAD_Y));
    }
    canvas
}

/// A compartment's height round its lines (an empty one is thin).
fn compartment(label: &Label) -> f64 {
    let empty = label.text.is_empty();
    if empty { 1.0 + 2.0 * PAD_Y } else { label.wh().1 + 2.0 * PAD_Y }
}
