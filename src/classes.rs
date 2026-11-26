//! Mermaid class diagrams drawn: read by `nevis_core::classes`, laid out and painted here.

use gtk::{gdk, glib, graphene, gsk, pango, prelude::*};

use crate::flowchart::{self, Chart, Edge, End, Group, Line, Node, Shape};
use crate::{render, theme};
pub use nevis_core::classes::*;


/// Room round a compartment's text, and round a relation's label.
const PAD_X: f64 = 12.0;
const PAD_Y: f64 = 6.0;
/// Wider diagrams are shown smaller.
const WIDEST: f64 = 900.0;

/// A class as drawn: its name (and annotation), attributes and methods, laid out; its size.
struct Drawn {
    name: pango::Layout,
    attributes: Option<pango::Layout>,
    methods: Option<pango::Layout>,
    size: (f64, f64),
}

/// The diagram drawn as a picture; `text` lays out words in the rendered view's font.
pub fn picture(diagram: &Diagram, text: &dyn Fn(&str) -> pango::Layout) -> gtk::Picture {
    let lines = |lines: &[String]| {
        let layout = text("");
        layout.set_text(&lines.join("\n"));
        layout
    };
    let tall = |layout: &pango::Layout| f64::from(layout.pixel_size().1);
    let wide = |layout: &pango::Layout| f64::from(layout.pixel_size().0);
    let classes: Vec<Drawn> = diagram
        .classes
        .iter()
        .map(|class| {
            let name = text("");
            let annotation = class.annotation.as_ref().map(|a| format!("<small>\u{ab}{}\u{bb}</small>\n", glib::markup_escape_text(a))).unwrap_or_default();
            name.set_markup(&format!("{annotation}<b>{}</b>", glib::markup_escape_text(&class.label)));
            name.set_alignment(pango::Alignment::Center);
            // A class with members shows both compartments, an empty one thin.
            let members = !class.attributes.is_empty() || !class.methods.is_empty();
            let (attributes, methods) = if members { (Some(lines(&class.attributes)), Some(lines(&class.methods))) } else { (None, None) };
            let parts = [Some(&name), attributes.as_ref(), methods.as_ref()];
            let width = parts.iter().flatten().map(|layout| wide(layout)).fold(0.0, f64::max) + 2.0 * PAD_X;
            let height = parts.iter().flatten().map(|layout| tall(layout).max(1.0) + 2.0 * PAD_Y).sum();
            Drawn { name, attributes, methods, size: (width.max(80.0), height) }
        })
        .collect();
    let notes: Vec<pango::Layout> = diagram.notes.iter().map(|(_, note)| text(note)).collect();

    // Laid out as a flowchart: classes and notes its nodes, relations its edges, a note beside its
    // class on a dotted line.
    let mut chart = Chart {
        direction: diagram.direction,
        nodes: diagram.classes.iter().map(|class| Node { id: class.name.clone(), label: String::new(), shape: Shape::Box }).collect(),
        edges: diagram
            .relations
            .iter()
            .map(|relation| Edge {
                from: relation.from,
                to: relation.to,
                label: relation.label.clone(),
                line: relation.line,
                tail: relation.tail,
                head: relation.head,
                length: 1,
            })
            .collect(),
        groups: diagram.namespaces.iter().map(|(name, members)| Group { label: name.clone(), members: members.clone() }).collect(),
    };
    let mut sizes: Vec<(f64, f64)> = classes.iter().map(|class| class.size).collect();
    for ((about, _), layout) in diagram.notes.iter().zip(&notes) {
        chart.nodes.push(Node { id: String::new(), label: String::new(), shape: Shape::Box });
        sizes.push((wide(layout) + 2.0 * PAD_X, tall(layout) + 2.0 * PAD_Y));
        if let Some(class) = *about {
            let note = chart.nodes.len() - 1;
            chart.edges.push(Edge { from: class, to: note, label: String::new(), line: Line::Dotted, tail: End::Plain, head: End::Plain, length: 0 });
        }
    }
    let words: Vec<Option<pango::Layout>> = chart.edges.iter().map(|edge| (!edge.label.is_empty()).then(|| text(&edge.label))).collect();
    let labels: Vec<(f64, f64)> = words.iter().map(|word| word.as_ref().map_or((0.0, 0.0), |layout| (wide(layout) + 10.0, tall(layout) + 4.0))).collect();
    let laid = flowchart::layout(&chart, &sizes, &labels);

    let colors = theme::colors();
    let (line, border, fill, ink, ground, dim) = (
        render::rgba(colors.dim, 1.0),
        render::rgba(colors.marker, 1.0),
        render::rgba(colors.quote_background, 1.0),
        render::rgba(colors.text, 1.0),
        render::rgba(colors.background, 1.0),
        render::rgba(colors.quote, 1.0),
    );
    let snapshot = gtk::Snapshot::new();
    let (left, top, right, bottom) = flowchart::draw_groups(&snapshot, &chart, &laid, text);
    let put = |layout: &pango::Layout, (x, y): (f64, f64), ink: &gdk::RGBA| {
        snapshot.save();
        snapshot.translate(&graphene::Point::new(x as f32, y as f32));
        snapshot.append_layout(layout, ink);
        snapshot.restore();
    };
    // Relations, with their labels on a patch of the page and how many at each end.
    for (index, (edge, route)) in chart.edges.iter().zip(&laid.edges).enumerate() {
        flowchart::draw_edge(&snapshot, edge, &route.points, &line);
        if let Some(word) = &words[index] {
            let (w, h) = (wide(word), tall(word));
            snapshot.append_color(&ground, &graphene::Rect::new((route.label.0 - w / 2.0 - 4.0) as f32, (route.label.1 - h / 2.0) as f32, (w + 8.0) as f32, h as f32));
            put(word, (route.label.0 - w / 2.0, route.label.1 - h / 2.0), &dim);
        }
        let Some(relation) = diagram.relations.get(index) else { continue };
        let points = &route.points;
        for (count, end, next) in [(&relation.tail_count, points.first(), points.get(1)), (&relation.head_count, points.last(), points.len().checked_sub(2).and_then(|i| points.get(i)))] {
            let (Some(&end), Some(&next), false) = (end, next, count.is_empty()) else { continue };
            let (end, next) = ((end.0 as f32, end.1 as f32), (next.0 as f32, next.1 as f32));
            let along = flowchart::towards(end, next, 22.0);
            let layout = text(count);
            // Beside the line, not on it.
            let (dx, dy) = (next.0 - end.0, next.1 - end.1);
            let length = dx.hypot(dy).max(0.001);
            let aside = (-dy / length * 12.0, dx / length * 12.0);
            put(&layout, (f64::from(along.0 + aside.0) - wide(&layout) / 2.0, f64::from(along.1 + aside.1) - tall(&layout) / 2.0), &dim);
        }
    }
    // Classes: a box, its name (and annotation) on top, then a compartment for attributes and
    // one for methods.
    for (class, rect) in classes.iter().zip(&laid.nodes) {
        let frame = graphene::Rect::new(rect.x as f32, rect.y as f32, rect.width as f32, rect.height as f32);
        let outline = gsk::RoundedRect::from_rect(frame, 4.0);
        snapshot.push_rounded_clip(&outline);
        snapshot.append_color(&fill, &frame);
        snapshot.pop();
        snapshot.append_border(&outline, &[1.2; 4], &[border; 4]);
        let mut y = rect.y + PAD_Y;
        put(&class.name, (rect.x + (rect.width - wide(&class.name)) / 2.0, y), &ink);
        y += tall(&class.name) + PAD_Y;
        for part in [&class.attributes, &class.methods].into_iter().flatten() {
            snapshot.append_color(&border, &graphene::Rect::new(rect.x as f32, y as f32, rect.width as f32, 1.0));
            put(part, (rect.x + PAD_X, y + PAD_Y), &ink);
            y += tall(part).max(1.0) + 2.0 * PAD_Y;
        }
    }
    // Notes.
    for (layout, rect) in notes.iter().zip(&laid.nodes[classes.len()..]) {
        let frame = graphene::Rect::new(rect.x as f32, rect.y as f32, rect.width as f32, rect.height as f32);
        let outline = gsk::RoundedRect::from_rect(frame, 3.0);
        snapshot.push_rounded_clip(&outline);
        snapshot.append_color(&ground, &frame);
        snapshot.append_color(&render::rgba(colors.changed, 0.16), &frame);
        snapshot.pop();
        snapshot.append_border(&outline, &[1.0; 4], &[border; 4]);
        put(layout, (rect.x + PAD_X, rect.y + PAD_Y), &ink);
    }

    let (wide, tall) = (f64::from(right - left), f64::from(bottom - top));
    let picture = match snapshot.to_paintable(Some(&graphene::Size::new(wide as f32, tall as f32))) {
        Some(paintable) => gtk::Picture::for_paintable(&paintable),
        None => gtk::Picture::new(),
    };
    picture.set_can_shrink(true);
    let width = wide.min(WIDEST);
    picture.set_size_request(width as i32, (tall * width / wide.max(1.0)) as i32);
    picture.set_alternative_text(Some("Class diagram"));
    picture
}
