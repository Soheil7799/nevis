//! Go to Line (Ctrl+I, as gedit and GNOME Text Editor: Ctrl+G is Find Next in nevis, as in
//! GTK nevis): a one-line bar above the note that takes "line" or "line:column", in Latin,
//! Persian (۰-۹) or Arabic-Indic (٠-٩) digits. Its placeholder is the caret's line and the
//! line count. The caret follows what is typed, the line centred in the view; Enter keeps it
//! there and closes the bar, Escape closes it and puts the caret, the scroll and the rendered
//! view back. Focus moving elsewhere in the window (a click in the note) closes it where the
//! caret is, so a later Escape puts back nothing stale. A line
//! past the note's end, or anything not a number, marks the input and Enter rings the bell.
//!
//! One [`Input`] serves every opening (its text emptied, its placeholder set anew). Enter in a
//! one-line input submits and hands the key on, so the bar's own `ConfirmGoToLine` binding
//! acts on it once; the input's `Submit` event is not used.

use gpui::{AppContext, Context, Entity, Focusable, MouseButton, Pixels, Subscription, Window, actions, div, prelude::*, px};

use super::Editor;
use crate::input::{Input, InputEvent};
use crate::history::Selection;
use crate::theme::{Style, hsla};

actions!(
    libnevis,
    [
        /// Opens the go-to-line bar.
        GoToLine,
        /// Goes to the line typed and closes the bar.
        ConfirmGoToLine,
        /// Closes the bar, the caret back where it was.
        CloseGoToLine,
    ]
);

/// The digit `c` is, in Latin, Persian or Arabic-Indic digits.
fn digit(c: char) -> Option<u32> {
    let zero = match c {
        '0'..='9' => '0',
        '۰'..='۹' => '۰',
        '٠'..='٩' => '٠',
        _ => return None,
    };
    Some(c as u32 - zero as u32)
}

fn number(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    text.chars().try_fold(0u32, |n, c| n.checked_mul(10)?.checked_add(digit(c)?))
}

/// The place "line" or "line:column" (or "line؛column"; both from 1) names in a note of
/// `lines` lines, from 0; `None` when it is not one or the line is past the end. A column past the line's end is the
/// line's end.
pub fn parse(text: &str, lines: usize) -> Option<(u32, u32)> {
    // `؛` (the Arabic semicolon) too, for a Persian keyboard left on.
    let (line, column) = match text.split_once([':', '؛']) {
        Some((line, column)) => (line, Some(column)),
        None => (text, None),
    };
    let line = number(line)?.checked_sub(1)?;
    let column = match column {
        Some(column) => number(column)?.checked_sub(1)?,
        None => 0,
    };
    ((line as usize) < lines).then_some((line, column))
}

/// The empty input's text: the caret's `line` (from 0) and the line count.
fn placeholder(line: u32, lines: usize) -> String {
    format!("Line {} of {lines}", line + 1)
}

/// The bar: its input, kept while closed, and what it opened on.
pub struct GoTo {
    pub(super) input: Entity<Input>,
    /// While open: the selection, the scroll anchor and whether the rendered view showed when
    /// it opened, for Escape.
    before: Option<Before>,
    pub(super) invalid: bool,
    /// The input's emptying on opening is yet to be heard.
    opening: bool,
    /// Focus left for a press in the note: the bar closes when the press ends.
    leave_after_press: bool,
    _typed: Subscription,
    _left: Subscription,
}

#[derive(Clone)]
struct Before {
    selection: Selection,
    top: (usize, Pixels),
    reading: bool,
}

impl GoTo {
    pub(super) fn new(style: &Style, window: &mut Window, cx: &mut Context<Editor>) -> Self {
        let input = cx.new(|cx| Input::new(cx).label("Go to line").style(style.clone()));
        let typed = cx.subscribe(&input, |editor, _, event: &InputEvent, cx| {
            if *event == InputEvent::Changed {
                editor.follow_go_to(cx);
            }
        });
        let left = cx.on_focus_out(&input.focus_handle(cx), window, |editor, _, window, cx| {
            // Not when the whole window lost the focus (another app in front): still open on return.
            if window.is_window_active() {
                editor.leave_go_to(cx);
            }
        });
        GoTo { input, before: None, invalid: false, opening: false, leave_after_press: false, _typed: typed, _left: left }
    }

    pub(super) fn is_open(&self) -> bool {
        self.before.is_some()
    }
}

/// The input's style: the editor's, its border in the error colour while `invalid`.
fn field_style(style: &Style, invalid: bool) -> Style {
    let mut style = style.clone();
    if invalid {
        style.colors.border = style.colors.error;
        style.colors.accent = style.colors.error;
    }
    style
}

impl Editor {
    pub(super) fn show_go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.go_to.input.clone();
        window.focus(&input.focus_handle(cx), cx);
        // Asked for again during a press that took the focus: the bar stays when it ends.
        self.go_to.leave_after_press = false;
        if self.go_to.is_open() {
            return;
        }
        let reading = self.is_reading();
        // Lines are the source's, as Find's matches.
        self.set_reading(false, cx);
        let placeholder = placeholder(self.caret_place().0, self.rope.len_lines());
        // The `Changed` this emits (when text was left from the last opening) arrives after this
        // update, `before` set by then: `opening` has `follow_go_to` skip it.
        self.go_to.opening = !input.read(cx).text().is_empty();
        input.update(cx, |input, cx| {
            input.set_text("", cx);
            input.set_placeholder(placeholder, cx);
        });
        self.go_to.before = Some(Before { selection: self.selection(), top: (self.top_line, self.top_offset), reading });
        self.set_go_to_invalid(false, cx);
        cx.notify();
    }

    /// The input's text, parsed: `Ok(None)` while empty or closed.
    fn go_to_target(&self, cx: &gpui::App) -> Result<Option<(u32, u32)>, ()> {
        if !self.go_to.is_open() {
            return Ok(None);
        }
        let text = self.go_to.input.read(cx).text();
        if text.trim().is_empty() {
            return Ok(None);
        }
        parse(text, self.rope.len_lines()).map(Some).ok_or(())
    }

    /// The caret to what is typed, or back where it was while the field is empty.
    fn follow_go_to(&mut self, cx: &mut Context<Self>) {
        // The opening's own emptying: restoring would undo what was set since.
        if std::mem::take(&mut self.go_to.opening) {
            return;
        }
        let target = self.go_to_target(cx);
        match target {
            Ok(Some((line, column))) => self.go_to_centred(line, column, cx),
            Ok(None) => self.restore_go_to(cx),
            Err(()) => {}
        }
        self.set_go_to_invalid(target.is_err(), cx);
        cx.notify();
    }

    /// Marks the input in the error colour, or not.
    fn set_go_to_invalid(&mut self, invalid: bool, cx: &mut Context<Self>) {
        if self.go_to.invalid != invalid {
            self.go_to.invalid = invalid;
            let style = field_style(&self.theme, invalid);
            self.go_to.input.update(cx, |input, cx| input.set_style(style, cx));
        }
    }

    /// As `go_to_place`, the line centred in the view on the next layout.
    pub fn go_to_centred(&mut self, line: u32, column: u32, cx: &mut Context<Self>) {
        self.go_to_place(line, column, cx);
        self.center = true;
    }

    /// The caret and the scroll back where they were when the bar opened.
    fn restore_go_to(&mut self, cx: &mut Context<Self>) {
        let Some(before) = self.go_to.before.clone() else { return };
        self.restore(&before.selection);
        (self.top_line, self.top_offset) = before.top;
        (self.reveal, self.center) = (false, false);
        cx.notify();
    }

    /// The focus went elsewhere in the window: the bar closes, the caret where it is now. For a
    /// press in the note, once it ends: closing moves the note up, and a drag it starts would
    /// select in text that moved under the pointer.
    pub(super) fn leave_go_to(&mut self, cx: &mut Context<Self>) {
        if self.selecting {
            self.go_to.leave_after_press = true;
            return;
        }
        if self.go_to.before.take().is_some() {
            cx.notify();
        }
    }

    fn confirm_go_to(&mut self, _: &ConfirmGoToLine, window: &mut Window, cx: &mut Context<Self>) {
        match self.go_to_target(cx) {
            Ok(None) => self.close_go_to(&CloseGoToLine, window, cx),
            Ok(Some((line, column))) => {
                self.go_to_centred(line, column, cx);
                self.go_to.before = None;
                window.focus(&self.focus, cx);
            }
            Err(()) => window.play_system_bell(),
        }
    }

    fn close_go_to(&mut self, _: &CloseGoToLine, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_go_to(cx);
        if let Some(before) = self.go_to.before.take() {
            self.set_reading(before.reading, cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// A press in the note ended: the bar closes if the press took its focus.
    pub(super) fn pressed_go_to(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.go_to.leave_after_press) {
            self.leave_go_to(cx);
        }
    }

    /// The input draws in `style` from now on.
    pub(super) fn set_go_to_style(&self, style: &Style, cx: &mut Context<Self>) {
        let style = field_style(style, self.go_to.invalid);
        self.go_to.input.update(cx, |input, cx| input.set_style(style, cx));
    }

    /// The note with the go-to-line bar above it, when open (`with_find_bar` hears the key
    /// that opens it).
    pub(super) fn with_go_to_bar(&self, note: impl IntoElement, cx: &mut Context<Self>) -> gpui::Div {
        let go = &self.go_to;
        let bar = go.is_open().then(|| {
            let c = &self.theme.colors;
            div()
                .id("go-to-bar")
                .role(gpui::Role::Dialog)
                .aria_label("Go to line")
                .key_context("GoToBar")
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                // As the find bar's.
                .bg(hsla(c.text).opacity(0.035))
                .border_b_1()
                .border_color(hsla(c.text).opacity(0.07))
                .text_size(px(14.))
                .font_family(self.theme.body.clone())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(Self::confirm_go_to))
                .on_action(cx.listener(Self::close_go_to))
                .child(go.input.clone())
                .when(go.invalid, |bar| {
                    bar.child(div().id("go-to-status").role(gpui::Role::Status).text_color(hsla(c.error)).child("No such line"))
                })
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(bar)
            .child(div().flex_1().min_h_0().child(note))
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, placeholder};

    #[test]
    fn the_placeholder_is_the_caret_line_of_the_count() {
        assert_eq!(placeholder(4, 200), "Line 5 of 200");
    }

    #[test]
    fn a_line_or_a_line_and_column_from_one() {
        assert_eq!(parse("3", 10), Some((2, 0)));
        assert_eq!(parse(" 3 : 7 ", 10), Some((2, 6)));
        assert_eq!(parse("10", 10), Some((9, 0)));
        // A long column is clamped later, to the line's end.
        assert_eq!(parse("1:999", 10), Some((0, 998)));
    }

    #[test]
    fn persian_and_arabic_indic_digits() {
        assert_eq!(parse("۱۲", 20), Some((11, 0)));
        assert_eq!(parse("۳:۴", 20), Some((2, 3)));
        assert_eq!(parse("٥:٦", 20), Some((4, 5)));
        assert_eq!(parse("1۲", 20), Some((11, 0)));
        assert_eq!(parse("۳؛۴", 20), Some((2, 3)));
    }

    #[test]
    fn anything_else_is_no_place() {
        for text in ["", "0", "11", "1:0", "x", "-1", "1:", ":3", "1:2:3", "1.5", "99999999999"] {
            assert_eq!(parse(text, 10), None, "{text:?}");
        }
    }
}
