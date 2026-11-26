//! The keyboard shortcut sheet (F1 or Ctrl+?), drawn over the window, as GTK nevis's
//! `help.rs`: every key of the keymap, by section, its keys as keycaps; and "About nevis".
//! Esc or a click outside closes it.

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, Role, ScrollHandle, Window,
    actions, div, prelude::*, px,
};

use crate::commands::{self, About, LEFT, RIGHT, Row, Section};
use crate::palette::{self, Dismissed};
use crate::theme::{Theme, hsla};

actions!(
    help,
    [
        /// Closes the sheet.
        Close,
        /// Between the sheet and its About button.
        FocusNext,
        /// Runs the focused button.
        Activate,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some("Help")),
        KeyBinding::new("tab", FocusNext, Some("Help")),
        KeyBinding::new("shift-tab", FocusNext, Some("Help")),
        KeyBinding::new("enter", Activate, Some("AboutButton")),
        KeyBinding::new("space", Activate, Some("AboutButton")),
    ]);
}

pub struct Help {
    focus: FocusHandle,
    about: FocusHandle,
    scroll: ScrollHandle,
    /// Each column's sections with their rows, read from the keymap when the sheet opened.
    columns: [Vec<(&'static str, Vec<Row>)>; 2],
    /// Where About runs: the focus when the sheet opened.
    target: Option<FocusHandle>,
}

impl EventEmitter<Dismissed> for Help {}

impl Help {
    pub fn new(target: Option<FocusHandle>, cx: &mut Context<Self>) -> Self {
        let keys = commands::bound_keys(cx);
        let column = |sections: &[Section]| {
            sections
                .iter()
                .map(|&s| (s.title(), commands::rows(Some(s), &keys)))
                .filter(|(_, rows)| !rows.is_empty())
                .collect::<Vec<_>>()
        };
        let mut right = column(RIGHT);
        let other = commands::rows(None, &keys);
        if !other.is_empty() {
            right.push(("Other", other));
        }
        Help {
            focus: cx.focus_handle(),
            about: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            columns: [column(LEFT), right],
            target,
        }
    }

    fn about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(Dismissed);
        if let Some(target) = &self.target {
            window.focus(target, cx);
            target.dispatch_action(&About, window, cx);
        }
    }
}

impl Focusable for Help {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Help {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        let (c, body) = (theme.colors.clone(), theme.body.clone());
        let (backdrop, card) = card("help", 860., &c, cx);
        let column = |sections: &Vec<(&'static str, Vec<Row>)>| {
            div().flex_1().min_w_0().flex().flex_col().gap_1().children(sections.iter().enumerate().map(|(n, (title, rows))| {
                div()
                    .id(*title)
                    .role(Role::Group)
                    .aria_label(*title)
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when(n > 0, |d| d.mt_3())
                    .child(
                        div()
                            .id("heading")
                            .role(Role::Heading)
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(hsla(c.accent))
                            .child(title.to_uppercase()),
                    )
                    .children(rows.iter().map(|row| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .id(gpui::ElementId::Name(row.label.clone().into()))
                            .role(Role::Row)
                            .aria_label(row.label.clone())
                            .aria_keyshortcuts(row.keys.join(" "))
                            .child(div().flex_1().min_w_0().child(row.label.clone()))
                            .children(row.keys.iter().map(|k| palette::keycap(k.clone(), &c)))
                    }))
            }))
        };
        let about_focused = self.about.is_focused(window);
        let about = div()
            .id("about")
            .key_context("AboutButton")
            .track_focus(&self.about)
            .role(Role::Button)
            .aria_label("About nevis")
            .px_2()
            .py_1()
            .rounded(px(6.))
            .cursor_pointer()
            .text_color(hsla(c.accent))
            .hover(|s| s.bg(palette::alpha(c.text, 0.05)))
            .when(about_focused, |d| d.border_1().border_color(palette::alpha(c.accent, 0.7)))
            .on_action(cx.listener(|help, _: &Activate, w, cx| help.about(w, cx)))
            .on_click(cx.listener(|help, _, w, cx| help.about(w, cx)))
            .child("About nevis");
        backdrop.font_family(body).text_size(px(14.)).child(
            card
                .key_context("Help")
                .track_focus(&self.focus)
                .aria_label("Keyboard shortcuts")
                .max_h(window.viewport_size().height - px(64.))
                .p(px(24.))
                .gap_4()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .on_action(cx.listener(|_, _: &Close, _, cx| cx.emit(Dismissed)))
                .on_action(cx.listener(|help, _: &FocusNext, w, cx| {
                    let next = if help.about.is_focused(w) { &help.focus } else { &help.about };
                    w.focus(next, cx);
                    cx.notify();
                }))
                .child(div().text_size(px(17.)).font_weight(FontWeight::BOLD).child("Keyboard shortcuts"))
                .child(div().flex().flex_row().gap(px(32.)).child(column(&self.columns[0])).child(column(&self.columns[1])))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_color(hsla(c.dim))
                        .child("Esc or a click outside closes this")
                        .child(about),
                ),
        )
    }
}

/// The dimmed backdrop over the window and the card on it, `width` wide, as GTK nevis's
/// `popup.rs`: a click on the backdrop closes it, nothing under it takes the mouse.
pub fn card<V: EventEmitter<Dismissed>>(
    id: &'static str,
    width: f32,
    c: &nevis_core::palettes::Colors,
    cx: &mut Context<V>,
) -> (gpui::Stateful<gpui::Div>, gpui::Stateful<gpui::Div>) {
    let backdrop = div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(48.))
        .bg(gpui::black().opacity(0.3))
        .occlude()
        .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(Dismissed)));
    let card = div()
        .id("card")
        .role(Role::Dialog)
        .w(px(width))
        .max_w_full()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(px(12.))
        .bg(hsla(c.surface))
        .text_color(hsla(c.text))
        .border_1()
        .border_color(palette::alpha(c.text, 0.12))
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    (backdrop, card)
}
