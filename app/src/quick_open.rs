//! Quick open (Ctrl+P), as GTK nevis's `switcher.rs`: find a file in the folder by typing a few
//! of its letters; the vault's headings, aliases and tags too once something is typed (`#`
//! first for tags). The files and the vault's notes are read in the background.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    ScrollHandle, SharedString, Subscription, Task, Window, div, prelude::*, px,
};
use nevis_core::vault::{self, Note};
use nevis_core::{fuzzy::rank, listing};

use crate::input::{Input, InputEvent};
use crate::finder::{self, Choose, ChooseInNewTab, Dismiss, Down, Up};

/// Most files listed with nothing typed.
const SHOWN: usize = 50;

/// What the window is asked to do.
pub enum Event {
    /// Open `path` (at `heading`), in a tab of its own when `new_tab`.
    Open { path: PathBuf, heading: Option<String>, new_tab: bool },
    /// Search the folder for this tag.
    Tag(String),
    /// Closed without picking anything.
    Closed,
}

/// A row: a file (in `paths`), a heading of a note (its path in the vault, its text), a tag, or
/// a note (its path) by one of its aliases.
#[derive(Debug, PartialEq)]
pub enum Found {
    File(usize),
    Heading(String, String),
    Tag(String),
    Alias(String, String),
}

/// The rows for `query` among the folder's `paths` and the vault's `notes`, as GTK nevis lists
/// them: tags first when the query starts with "#", then files, then headings, aliases and tags.
pub fn found(query: &str, paths: &[String], notes: &[Note]) -> Vec<Found> {
    let mut shown = Vec::new();
    let tagging = query.strip_prefix('#');
    let tags = || {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for tag in notes.iter().flat_map(|note| &note.tags) {
            *counts.entry(tag.as_str()).or_default() += 1;
        }
        let mut tags: Vec<(&str, usize)> = counts.into_iter().collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        tags.into_iter().map(|(tag, _)| tag.trim_start_matches('#').to_owned()).collect::<Vec<_>>()
    };
    if let Some(tag) = tagging {
        let tags = tags();
        shown.extend(rank(tag, &tags).into_iter().take(SHOWN).map(|i| Found::Tag(format!("#{}", tags[i]))));
    }
    let files = if query.is_empty() { SHOWN } else { 30 };
    shown.extend(rank(query, paths).into_iter().take(files).map(Found::File));
    if !query.is_empty() && tagging.is_none() {
        let headings: Vec<(&str, &str)> = notes
            .iter()
            .flat_map(|note| note.headings.iter().map(|heading| (note.path.as_str(), heading.as_str())))
            .collect();
        let texts: Vec<String> = headings.iter().map(|(_, heading)| heading.to_string()).collect();
        shown.extend(
            rank(query, &texts)
                .into_iter()
                .take(15)
                .map(|i| Found::Heading(headings[i].0.to_owned(), headings[i].1.to_owned())),
        );
        let aliases: Vec<(&str, &str)> = notes
            .iter()
            .flat_map(|note| note.aliases.iter().map(|alias| (note.path.as_str(), alias.as_str())))
            .collect();
        let words: Vec<String> = aliases.iter().map(|(_, alias)| alias.to_string()).collect();
        shown.extend(
            rank(query, &words)
                .into_iter()
                .take(10)
                .map(|i| Found::Alias(aliases[i].0.to_owned(), aliases[i].1.to_owned())),
        );
        let tags = tags();
        shown.extend(rank(query, &tags).into_iter().take(5).map(|i| Found::Tag(format!("#{}", tags[i]))));
    }
    shown
}

/// "name" and "folder/" of a path in the folder, ".md" left out as in the sidebar.
pub fn name_and_folder(path: &str) -> (&str, &str) {
    let (folder, name) = path.rsplit_once('/').map_or(("", path), |(f, n)| (f, n));
    (name.strip_suffix(".md").unwrap_or(name), folder)
}

fn note_name(path: &str) -> &str {
    name_and_folder(path).0
}

pub struct QuickOpen {
    field: Entity<Input>,
    root: PathBuf,
    vault: PathBuf,
    /// Files under the root, relative to it.
    paths: Vec<String>,
    /// The vault's notes with their headings, tags and aliases.
    notes: Vec<Note>,
    shown: Vec<Found>,
    selected: usize,
    scroll: ScrollHandle,
    _typed: Subscription,
    _reading: Task<()>,
}

impl EventEmitter<Event> for QuickOpen {}

impl QuickOpen {
    /// The switcher on the files under `root`, its field focused.
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| Input::new(cx).label("Go to file").placeholder("Go to file").style(crate::theme::style(cx)));
        let typed = cx.subscribe(&field, |this, _, event: &InputEvent, cx| {
            if *event == InputEvent::Changed {
                this.refresh(cx);
            }
        });
        window.focus(&field.focus_handle(cx), cx);
        let vault = vault::root_of(&root, Some(&root));
        let (dir, vault_root) = (root.clone(), vault.clone());
        let reading = cx.spawn(async move |this, cx| {
            let paths = cx.background_spawn(async move { listing::files_under(&dir) }).await;
            if this.update(cx, |q, cx| {
                q.paths = paths;
                q.refresh(cx);
            }).is_err() {
                return;
            }
            let notes = cx
                .background_spawn(async move {
                    let notes: Vec<String> = vault::files_in(&vault_root).into_iter().filter(|p| listing::is_note(p)).collect();
                    vault::read_notes(&vault_root, &notes)
                })
                .await;
            this.update(cx, |q, cx| {
                q.notes = notes;
                q.refresh(cx);
            })
            .ok();
        });
        QuickOpen {
            field,
            root,
            vault,
            paths: Vec::new(),
            notes: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            _typed: typed,
            _reading: reading,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.field.read(cx).text().to_owned();
        self.shown = found(&query, &self.paths, &self.notes);
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.selected = finder::step(self.selected, self.shown.len(), by);
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn choose(&mut self, ix: usize, new_tab: bool, cx: &mut Context<Self>) {
        let event = match self.shown.get(ix) {
            Some(Found::File(i)) => Event::Open { path: self.root.join(&self.paths[*i]), heading: None, new_tab },
            Some(Found::Heading(path, heading)) => {
                Event::Open { path: self.vault.join(path), heading: Some(heading.clone()), new_tab }
            }
            Some(Found::Alias(path, _)) => Event::Open { path: self.vault.join(path), heading: None, new_tab },
            Some(Found::Tag(tag)) => Event::Tag(tag.clone()),
            None => return,
        };
        cx.emit(event);
    }

    /// A row's text: what it is, and where, dimmed.
    fn label(&self, found: &Found) -> (String, Option<String>) {
        match found {
            Found::File(i) => {
                let (name, folder) = name_and_folder(&self.paths[*i]);
                (name.to_owned(), (!folder.is_empty()).then(|| format!("{folder}/")))
            }
            Found::Heading(path, heading) => (format!("# {heading}"), Some(note_name(path).to_owned())),
            Found::Tag(tag) => (tag.clone(), None),
            Found::Alias(path, alias) => (alias.clone(), Some(format!("\u{2192} {}", note_name(path)))),
        }
    }
}

impl Focusable for QuickOpen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for QuickOpen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = finder::muted(cx);
        let text = crate::theme::hsla(cx.global::<crate::theme::Theme>().colors.text);
        let rows: Vec<AnyElement> = self
            .shown
            .iter()
            .enumerate()
            .map(|(ix, found)| {
                let (what, place) = self.label(found);
                let spoken = SharedString::from(match &place {
                    Some(place) => format!("{what}, {place}"),
                    None => what.clone(),
                });
                let this = cx.entity().downgrade();
                finder::row(("found", ix), ix == self.selected, spoken, move |e, _, cx| {
                    let new_tab = e.modifiers().control;
                    this.update(cx, |q, cx| q.choose(ix, new_tab, cx)).ok();
                }, cx)
                .flex()
                .gap(px(10.))
                .child(div().truncate().child(finder::text(what, text, None, cx)))
                .children(place.map(|place| div().flex_none().truncate().child(finder::text(place, muted, None, cx))))
                .into_any_element()
            })
            .collect();
        let list = div()
            .id("quick-open-list")
            .role(gpui::Role::ListBox)
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows)
            .into_any_element();
        let this = cx.entity().downgrade();
        let card = finder::card(
            "Go to a file, heading or tag",
            560.,
            self.field.clone().into_any_element(),
            if self.shown.is_empty() { Vec::new() } else { vec![list] },
            move |_, cx| {
                this.update(cx, |_, cx| cx.emit(Event::Closed)).ok();
            },
            cx,
        );
        div()
            .absolute()
            .inset_0()
            .on_action(cx.listener(|q, _: &Up, _, cx| q.step(-1, cx)))
            .on_action(cx.listener(|q, _: &Down, _, cx| q.step(1, cx)))
            .on_action(cx.listener(|q, _: &Choose, _, cx| q.choose(q.selected, false, cx)))
            .on_action(cx.listener(|q, _: &ChooseInNewTab, _, cx| q.choose(q.selected, true, cx)))
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(Event::Closed)))
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(path: &str, headings: &[&str], tags: &[&str], aliases: &[&str]) -> Note {
        let own = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        Note { path: path.into(), headings: own(headings), tags: own(tags), aliases: own(aliases) }
    }

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn nothing_typed_lists_the_files_only() {
        let notes = [note("a.md", &["Alpha"], &["#x"], &[])];
        assert_eq!(found("", &paths(&["a.md", "b.md"]), &notes), [Found::File(0), Found::File(1)]);
    }

    #[test]
    fn typing_finds_files_then_headings_aliases_and_tags() {
        let notes = [note("Trips/Plan.md", &["Sicily"], &["#sicily"], &["Sicily trip"])];
        let files = paths(&["Trips/Plan.md", "sicily.md"]);
        assert_eq!(
            found("sicily", &files, &notes),
            [
                Found::File(1),
                Found::Heading("Trips/Plan.md".into(), "Sicily".into()),
                Found::Alias("Trips/Plan.md".into(), "Sicily trip".into()),
                Found::Tag("#sicily".into()),
            ]
        );
    }

    #[test]
    fn a_hash_lists_tags_first_most_used_first() {
        let notes = [note("a.md", &[], &["#idea", "#ink"], &[]), note("b.md", &[], &["#ink"], &[])];
        assert_eq!(found("#i", &[], &notes), [Found::Tag("#ink".into()), Found::Tag("#idea".into())]);
    }

    #[test]
    fn persian_names_and_headings_are_found() {
        let notes = [note("یادداشت.md", &["سفر به شیراز"], &[], &[])];
        let files = paths(&["کتاب.md", "یادداشت.md"]);
        assert_eq!(found("یاد", &files, &notes), [Found::File(1)]);
        assert_eq!(found("شیراز", &files, &notes), [Found::Heading("یادداشت.md".into(), "سفر به شیراز".into())]);
    }

    #[test]
    fn rows_show_the_name_without_md_and_the_folder_apart() {
        assert_eq!(name_and_folder("Trips/2026/Plan.md"), ("Plan", "Trips/2026"));
        assert_eq!(name_and_folder("todo.txt"), ("todo.txt", ""));
    }
}
