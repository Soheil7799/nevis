//! The pointer and the layout it hits: a drag that leaves the editor goes on selecting and
//! scrolls; a move before the next layout does not read stale offsets. Hosted in a headless
//! GPUI window (no display server) with default `Options` and a new note.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext, AsyncApp, Bounds, Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, WindowBounds, WindowHandle, WindowOptions, point, px, size,
};
use libnevis::editor::{self, Editor};
use libnevis::{Options, Style};

/// Opens `text` in an 800×600 headless window, laid out once, and runs `test` on it.
fn with_editor(text: String, test: impl AsyncFnOnce(WindowHandle<Editor>, Entity<Editor>, &mut AsyncApp) + 'static) {
    gpui_platform::headless().run(move |cx| {
        let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(600.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(options, |window, cx| cx.new(|cx| Editor::new(PathBuf::new(), &text, None, style, Options::default(), window, cx)))
            .unwrap();
        let editor = window.entity(cx).unwrap();
        cx.spawn(async move |cx| {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            test(window, editor, cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

fn send(window: WindowHandle<Editor>, input: PlatformInput, cx: &mut AsyncApp) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(input, cx);
    })
    .unwrap();
}

#[test]
fn a_move_after_a_paste_above_waits_for_the_layout() {
    let caret = Rc::new(RefCell::new(None));
    let seen = caret.clone();
    with_editor(vec!["x".repeat(100); 10].join("\n"), async move |window, editor, cx| {
        window
            .update(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                // Three lines pasted at the top, the caret after them: line 3 now starts at 3,
                // not at 303 as last laid out.
                editor.apply(0..0, "\n\n\n", false);
                window.dispatch_action(Box::new(editor::Down), cx);
            })
            .unwrap();
        *seen.borrow_mut() = Some(editor.read_with(cx, |editor, _| editor.cursor()));
    });
    // Not laid out since: by paragraph, to the next line's start.
    assert_eq!(*caret.borrow(), Some(3 + 101));
}

#[test]
fn a_drag_out_of_the_editor_selects_on_and_scrolls() {
    let seen: Rc<RefCell<Vec<(usize, f32)>>> = Rc::default();
    let log = seen.clone();
    with_editor((0..200).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n"), async move |window, editor, cx| {
        let state = |cx: &mut AsyncApp| editor.read_with(cx, |editor, _| (editor.sel.end, f32::from(editor.pending_scroll)));
        let (inside, below) = (point(px(400.), px(100.)), point(px(400.), px(700.)));
        let down = MouseDownEvent { button: MouseButton::Left, position: inside, modifiers: Modifiers::none(), click_count: 1, first_mouse: false };
        send(window, PlatformInput::MouseDown(down), cx);
        log.borrow_mut().push(state(cx));
        // Below the window: no element is hovered there.
        let moved = MouseMoveEvent { position: below, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::none() };
        send(window, PlatformInput::MouseMove(moved), cx);
        log.borrow_mut().push(state(cx));
        cx.background_executor().timer(Duration::from_millis(200)).await;
        log.borrow_mut().push(state(cx));
        let up = MouseUpEvent { button: MouseButton::Left, position: below, modifiers: Modifiers::none(), click_count: 1 };
        send(window, PlatformInput::MouseUp(up), cx);
        log.borrow_mut().push(state(cx));
        cx.background_executor().timer(Duration::from_millis(100)).await;
        log.borrow_mut().push(state(cx));
    });
    let seen = seen.borrow();
    let [pressed, dragged, held, released, after] = seen[..] else { panic!("{seen:?}") };
    assert!(dragged.0 > pressed.0, "the selection followed the pointer out: {seen:?}");
    assert!(held.1 >= 64. * 3., "held 200 ms past the edge, it scrolled at full speed: {seen:?}");
    assert_eq!(released.1, after.1, "the release stopped the scrolling: {seen:?}");
}
