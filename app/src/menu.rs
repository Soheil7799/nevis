//! A small menu at a point of the window (the sidebar row's: new note here, rename, move to
//! trash), as GTK nevis's popover menus: ↑ and ↓ move, Enter or a click runs an item, Esc
//! or a click beside it closes it.

use gpui::{App, Context, EventEmitter, FocusHandle, Focusable, MouseButton, Pixels, Point, Role, SharedString, Window, div, prelude::*, px};

use crate::finder::{self, Choose, ChooseInNewTab, Dismiss, Down, Up};
use crate::palette::Dismissed;
use crate::theme::{Theme, hsla};

/// Runs an item, after the menu has closed.
pub type Run = Box<dyn Fn(&mut Window, &mut App)>;

pub struct Menu {
    name: SharedString,
    at: Point<Pixels>,
    items: Vec<(SharedString, Run)>,
    selected: usize,
    focus: FocusHandle,
}

impl EventEmitter<Dismissed> for Menu {}

impl Menu {
    /// `name` is what a screen reader calls it; `at` is its top-left corner in the window.
    pub fn new(name: &str, at: Point<Pixels>, items: Vec<(&str, Run)>, cx: &mut Context<Self>) -> Self {
        Menu {
            name: SharedString::from(name.to_owned()),
            at,
            items: items.into_iter().map(|(label, run)| (SharedString::from(label.to_owned()), run)).collect(),
            selected: 0,
            focus: cx.focus_handle(),
        }
    }

    fn run(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(Dismissed);
        if let Some((_, run)) = self.items.get(ix) {
            run(window, cx);
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.selected = finder::step(self.selected, self.items.len(), by);
        cx.notify();
    }
}

impl Focusable for Menu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        let c = theme.colors.clone();
        let items = self.items.iter().enumerate().map(|(ix, (label, _))| {
            let selected = ix == self.selected;
            div()
                .id(("item", ix))
                .role(Role::MenuItem)
                .aria_label(label.clone())
                .aria_selected(selected)
                .when(selected, |d| d.aria_active_descendant().bg(hsla(c.accent).opacity(0.12)))
                .when(!selected, |d| d.hover(|s| s.bg(hsla(c.text).opacity(0.05))))
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .cursor_pointer()
                .on_click(cx.listener(move |menu, _, window, cx| menu.run(ix, window, cx)))
                .child(label.clone())
        });
        div()
            .id("menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .font_family(theme.body.clone())
            .text_size(px(14.))
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(Dismissed)))
            .on_mouse_down(MouseButton::Right, cx.listener(|_, _, _, cx| cx.emit(Dismissed)))
            .child(
                div()
                    .id("menu")
                    .key_context("Finder")
                    .track_focus(&self.focus)
                    .role(Role::Menu)
                    .aria_label(self.name.clone())
                    .absolute()
                    .left(self.at.x)
                    .top(self.at.y)
                    .min_w(px(180.))
                    .flex()
                    .flex_col()
                    .p(px(4.))
                    .rounded(px(10.))
                    .bg(hsla(c.surface))
                    .text_color(hsla(c.text))
                    .border_1()
                    .border_color(hsla(c.text).opacity(0.12))
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_action(cx.listener(|m, _: &Up, _, cx| m.step(-1, cx)))
                    .on_action(cx.listener(|m, _: &Down, _, cx| m.step(1, cx)))
                    .on_action(cx.listener(|m, _: &Choose, w, cx| m.run(m.selected, w, cx)))
                    .on_action(cx.listener(|m, _: &ChooseInNewTab, w, cx| m.run(m.selected, w, cx)))
                    .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(Dismissed)))
                    .children(items),
            )
    }
}
