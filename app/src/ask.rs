//! A small question with a text field, on a card over the window ("New note", "Rename"), as
//! GTK nevis's `prompt.rs`: the name part (before the last ".") selected; Enter accepts, Esc
//! or a click outside cancels; if the text can't be used, the reason shows under the field
//! and the question stays open.

use gpui::{App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Role, SharedString, Subscription, Window, div, prelude::*, px};

use crate::input::{Input, InputEvent};
use crate::finder::{Choose, ChooseInNewTab, Dismiss};
use crate::palette::Dismissed;
use crate::theme::{Theme, hsla};

/// Turns what was typed into the value to use, or says why it can't be used.
type Check = Box<dyn Fn(&str) -> Result<String, String>>;
/// Gets the value once accepted, after the question has closed.
type Done = Box<dyn Fn(String, &mut Window, &mut App)>;

pub struct Ask {
    title: SharedString,
    field: Entity<Input>,
    error: Option<SharedString>,
    check: Check,
    done: Done,
    _typed: Subscription,
}

impl EventEmitter<Dismissed> for Ask {}

impl Ask {
    /// Asks `title`, with `initial` typed in and its name part selected.
    pub fn new(
        title: &str,
        initial: &str,
        check: impl Fn(&str) -> Result<String, String> + 'static,
        done: impl Fn(String, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| {
            let mut field = Input::new(cx).label(title.to_owned()).style(crate::theme::style(cx));
            field.set_text(initial, cx);
            field.select(0..stem(initial), cx);
            field
        });
        let typed = cx.subscribe(&field, |ask, _, event: &InputEvent, cx| {
            if *event != InputEvent::Changed {
                return;
            }
            ask.error = None;
            cx.notify();
        });
        Ask {
            title: SharedString::from(title.to_owned()),
            field,
            error: None,
            check: Box::new(check),
            done: Box::new(done),
            _typed: typed,
        }
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (self.check)(self.field.read(cx).text()) {
            Ok(value) => {
                cx.emit(Dismissed);
                (self.done)(value, window, cx);
            }
            Err(reason) => {
                self.error = Some(reason.into());
                cx.notify();
            }
        }
    }
}

/// The byte length of the name part of `name`: before the last ".", unless it starts there.
fn stem(name: &str) -> usize {
    name.rfind('.').filter(|&dot| dot > 0).unwrap_or(name.len())
}

impl Focusable for Ask {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Ask {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        let (c, body) = (theme.colors.clone(), theme.body.clone());
        let (backdrop, card) = crate::help::card("ask", 420., &c, cx);
        backdrop.font_family(body).text_size(px(14.)).child(
            card.key_context("Finder")
                .aria_label(self.title.clone())
                .p(px(12.))
                .on_action(cx.listener(|ask, _: &Choose, window, cx| ask.accept(window, cx)))
                .on_action(cx.listener(|ask, _: &ChooseInNewTab, window, cx| ask.accept(window, cx)))
                .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(Dismissed)))
                .child(div().px(px(2.)).font_weight(FontWeight::SEMIBOLD).child(self.title.clone()))
                .child(div().flex().child(self.field.clone()))
                .children(self.error.clone().map(|error| {
                    div().id("ask-error").role(Role::Alert).aria_label(error.clone()).px(px(2.)).text_color(hsla(c.error)).child(error)
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_part_is_selected_without_its_extension() {
        assert_eq!(stem("notes.md"), 5);
        assert_eq!(stem("archive.tar.gz"), 11);
        assert_eq!(stem(".hidden"), 7);
        assert_eq!(stem("folder"), 6);
        assert_eq!(stem("یادداشت.md"), "یادداشت".len());
    }
}
