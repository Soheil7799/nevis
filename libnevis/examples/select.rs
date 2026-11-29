//! Selectable text (`libnevis::select`) over a virtual list of chat messages, in English and
//! Persian, with links.
//!
//! ```sh
//! cargo run -p libnevis --example select
//! ```
//!
//! Drag across messages (past the list's top or bottom edge, it scrolls); double-click takes a
//! word, triple-click a whole line, Shift+click moves the selection's end. Ctrl+C copies, lines
//! joined by line breaks and messages by blank lines. A click on a link prints where it goes.
//!
//! The parts a host wires up: a `SelectableText` per piece of text, keyed (message, line);
//! `begin_frame` before the list paints; window-level mouse listeners registered while
//! painting (so a drag goes on outside the list and the window), with `end_drag` when a move
//! comes with the button up; an `Autoscroll` for the drag at the edges; `selected_text` for
//! the copy.
//!
//! `LIBNEVIS_SELECT_APP_ID` sets the Wayland app id (`dev.shirvani.NevisSelect` by default).
//! For screenshots, `LIBNEVIS_SELECT_DEMO=1` selects from the first message into the second
//! after the first frame, copies it, and prints what was copied.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Bounds, ClipboardItem, Context, FocusHandle, FontWeight, Hitbox, HitboxBehavior, Hsla, ListAlignment, ListState,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, TextRun, UnderlineStyle,
    Window, WindowBounds, WindowOptions, actions, canvas, div, list, point, prelude::*, px, size,
};
use libnevis::autoscroll::Autoscroll;
use libnevis::select::{Links, Pos, SelectableText, Selection, SharedSelection, selected_text};

actions!(select_example, [
    /// Copies the selected text.
    Copy
]);

const BACKGROUND: u32 = 0x1e1e2e;
const TEXT: u32 = 0xcdd6f4;
const ACCENT: u32 = 0x89b4fa;

/// A line of a message: (message, line), in reading order.
type Key = (usize, usize);

/// Messages, each a few lines; repeated (numbered) so the list scrolls.
const MESSAGES: &[&[&str]] = &[
    &["Hello! Every line here can be selected.", "Drag across messages, or double-click a word."],
    &["سلام! این متن هم انتخاب می‌شود.", "کلمه‌ای با نیم‌فاصله: می‌خواهم، یک کلمه است.", "A link in English: https://example.org", "پیوند https://example.org را ببینید."],
    &["The docs are at https://zed.dev; a click on the link prints it.", "Mixed: loom در حالت dark."],
    &["Triple-click takes this whole line.", "", "A blank line above is copied as one."],
];

struct Demo {
    messages: Rc<Vec<Vec<SharedString>>>,
    list: ListState,
    sel: SharedSelection<Key>,
    scroll: Rc<RefCell<Autoscroll>>,
    focus: FocusHandle,
}

impl Demo {
    fn new(cx: &mut Context<Self>) -> Demo {
        let messages: Vec<Vec<SharedString>> = (0..60)
            .map(|n| {
                let lines = MESSAGES[n % MESSAGES.len()];
                let mut lines: Vec<SharedString> = lines.iter().map(|l| SharedString::from(*l)).collect();
                if let Some(first) = lines.first_mut() {
                    *first = format!("{}. {first}", n + 1).into();
                }
                lines
            })
            .collect();
        let list = ListState::new(messages.len(), ListAlignment::Top, px(400.));
        Demo { messages: Rc::new(messages), list, sel: SharedSelection::default(), scroll: Rc::default(), focus: cx.focus_handle() }
    }

    /// The selected text, lines joined by line breaks, messages by blank lines.
    fn selected(&self) -> Option<String> {
        let sel = self.sel.borrow().selection().filter(|s| !s.is_empty())?;
        let (start, end) = sel.ordered();
        let messages = &self.messages;
        let lines = (start.seg.0..=end.seg.0.min(messages.len().saturating_sub(1)))
            .flat_map(|m| messages[m].iter().enumerate().map(move |(l, text)| ((m, l), text.as_ref())));
        Some(selected_text(&sel, lines, |a, b| if a.0 == b.0 { "\n" } else { "\n\n" }))
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.selected() {
            println!("copied: {text:?}");
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}

/// A line's runs: Persian pieces in Vazirmatn (named per run, as libnevis does), links in the
/// accent and underlined. Returns the runs and the links.
fn styled(text: &str) -> (Vec<TextRun>, Links) {
    let links: Links = text
        .match_indices("https://")
        .map(|(start, _)| {
            let len = text[start..].find(|c: char| c.is_whitespace()).unwrap_or(text.len() - start);
            // A sentence's last stop or semicolon is not the link's.
            let len = text[start..start + len].trim_end_matches(['.', ';', ',']).len();
            (start..start + len, text[start..start + len].to_owned())
        })
        .collect();
    let mut runs = Vec::new();
    let mut at = 0;
    for (len, persian) in libnevis::fonts::by_script(text) {
        let family: SharedString = if persian { libnevis::fonts::PERSIAN.into() } else { libnevis::theme::DEFAULT_BODY.into() };
        // Cut at the links' edges too, so a link has runs of its own.
        let mut cuts = vec![at, at + len];
        cuts.extend(links.iter().flat_map(|(r, _)| [r.start, r.end]).filter(|&c| at < c && c < at + len));
        cuts.sort_unstable();
        for piece in cuts.windows(2) {
            let link = links.iter().any(|(r, _)| r.start <= piece[0] && piece[1] <= r.end);
            let color: Hsla = gpui::rgb(if link { ACCENT } else { TEXT }).into();
            runs.push(TextRun {
                len: piece[1] - piece[0],
                font: libnevis::fonts::font(family.clone(), FontWeight::NORMAL),
                color,
                background_color: None,
                underline: link.then_some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
                strikethrough: None,
            });
        }
        at += len;
    }
    runs.retain(|r| r.len > 0);
    (runs, links)
}

impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Lines re-register as they paint this frame; one scrolled away is not hit-tested.
        self.sel.borrow_mut().begin_frame();
        let (messages, shared) = (self.messages.clone(), self.sel.clone());
        let highlight: Hsla = gpui::rgba((ACCENT << 8) | 0x59).into();
        let rows = list(self.list.clone(), move |ix, _, _| {
            let lines = messages[ix].iter().enumerate().map(|(l, text)| {
                let (runs, links) = styled(text);
                let line = SelectableText::new(text.clone(), runs, links, (ix, l), shared.clone(), highlight);
                // A blank line keeps its height; a Persian line reads from the right.
                div().min_h(px(20.)).when(libnevis::bidi::first_strong_rtl(text), |d| d.text_right()).child(line)
            });
            div()
                .px_4()
                .py_1()
                .child(div().p_2().rounded_lg().bg(gpui::rgb(0x313244)).flex().flex_col().children(lines))
                .into_any_element()
        })
        .flex_1();
        let (list, sel, scroll) = (self.list.clone(), self.sel.clone(), self.scroll.clone());
        let focus = self.focus.clone();
        div()
            .key_context("SelectExample")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::copy))
            .size_full()
            .flex()
            .flex_col()
            .bg(gpui::rgb(BACKGROUND))
            .text_color(gpui::rgb(TEXT))
            .text_size(px(15.))
            .child(div().p_2().child("Select across messages; Ctrl+C copies."))
            .child(rows)
            .child(
                canvas(
                    {
                        let list = list.clone();
                        // Over the list's viewport: hovered only when nothing lies over it there.
                        move |_, window, _| window.insert_hitbox(list.viewport_bounds(), HitboxBehavior::Normal)
                    },
                    move |_, over, window, _| listeners(list, sel, scroll, focus, over, window),
                )
                .absolute()
                .size_0(),
            )
    }
}

/// The list's mouse handling for selection, registered each frame while painting:
/// window-level listeners, so a drag keeps going outside the list and the window.
fn listeners(
    list: ListState,
    sel: SharedSelection<Key>,
    scroll: Rc<RefCell<Autoscroll>>,
    focus: FocusHandle,
    over: Hitbox,
    window: &mut Window,
) {
    {
        let (sel, scroll) = (sel.clone(), scroll.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || e.button != MouseButton::Left {
                return;
            }
            scroll.borrow_mut().stop();
            let mut shared = sel.borrow_mut();
            if !over.is_hovered(window) {
                // A click elsewhere clears the selection.
                if shared.selection().is_some() {
                    shared.set_selection(None);
                    window.refresh();
                }
                return;
            }
            // Ctrl+C reaches the list's copy.
            window.focus(&focus, cx);
            shared.press_at(e.position, e.click_count, e.modifiers.shift);
            window.refresh();
        });
    }
    {
        let (list, sel, scroll) = (list.clone(), sel.clone(), scroll.clone());
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if !phase.bubble() || !sel.borrow().is_dragging() {
                return;
            }
            if e.pressed_button != Some(MouseButton::Left) {
                // Released outside the window: the drag ends, the selection stays.
                sel.borrow_mut().end_drag();
                return scroll.borrow_mut().stop();
            }
            drag_to(&list, &sel, e.position, window);
            let (list, sel) = (list.clone(), sel.clone());
            let view = list.viewport_bounds();
            scroll.borrow_mut().update(e.position, view, window, cx, move |delta, at, window, _| {
                let top = list.logical_scroll_top();
                // Held past an edge the list has already reached: no more ticks.
                let can_move = if delta > px(0.) {
                    list.is_scrolled_to_end() != Some(true)
                } else {
                    top.item_ix > 0 || top.offset_in_item > px(0.)
                };
                if !can_move || !sel.borrow().is_dragging() {
                    return false;
                }
                list.scroll_by(delta);
                drag_to(&list, &sel, at, window);
                window.refresh();
                true
            });
        });
    }
    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, _| {
        if !phase.bubble() || e.button != MouseButton::Left {
            return;
        }
        scroll.borrow_mut().stop();
        // A click that selected nothing, on a link: where it goes. A real host checks the
        // scheme before opening it.
        if let Some(link) = sel.borrow_mut().release(e.position, e.click_count) {
            println!("link: {link}");
        }
    });
}

/// The selection's head to the text under `p`, held inside the list's viewport.
fn drag_to(list: &ListState, sel: &SharedSelection<Key>, p: Point<Pixels>, window: &mut Window) {
    let view: Bounds<Pixels> = list.viewport_bounds();
    let p = point(p.x, p.y.clamp(view.top(), view.bottom() - px(1.)));
    if sel.borrow_mut().drag_at(p) {
        window.refresh();
    }
}

/// `LIBNEVIS_SELECT_DEMO`: from "Hello" in the first message to the second's first line's end.
fn demo_selection() -> Selection<Key> {
    let start = "1. ".len();
    Selection { anchor: Pos { seg: (0, 0), byte: start }, head: Pos { seg: (1, 0), byte: usize::MAX } }
}

fn main() {
    let app_id = std::env::var("LIBNEVIS_SELECT_APP_ID").unwrap_or_else(|_| "dev.shirvani.NevisSelect".into());
    let demo = std::env::var_os("LIBNEVIS_SELECT_DEMO").is_some();
    gpui_platform::application().run(move |cx: &mut App| {
        libnevis::fonts::load(cx);
        cx.bind_keys([gpui::KeyBinding::new("ctrl-c", Copy, Some("SelectExample"))]);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(560.), px(520.)), cx);
        let options =
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), app_id: Some(app_id), ..Default::default() };
        let window = match cx.open_window(options, |window, cx| {
            let demo = cx.new(Demo::new);
            let focus = demo.read(cx).focus.clone();
            window.focus(&focus, cx);
            demo
        }) {
            Ok(window) => window,
            Err(err) => {
                eprintln!("select: no window: {err}");
                cx.quit();
                return;
            }
        };
        if !demo {
            return;
        }
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let done = window.update(cx, |demo, window, cx| {
                demo.sel.borrow_mut().set_selection(Some(demo_selection()));
                demo.copy(&Copy, window, cx);
                window.refresh();
            });
            if let Err(err) = done {
                eprintln!("select: {err}");
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_cut_out_of_the_runs() {
        let text = "docs at https://zed.dev; more";
        let (runs, links) = styled(text);
        assert_eq!(links, vec![(8..23, "https://zed.dev".to_owned())]);
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), text.len());
        assert!(runs.iter().any(|r| r.underline.is_some() && r.len == 15));
    }
}
