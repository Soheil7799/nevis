//! A list to pick from by typing, on a card over the window: the command palette
//! (Ctrl+Shift+P: every command by name, its keys as keycaps) and the outline (Ctrl+R: the
//! note's headings, to go to one), as GTK nevis's `palette.rs` and `outline.rs`.
//!
//! Typing narrows the list (`nevis_core::fuzzy`); ↑ and ↓ move through it while the typing
//! stays in the field; Enter or a click picks, Esc or a click outside the card closes.

use gpui::{
    AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding, ListSizingBehavior, MouseButton,
    Role, ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, actions, div, prelude::*, px,
    uniform_list,
};
use nevis_core::color::Rgb;
use nevis_core::fuzzy;

use crate::commands::{self, Command};
use crate::editor::Editor;
use crate::field::{self, Field};
use crate::theme::{Theme, hsla};

actions!(
    picker,
    [
        /// The next or previous row (round and round).
        SelectNext,
        SelectPrevious,
        /// Picks the selected row.
        Confirm,
        /// Closes without picking.
        Dismiss,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Picker");
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("escape", Dismiss, context),
    ]);
}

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
type Pick = Box<dyn Fn(usize, &mut Window, &mut App)>;

pub struct Picker {
    name: SharedString,
    field: Entity<Field>,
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
        (name, placeholder, empty): (&str, &str, &str),
        width: f32,
        items: Vec<Item>,
        selected: Option<usize>,
        pick: Pick,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| Field::new(name, placeholder, cx));
        let typed = cx.subscribe(&field, |picker, _, _: &field::Changed, cx| picker.refilter(None, cx));
        let mut picker = Picker {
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
        Self::new(("Command", "Run a command", "No commands"), 520., items, None, pick, cx)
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
                editor.update(cx, |editor, cx| editor.go_to_place(line as u32, 0, cx));
            }
        });
        let empty = "No headings here. Lines starting with # are headings.";
        Self::new(("Heading", "Go to heading", empty), 480., items, current, pick, cx)
    }

    /// Lists the items matching what is typed; selects `wanted` if it shows, else the first.
    fn refilter(&mut self, wanted: Option<usize>, cx: &mut Context<Self>) {
        let labels: Vec<String> = self.items.iter().map(|item| item.label.to_string()).collect();
        self.shown = fuzzy::rank(&self.field.read(cx).text, &labels);
        self.selected = wanted.and_then(|w| self.shown.iter().position(|&i| i == w)).unwrap_or(0);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.shown.is_empty() {
            return;
        }
        self.selected = (self.selected as isize + by).rem_euclid(self.shown.len() as isize) as usize;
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
        div()
            .id(("row", at))
            .role(Role::ListBoxOption)
            .w_full()
            .aria_label(label.clone())
            .aria_selected(selected)
            .when(!keys.is_empty(), |d| d.aria_keyshortcuts(keys.join(" ")))
            .when(selected, |d| d.aria_active_descendant())
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .px(px(10.))
            .py(px(7.))
            .pl(px(10. + 16. * item.map_or(0, |i| i.indent) as f32))
            .rounded(px(8.))
            .cursor_pointer()
            .when(selected, |d| d.bg(alpha(c.accent, 0.12)))
            .when(!selected, |d| d.hover(|s| s.bg(alpha(c.text, 0.05))))
            .on_click(cx.listener(move |picker, _, window, cx| picker.confirm(at, window, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .when(item.is_some_and(|i| i.strong), |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(label),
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
        .border_color(alpha(c.text, 0.12))
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    (backdrop, card)
}

impl Focusable for Picker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        let (c, body) = (theme.colors.clone(), theme.body.clone());
        let (backdrop, card) = card("picker", self.width, &c, cx);
        let list = if self.items.is_empty() {
            div().id("empty").px(px(2.)).py(px(6.)).text_color(hsla(c.dim)).child(self.empty.clone()).into_any_element()
        } else {
            let colors = c.clone();
            let rows = uniform_list(
                "rows",
                self.shown.len(),
                cx.processor(move |picker, range: std::ops::Range<usize>, _, cx| {
                    range.map(|at| picker.row(at, &colors, cx)).collect()
                }),
            )
            .with_sizing_behavior(ListSizingBehavior::Infer)
            .max_h(px(460.))
            .track_scroll(&self.scroll);
            div().id("list").role(Role::ListBox).aria_label(self.name.clone()).child(rows).into_any_element()
        };
        backdrop.font_family(body).text_size(px(14.)).child(
            card.key_context("Picker")
                .aria_label(self.name.clone())
                .on_action(cx.listener(|p, _: &SelectNext, _, cx| p.step(1, cx)))
                .on_action(cx.listener(|p, _: &SelectPrevious, _, cx| p.step(-1, cx)))
                .on_action(cx.listener(|p, _: &Confirm, w, cx| p.confirm(p.selected, w, cx)))
                .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(Dismissed)))
                .child(self.field.clone())
                .child(list),
        )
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
