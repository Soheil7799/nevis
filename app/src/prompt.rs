//! nevis's own question dialog, for every `window.prompt` (save errors, a file changed on
//! disk, unsaved changes, overwriting): a card in the theme's colours over the dimmed window,
//! the text wrapped in full, as GTK nevis's `AlertDialog`s. The keyboard works it: the last
//! answer is the default and has the focus, so Enter picks it; Esc picks Cancel (or the first
//! answer, the one that changes nothing); Tab, Shift+Tab, ← and → move between the answers.
//! Installed with `cx.set_prompt_builder(prompt::build)`.

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding, PromptButton, PromptHandle,
    PromptLevel, PromptResponse, RenderablePromptHandle, Role, SharedString, Window, actions, div, prelude::*, px,
};

use crate::palette;
use crate::theme::{Theme, hsla};

actions!(
    prompt,
    [
        /// Picks the focused answer.
        Activate,
        /// Picks Cancel, or the first answer.
        Cancel,
        Next,
        Previous,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Prompt");
    cx.bind_keys([
        KeyBinding::new("enter", Activate, context),
        KeyBinding::new("space", Activate, context),
        KeyBinding::new("escape", Cancel, context),
        KeyBinding::new("tab", Next, context),
        KeyBinding::new("right", Next, context),
        KeyBinding::new("shift-tab", Previous, context),
        KeyBinding::new("left", Previous, context),
    ]);
}

/// GPUI's prompt builder: nevis's dialog for every question a window asks.
pub fn build(
    _: PromptLevel,
    message: &str,
    detail: Option<&str>,
    answers: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let view = cx.new(|cx| Prompt {
        message: SharedString::from(message.to_owned()),
        detail: detail.map(|d| SharedString::from(d.to_owned())),
        cancel: cancel_answer(answers),
        answers: answers.iter().map(|a| a.label().clone()).collect(),
        focus: answers.iter().map(|_| cx.focus_handle().tab_stop(true)).collect(),
        root: cx.focus_handle(),
    });
    handle.with_view(view, window, cx)
}

/// The answer Esc picks: Cancel or "Keep Mine" if there is one, else the first (callers put the
/// answer that changes nothing first, as "OK").
fn cancel_answer(answers: &[PromptButton]) -> usize {
    answers
        .iter()
        .position(|a| a.is_cancel() || a.label().as_ref() == "Keep Mine")
        .unwrap_or(0)
}

/// The answer `by` steps from `at` among `count`, round and round.
fn step(at: usize, by: isize, count: usize) -> usize {
    if count == 0 { 0 } else { (at as isize + by).rem_euclid(count as isize) as usize }
}

struct Prompt {
    message: SharedString,
    detail: Option<SharedString>,
    answers: Vec<SharedString>,
    cancel: usize,
    /// One focus per answer; the last answer's has it first.
    focus: Vec<FocusHandle>,
    /// For a question without answers.
    root: FocusHandle,
}

impl EventEmitter<PromptResponse> for Prompt {}

impl Prompt {
    fn focused(&self, window: &Window) -> Option<usize> {
        self.focus.iter().position(|f| f.is_focused(window))
    }

    fn move_focus(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.focus.len().saturating_sub(1);
        let at = step(self.focused(window).unwrap_or(last), by, self.focus.len());
        if let Some(focus) = self.focus.get(at) {
            window.focus(focus, cx);
        }
        cx.notify();
    }
}

impl Focusable for Prompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.last().unwrap_or(&self.root).clone()
    }
}

impl Render for Prompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        let (c, body) = (theme.colors.clone(), theme.body.clone());
        let last = self.answers.len().saturating_sub(1);
        let buttons = self.answers.iter().enumerate().map(|(ix, label)| {
            let default = ix == last;
            let focused = self.focus.get(ix).is_some_and(|f| f.is_focused(window));
            div()
                .id(("answer", ix))
                .role(Role::Button)
                .aria_label(label.clone())
                .when_some(self.focus.get(ix), |d, f| d.track_focus(f))
                .px_3()
                .py(px(6.))
                .rounded(px(8.))
                .cursor_pointer()
                .border_2()
                // On the accent-filled default too, so the text colour, not the accent.
                .border_color(if focused { palette::alpha(c.text, 0.6) } else { gpui::transparent_black() })
                .when(default, |d| d.bg(hsla(c.accent)).text_color(hsla(c.background)).font_weight(FontWeight::SEMIBOLD))
                .when(!default, |d| d.bg(palette::alpha(c.text, 0.08)).hover(|s| s.bg(palette::alpha(c.text, 0.12))))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(ix))))
                .child(label.clone())
        });
        div()
            .id("prompt")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.3))
            .occlude()
            .font_family(body)
            .text_size(px(14.))
            .child(
                div()
                    .id("question")
                    .key_context("Prompt")
                    .track_focus(&self.root)
                    .role(Role::AlertDialog)
                    .aria_label(self.message.clone())
                    .when_some(self.detail.clone(), |d, detail| d.aria_description(detail))
                    .w(px(440.))
                    .max_w(window.viewport_size().width - px(32.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p(px(20.))
                    .rounded(px(12.))
                    .bg(hsla(c.surface))
                    .text_color(hsla(c.text))
                    .border_1()
                    .border_color(palette::alpha(c.text, 0.12))
                    .shadow_lg()
                    .on_action(cx.listener(|p, _: &Activate, window, cx| {
                        let last = p.answers.len().saturating_sub(1);
                        cx.emit(PromptResponse(p.focused(window).unwrap_or(last)));
                    }))
                    .on_action(cx.listener(|p, _: &Cancel, _, cx| cx.emit(PromptResponse(p.cancel))))
                    .on_action(cx.listener(|p, _: &Next, window, cx| p.move_focus(1, window, cx)))
                    .on_action(cx.listener(|p, _: &Previous, window, cx| p.move_focus(-1, window, cx)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(15.)).child(self.message.clone()))
                    .children(self.detail.clone().map(|d| div().text_color(hsla(c.dim)).child(d)))
                    .child(div().mt_2().flex().flex_row().flex_wrap().justify_end().gap_2().children(buttons)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answers(labels: &[&str]) -> Vec<PromptButton> {
        labels.iter().map(|&l| PromptButton::from(l)).collect()
    }

    #[test]
    fn esc_picks_cancel_wherever_it_is() {
        assert_eq!(cancel_answer(&answers(&["Cancel", "Don't Save", "Save"])), 0);
        assert_eq!(cancel_answer(&answers(&["Overwrite", "Cancel"])), 1);
    }

    #[test]
    fn without_cancel_esc_picks_the_first_answer() {
        assert_eq!(cancel_answer(&answers(&["Reload", "Keep Mine"])), 1);
        assert_eq!(cancel_answer(&answers(&["OK"])), 0);
    }

    #[test]
    fn tab_and_the_arrows_go_round_the_answers() {
        assert_eq!(step(2, 1, 3), 0);
        assert_eq!(step(0, -1, 3), 2);
        assert_eq!(step(1, 1, 3), 2);
        assert_eq!(step(0, 1, 0), 0);
    }
}
