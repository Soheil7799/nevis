//! A list to pick from by typing, on a card over the window: the command palette
//! (Ctrl+Shift+P: every command by name, its keys as keycaps) and the outline (Ctrl+R: the
//! note's headings, to go to one), as GTK nevis's `palette.rs` and `outline.rs`.
//!
//! Typing narrows the list (`nevis_core::fuzzy`); ↑ and ↓ move through it while the typing
//! stays in the field; Enter or a click picks, Esc or a click outside the card closes (the
//! card and keys of `finder.rs`, as quick open's).

use gpui::{
    AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, ListSizingBehavior, Role,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nevis_core::color::Rgb;
use nevis_core::fuzzy;

use crate::commands::{self, Command};
use crate::editor::Editor;
use crate::input::{Input, InputEvent};
use crate::finder::{self, Choose, ChooseInNewTab, Dismiss, Down, Up};
use crate::theme::{Theme, hsla};

/// The popup is done (picked or closed): its host lets it go and gives the focus back.
pub struct Dismissed;

/// A row of the list.
pub struct Item {
    pub label: SharedString,
    pub keys: Vec<String>,
    /// Steps in from the left (a heading under a higher one).
    pub indent: usize,
    pub strong: bool,
}

/// Runs the picked item (its index in the items given), after the popup has closed.
pub type Pick = Box<dyn Fn(usize, &mut Window, &mut App)>;

pub struct Picker {
    /// What a screen reader calls the popup, and its list.
    title: &'static str,
    name: SharedString,
    field: Entity<Input>,
    items: Vec<Item>,
    /// Which items show, in order, and which of those is selected.
    shown: Vec<usize>,
    selected: usize,
    /// What the list says when there is nothing in it at all.
    empty: SharedString,
    width: f32,
    scroll: UniformListScrollHandle,
    pick: Pick,
    _typed: Subscription,
}

impl EventEmitter<Dismissed> for Picker {}

impl Picker {
    fn new(
        (title, name, placeholder, empty): (&'static str, &str, &str, &str),
        width: f32,
        items: Vec<Item>,
        selected: Option<usize>,
        pick: Pick,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| Input::new(cx).label(name.to_owned()).placeholder(placeholder.to_owned()).style(crate::theme::style(cx)));
        let typed = cx.subscribe(&field, |picker, _, event: &InputEvent, cx| {
            if *event == InputEvent::Changed {
                picker.refilter(None, cx);
            }
        });
        let mut picker = Picker {
            title,
            name: SharedString::from(name.to_owned()),
            field,
            items,
            shown: Vec::new(),
            selected: 0,
            empty: SharedString::from(empty.to_owned()),
            width,
            scroll: UniformListScrollHandle::new(),
            pick,
            _typed: typed,
        };
        picker.refilter(selected, cx);
        picker
    }

    /// The command palette: every command, run on `target` (the focus when it opened).
    pub fn commands(target: Option<FocusHandle>, cx: &mut Context<Self>) -> Self {
        let commands: Vec<Command> = commands::palette(&commands::bound_keys(cx));
        let items = commands
            .iter()
            .map(|c| Item { label: c.label.into(), keys: c.keys.clone(), indent: 0, strong: false })
            .collect();
        let names: Vec<&'static str> = commands.iter().map(|c| c.name).collect();
        let pick: Pick = Box::new(move |ix, window, cx| {
            let Some(name) = names.get(ix) else { return };
            match cx.build_action(name, None) {
                Ok(action) => match &target {
                    Some(target) => {
                        // Focused first: a question the command asks gives the focus back there.
                        window.focus(target, cx);
                        target.dispatch_action(action.as_ref(), window, cx);
                    }
                    None => window.dispatch_action(action, cx),
                },
                Err(err) => eprintln!("nevis-gpui: no command {name}: {err}"),
            }
        });
        Self::new(("Command palette", "Commands", "Run a command", "No commands"), 520., items, None, pick, cx)
    }

    /// A list of `names` to pick one of, as GTK nevis shows its templates in the palette.
    pub fn choices(title: &'static str, name: &str, names: Vec<String>, pick: Pick, cx: &mut Context<Self>) -> Self {
        let items = names.into_iter().map(|n| Item { label: n.into(), keys: Vec::new(), indent: 0, strong: false }).collect();
        Self::new((title, name, title, "Nothing to pick"), 480., items, None, pick, cx)
    }

    /// The outline of `editor`'s note: its headings, the one the caret is in selected.
    pub fn outline(editor: Entity<Editor>, cx: &mut Context<Self>) -> Self {
        let (headings, caret_line) = {
            let editor = editor.read(cx);
            (nevis_core::outline::headings(&editor.rope.to_string()), editor.caret_place().0 as usize)
        };
        // The note's top level sits at the left edge, whichever level it is.
        let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
        let current = headings.iter().rposition(|h| h.line <= caret_line);
        let items = headings
            .iter()
            .map(|h| Item {
                label: SharedString::from(h.text.clone()),
                keys: Vec::new(),
                indent: usize::from(h.level - top),
                strong: h.level == top,
            })
            .collect();
        let lines: Vec<usize> = headings.iter().map(|h| h.line).collect();
        let pick: Pick = Box::new(move |ix, _, cx| {
            if let Some(&line) = lines.get(ix) {
                editor.update(cx, |editor, cx| editor.go_to_heading_line(line, cx));
            }
        });
        let empty = "No headings here. Lines starting with # are headings.";
        Self::new(("Go to a heading", "Headings", "Go to heading", empty), 480., items, current, pick, cx)
    }

    /// Lists the items matching what is typed; selects `wanted` if it shows, else the first.
    fn refilter(&mut self, wanted: Option<usize>, cx: &mut Context<Self>) {
        let labels: Vec<String> = self.items.iter().map(|item| item.label.to_string()).collect();
        self.shown = fuzzy::rank(self.field.read(cx).text(), &labels);
        self.selected = wanted.and_then(|w| self.shown.iter().position(|&i| i == w)).unwrap_or(0);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.selected = finder::step(self.selected, self.shown.len(), by);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Closes, then runs the row `at` of the list, if there is one.
    fn confirm(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(Dismissed);
        if let Some(&ix) = self.shown.get(at) {
            (self.pick)(ix, window, cx);
        }
    }

    fn row(&self, at: usize, c: &nevis_core::palettes::Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selected = at == self.selected;
        let item = self.shown.get(at).and_then(|&ix| self.items.get(ix));
        let label = item.map(|i| i.label.clone()).unwrap_or_default();
        let keys = item.map(|i| i.keys.clone()).unwrap_or_default();
        let this = cx.entity().downgrade();
        let text = finder::text(label.clone(), hsla(c.text), None, cx);
        finder::row(("row", at), selected, label, move |_, window, cx| {
            this.update(cx, |picker, cx| picker.confirm(at, window, cx)).ok();
        }, cx)
        .w_full()
        .when(!keys.is_empty(), |d| d.aria_keyshortcuts(keys.join(" ")))
        .when(selected, |d| d.aria_active_descendant())
        .flex()
        .items_center()
        .gap_3()
        .pl(px(10. + 16. * item.map_or(0, |i| i.indent) as f32))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(item.is_some_and(|i| i.strong), |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(text),
        )
        .children(keys.into_iter().map(|key| keycap(key, c)))
    }
}

/// `c` at opacity `a`.
pub fn alpha(c: Rgb, a: f64) -> gpui::Hsla {
    hsla(Rgb { a, ..c })
}

/// Keys as a keycap: muted, on a faint chip as wide as its text (GTK nevis's `nevis-help-keys`).
pub fn keycap(key: String, c: &nevis_core::palettes::Colors) -> gpui::Div {
    div()
        .flex_none()
        .px(px(7.))
        .py(px(1.))
        .rounded(px(6.))
        .text_size(px(12.))
        .text_color(hsla(c.dim))
        .bg(alpha(c.text, 0.08))
        .border_b_1()
        .border_color(alpha(c.text, 0.14))
        .child(key)
}

impl Focusable for Picker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.global::<Theme>().colors.clone();
        let list = if self.items.is_empty() {
            div().px(px(10.)).py(px(6.)).text_color(finder::muted(cx)).child(self.empty.clone()).into_any_element()
        } else {
            let rows = uniform_list(
                "rows",
                self.shown.len(),
                cx.processor(move |picker, range: std::ops::Range<usize>, _, cx| {
                    range.map(|at| picker.row(at, &c, cx)).collect()
                }),
            )
            .with_sizing_behavior(ListSizingBehavior::Infer)
            .max_h(px(460.))
            .track_scroll(&self.scroll);
            div().id("list").role(Role::ListBox).aria_label(self.name.clone()).child(rows).into_any_element()
        };
        let this = cx.entity().downgrade();
        let card = finder::card(
            self.title,
            self.width,
            self.field.clone().into_any_element(),
            vec![list],
            move |_, cx| {
                this.update(cx, |_, cx| cx.emit(Dismissed)).ok();
            },
            cx,
        );
        div()
            .absolute()
            .inset_0()
            .on_action(cx.listener(|p, _: &Up, _, cx| p.step(-1, cx)))
            .on_action(cx.listener(|p, _: &Down, _, cx| p.step(1, cx)))
            .on_action(cx.listener(|p, _: &Choose, w, cx| p.confirm(p.selected, w, cx)))
            .on_action(cx.listener(|p, _: &ChooseInNewTab, w, cx| p.confirm(p.selected, w, cx)))
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(Dismissed)))
            .child(card)
    }
}

/// The popup over a window (the palette, the outline or the shortcut sheet), if one is open.
#[derive(Default)]
pub struct Host(Option<(AnyView, Subscription)>);

impl Host {
    /// Shows `view`, focused, in place of any other; `host` finds this in the window's view.
    /// When it is done, the focus goes back to the view unless the command run took it
    /// elsewhere (the find field, a question).
    pub fn show<T: Focusable, V: Render + Focusable + EventEmitter<Dismissed>>(
        &mut self,
        view: Entity<V>,
        host: fn(&mut T) -> &mut Host,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        window.focus(&view.focus_handle(cx), cx);
        let done = cx.subscribe_in(&view, window, move |this, view, _: &Dismissed, window, cx| {
            // Only if it is still the one shown: a menu item may have opened the next popup.
            if host(this).view().is_none_or(|shown| shown.entity_id() != view.entity_id()) {
                return;
            }
            if view.focus_handle(cx).contains_focused(window, cx) || window.focused(cx).is_none() {
                window.focus(&this.focus_handle(cx), cx);
            }
            host(this).0 = None;
            cx.notify();
        });
        self.0 = Some((view.into(), done));
        cx.notify();
    }

    pub fn view(&self) -> Option<AnyView> {
        self.0.as_ref().map(|(view, _)| view.clone())
    }
}
