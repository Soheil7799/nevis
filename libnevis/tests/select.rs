//! `select`'s elements in a headless GPUI window (no display server): segments paint and
//! register, a point hits the right byte in left-to-right and right-to-left text, a drag
//! crosses segments, a link is found by its glyph, and a segment's selection paints per piece.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Bounds, Context, FontWeight, IntoElement, Render, SharedString, TextRun, Window, WindowBounds,
    WindowOptions, div, point, prelude::*, px, size,
};
use libnevis::select::{Links, SelectableText, SharedSelection, selected_text};

const TEXTS: [&str; 3] = ["hello world", "سلام دنیا", "see link here"];

struct Segments {
    shared: SharedSelection<usize>,
}

fn run(len: usize) -> TextRun {
    TextRun {
        len,
        font: libnevis::fonts::font("Onest".into(), FontWeight::NORMAL),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

impl Render for Segments {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.shared.borrow_mut().begin_frame();
        let segment = |key: usize| {
            let text = TEXTS[key];
            let links: Links = if key == 2 { vec![(4..8, "https://example.invalid".to_owned())] } else { Vec::new() };
            SelectableText::new(SharedString::from(text), vec![run(text.len())], links, key, self.shared.clone(), gpui::blue())
        };
        div()
            .flex()
            .flex_col()
            .w(px(400.))
            .text_size(px(16.))
            .child(div().w_full().child(segment(0)))
            .child(div().w_full().text_right().child(segment(1)))
            .child(div().w_full().child(segment(2)))
    }
}

#[test]
fn selects_across_segments_in_both_directions_and_finds_links() {
    let shared: SharedSelection<usize> = Rc::default();
    let checked: Rc<RefCell<Option<std::thread::Result<()>>>> = Rc::default();
    let (view_shared, done) = (shared.clone(), checked.clone());
    gpui_platform::headless().run(move |cx| {
        libnevis::fonts::load(cx);
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(500.), px(300.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx.open_window(options, |_, cx| cx.new(|_| Segments { shared: view_shared })).unwrap();
        let outcome = done.clone();
        cx.spawn(async move |cx| {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            // A failed check must not stop the app from quitting: caught, and raised after it.
            let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut sel = shared.borrow_mut();
                let b: Vec<Bounds<gpui::Pixels>> = (0..3).map(|k| sel.painted(&k).expect("painted").bounds()).collect();
                let mid = |k: usize| b[k].top() + b[k].size.height / 2.;
                // Left of the English segment: its start. The Persian one sits at the right: its right
                // edge is its start, left of its text its end.
                assert_eq!(sel.hit(point(b[0].left() + px(0.5), mid(0))).map(|p| (p.seg, p.byte)), Some((0, 0)));
                assert_eq!(sel.hit(point(b[1].right() - px(0.5), mid(1))).map(|p| (p.seg, p.byte)), Some((1, 0)));
                assert_eq!(sel.hit(point(b[1].left() + px(1.), mid(1))).map(|p| (p.seg, p.byte)), Some((1, TEXTS[1].len())));
                // Below everything: the end of the last segment.
                assert_eq!(sel.hit(point(px(10.), px(290.))).map(|p| (p.seg, p.byte)), Some((2, TEXTS[2].len())));

                // A drag from the first segment's start to the left of the Persian one: both whole.
                assert!(sel.press_at(point(b[0].left() + px(0.5), mid(0)), 1, false));
                assert!(sel.drag_at(point(b[1].left() + px(1.), mid(1))));
                let s = sel.selection().unwrap();
                let texts = TEXTS.iter().enumerate().map(|(k, t)| (k, *t));
                assert_eq!(selected_text(&s, texts.clone(), |_, _| "\n"), "hello world\nسلام دنیا");
                // Its Persian part paints as one piece on its row.
                let range = s.range_in(&1, TEXTS[1]).unwrap();
                assert_eq!(sel.painted(&1).unwrap().highlight(range).len(), 1);
                assert_eq!(sel.release(point(b[1].left() + px(1.), mid(1)), 1), None, "a drag follows no link");

                // A double click near the Persian segment's right edge takes its first word.
                sel.press_at(point(b[1].right() - px(3.), mid(1)), 2, false);
                let s = sel.selection().unwrap();
                assert_eq!(selected_text(&s, texts.clone(), |_, _| "\n"), "سلام");
                sel.release(point(b[1].right() - px(3.), mid(1)), 2);

                // A click on the link's glyphs follows it; past the text's end it does not.
                let link_x = {
                    let p = sel.painted(&2).unwrap();
                    (0..400).map(|x| b[2].left() + px(x as f32)).find(|&x| p.glyph_at(point(x, mid(2))) == Some(5)).expect("a glyph of \"link\"")
                };
                sel.press_at(point(link_x, mid(2)), 1, false);
                assert_eq!(sel.release(point(link_x, mid(2)), 1).as_deref(), Some("https://example.invalid"));
                let past = point(b[2].right() - px(1.), mid(2));
                assert_eq!(sel.link_at(past), None);
                sel.press_at(past, 1, false);
                assert_eq!(sel.release(past, 1), None);
            }));
            *outcome.borrow_mut() = Some(checked);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    match checked.borrow_mut().take() {
        Some(Ok(())) => {}
        Some(Err(panic)) => std::panic::resume_unwind(panic),
        None => panic!("the checks never ran"),
    }
}

const URL: &str = "https://example.com/a/very/long/path/that/wraps";

/// One segment, a URL too long for its 150 px: broken inside a word.
struct Wrapped {
    shared: SharedSelection<usize>,
}

impl Render for Wrapped {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.shared.borrow_mut().begin_frame();
        let url = SelectableText::new(SharedString::from(URL), vec![run(URL.len())], Vec::new(), 0, self.shared.clone(), gpui::blue());
        div().w(px(150.)).text_size(px(16.)).child(url)
    }
}

#[test]
fn a_drag_past_a_row_broken_inside_a_word_takes_its_last_letter() {
    let shared: SharedSelection<usize> = Rc::default();
    let checked: Rc<RefCell<Option<std::thread::Result<()>>>> = Rc::default();
    let (view_shared, done) = (shared.clone(), checked.clone());
    gpui_platform::headless().run(move |cx| {
        libnevis::fonts::load(cx);
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(300.), px(300.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx.open_window(options, |_, cx| cx.new(|_| Wrapped { shared: view_shared })).unwrap();
        let outcome = done.clone();
        cx.spawn(async move |cx| {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut sel = shared.borrow_mut();
                let painted = sel.painted(&0).expect("painted");
                let b = painted.bounds();
                let first_row = painted.highlight(0..1)[0];
                // The first byte drawn on the second row.
                let next = (1..URL.len())
                    .find(|&i| painted.highlight(i..i + 1)[0].top() > first_row.top())
                    .expect("the URL wraps");
                let past = point(b.right() - px(1.), first_row.top() + first_row.size.height / 2.);
                assert_eq!(painted.index_at(past), next, "after the first row's last letter");
                assert!(sel.press_at(point(b.left() + px(0.5), first_row.center().y), 1, false));
                assert!(sel.drag_at(past));
                let s = sel.selection().unwrap();
                assert_eq!(selected_text(&s, [(0, URL)], |_, _| "\n"), &URL[..next], "the copy keeps the row's last letter");
            }));
            *outcome.borrow_mut() = Some(checked);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    match checked.borrow_mut().take() {
        Some(Ok(())) => {}
        Some(Err(panic)) => std::panic::resume_unwind(panic),
        None => panic!("the checks never ran"),
    }
}
