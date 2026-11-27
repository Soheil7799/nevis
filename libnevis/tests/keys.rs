//! The default keys reach an editor under the context the host names, and only there.
//! Hosted in a headless GPUI window with default `Options` and a new note, as tests/events.rs.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{AppContext, Bounds, Focusable, Keystroke, WindowBounds, WindowOptions, point, px, size};
use libnevis::editor::{Editor, Event};
use libnevis::keys::KeysError;
use libnevis::{Options, Style};

#[test]
fn default_keys_work_under_the_hosts_context() {
    let seen: Rc<RefCell<Vec<Event>>> = Rc::default();
    let heard = seen.clone();
    gpui_platform::headless().run(move |cx| {
        libnevis::init(cx);
        assert_eq!(
            libnevis::bind_default_keys(cx, "a || b"),
            Err(KeysError::InvalidContext("a || b".to_owned()))
        );
        libnevis::bind_default_keys(cx, "NoteEditor").unwrap();
        for binding in cx.key_bindings().borrow().bindings() {
            assert!(binding.predicate().is_some(), "{} bound with no context", binding.action().name());
        }
        let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
        let options = Options::default().with_key_context("NoteEditor");
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(600.)) };
        let window_options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(window_options, |window, cx| cx.new(|cx| Editor::new(PathBuf::new(), "hello", None, style, options, window, cx)))
            .unwrap();
        let editor = window.entity(cx).unwrap();
        cx.subscribe(&editor, move |_, event: &Event, _| heard.borrow_mut().push(event.clone())).detach();
        cx.spawn(async move |cx| {
            cx.update_window(window.into(), |_, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                window.draw(cx).clear(cx);
                for keys in ["ctrl-s", "ctrl-shift-l"] {
                    window.dispatch_keystroke(Keystroke::parse(keys).unwrap(), cx);
                }
            })
            .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let seen = seen.borrow();
    for wanted in [Event::SaveRequested, Event::OptionsChanged] {
        assert!(seen.contains(&wanted), "no {wanted:?} in {seen:?}");
    }
}
