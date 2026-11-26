//! Mermaid sequence diagrams drawn: read and laid out by `nevis_core::sequence`, painted here.

use gtk::{gdk, glib, graphene, gsk, pango, prelude::*};

use crate::flowchart::Rect;
use crate::theme;
pub use nevis_core::sequence::*;

/// Words wider than this wrap.
const WRAP: i32 = 260;
/// An arrowhead's length; an actor's figure's height (above the name); a number's circle.
const ARROW: f32 = 9.0;
const FIGURE: f64 = 30.0;
const NUMBER: f32 = 8.0;
/// Wider diagrams are shown smaller.
const WIDEST: f64 = 900.0;

/// The diagram drawn as a picture; `text` lays out words in the rendered view's font.
pub fn picture(diagram: &Diagram, text: &dyn Fn(&str) -> pango::Layout) -> gtk::Picture {
    let laid = |words: &str, markup: bool| {
        let layout = text("");
        if markup {
            layout.set_markup(words);
        } else {
            layout.set_text(words);
        }
        layout.set_alignment(pango::Alignment::Center);
        if layout.pixel_size().0 > WRAP {
            layout.set_wrap(pango::WrapMode::WordChar);
            layout.set_width(WRAP * pango::SCALE);
        }
        let (_, extents) = layout.pixel_extents();
        (layout, extents)
    };
    let names: Vec<_> = diagram.participants.iter().map(|participant| laid(&participant.label, false)).collect();
    let words: Vec<Option<_>> = diagram
        .steps
        .iter()
        .map(|step| match step {
            Step::Message { text, .. } | Step::Note { text, .. } if !text.is_empty() => Some(laid(text, false)),
            Step::Start { kind, label } => Some(laid(&format!("<b>{kind}</b>  {}", glib::markup_escape_text(label)), true)),
            Step::Part { label } if !label.is_empty() => Some(laid(&format!("[{label}]"), false)),
            _ => None,
        })
        .collect();
    let extent = |extents: &pango::Rectangle| (f64::from(extents.width()), f64::from(extents.height()));
    // An actor's figure stands over its name.
    let name_sizes: Vec<(f64, f64)> = diagram
        .participants
        .iter()
        .zip(&names)
        .map(|(participant, (_, extents))| {
            let (width, height) = extent(extents);
            (width, if participant.actor { height + FIGURE } else { height })
        })
        .collect();
    let word_sizes: Vec<(f64, f64)> = words.iter().map(|words| words.as_ref().map_or((0.0, 0.0), |(_, extents)| extent(extents))).collect();
    let laid = layout(diagram, &name_sizes, &word_sizes);

    let colors = theme::colors();
    let color = |rgb: crate::color::Rgb, alpha: f32| gdk::RGBA::new(rgb.r as f32, rgb.g as f32, rgb.b as f32, alpha);
    let (line, border, fill, ink, ground) =
        (color(colors.dim, 1.0), color(colors.marker, 1.0), color(colors.quote_background, 1.0), color(colors.text, 1.0), color(colors.background, 1.0));
    let snapshot = gtk::Snapshot::new();
    // Words centred on `(x, y)` (or with their top left there).
    let write = |(layout, extents): &(pango::Layout, pango::Rectangle), (x, y): (f64, f64), centred: bool, ink: &gdk::RGBA| {
        let (left, top) = if centred {
            (x - f64::from(extents.width()) / 2.0, y - f64::from(extents.height()) / 2.0)
        } else {
            (x, y)
        };
        snapshot.save();
        snapshot.translate(&graphene::Point::new((left - f64::from(extents.x())) as f32, (top - f64::from(extents.y())) as f32));
        snapshot.append_layout(layout, ink);
        snapshot.restore();
    };
    let rect = |rect: &Rect| graphene::Rect::new(rect.x as f32, rect.y as f32, rect.width as f32, rect.height as f32);
    let dashed = |width: f32| {
        let stroke = gsk::Stroke::new(width);
        stroke.set_dash(&[3.0, 4.0]);
        stroke
    };

    // Frames first, under everything; a rect is a patch of colour.
    for (step, (spot, words)) in diagram.steps.iter().zip(laid.spots.iter().zip(&words)) {
        match (step, spot) {
            (Step::Start { kind, .. }, Spot::Frame(frame)) if kind == "rect" => {
                snapshot.append_color(&color(colors.quote_background, 0.6), &rect(frame));
            }
            (Step::Start { .. }, Spot::Frame(frame)) => {
                let outline = gsk::RoundedRect::from_rect(rect(frame), 4.0);
                snapshot.append_border(&outline, &[1.0; 4], &[border; 4]);
                if let Some(words) = words {
                    write(words, (frame.x + 8.0, frame.y + 4.0), false, &ink);
                }
            }
            (_, Spot::Part { y, from, to }) => {
                let path = gsk::PathBuilder::new();
                path.move_to(*from as f32, *y as f32);
                path.line_to(*to as f32, *y as f32);
                snapshot.append_stroke(&path.to_path(), &dashed(1.0), &border);
                if let Some(words) = words {
                    write(words, (from + 8.0, y + 4.0), false, &ink);
                }
            }
            _ => {}
        }
    }
    // Lifelines, from the boxes at the top to those at the bottom.
    for (x, (top, bottom)) in laid.columns.iter().zip(laid.tops.iter().zip(&laid.bottoms)) {
        let path = gsk::PathBuilder::new();
        path.move_to(*x as f32, (top.y + top.height) as f32);
        path.line_to(*x as f32, bottom.y as f32);
        snapshot.append_stroke(&path.to_path(), &dashed(1.0), &line);
    }
    // Messages and notes.
    let mut number = 0;
    for (step, (spot, words)) in diagram.steps.iter().zip(laid.spots.iter().zip(&words)) {
        match (step, spot) {
            (Step::Message { line: kind, head, both, .. }, Spot::Arrow { y, from, to, words: middle }) => {
                draw_message(&snapshot, *y as f32, *from as f32, *to as f32, *kind, *head, *both, &line);
                if let Some(words) = words {
                    // On a patch of the page: an arrow may cross other lifelines.
                    let (w, h) = (words.1.width() as f32 + 8.0, words.1.height() as f32 + 2.0);
                    let patch = graphene::Rect::new(middle.0 as f32 - w / 2.0, middle.1 as f32 - h / 2.0, w, h);
                    snapshot.append_color(&ground, &patch);
                    write(words, *middle, true, &ink);
                }
                if diagram.numbered {
                    number += 1;
                    draw_number(&snapshot, number, (*from as f32, *y as f32), text, &color(colors.accent, 1.0), &ground);
                }
            }
            (Step::Note { .. }, Spot::Note(note)) => {
                let outline = gsk::RoundedRect::from_rect(rect(note), 3.0);
                snapshot.push_rounded_clip(&outline);
                snapshot.append_color(&ground, &rect(note));
                snapshot.append_color(&color(colors.changed, 0.16), &rect(note));
                snapshot.pop();
                snapshot.append_border(&outline, &[1.0; 4], &[border; 4]);
                if let Some(words) = words {
                    write(words, (note.x + note.width / 2.0, note.y + note.height / 2.0), true, &ink);
                }
            }
            _ => {}
        }
    }
    // The participants, at the top and at the bottom: boxes, or figures for actors.
    for ((participant, name), (top, bottom)) in diagram.participants.iter().zip(&names).zip(laid.tops.iter().zip(&laid.bottoms)) {
        for at in [top, bottom] {
            if participant.actor {
                draw_figure(&snapshot, (at.x + at.width / 2.0) as f32, at.y as f32 + 2.0, &border);
                write(name, (at.x + at.width / 2.0, at.y + FIGURE + (at.height - FIGURE) / 2.0), true, &ink);
            } else {
                let outline = gsk::RoundedRect::from_rect(rect(at), 4.0);
                snapshot.push_rounded_clip(&outline);
                snapshot.append_color(&fill, &rect(at));
                snapshot.pop();
                snapshot.append_border(&outline, &[1.2; 4], &[border; 4]);
                write(name, (at.x + at.width / 2.0, at.y + at.height / 2.0), true, &ink);
            }
        }
    }

    let picture = match snapshot.to_paintable(Some(&graphene::Size::new(laid.width as f32, laid.height as f32))) {
        Some(paintable) => gtk::Picture::for_paintable(&paintable),
        None => gtk::Picture::new(),
    };
    picture.set_can_shrink(true);
    let width = laid.width.min(WIDEST);
    picture.set_size_request(width as i32, (laid.height * width / laid.width.max(1.0)) as i32);
    picture.set_alternative_text(Some("Sequence diagram"));
    picture
}

/// A message's arrow at height `y`, from one lifeline to another, or out to the right and
/// back for one to oneself.
#[allow(clippy::too_many_arguments)]
fn draw_message(snapshot: &gtk::Snapshot, y: f32, from: f32, to: f32, line: Line, head: Head, both: bool, color: &gdk::RGBA) {
    let stroke = gsk::Stroke::new(1.4);
    stroke.set_line_join(gsk::LineJoin::Round);
    if line == Line::Dotted {
        stroke.set_dash(&[3.0, 4.0]);
    }
    let path = gsk::PathBuilder::new();
    // A filled head ends the line at its base.
    let short = |head: Head| if head == Head::Arrow { ARROW } else { 0.0 };
    if from == to {
        let (out, down) = (from + LOOP as f32, y + LOOP_DOWN as f32);
        path.move_to(from, y);
        path.line_to(out, y);
        path.line_to(out, down);
        path.line_to(from + short(head), down);
        snapshot.append_stroke(&path.to_path(), &stroke, color);
        draw_head(snapshot, head, (from, down), (out, down), color);
        return;
    }
    let way = (to - from).signum();
    path.move_to(if both { from + way * short(head) } else { from }, y);
    path.line_to(to - way * short(head), y);
    snapshot.append_stroke(&path.to_path(), &stroke, color);
    draw_head(snapshot, head, (to, y), (from, y), color);
    if both {
        draw_head(snapshot, head, (from, y), (to, y), color);
    }
}

/// An arrow's head at `tip`, coming from `from`.
fn draw_head(snapshot: &gtk::Snapshot, head: Head, tip: (f32, f32), from: (f32, f32), color: &gdk::RGBA) {
    let length = (tip.0 - from.0).hypot(tip.1 - from.1).max(0.001);
    let (dx, dy) = ((tip.0 - from.0) / length, (tip.1 - from.1) / length);
    let base = (tip.0 - dx * ARROW, tip.1 - dy * ARROW);
    let side = (-dy * ARROW / 2.0, dx * ARROW / 2.0);
    let path = gsk::PathBuilder::new();
    match head {
        Head::None => {}
        Head::Arrow => {
            path.move_to(tip.0, tip.1);
            path.line_to(base.0 + side.0, base.1 + side.1);
            path.line_to(base.0 - side.0, base.1 - side.1);
            path.close();
            snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, color);
        }
        Head::Open => {
            path.move_to(base.0 + side.0, base.1 + side.1);
            path.line_to(tip.0, tip.1);
            path.line_to(base.0 - side.0, base.1 - side.1);
            snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(1.4), color);
        }
        Head::Cross => {
            let (cx, cy, r) = (tip.0 - dx * 5.0, tip.1 - dy * 5.0, 4.0);
            path.move_to(cx - r, cy - r);
            path.line_to(cx + r, cy + r);
            path.move_to(cx + r, cy - r);
            path.line_to(cx - r, cy + r);
            snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(1.6), color);
        }
    }
}

/// `autonumber`'s number for a message, in a circle where its arrow starts.
fn draw_number(snapshot: &gtk::Snapshot, number: usize, (x, y): (f32, f32), text: &dyn Fn(&str) -> pango::Layout, color: &gdk::RGBA, ink: &gdk::RGBA) {
    let circle = gsk::PathBuilder::new();
    circle.add_circle(&graphene::Point::new(x, y), NUMBER);
    snapshot.append_fill(&circle.to_path(), gsk::FillRule::Winding, color);
    let layout = text(&number.to_string());
    if let Some(mut font) = layout.font_description().or_else(|| layout.context().font_description()) {
        font.set_size(font.size() * 3 / 4);
        layout.set_font_description(Some(&font));
    }
    let (_, extents) = layout.pixel_extents();
    snapshot.save();
    let (left, top) = (x - extents.width() as f32 / 2.0 - extents.x() as f32, y - extents.height() as f32 / 2.0 - extents.y() as f32);
    snapshot.translate(&graphene::Point::new(left, top));
    snapshot.append_layout(&layout, ink);
    snapshot.restore();
}

/// An actor: a figure, its head at `top`.
fn draw_figure(snapshot: &gtk::Snapshot, x: f32, top: f32, color: &gdk::RGBA) {
    let path = gsk::PathBuilder::new();
    path.add_circle(&graphene::Point::new(x, top + 5.0), 5.0);
    path.move_to(x, top + 10.0);
    path.line_to(x, top + 19.0);
    path.move_to(x - 8.0, top + 13.0);
    path.line_to(x + 8.0, top + 13.0);
    path.move_to(x - 6.0, top + 27.0);
    path.line_to(x, top + 19.0);
    path.line_to(x + 6.0, top + 27.0);
    snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(1.4), color);
}
