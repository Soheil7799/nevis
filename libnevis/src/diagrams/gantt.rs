//! Gantt charts drawn as GTK nevis's `gantt.rs` draws them: the title, sections on bands, the
//! axis's ticks and dates, then the tasks' bars (a milestone a diamond).

use gpui::{Bounds, FontWeight, point, px, size};
use nevis_core::gantt::{Gantt, MARGIN, ROW, layout, strftime};

use super::{Canvas, Ink, Pen, p, polygon, rect};

/// The bars' part of the chart is this wide (before it is shrunk to fit).
const ROOM: f64 = 640.0;

pub fn draw(gantt: &Gantt, pen: &Pen) -> Canvas {
    let (text, dim) = (pen.color(|c| c.text, 1.), pen.color(|c| c.dim, 1.));
    let title = (!gantt.title.is_empty()).then(|| pen.styled(&[(&gantt.title, FontWeight::BOLD)], text, 1., false, None));
    let names: Vec<_> = gantt.tasks.iter().map(|task| pen.label(&task.name, text, false, None)).collect();
    let sections: Vec<_> = gantt.sections.iter().map(|section| pen.label(section, dim, false, None)).collect();
    let laid = layout(gantt, &sections.iter().map(|s| s.wh()).collect::<Vec<_>>(), title.as_ref().map_or((0.0, 0.0), |t| t.wh()), ROOM);

    let mut canvas = Canvas::new(laid.width, laid.height);
    if let Some(title) = &title {
        canvas.text(title, p((laid.width - title.wh().0) / 2.0, MARGIN));
    }
    // Sections: every other one on a band, its name at the left.
    for (index, (band, name)) in laid.bands.iter().zip(&sections).enumerate() {
        if index % 2 == 0 {
            canvas.boxed(rect(band), 0., Some(pen.color(|c| c.quote_background, 0.6)), None);
        }
        canvas.text(name, p(band.x + 6.0, band.y + 6.0));
    }
    // The axis: a line down at each tick, its date under the rows.
    let rows_top = laid.bands.first().map_or(laid.axis - ROW * gantt.tasks.len() as f64 - 4.0, |band| band.y);
    let rule = pen.color(|c| c.rule, 0.8);
    for &(x, time) in &laid.ticks {
        canvas.boxed(Bounds::new(p(x, rows_top), size(px(1.), px((laid.axis - rows_top) as f32))), 0., Some(rule), None);
        let date = pen.label(&strftime(&gantt.axis, time), dim, false, None);
        canvas.text(&date, p(x - date.wh().0 / 2.0, laid.axis + 4.0));
    }
    // Tasks: a bar coloured by its kind, its name in it when it fits, else after it; a milestone
    // a diamond.
    for ((task, bar), name) in gantt.tasks.iter().zip(&laid.bars).zip(&names) {
        let b = rect(bar);
        let pick: fn(&nevis_core::palettes::Colors) -> nevis_core::color::Rgb = if task.crit {
            |c: &nevis_core::palettes::Colors| c.removed
        } else if task.active {
            |c: &nevis_core::palettes::Colors| c.accent
        } else if task.done {
            |c: &nevis_core::palettes::Colors| c.dim
        } else {
            |c: &nevis_core::palettes::Colors| c.link
        };
        let (width, height) = name.wh();
        let after = p(bar.x + bar.width + 6.0, bar.y + (bar.height - height) / 2.0);
        let inside = !task.milestone && width + 12.0 <= bar.width;
        if !inside {
            // Names after their bars may go past the right: the drawing grows to hold them.
            canvas.cover(Bounds::new(after, size(px((width + MARGIN) as f32), px(height as f32))));
        }
        if task.milestone {
            let (c, r) = (b.center(), b.size.width / 2.);
            let diamond = [point(c.x, c.y - r), point(c.x + r, c.y), point(c.x, c.y + r), point(c.x - r, c.y)];
            canvas.path(polygon(&diamond), Ink::Fill, pen.color(pick, 1.));
            canvas.text(name, after);
            continue;
        }
        canvas.boxed(b, 4., Some(pen.color(pick, if task.done { 0.35 } else { 0.55 })), Some((1., pen.color(pick, 1.))));
        if inside {
            canvas.text(name, p(bar.x + (bar.width - width) / 2.0, bar.y + (bar.height - height) / 2.0));
        } else {
            canvas.text(name, after);
        }
    }
    canvas
}
