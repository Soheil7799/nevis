//! The pointer and the layout it hits, in a headless GPUI window (no display server) drawn
//! frame by frame: a drag that leaves the editor goes on selecting and scrolls, up to the
//! text's ends; a move before the next layout does not read stale offsets.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    AppContext, AsyncApp, Bounds, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, Point, WindowBounds, WindowHandle, WindowOptions, point, px, size,
};

use super::Editor;
use crate::{Options, Style};

/// Opens `text` in an 800×600 headless window, drawn once, and runs `test` on it.
pub(super) fn with_editor(text: String, test: impl AsyncFnOnce(WindowHandle<Editor>, &mut AsyncApp) + 'static) {
    gpui_platform::headless().run(move |cx| {
        let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(600.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(options, |window, cx| cx.new(|cx| Editor::new(PathBuf::new(), &text, None, style, Options::default(), window, cx)))
            .unwrap();
        cx.spawn(async move |cx| {
            draw(window, cx);
            test(window, cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

pub(super) fn draw(window: WindowHandle<Editor>, cx: &mut AsyncApp) {
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
}

fn send(window: WindowHandle<Editor>, input: PlatformInput, cx: &mut AsyncApp) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(input, cx);
    })
    .unwrap();
}

fn drag(window: WindowHandle<Editor>, to: Point<gpui::Pixels>, cx: &mut AsyncApp) {
    let moved = MouseMoveEvent { position: to, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::none() };
    send(window, PlatformInput::MouseMove(moved), cx);
}

/// `frames` frames of 16 ms, each drawn.
async fn hold(window: WindowHandle<Editor>, frames: usize, cx: &mut AsyncApp) {
    for _ in 0..frames {
        cx.background_executor().timer(Duration::from_millis(16)).await;
        draw(window, cx);
    }
}

#[test]
fn a_move_after_a_paste_above_waits_for_the_layout() {
    let caret = std::rc::Rc::new(std::cell::Cell::new(None));
    let seen = caret.clone();
    with_editor(vec!["x".repeat(100); 10].join("\n"), async move |window, cx| {
        window
            .update(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                // Three lines pasted at the top, the caret after them: line 3 now starts at 3,
                // not at 303 as last laid out.
                editor.apply(0..0, "\n\n\n", false);
                window.dispatch_action(Box::new(super::Down), cx);
            })
            .unwrap();
        seen.set(Some(window.read_with(cx, |editor, _| editor.cursor()).unwrap()));
    });
    // Not laid out since: by paragraph, to the next line's start.
    assert_eq!(caret.get(), Some(3 + 101));
}

#[test]
fn a_drag_out_of_the_editor_scrolls_to_the_ends_and_no_further() {
    with_editor((0..60).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n"), async move |window, cx| {
        let scroll = |cx: &mut AsyncApp| window.read_with(cx, |e, _| (e.top_line, f32::from(e.top_offset))).unwrap();
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(400.), px(100.)),
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        };
        send(window, PlatformInput::MouseDown(down), cx);
        let start = window.read_with(cx, |e, _| e.sel.start).unwrap();

        // Below the window, where no element is hovered: it scrolls, frame by frame.
        drag(window, point(px(400.), px(700.)), cx);
        hold(window, 5, cx).await;
        let early = scroll(cx);
        assert!(early > (0, 0.), "it scrolled down: {early:?}");

        // Held long enough to reach the end: the last line's bottom stops at the view's.
        hold(window, 120, cx).await;
        window
            .read_with(cx, |e, _| {
                let last = e.laid_out().last().unwrap();
                assert_eq!(last.line, 59);
                let gap = f32::from(last.top + last.height - e.view_bottom);
                assert!(gap.abs() < 0.5, "the text ends at the view's bottom, {gap} px off");
                assert_eq!(e.pending_scroll, px(0.), "nothing more is asked");
                assert_eq!(e.sel, start..e.rope.len_bytes(), "selected to the end");
            })
            .unwrap();
        let at_end = scroll(cx);
        hold(window, 10, cx).await;
        assert_eq!(scroll(cx), at_end, "held at the end, it stays");

        // Above the window: back up to the top, and no further.
        drag(window, point(px(400.), px(-100.)), cx);
        hold(window, 150, cx).await;
        assert_eq!(scroll(cx), (0, 0.), "back at the top");
        window.read_with(cx, |e, _| assert_eq!(e.sel.start, 0, "selected to the start")).unwrap();

        // Released: the timer stops.
        let up = MouseUpEvent { button: MouseButton::Left, position: point(px(400.), px(-100.)), modifiers: Modifiers::none(), click_count: 1 };
        send(window, PlatformInput::MouseUp(up), cx);
        drag(window, point(px(400.), px(700.)), cx);
        hold(window, 10, cx).await;
        assert_eq!(scroll(cx), (0, 0.), "a move after the release scrolls nothing");
    });
}

#[test]
fn the_ime_gets_the_last_caret_while_the_layout_is_stale() {
    with_editor("one\ntwo".to_owned(), async move |window, cx| {
        window.update(cx, |e, window, cx| window.focus(&e.focus_handle(cx), cx)).unwrap();
        draw(window, cx);
        window
            .update(cx, |e, window, cx| {
                let told = e.ime_caret.expect("the caret was told on the focused frame");
                e.apply(0..0, "\n\n", false);
                let asked = gpui::EntityInputHandler::bounds_for_range(e, 0..1, Bounds::default(), window, cx);
                assert_eq!(asked, Some(told), "edited since the last frame: the caret as last drawn");
            })
            .unwrap();
    });
}

#[test]
fn down_right_after_typing_keeps_to_the_rows() {
    let caret = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = caret.clone();
    // One paragraph wrapped over several rows, then another.
    with_editor(format!("{}\nsecond", "word ".repeat(80)), async move |window, cx| {
        window
            .update(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                // Typed, and ↓ before the next frame: its layout still serves.
                editor.apply(0..0, "y", true);
                editor.place(1, false);
                window.dispatch_action(Box::new(super::Down), cx);
            })
            .unwrap();
        seen.set(window.read_with(cx, |editor, _| editor.cursor()).unwrap());
    });
    assert!((2..401).contains(&caret.get()), "the next row of the same paragraph, not the next paragraph: {}", caret.get());
}

#[test]
fn a_click_before_the_layout_catches_up_does_nothing() {
    with_editor("one\ntwo\nthree".to_owned(), async move |window, cx| {
        window
            .update(cx, |editor, _, _| {
                editor.apply(0..0, "\n\n", false);
                editor.place(0, false);
            })
            .unwrap();
        let down = MouseDownEvent { button: MouseButton::Left, position: point(px(400.), px(60.)), modifiers: Modifiers::none(), click_count: 1, first_mouse: false };
        send(window, PlatformInput::MouseDown(down), cx);
        window
            .read_with(cx, |e, _| {
                assert_eq!(e.sel, 0..0, "the caret stays");
                assert!(!e.selecting, "no drag starts");
            })
            .unwrap();
    });
}
