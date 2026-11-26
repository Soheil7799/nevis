//! What the folder's popups share (quick open, `quick_open.rs`; search, `folder_search.rs`): a
//! card over the window with a field on top and a list under it, as GTK nevis's `popup.rs`.
//! Up and Down move through the list round and round while typing stays in the field; Enter
//! picks (Ctrl+Enter in a tab of its own), Esc or a click beside the card closes it.

use std::ops::Range;

use gpui::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, KeyBinding, MouseButton, Role, SharedString,
    StyledText, TextRun, Window, actions, div, prelude::*, px,
};

use crate::theme::{Theme, hsla};
use crate::fonts;

actions!(
    finder,
    [
        /// The row above (the last, from the first).
        Up,
        /// The row below (the first, from the last).
        Down,
        /// Opens the chosen row.
        Choose,
        /// Opens the chosen row in a tab of its own.
        ChooseInNewTab,
        /// Closes the popup.
        Dismiss,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Finder");
    cx.bind_keys([
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("enter", Choose, context),
        KeyBinding::new("ctrl-enter", ChooseInNewTab, context),
        KeyBinding::new("escape", Dismiss, context),
    ]);
}

/// The row `by` away from `selected` among `count`, round and round.
pub fn step(selected: usize, count: usize, by: isize) -> usize {
    if count == 0 {
        return 0;
    }
    (selected as isize + by).rem_euclid(count as isize) as usize
}

/// The dimmed text colour of the popups (the tab bar's).
pub fn muted(cx: &App) -> gpui::Hsla {
    let c = &cx.global::<Theme>().colors;
    hsla(
        c.text
            .mix(c.surface, 0.32)
            .readable_on(c.surface, 4.5)
            .readable_on(c.background, 4.5),
    )
}

/// `text` in `color`, Persian pieces named in Vazirmatn (as the editor's runs: a fallback font
/// splits the shaping, and Persian words then come out in the wrong order), with `mark`'s
/// bytes on its background.
pub fn text(text: impl Into<SharedString>, color: Hsla, mark: Option<(Range<usize>, Hsla)>, cx: &App) -> StyledText {
    let text: SharedString = text.into();
    let body = cx.global::<Theme>().body.clone();
    let mut runs = Vec::new();
    let mut at = 0;
    for (len, persian) in fonts::by_script(&text) {
        let family = if persian { fonts::PERSIAN.into() } else { body.clone() };
        let run = TextRun {
            len,
            font: fonts::font(family, FontWeight::NORMAL),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // Cut at the mark's edges, which fall on character boundaries.
        let mut cuts = vec![at, at + len];
        if let Some((range, _)) = &mark {
            cuts.extend([range.start, range.end].into_iter().filter(|&c| at < c && c < at + len));
        }
        cuts.sort_unstable();
        for piece in cuts.windows(2) {
            let marked = mark.as_ref().filter(|(r, _)| r.start <= piece[0] && piece[1] <= r.end);
            runs.push(TextRun { len: piece[1] - piece[0], background_color: marked.map(|(_, c)| *c), ..run.clone() });
        }
        at += len;
    }
    runs.retain(|r| r.len > 0);
    StyledText::new(text).with_runs(runs)
}

/// A list row: the chosen one tinted in the accent, the others on hover.
pub fn row(
    id: (&'static str, usize),
    chosen: bool,
    label: SharedString,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let c = &cx.global::<Theme>().colors;
    div()
        .id(id)
        .role(Role::ListBoxOption)
        .aria_label(label)
        .aria_selected(chosen)
        .px(px(10.))
        .py(px(6.))
        .rounded(px(8.))
        .text_color(hsla(c.text))
        .cursor_pointer()
        .when(!chosen, |d| d.hover(|s| s.bg(hsla(c.text).opacity(0.05))))
        .when(chosen, |d| d.bg(hsla(c.accent).opacity(0.12)))
        .on_click(on_click)
}

/// The card over the window: a backdrop (a click on it closes), the card `width` wide 48 px
/// from the top, `field` as its first line and `body` under it. `name` is what a screen
/// reader calls it.
pub fn card(
    name: &'static str,
    width: f32,
    field: AnyElement,
    body: Vec<AnyElement>,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.global::<Theme>();
    let c = &theme.colors;
    div()
        .id(name)
        .key_context("Finder")
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .bg(gpui::black().opacity(0.3))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| dismiss(window, cx))
        .child(
            div()
                .id("card")
                .role(Role::Dialog)
                .aria_label(name)
                .mt(px(48.))
                .w(px(width))
                .max_w_full()
                .max_h(px(560.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(8.))
                .bg(hsla(c.surface))
                .text_color(hsla(c.text))
                .border_1()
                .border_color(hsla(c.text).opacity(0.12))
                .rounded(px(12.))
                .shadow_lg()
                .font(fonts::font(theme.body.clone(), FontWeight::NORMAL))
                .text_size(px(14.))
                // Clicks on the card stay on it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().flex().pb(px(4.)).child(field))
                .children(body),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_round_the_list() {
        assert_eq!(step(0, 3, -1), 2);
        assert_eq!(step(2, 3, 1), 0);
        assert_eq!(step(1, 3, 1), 2);
        assert_eq!(step(0, 0, 1), 0);
    }
}
