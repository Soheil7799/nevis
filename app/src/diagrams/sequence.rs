//! Sequence diagrams drawn as GTK nevis's `sequence.rs` draws them: frames, lifelines,
//! messages and notes, then the participants at the top and the bottom.

use gpui::{Bounds, FontWeight, Hsla, Pixels, Point, point, px, size};
use nevis_core::sequence::{Diagram, Head, LOOP, LOOP_DOWN, Line, Spot, Step, layout};

use super::{Canvas, Ink, Op, Pen, circle, cross, head, p, polygon, rect};

/// Words wider than this wrap.
const WRAP: f32 = 260.0;
/// An arrowhead's length; an actor's figure's height (above the name); a number's circle.
const ARROW: f32 = 9.0;
const FIGURE: f64 = 30.0;
const NUMBER: f32 = 8.0;

pub fn draw(diagram: &Diagram, pen: &Pen) -> Canvas {
    let ink = pen.color(|c| c.text, 1.);
    let names: Vec<_> = diagram.participants.iter().map(|who| pen.label(&who.label, ink, true, Some(WRAP))).collect();
    let words: Vec<_> = diagram
        .steps
        .iter()
        .map(|step| match step {
            Step::Message { text, .. } | Step::Note { text, .. } if !text.is_empty() => Some(pen.label(text, ink, true, Some(WRAP))),
            Step::Start { kind, label } => {
                Some(pen.styled(&[(kind, FontWeight::BOLD), ("  ", FontWeight::NORMAL), (label, FontWeight::NORMAL)], ink, 1., true, Some(WRAP)))
            }
            Step::Part { label } if !label.is_empty() => Some(pen.label(&format!("[{label}]"), ink, true, Some(WRAP))),
            _ => None,
        })
        .collect();
    // An actor's figure stands over its name.
    let name_sizes: Vec<(f64, f64)> = diagram
        .participants
        .iter()
        .zip(&names)
        .map(|(who, name)| {
            let (w, h) = name.wh();
            (w, if who.actor { h + FIGURE } else { h })
        })
        .collect();
    let word_sizes: Vec<(f64, f64)> = words.iter().map(|w| w.as_ref().map_or((0.0, 0.0), |w| w.wh())).collect();
    let laid = layout(diagram, &name_sizes, &word_sizes);

    let (line, border, fill, ground) =
        (pen.color(|c| c.dim, 1.), pen.color(|c| c.marker, 1.), pen.color(|c| c.quote_background, 1.), pen.color(|c| c.background, 1.));
    let mut canvas = Canvas::new(laid.width, laid.height);
    // Frames first, under everything; a rect is a patch of colour.
    for (step, (spot, words)) in diagram.steps.iter().zip(laid.spots.iter().zip(&words)) {
        match (step, spot) {
            (Step::Start { kind, .. }, Spot::Frame(frame)) if kind == "rect" => {
                canvas.boxed(rect(frame), 0., Some(pen.color(|c| c.quote_background, 0.6)), None);
            }
            (Step::Start { .. }, Spot::Frame(frame)) => {
                canvas.boxed(rect(frame), 4., None, Some((1., border)));
                if let Some(words) = words {
                    canvas.text(words, p(frame.x + 8.0, frame.y + 4.0));
                }
            }
            (_, Spot::Part { y, from, to }) => {
                canvas.path(vec![Op::Move(p(*from, *y)), Op::Line(p(*to, *y))], Ink::Stroke(1., true), border);
                if let Some(words) = words {
                    canvas.text(words, p(from + 8.0, y + 4.0));
                }
            }
            _ => {}
        }
    }
    // Lifelines, from the boxes at the top to those at the bottom.
    for (x, (top, bottom)) in laid.columns.iter().zip(laid.tops.iter().zip(&laid.bottoms)) {
        canvas.path(vec![Op::Move(p(*x, top.y + top.height)), Op::Line(p(*x, bottom.y))], Ink::Stroke(1., true), line);
    }
    // Messages and notes.
    let mut number = 0;
    for (step, (spot, words)) in diagram.steps.iter().zip(laid.spots.iter().zip(&words)) {
        match (step, spot) {
            (Step::Message { line: kind, head, both, .. }, Spot::Arrow { y, from, to, words: middle }) => {
                draw_message(&mut canvas, p(*from, *y), px(*to as f32), *kind, *head, *both, line);
                if let Some(words) = words {
                    // On a patch of the page: an arrow may cross other lifelines.
                    let (w, h) = (words.size.width + px(8.), words.size.height + px(2.));
                    let at = p(middle.0, middle.1);
                    canvas.boxed(Bounds::new(at - point(w / 2., h / 2.), size(w, h)), 0., Some(ground), None);
                    canvas.centred(words, at);
                }
                if diagram.numbered {
                    number += 1;
                    canvas.path(circle(p(*from, *y), NUMBER), Ink::Fill, pen.color(|c| c.accent, 1.));
                    let digits = pen.styled(&[(&number.to_string(), FontWeight::NORMAL)], ground, 0.75, true, None);
                    canvas.centred(&digits, p(*from, *y));
                }
            }
            (Step::Note { .. }, Spot::Note(note)) => {
                let b = rect(note);
                canvas.boxed(b, 3., Some(ground), None);
                canvas.boxed(b, 3., Some(pen.color(|c| c.changed, 0.16)), Some((1., border)));
                if let Some(words) = words {
                    canvas.centred(words, b.center());
                }
            }
            _ => {}
        }
    }
    // The participants, at the top and at the bottom: boxes, or figures for actors.
    for ((who, name), (top, bottom)) in diagram.participants.iter().zip(&names).zip(laid.tops.iter().zip(&laid.bottoms)) {
        for at in [top, bottom] {
            let middle = at.x + at.width / 2.0;
            if who.actor {
                canvas.path(figure(p(middle, at.y + 2.0)), Ink::Stroke(1.4, false), border);
                canvas.centred(name, p(middle, at.y + FIGURE + (at.height - FIGURE) / 2.0));
            } else {
                canvas.boxed(rect(at), 4., Some(fill), Some((1.2, border)));
                canvas.centred(name, p(middle, at.y + at.height / 2.0));
            }
        }
    }
    canvas
}

/// A message's arrow from `from` across to `to`, or out to the right and back for one to
/// oneself.
fn draw_message(canvas: &mut Canvas, from: Point<Pixels>, to: Pixels, line: Line, head: Head, both: bool, color: Hsla) {
    let ink = Ink::Stroke(1.4, line == Line::Dotted);
    // A filled head ends the line at its base.
    let short = px(if head == Head::Arrow { ARROW } else { 0. });
    let y = from.y;
    if from.x == to {
        let (out, down) = (from.x + px(LOOP as f32), y + px(LOOP_DOWN as f32));
        let ops = vec![Op::Move(from), Op::Line(point(out, y)), Op::Line(point(out, down)), Op::Line(point(from.x + short, down))];
        canvas.path(ops, ink, color);
        draw_head(canvas, head, point(from.x, down), point(out, down), color);
        return;
    }
    let way = if to > from.x { 1. } else { -1. };
    let start = if both { from.x + short * way } else { from.x };
    canvas.path(vec![Op::Move(point(start, y)), Op::Line(point(to - short * way, y))], ink, color);
    draw_head(canvas, head, point(to, y), from, color);
    if both {
        draw_head(canvas, head, from, point(to, y), color);
    }
}

/// An arrow's head at `tip`, coming from `from`.
fn draw_head(canvas: &mut Canvas, kind: Head, tip: Point<Pixels>, from: Point<Pixels>, color: Hsla) {
    let [_, a, b] = head(tip, from, ARROW, ARROW / 2.);
    match kind {
        Head::None => {}
        Head::Arrow => canvas.path(polygon(&[tip, a, b]), Ink::Fill, color),
        Head::Open => canvas.path(vec![Op::Move(a), Op::Line(tip), Op::Line(b)], Ink::Stroke(1.4, false), color),
        Head::Cross => canvas.path(cross(super::towards(tip, from, 5.), 4.), Ink::Stroke(1.6, false), color),
    }
}

/// An actor: a figure, its head at `top`.
fn figure(top: Point<Pixels>) -> Vec<Op> {
    let at = |x: f32, y: f32| top + point(px(x), px(y));
    let mut ops = circle(at(0., 5.), 5.);
    ops.extend([
        Op::Move(at(0., 10.)),
        Op::Line(at(0., 19.)),
        Op::Move(at(-8., 13.)),
        Op::Line(at(8., 13.)),
        Op::Move(at(-6., 27.)),
        Op::Line(at(0., 19.)),
        Op::Line(at(6., 27.)),
    ]);
    ops
}
