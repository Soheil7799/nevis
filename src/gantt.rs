//! Mermaid Gantt charts drawn: read and laid out by `nevis_core::gantt`, painted here.

use gtk::{gdk, glib, graphene, gsk, pango, prelude::*};

use crate::{render, theme};
pub use nevis_core::gantt::*;

/// Wider charts are shown smaller.
const WIDEST: f64 = 900.0;

/// The chart drawn as a picture; `text` lays out words in the rendered view's font.
pub fn picture(gantt: &Gantt, text: &dyn Fn(&str) -> pango::Layout) -> gtk::Picture {
    let size = |layout: &pango::Layout| {
        let (width, height) = layout.pixel_size();
        (f64::from(width), f64::from(height))
    };
    let title = (!gantt.title.is_empty()).then(|| {
        let layout = text("");
        layout.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(&gantt.title)));
        layout
    });
    let names: Vec<pango::Layout> = gantt.tasks.iter().map(|task| text(&task.name)).collect();
    let sections: Vec<pango::Layout> = gantt.sections.iter().map(|section| text(section)).collect();
    let laid = layout(
        gantt,
        &sections.iter().map(size).collect::<Vec<_>>(),
        title.as_ref().map_or((0.0, 0.0), size),
        640.0,
    );

    let colors = theme::colors();
    let tint = |color, alpha| render::rgba(color, alpha);
    let snapshot = gtk::Snapshot::new();
    let put = |layout: &pango::Layout, x: f64, y: f64, ink: &gdk::RGBA| {
        snapshot.save();
        snapshot.translate(&graphene::Point::new(x as f32, y as f32));
        snapshot.append_layout(layout, ink);
        snapshot.restore();
    };
    if let Some(title) = &title {
        put(title, (laid.width - size(title).0) / 2.0, MARGIN, &tint(colors.text, 1.0));
    }
    // Sections: every other one on a band, its name at the left.
    for (index, (band, name)) in laid.bands.iter().zip(&sections).enumerate() {
        if index % 2 == 0 {
            snapshot.append_color(&tint(colors.quote_background, 0.6), &graphene::Rect::new(band.x as f32, band.y as f32, band.width as f32, band.height as f32));
        }
        put(name, band.x + 6.0, band.y + 6.0, &tint(colors.dim, 1.0));
    }
    // The axis: a line down at each tick, its date under the rows.
    let rows_top = laid.bands.first().map_or(laid.axis - ROW * gantt.tasks.len() as f64 - 4.0, |band| band.y);
    for &(x, time) in &laid.ticks {
        snapshot.append_color(&tint(colors.rule, 0.8), &graphene::Rect::new(x as f32, rows_top as f32, 1.0, (laid.axis - rows_top) as f32));
        let label = text(&strftime(&gantt.axis, time));
        put(&label, x - size(&label).0 / 2.0, laid.axis + 4.0, &tint(colors.dim, 1.0));
    }
    // Tasks: a bar coloured by its kind, its name in it when it fits, else after it; a milestone
    // a diamond.
    for ((task, bar), name) in gantt.tasks.iter().zip(&laid.bars).zip(&names) {
        let rect = graphene::Rect::new(bar.x as f32, bar.y as f32, bar.width as f32, bar.height as f32);
        let color = if task.crit {
            colors.removed
        } else if task.active {
            colors.accent
        } else if task.done {
            colors.dim
        } else {
            colors.link
        };
        let (width, height) = size(name);
        if task.milestone {
            let path = gsk::PathBuilder::new();
            let (cx, cy, r) = (rect.x() + rect.width() / 2.0, rect.y() + rect.height() / 2.0, rect.width() / 2.0);
            path.move_to(cx, cy - r);
            path.line_to(cx + r, cy);
            path.line_to(cx, cy + r);
            path.line_to(cx - r, cy);
            path.close();
            snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, &tint(color, 1.0));
            put(name, bar.x + bar.width + 6.0, bar.y + (bar.height - height) / 2.0, &tint(colors.text, 1.0));
            continue;
        }
        let rounded = gsk::RoundedRect::from_rect(rect, 4.0);
        snapshot.push_rounded_clip(&rounded);
        snapshot.append_color(&tint(color, if task.done { 0.35 } else { 0.55 }), &rect);
        snapshot.pop();
        snapshot.append_border(&rounded, &[1.0; 4], &[tint(color, 1.0); 4]);
        if width + 12.0 <= bar.width {
            put(name, bar.x + (bar.width - width) / 2.0, bar.y + (bar.height - height) / 2.0, &tint(colors.text, 1.0));
        } else {
            put(name, bar.x + bar.width + 6.0, bar.y + (bar.height - height) / 2.0, &tint(colors.text, 1.0));
        }
    }

    // Names after their bars may go past the right: the picture grows to hold them.
    let right = gantt
        .tasks
        .iter()
        .zip(&laid.bars)
        .zip(&names)
        .map(|((_, bar), name)| bar.x + bar.width + 6.0 + size(name).0 + MARGIN)
        .fold(laid.width, f64::max);
    let picture = match snapshot.to_paintable(Some(&graphene::Size::new(right as f32, laid.height as f32))) {
        Some(paintable) => gtk::Picture::for_paintable(&paintable),
        None => gtk::Picture::new(),
    };
    picture.set_can_shrink(true);
    let width = right.min(WIDEST);
    picture.set_size_request(width as i32, (laid.height * width / right.max(1.0)) as i32);
    picture.set_alternative_text(Some("Gantt chart"));
    picture
}
