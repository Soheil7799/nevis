//! The editor's effects go out as events: it never opens URLs, picks paths or writes settings
//! itself. Hosted in a headless GPUI window (no display server) with default `Options` (no
//! dictionaries, no personal word list) and a new note, so nothing is read from the user's
//! folders or written; the URL clicked is only reported, never opened.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AppContext, Bounds, Focusable, Modifiers, MouseButton, MouseDownEvent, PlatformInput, WindowBounds,
    WindowOptions, point, px, size,
};
use libnevis::editor::{self, Editor, Event};
use libnevis::{Options, Style};

#[test]
fn effects_go_out_as_events() {
    let seen: Rc<RefCell<Vec<Event>>> = Rc::default();
    let heard = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
        // Every paragraph one long autolink, so a Ctrl+click on text lands on one.
        let url = format!("https://example.invalid/{}", "x".repeat(200));
        let text = vec![format!("<{url}>"); 40].join("\n\n");
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(600.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(options, |window, cx| cx.new(|cx| Editor::new(PathBuf::new(), &text, None, style, Options::default(), window, cx)))
            .unwrap();
        let editor = window.entity(cx).unwrap();
        cx.subscribe(&editor, move |_, event: &Event, _| heard.borrow_mut().push(event.clone())).detach();
        cx.spawn(async move |cx| {
            let act = |action: Box<dyn gpui::Action>, cx: &mut gpui::AsyncApp| {
                window
                    .update(cx, |editor, window, cx| {
                        window.focus(&editor.focus_handle(cx), cx);
                        window.dispatch_action(action, cx);
                    })
                    .unwrap();
            };
            act(Box::new(editor::Save), cx);
            act(Box::new(editor::SaveAs), cx);
            act(Box::new(editor::ToggleLineNumbers), cx);
            window
                .update(cx, |editor, window, cx| {
                    editor.apply(0..0, "a", false);
                    cx.notify();
                    editor.set_spell_check(true, window, cx);
                })
                .unwrap();
            // The click needs the text laid out after the edit; a headless window draws only
            // when told to. Not through the editor's handle: the click updates the editor.
            cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                // Down the middle, so one lands on a link whatever the fonts' line heights.
                for y in (100..500).step_by(25) {
                    let down = MouseDownEvent {
                        button: MouseButton::Left,
                        position: point(px(400.), px(y as f32)),
                        modifiers: Modifiers::control(),
                        click_count: 1,
                        first_mouse: false,
                    };
                    window.dispatch_event(PlatformInput::MouseDown(down), cx);
                }
            })
            .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let seen = seen.borrow();
    for wanted in [
        Event::SaveRequested,
        Event::OptionsChanged,
        Event::Edited,
        Event::DirtyChanged(true),
        // Not `FocusOut`: a headless window is never active, so GPUI sends it no focus changes.
    ] {
        assert!(seen.contains(&wanted), "no {wanted:?} in {seen:?}");
    }
    assert!(seen.iter().any(|e| matches!(e, Event::SaveAsRequested { .. })), "no Save As in {seen:?}");
    assert!(
        seen.iter().any(|e| matches!(e, Event::OpenUrl(u) if u.starts_with("https://example.invalid/"))),
        "no OpenUrl in {seen:?}"
    );
}
