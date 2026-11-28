//! Go to Line (Ctrl+I, as gedit and GNOME Text Editor: Ctrl+G is Find Next in nevis, as in
//! GTK nevis): a one-line bar above the note that takes "line" or "line:column", in Latin,
//! Persian (۰-۹) or Arabic-Indic (٠-٩) digits. Its placeholder is the caret's line and the
//! line count. The caret follows what is typed, the line centred in the view; Enter keeps it
//! there and closes the bar, Escape closes it and puts the caret and the scroll back. A line
//! past the note's end, or anything not a number, marks the field and Enter rings the bell.

use gpui::{Context, Entity, Focusable, MouseButton, Pixels, Subscription, Window, actions, div, prelude::*, px};

use super::Editor;
use crate::field::{self, Field};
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

/// The place "line" or "line:column" (both from 1) names in a note of `lines` lines, from 0;
/// `None` when it is not one or the line is past the end. A column past the line's end is the
/// line's end.
pub fn parse(text: &str, lines: usize) -> Option<(u32, u32)> {
    let (line, column) = match text.split_once(':') {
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

/// The empty field's text: the caret's `line` (from 0) and the line count.
fn placeholder(line: u32, lines: usize) -> String {
    format!("Line {} of {lines}", line + 1)
}

/// The bar while it is open.
pub struct GoTo {
    pub(super) field: Entity<Field>,
    /// The selection and the scroll anchor when it opened, for Escape.
    before: (Selection, (usize, Pixels)),
    pub(super) invalid: bool,
    _typed: Subscription,
}

/// The field's style: the editor's, its border in the error colour while `invalid`.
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
        if let Some(go) = &self.go_to {
            return window.focus(&go.field.focus_handle(cx), cx);
        }
        // Lines are the source's, as Find's matches.
        self.set_reading(false, cx);
        let placeholder = placeholder(self.caret_place().0, self.rope.len_lines());
        let style = self.theme.clone();
        let field = cx.new(|cx| Field::new("Go to line", &placeholder, style, cx));
        let typed = cx.subscribe(&field, |editor, _, _: &field::Changed, cx| editor.follow_go_to(cx));
        window.focus(&field.focus_handle(cx), cx);
        let before = (self.selection(), (self.top_line, self.top_offset));
        self.go_to = Some(GoTo { field, before, invalid: false, _typed: typed });
        cx.notify();
    }

    /// The field's text, parsed: `Ok(None)` while empty.
    fn go_to_target(&self, cx: &gpui::App) -> Result<Option<(u32, u32)>, ()> {
        let Some(go) = &self.go_to else { return Ok(None) };
        let text = &go.field.read(cx).text;
        if text.trim().is_empty() {
            return Ok(None);
        }
        parse(text, self.rope.len_lines()).map(Some).ok_or(())
    }

    /// The caret to what is typed, or back where it was while the field is empty.
    fn follow_go_to(&mut self, cx: &mut Context<Self>) {
        let target = self.go_to_target(cx);
        match target {
            Ok(Some((line, column))) => self.go_to_centred(line, column, cx),
            Ok(None) => self.restore_go_to(cx),
            Err(()) => {}
        }
        if let Some(go) = &mut self.go_to
            && go.invalid != target.is_err()
        {
            go.invalid = target.is_err();
            let style = field_style(&self.theme, go.invalid);
            go.field.update(cx, |field, cx| field.set_style(style, cx));
        }
        cx.notify();
    }

    /// As `go_to_place`, the line centred in the view on the next layout.
    pub fn go_to_centred(&mut self, line: u32, column: u32, cx: &mut Context<Self>) {
        self.go_to_place(line, column, cx);
        self.center = true;
    }

    fn restore_go_to(&mut self, cx: &mut Context<Self>) {
        let Some((sel, top)) = self.go_to.as_ref().map(|go| go.before.clone()) else { return };
        self.restore(&sel);
        (self.top_line, self.top_offset) = top;
        (self.reveal, self.center) = (false, false);
        cx.notify();
    }

    fn confirm_go_to(&mut self, _: &ConfirmGoToLine, window: &mut Window, cx: &mut Context<Self>) {
        match self.go_to_target(cx) {
            Ok(None) => self.close_go_to(&CloseGoToLine, window, cx),
            Ok(Some((line, column))) => {
                self.go_to_centred(line, column, cx);
                self.go_to = None;
                window.focus(&self.focus, cx);
            }
            Err(()) => window.play_system_bell(),
        }
    }

    fn close_go_to(&mut self, _: &CloseGoToLine, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_go_to(cx);
        self.go_to = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The field draws in `style` from now on.
    pub(super) fn set_go_to_style(&self, style: &Style, cx: &mut Context<Self>) {
        if let Some(go) = &self.go_to {
            let style = field_style(style, go.invalid);
            go.field.update(cx, |field, cx| field.set_style(style, cx));
        }
    }

    /// The note with the go-to-line bar above it, when open, and the key that opens it.
    pub(super) fn with_go_to_bar(&self, note: impl IntoElement, cx: &mut Context<Self>) -> gpui::Div {
        let bar = self.go_to.as_ref().map(|go| {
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
                .child(go.field.clone())
                .when(go.invalid, |bar| {
                    bar.child(div().id("go-to-status").role(gpui::Role::Status).text_color(hsla(c.error)).child("No such line"))
                })
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|e, _: &GoToLine, w, cx| e.show_go_to(w, cx)))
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
    }

    #[test]
    fn anything_else_is_no_place() {
        for text in ["", "0", "11", "1:0", "x", "-1", "1:", ":3", "1:2:3", "1.5", "99999999999"] {
            assert_eq!(parse(text, 10), None, "{text:?}");
        }
    }
}
