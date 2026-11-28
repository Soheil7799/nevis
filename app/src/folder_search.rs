//! Searching the text of the notes in a folder (Ctrl+Shift+F), as GTK nevis's `search.rs`: the
//! search runs in the background once the typing pauses (`nevis_core::search`), a newer one
//! stopping the one still running; each hit shows its file, line and the text around it.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    ScrollHandle, SharedString, Subscription, Task, Window, div,
    prelude::*, px,
};
use nevis_core::listing;
use nevis_core::search::{self, Found};

use crate::bidi;
use crate::input::{Input, InputEvent};
use crate::finder::{self, Choose, ChooseInNewTab, Dismiss, Down, Up};
use crate::quick_open::name_and_folder;
use crate::theme::{Theme, hsla};

/// What the window is asked to do.
pub enum Event {
    /// Open `path` with `in_line` (bytes) of `line` selected, in a tab of its own when `new_tab`.
    Open { path: PathBuf, line: usize, in_line: Range<usize>, new_tab: bool },
    Closed,
}

pub struct FolderSearch {
    field: Entity<Input>,
    root: PathBuf,
    /// The files under the root, listed by the first search after the popup opens.
    files: Option<Arc<Vec<String>>>,
    found: Vec<Found>,
    /// The search stopped before the end.
    more: bool,
    selected: usize,
    /// Counts searches; one still running stops once a newer one starts.
    searches: Arc<AtomicUsize>,
    /// Which search the list shows.
    shown: usize,
    /// Enter came before the results: open the first one when they are in.
    open_when_found: Option<bool>,
    /// The search waiting for the typing to pause, or running.
    pending: Option<Task<()>>,
    scroll: ScrollHandle,
    _typed: Subscription,
}

impl EventEmitter<Event> for FolderSearch {}

impl FolderSearch {
    /// The search through the notes under `root` for `query`, its field focused.
    pub fn new(root: PathBuf, query: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            let mut field = Input::new(cx).label("Search in folder").placeholder("Search in folder").style(crate::theme::style(cx));
            field.set_text(query, cx);
            field.select_all(cx);
            field
        });
        let typed = cx.subscribe(&field, |this, _, event: &InputEvent, cx| {
            if *event == InputEvent::Changed {
                this.schedule(cx);
            }
        });
        window.focus(&field.focus_handle(cx), cx);
        let mut search = FolderSearch {
            field,
            root,
            files: None,
            found: Vec::new(),
            more: false,
            selected: 0,
            searches: Arc::new(AtomicUsize::new(0)),
            shown: 0,
            open_when_found: None,
            pending: None,
            scroll: ScrollHandle::new(),
            _typed: typed,
        };
        search.run(cx);
        search
    }

    /// Puts `text` in the field (a tag clicked), searching for it.
    pub fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |f, cx| {
            f.set_text(text, cx);
            f.select_all(cx);
        });
        window.focus(&self.field.focus_handle(cx), cx);
        self.run(cx);
    }

    /// Searches once the typing pauses.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.searches.fetch_add(1, Ordering::SeqCst);
        self.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            this.update(cx, |s, cx| s.run(cx)).ok();
        }));
    }

    /// Searches the files in the background; the list fills in when that's done.
    fn run(&mut self, cx: &mut Context<Self>) {
        let query = self.field.read(cx).text().to_owned();
        let this = self.searches.fetch_add(1, Ordering::SeqCst) + 1;
        if query.trim().is_empty() {
            self.pending = None;
            return self.fill(this, Vec::new(), false, cx);
        }
        let (root, files, searches) = (self.root.clone(), self.files.clone(), self.searches.clone());
        self.pending = Some(cx.spawn(async move |view, cx| {
            let searched = cx
                .background_spawn(async move {
                    let files = files.unwrap_or_else(|| Arc::new(listing::files_under(&root)));
                    let stale = || searches.load(Ordering::SeqCst) != this;
                    let (found, more) = search::run(&root, &files, &query, &stale)?;
                    Some((files, found, more))
                })
                .await;
            let Some((files, found, more)) = searched else { return };
            view.update(cx, |s, cx| {
                s.files = Some(files);
                if s.searches.load(Ordering::SeqCst) == this {
                    s.fill(this, found, more, cx);
                }
            })
            .ok();
        }));
    }

    /// Lists what search number `this` found; `more` when it stopped before the end.
    fn fill(&mut self, this: usize, found: Vec<Found>, more: bool, cx: &mut Context<Self>) {
        self.found = found;
        self.more = more;
        self.selected = 0;
        self.shown = this;
        self.scroll.scroll_to_item(0);
        if let Some(new_tab) = self.open_when_found.take() {
            self.choose(0, new_tab, cx);
        }
        cx.notify();
    }

    /// Enter: opens the chosen hit, or the first one once the search is done.
    fn accept(&mut self, new_tab: bool, cx: &mut Context<Self>) {
        if self.shown == self.searches.load(Ordering::SeqCst) {
            self.choose(self.selected, new_tab, cx);
        } else {
            if self.pending.is_none() {
                self.run(cx);
            }
            self.open_when_found = Some(new_tab);
        }
    }

    fn choose(&mut self, ix: usize, new_tab: bool, cx: &mut Context<Self>) {
        if let Some((path, hit)) = self.found.get(ix) {
            let path = self.root.join(path);
            cx.emit(Event::Open { path, line: hit.line, in_line: hit.in_line.clone(), new_tab });
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.selected = finder::step(self.selected, self.found.len(), by);
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn status(&self) -> String {
        match (self.found.len(), self.more) {
            (0, _) => "No matches".to_owned(),
            (count, true) => format!("The first {count} matching lines"),
            (1, false) => "1 matching line".to_owned(),
            (count, false) => format!("{count} matching lines"),
        }
    }
}

impl Focusable for FolderSearch {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for FolderSearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = finder::muted(cx);
        let c = &cx.global::<Theme>().colors;
        let (accent, text) = (hsla(c.accent), hsla(c.text));
        let rows: Vec<AnyElement> = self
            .found
            .iter()
            .enumerate()
            .map(|(ix, (path, hit))| {
                let (name, folder) = name_and_folder(path);
                let place = if folder.is_empty() { String::new() } else { format!("{folder}/  ") };
                let place = format!("{place}· line {}", hit.line + 1);
                let spoken = SharedString::from(format!("{}, {name}, line {}", hit.snippet, hit.line + 1));
                // A background only, so Persian letters still join across the edges of the match.
                let mark = Some((hit.matched.clone(), accent.opacity(0.3)));
                let snippet = finder::text(hit.snippet.clone(), text, mark, cx);
                let rtl = bidi::first_strong_rtl(&hit.snippet);
                let this = cx.entity().downgrade();
                finder::row(("hit", ix), ix == self.selected, spoken, move |e, _, cx| {
                    let new_tab = e.modifiers().control;
                    this.update(cx, |s, cx| s.choose(ix, new_tab, cx)).ok();
                }, cx)
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .text_size(px(12.5))
                        .child(div().truncate().child(finder::text(name.to_owned(), text, None, cx)))
                        .child(div().flex_none().text_color(muted).child(place)),
                )
                // shortcut: a right-to-left snippet wraps (GPUI's truncation lays it out left to
                // right) and its match isn't tinted (GPUI paints run backgrounds in byte order);
                // draw them as the editor does if that matters.
                .child(div().w_full().when(!rtl, |d| d.truncate()).when(rtl, |d| d.text_right()).child(snippet))
                .into_any_element()
            })
            .collect();
        let typed = !self.field.read(cx).text().trim().is_empty();
        let mut body = Vec::new();
        if typed && self.shown == self.searches.load(Ordering::SeqCst) {
            let status = self.status();
            body.push(
                div()
                    .id("search-status")
                    .role(gpui::Role::Status)
                    .aria_label(SharedString::from(status.clone()))
                    .px(px(4.))
                    .text_size(px(12.5))
                    .text_color(muted)
                    .child(status)
                    .into_any_element(),
            );
        }
        if !rows.is_empty() {
            body.push(
                div()
                    .id("search-list")
                    .role(gpui::Role::ListBox)
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows)
                    .into_any_element(),
            );
        }
        let this = cx.entity().downgrade();
        let card = finder::card(
            "Search in the folder",
            680.,
            self.field.clone().into_any_element(),
            body,
            move |_, cx| {
                this.update(cx, |_, cx| cx.emit(Event::Closed)).ok();
            },
            cx,
        );
        div()
            .absolute()
            .inset_0()
            .on_action(cx.listener(|s, _: &Up, _, cx| s.step(-1, cx)))
            .on_action(cx.listener(|s, _: &Down, _, cx| s.step(1, cx)))
            .on_action(cx.listener(|s, _: &Choose, _, cx| s.accept(false, cx)))
            .on_action(cx.listener(|s, _: &ChooseInNewTab, _, cx| s.accept(true, cx)))
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(Event::Closed)))
            .child(card)
    }
}
