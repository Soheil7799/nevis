//! The caret's keys and the typing aids in a headless window: the goal column off screen,
//! ↑ ↓ leaving a selection from its edge, Home / End pressed twice, and a bracket pair typed,
//! stepped over and undone as one step, but not one typed by hand; a callout completed in an
//! auto-closed bracket; the caret's reveal using the kept rows.

use gpui::{Action, AsyncApp, EntityInputHandler, Focusable, WindowHandle};

use super::complete::CompleteAccept;
use super::pointer_tests::{draw, with_editor, with_editor_at};
use super::{Backspace, Down, Editor, End, Enter, Home, Redo, Undo, Up};

/// The editor focused, then `setup` run on it.
fn set(window: WindowHandle<Editor>, cx: &mut AsyncApp, setup: impl FnOnce(&mut Editor, &mut gpui::Context<Editor>)) {
    window
        .update(cx, |e, window, cx| {
            window.focus(&e.focus_handle(cx), cx);
            setup(e, cx);
        })
        .unwrap();
}

/// `action` dispatched (it runs once the update ends), then the caret.
fn press(window: WindowHandle<Editor>, action: impl Action, cx: &mut AsyncApp) -> usize {
    window.update(cx, |_, window, cx| window.dispatch_action(action.boxed_clone(), cx)).unwrap();
    window.read_with(cx, |e, _| e.cursor()).unwrap()
}

/// `key` typed as the platform's input handler gets it.
fn typed(window: WindowHandle<Editor>, key: &str, cx: &mut AsyncApp) {
    window.update(cx, |e, window, cx| e.replace_text_in_range(None, key, window, cx)).unwrap();
}

fn text(window: WindowHandle<Editor>, cx: &mut AsyncApp) -> String {
    window.read_with(cx, |e, _| e.text()).unwrap()
}

#[test]
fn down_off_screen_keeps_the_column_over_a_short_line() {
    let mut lines = vec!["x".to_owned(); 300];
    lines[200] = "abcdefghij".into();
    lines[201] = "ab".into();
    lines[202] = "abcdefghij".into();
    with_editor(lines.join("\n"), async move |window, cx| {
        let starts = window.read_with(cx, |e, _| [200, 201, 202].map(|ix| e.line_start(ix))).unwrap();
        // Far below what was laid out, at column 6; not drawn since.
        set(window, cx, |e, _| e.place(starts[0] + 6, false));
        assert_eq!(press(window, Down, cx), starts[1] + 2, "the short line's end");
        assert_eq!(press(window, Down, cx), starts[2] + 6, "back at the column");
        // The IME moving the caret forgets the goal.
        window
            .update(cx, |e, window, cx| {
                e.set_selected_text_range(0..0, window, cx);
                assert_eq!(e.goal, None);
            })
            .unwrap();
    });
}

#[test]
fn up_and_down_leave_a_selection_from_its_edge() {
    with_editor("xxxx\nxxxx\nxxxx".to_owned(), async move |window, cx| {
        // From line 1 column 1 to line 2 column 2, the caret at its end: ↑ goes from its top.
        set(window, cx, |e, cx| e.select(6, 12, cx));
        assert_eq!(press(window, Up, cx), 1);
        set(window, cx, |e, cx| e.select(1, 2, cx));
        assert_eq!(press(window, Down, cx), 7);
        window.read_with(cx, |e, _| assert!(e.sel.is_empty())).unwrap();
    });
}

#[test]
fn home_and_end_pressed_again_go_to_the_paragraphs_edge() {
    // One paragraph wrapped over several rows.
    with_editor("word ".repeat(80), async move |window, cx| {
        set(window, cx, |e, _| e.place(202, false));
        let row_start = press(window, Home, cx);
        assert!((1..202).contains(&row_start), "the wrapped row's start: {row_start}");
        assert_eq!(press(window, Home, cx), 0);
        set(window, cx, |e, _| e.place(202, false));
        let row_end = press(window, End, cx);
        assert!((203..399).contains(&row_end), "the wrapped row's end: {row_end}");
        assert_eq!(press(window, End, cx), 400);
    });
}

#[test]
fn a_bracket_pair_is_typed_stepped_over_and_undone_as_one_step() {
    with_editor(String::new(), async move |window, cx| {
        set(window, cx, |_, _| {});
        for key in ["f", "(", "x", ")"] {
            typed(window, key, cx);
        }
        assert_eq!(text(window, cx), "f(x)");
        assert_eq!(window.read_with(cx, |e, _| e.cursor()).unwrap(), 4, "the closer was stepped over");
        press(window, Undo, cx);
        assert_eq!(text(window, cx), "f()", "the x undone");
        press(window, Undo, cx);
        assert_eq!(text(window, cx), "f", "the pair undone in one step");
        // Backspace in an empty pair takes both halves.
        typed(window, "[", cx);
        press(window, Backspace, cx);
        assert_eq!(text(window, cx), "f");
        // Off in the options: as typed.
        set(window, cx, |e, _| e.options = e.options.clone().with_auto_close(false));
        typed(window, "(", cx);
        assert_eq!(text(window, cx), "f(");
    });
}

#[test]
fn a_pair_undone_and_redone_is_still_stepped_over() {
    with_editor(String::new(), async move |window, cx| {
        set(window, cx, |_, _| {});
        typed(window, "(", cx);
        press(window, Undo, cx);
        assert_eq!(press(window, Redo, cx), 1, "redo puts the caret back in the pair");
        typed(window, ")", cx);
        assert_eq!(text(window, cx), "()", "the closer auto-close typed is stepped over");
        // Undo puts back the pair tracked before a step: the x undone, ")" still steps over.
        set(window, cx, |e, _| {
            let end = e.rope.len_bytes();
            e.apply(0..end, "", false);
        });
        typed(window, "(", cx);
        typed(window, "x", cx);
        press(window, Undo, cx);
        typed(window, ")", cx);
        assert_eq!(text(window, cx), "()");
    });
}

#[test]
fn enter_in_a_file_with_no_extension_does_not_split_brackets_before_its_language_is_known() {
    // Laid out once, the lookup only started: nothing says it is code yet.
    with_editor_at("/nonexistent/notes".into(), "f()".to_owned(), async move |window, cx| {
        set(window, cx, |e, _| e.place(2, false));
        press(window, Enter, cx);
        assert_eq!(text(window, cx), "f(\n)");
    });
}

#[test]
fn a_closer_typed_by_hand_or_left_by_the_caret_is_typed_not_stepped_over() {
    with_editor("say \"quoted\"".to_owned(), async move |window, cx| {
        set(window, cx, |e, _| e.place(4, false));
        typed(window, "\"", cx);
        assert_eq!(text(window, cx), "say \"\"quoted\"", "a quote typed by hand stays");
        set(window, cx, |e, _| {
            let end = e.rope.len_bytes();
            e.apply(0..end, "f", false);
            e.place(1, false);
        });
        typed(window, "(", cx);
        assert_eq!(text(window, cx), "f()");
        // The caret leaves the pair and comes back: its closer is no longer stepped over.
        set(window, cx, |e, _| {
            e.place(0, false);
            e.place(2, false);
        });
        typed(window, ")", cx);
        assert_eq!(text(window, cx), "f())");
    });
}

#[test]
fn a_pair_outlives_undoing_an_ime_step_inside_it() {
    with_editor(String::new(), async move |window, cx| {
        set(window, cx, |_, _| {});
        typed(window, "(", cx);
        // An IME composes and commits a Persian letter in the pair: a step with no pairs.
        window.update(cx, |e, window, cx| e.replace_and_mark_text_in_range(None, "ک", None, window, cx)).unwrap();
        typed(window, "ک", cx);
        assert_eq!(text(window, cx), "(ک)");
        assert_eq!(press(window, Undo, cx), 1);
        assert_eq!(text(window, cx), "()");
        typed(window, ")", cx);
        assert_eq!(text(window, cx), "()", "the closer is still stepped over");
    });
}

#[test]
fn a_callout_completed_in_an_auto_closed_bracket_is_closed_once() {
    with_editor(String::new(), async move |window, cx| {
        set(window, cx, |_, _| {});
        for key in [">", " ", "[", "!", "w", "a", "r"] {
            typed(window, key, cx);
        }
        assert_eq!(text(window, cx), "> [!war]", "the bracket auto-closed");
        draw(window, cx);
        let offered = window.read_with(cx, |e, _| e.complete.offers.first().map(|o| o.text.clone())).unwrap();
        assert_eq!(offered.as_deref(), Some("warning] "));
        assert_eq!(press(window, CompleteAccept, cx), "> [!warning] ".len());
        assert_eq!(text(window, cx), "> [!warning] ");
    });
}

#[test]
fn the_caret_reveal_takes_a_long_paragraphs_rows_from_the_kept_ones() {
    with_editor("word ".repeat(1000), async move |window, cx| {
        let asked = |window: WindowHandle<Editor>, reveal: bool, cx: &mut AsyncApp| {
            set(window, cx, |e, _| e.reveal = reveal);
            let before = window.read_with(cx, |e, _| e.kept.asked).unwrap();
            draw(window, cx);
            window.read_with(cx, |e, _| e.kept.asked).unwrap() - before
        };
        set(window, cx, |e, _| e.place(2500, false));
        draw(window, cx);
        let drawn = asked(window, false, cx);
        assert_eq!(asked(window, true, cx), drawn + 1, "the reveal asks the kept rows too");
    });
}
