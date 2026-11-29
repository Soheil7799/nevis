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
    with_editor_at(PathBuf::new(), text, test);
}

/// `with_editor` for the file at `path` (not read: it shows `text`).
pub(super) fn with_editor_at(path: PathBuf, text: String, test: impl AsyncFnOnce(WindowHandle<Editor>, &mut AsyncApp) + 'static) {
    gpui_platform::headless().run(move |cx| {
        let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(600.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(options, |window, cx| cx.new(|cx| Editor::new(path, &text, None, style, Options::default(), window, cx)))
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
fn an_autoscrolling_drag_selects_in_the_text_as_it_is_drawn() {
    with_editor((0..200).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n"), async move |window, cx| {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(400.), px(100.)),
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        };
        send(window, PlatformInput::MouseDown(down), cx);
        drag(window, point(px(400.), px(700.)), cx);
        for frame in 0..20 {
            hold(window, 1, cx).await;
            window
                .read_with(cx, |e, _| {
                    // The point held: the view's last pixel row, at the pointer's x.
                    let held = point(px(400.), e.view_bottom - px(1.));
                    assert_eq!(Some(e.sel.end), e.index_at(held), "frame {frame}: the selection ends under the pointer");
                })
                .unwrap();
        }
        assert!(window.read_with(cx, |e, _| e.top_line).unwrap() > 0, "it scrolled");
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

/// The go-to-line bar opened on a 200-line note, the caret on line 5, then `typed` typed.
fn go_to(window: WindowHandle<Editor>, typed: &str, cx: &mut AsyncApp) {
    window
        .update(cx, |e, window, cx| {
            window.focus(&e.focus_handle(cx), cx);
            e.place(e.line_start(4) + 2, false);
            e.show_go_to(window, cx);
        })
        .unwrap();
    draw(window, cx);
    window
        .update(cx, |e, _, cx| {
            let field = e.go_to.input.clone();
            field.update(cx, |f, cx| f.set_text(typed, cx));
        })
        .unwrap();
    draw(window, cx);
}

fn numbered() -> String {
    (1..=200).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n")
}

#[test]
fn go_to_line_follows_the_typing_centred_and_enter_keeps_it() {
    with_editor(numbered(), async move |window, cx| {
        go_to(window, "۱۲۰:۳", cx);
        window
            .read_with(cx, |e, _| {
                assert_eq!(e.cursor(), e.line_start(119) + 2, "line 120, column 3");
                // The line's middle is the view's.
                let row = e.laid_out().iter().find(|s| s.line == 119).unwrap();
                let middle = f32::from(row.top + row.height / 2.);
                let view = f32::from(e.view_bottom - e.view_height / 2.);
                assert!((middle - view).abs() < 2., "centred: {middle} vs {view}");
            })
            .unwrap();
        window.update(cx, |_, w, cx| w.dispatch_action(Box::new(super::goto::ConfirmGoToLine), cx)).unwrap();
        window
            .update(cx, |e, w, _| {
                assert!(!e.go_to.is_open(), "Enter closes the bar");
                assert!(e.focus.is_focused(w), "and gives the note the focus");
                assert_eq!(e.cursor(), e.line_start(119) + 2, "and keeps the caret there");
            })
            .unwrap();
    });
}

#[test]
fn escape_closes_go_to_line_and_puts_the_caret_back() {
    with_editor(numbered(), async move |window, cx| {
        go_to(window, "150", cx);
        let before = window.read_with(cx, |e, _| e.line_start(4) + 2).unwrap();
        assert_ne!(window.read_with(cx, |e, _| e.cursor()).unwrap(), before, "it followed the typing");
        window.update(cx, |_, w, cx| w.dispatch_action(Box::new(super::goto::CloseGoToLine), cx)).unwrap();
        draw(window, cx);
        window
            .read_with(cx, |e, _| {
                assert!(!e.go_to.is_open());
                assert_eq!(e.cursor(), before);
                assert_eq!((e.top_line, e.top_offset), (0, px(0.)), "the scroll back too");
            })
            .unwrap();
    });
}

#[test]
fn a_line_past_the_end_marks_the_field_and_enter_keeps_it_open() {
    with_editor(numbered(), async move |window, cx| {
        go_to(window, "201", cx);
        window
            .read_with(cx, |e, _| {
                assert!(e.go_to.invalid, "marked");
                assert_eq!(e.cursor(), e.line_start(4) + 2, "the caret stays");
            })
            .unwrap();
        window.update(cx, |_, w, cx| w.dispatch_action(Box::new(super::goto::ConfirmGoToLine), cx)).unwrap();
        window.read_with(cx, |e, _| assert!(e.go_to.is_open(), "still open")).unwrap();
    });
}

/// Enter pressed in the bar (the default keys bound): the input submits and hands the key on,
/// the bar goes to the line once, and the note gets no line break.
#[test]
fn the_enter_key_in_go_to_line_goes_there_once() {
    with_editor(numbered(), async move |window, cx| {
        cx.update(|cx| crate::bind_default_keys(cx, crate::keys::DEFAULT_CONTEXT).unwrap());
        go_to(window, "120", cx);
        let text = window.read_with(cx, |e, _| e.rope.to_string()).unwrap();
        let enter = gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        send(window, PlatformInput::KeyDown(enter), cx);
        window
            .update(cx, |e, w, _| {
                assert!(!e.go_to.is_open(), "Enter closes the bar");
                assert!(e.focus.is_focused(w), "and gives the note the focus");
                assert_eq!(e.cursor(), e.line_start(119), "line 120");
                assert_eq!(e.rope.to_string(), text, "no line break typed");
            })
            .unwrap();
    });
}

#[test]
fn escape_from_go_to_line_brings_the_rendered_view_back() {
    with_editor(numbered(), async move |window, cx| {
        window.update(cx, |e, _, cx| e.set_reading(true, cx)).unwrap();
        go_to(window, "150", cx);
        window.read_with(cx, |e, _| assert!(!e.is_reading(), "the source, for its lines")).unwrap();
        window.update(cx, |_, w, cx| w.dispatch_action(Box::new(super::goto::CloseGoToLine), cx)).unwrap();
        window.read_with(cx, |e, _| assert!(e.is_reading(), "back as it was")).unwrap();
        // Enter keeps the source: the caret went to the line.
        go_to(window, "150", cx);
        window.update(cx, |_, w, cx| w.dispatch_action(Box::new(super::goto::ConfirmGoToLine), cx)).unwrap();
        window.read_with(cx, |e, _| assert!(!e.is_reading())).unwrap();
    });
}

/// A headless window is never active, so GPUI sends no focus-out: the listener's step is run
/// as it would be.
#[test]
fn leaving_go_to_line_closes_it_where_the_caret_is() {
    with_editor(numbered(), async move |window, cx| {
        go_to(window, "150", cx);
        let there = window.read_with(cx, |e, _| e.cursor()).unwrap();
        window.update(cx, |e, _, cx| e.leave_go_to(cx)).unwrap();
        window.read_with(cx, |e, _| assert!(!e.go_to.is_open(), "closed")).unwrap();
        // A later Escape (bound in the bar only, so dispatched here) puts nothing back.
        window.update(cx, |_, w, cx| w.dispatch_action(Box::new(super::goto::CloseGoToLine), cx)).unwrap();
        assert_eq!(window.read_with(cx, |e, _| e.cursor()).unwrap(), there);
    });
}

#[test]
fn ctrl_i_in_the_find_field_opens_go_to_line() {
    with_editor(numbered(), async move |window, cx| {
        cx.update(|cx| crate::bind_default_keys(cx, crate::keys::DEFAULT_CONTEXT).unwrap());
        window
            .update(cx, |e, window, cx| {
                window.focus(&e.focus_handle(cx), cx);
                window.dispatch_action(Box::new(super::find::Find), cx);
            })
            .unwrap();
        draw(window, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-i").unwrap(), cx);
        })
        .unwrap();
        window
            .update(cx, |e, w, cx| {
                assert!(e.go_to.is_open(), "open");
                assert!(e.go_to.input.focus_handle(cx).is_focused(w), "and focused");
            })
            .unwrap();
    });
}

/// Opened again (text left from the last time): emptying the input restores nothing, so a
/// caret placed in the same update stays.
#[test]
fn reopening_go_to_line_undoes_nothing_set_while_opening() {
    with_editor(numbered(), async move |window, cx| {
        go_to(window, "150", cx);
        window.update(cx, |_, w, cx| w.dispatch_action(Box::new(super::goto::ConfirmGoToLine), cx)).unwrap();
        draw(window, cx);
        window
            .update(cx, |e, window, cx| {
                e.show_go_to(window, cx);
                e.place(e.line_start(10), false);
            })
            .unwrap();
        draw(window, cx);
        window.read_with(cx, |e, _| assert_eq!(e.cursor(), e.line_start(10))).unwrap();
        // The next typing is followed again.
        window.update(cx, |e, _, cx| e.go_to.input.update(cx, |f, cx| f.set_text("20", cx))).unwrap();
        window.read_with(cx, |e, _| assert_eq!(e.cursor(), e.line_start(19))).unwrap();
    });
}

#[test]
fn the_current_line_shows_unless_the_selection_spans_lines() {
    with_editor("one two\nthree".into(), async |window, cx| {
        let line = |anchor: usize, caret: usize, cx: &mut AsyncApp| {
            window.update(cx, |e, _, cx| {
                e.select(anchor, caret, cx);
                e.current_line()
            })
            .unwrap()
        };
        assert_eq!(line(9, 9, cx), Some(1), "the caret's line");
        // As GtkSourceView: a selection within the line keeps it, one across lines hides it.
        assert_eq!(line(0, 3, cx), Some(0));
        assert_eq!(line(2, 10, cx), None);
        window
            .update(cx, |e, _, cx| {
                e.set_options(Options::default().with_highlight_current_line(false), cx);
                e.select(1, 1, cx);
                assert_eq!(e.current_line(), None, "the option off");
            })
            .unwrap();
    });
}

#[test]
fn a_double_click_on_a_dot_after_a_word_takes_the_dot() {
    with_editor("see foo. bar".into(), async |window, cx| {
        let (dot, y) = window
            .read_with(cx, |e, _| {
                let s = &e.shown[0];
                let x = |i| e.text_left + s.lines.caret(i).x;
                ((x(7), x(8)), s.top + s.line_height / 2.)
            })
            .unwrap();
        let quarter = (dot.1 - dot.0) / 4.;
        // Either half of the "." takes the "."; the far half of the "o" before it, the word.
        for (x, want) in [(dot.0 + quarter, 7..8), (dot.1 - quarter, 7..8), (dot.0 - px(0.5), 4..7)] {
            let down = MouseDownEvent { button: MouseButton::Left, position: point(x, y), modifiers: Modifiers::none(), click_count: 2, first_mouse: false };
            send(window, PlatformInput::MouseDown(down), cx);
            let up = MouseUpEvent { button: MouseButton::Left, position: point(x, y), modifiers: Modifiers::none(), click_count: 2 };
            send(window, PlatformInput::MouseUp(up), cx);
            assert_eq!(window.read_with(cx, |e, _| e.sel.clone()).unwrap(), want, "at {x:?}");
        }
    });
}

#[test]
fn the_text_column_keeps_clear_of_the_scrollbar() {
    // A right-aligned Persian line ends at the column's right edge.
    with_editor(vec!["امروز صبح زود از خانه بیرون رفتم ".repeat(20); 40].join("\n"), async |window, cx| {
        let (right, caret) = window
            .read_with(cx, |e, _| {
                let s = &e.shown[0];
                (e.text_left + e.heights_width, e.text_left + s.lines.caret(0).x)
            })
            .unwrap();
        let bar = px(800.) - crate::scrollbar::WIDTH;
        assert!(right <= bar && caret <= bar, "the text ends at {right:?}, the bar starts at {bar:?}");
    });
}

#[test]
fn a_frame_that_changes_nothing_shapes_nothing() {
    with_editor(vec!["word ".repeat(300); 50].join("\n"), async |window, cx| {
        let shapings = |cx: &mut AsyncApp| window.read_with(cx, |e, _| e.heights.shapings).unwrap();
        // Plain text: no Markdown parsed again after an edit, no code colours coming in the
        // background, both of which shape what shows again.
        window
            .update(cx, |e, _, _| {
                e.markdown = false;
                e.syntax = crate::syntax::Highlights::new(std::path::Path::new("a.txt"), 50, false);
            })
            .unwrap();
        draw(window, cx);
        let first = shapings(cx);
        assert!(first > 0);
        draw(window, cx);
        draw(window, cx);
        assert_eq!(shapings(cx), first, "drawn again: nothing shaped again");
        // An edit shapes its paragraph again, only it.
        window.update(cx, |e, _, cx| {
            e.replace(0..0, "x");
            cx.notify();
        })
        .unwrap();
        draw(window, cx);
        assert_eq!(shapings(cx), first + 1);
        // New colours there: shaped again.
        window.update(cx, |e, _, cx| e.highlighted(1..2, cx)).unwrap();
        draw(window, cx);
        assert_eq!(shapings(cx), first + 2);
        // Line numbers: a narrower text column, everything in view shaped again.
        window
            .update(cx, |e, _, cx| {
                let on = e.options().line_numbers();
                e.set_options(e.options().clone().with_line_numbers(!on), cx);
            })
            .unwrap();
        draw(window, cx);
        assert!(shapings(cx) > first + 3, "{} after {first}", shapings(cx));
    });
}
