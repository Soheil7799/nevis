//! The quick switcher (Ctrl+P): find a file in the folder by typing a few of its letters; the
//! vault's headings and tags too, once something is typed (`#` first for tags).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::{gio, glib, prelude::*};

use crate::{listing, popup, vault};
pub use nevis_core::fuzzy::rank;

/// Most results shown at once.
const SHOWN: usize = 50;
/// Files listed at most, so a huge folder can't stall the switcher.
const MAX_FILES: usize = 20_000;

/// The switcher popup, drawn over the window.
pub struct Switcher {
    pub widget: gtk::Box,
    entry: gtk::Entry,
    list: gtk::ListBox,
    root: RefCell<Option<gio::File>>,
    /// Files under the root, relative to it.
    paths: RefCell<Vec<String>>,
    /// What the list shows, in order.
    shown: RefCell<Vec<Found>>,
    /// The vault the folder is in, and its notes' headings and tags (read in the background).
    vault: RefCell<Option<PathBuf>>,
    index: RefCell<Option<Rc<Vec<vault::Note>>>>,
    pick: Box<dyn Fn(gio::File, Option<String>)>,
    tag: Box<dyn Fn(String)>,
}

/// A row: a file (in `paths`), a heading of a note (its path in the vault, its text), or a tag.
enum Found {
    File(usize),
    Heading(String, String),
    Tag(String),
    /// A note (its path) by one of its aliases.
    Alias(String, String),
}

impl Switcher {
    /// `pick` is called with the file the user chose (and the heading in it, if one was);
    /// `tag` with a tag chosen, to search for.
    pub fn new(pick: impl Fn(gio::File, Option<String>) + 'static, tag: impl Fn(String) + 'static) -> Rc<Self> {
        let entry = gtk::Entry::builder().placeholder_text("Go to file").build();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).build();
        list.add_css_class("nevis-switcher-list");
        let (widget, card) = popup::card(560);
        card.append(&entry);
        card.append(&list);
        popup::browse_with_arrows(&widget, &list, &entry);

        let switcher = Rc::new(Self {
            widget,
            entry,
            list,
            root: RefCell::new(None),
            paths: RefCell::new(Vec::new()),
            shown: RefCell::new(Vec::new()),
            vault: RefCell::new(None),
            index: RefCell::new(None),
            pick: Box::new(pick),
            tag: Box::new(tag),
        });

        let weak = Rc::downgrade(&switcher);
        switcher.entry.connect_changed(move |_| {
            if let Some(s) = weak.upgrade() {
                s.refresh();
            }
        });
        let weak = Rc::downgrade(&switcher);
        switcher.entry.connect_activate(move |_| {
            if let Some(s) = weak.upgrade() {
                s.choose_selected();
            }
        });
        let weak = Rc::downgrade(&switcher);
        switcher.list.connect_row_activated(move |_, row| {
            if let Some(s) = weak.upgrade() {
                s.list.select_row(Some(row));
                s.choose_selected();
            }
        });
        switcher
    }

    pub fn is_open(&self) -> bool {
        self.widget.is_visible()
    }

    /// Opens the switcher on the files under `root`.
    pub fn show(self: &Rc<Self>, root: &gio::File) {
        let fresh = self.root.borrow().as_ref().is_none_or(|r| !r.equal(root));
        *self.root.borrow_mut() = Some(root.clone());
        if fresh {
            self.paths.borrow_mut().clear();
        }
        self.entry.set_text("");
        self.widget.set_visible(true);
        self.entry.grab_focus();
        self.refresh();
        // List the files in the background; the list fills in when that's done. The vault's
        // headings and tags too.
        let Some(dir) = root.path() else { return };
        let vault_root = vault::root_of(&dir, Some(&dir));
        let weak = Rc::downgrade(self);
        *self.index.borrow_mut() = vault::index(&vault_root, move |notes| {
            if let Some(s) = weak.upgrade() {
                *s.index.borrow_mut() = Some(notes);
                s.refresh();
            }
        });
        *self.vault.borrow_mut() = Some(vault_root);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(paths) = gio::spawn_blocking(move || files_under(&dir)).await else { return };
            if let Some(s) = weak.upgrade() {
                *s.paths.borrow_mut() = paths;
                s.refresh();
            }
        });
    }

    pub fn hide(&self) {
        self.widget.set_visible(false);
    }

    fn refresh(&self) {
        let query = self.entry.text().to_string();
        let paths = self.paths.borrow();
        let mut shown: Vec<Found> = Vec::new();
        // Tags first when the query starts with "#"; files then, and headings once typing.
        let tagging = query.strip_prefix('#');
        let index = self.index.borrow();
        let tags = || {
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for note in index.iter().flat_map(|notes| notes.iter()) {
                for tag in &note.tags {
                    *counts.entry(tag.as_str()).or_default() += 1;
                }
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
        shown.extend(rank(&query, &paths).into_iter().take(files).map(Found::File));
        if !query.is_empty() && tagging.is_none() {
            let headings: Vec<(&str, &str)> = index
                .iter()
                .flat_map(|notes| notes.iter())
                .flat_map(|note| note.headings.iter().map(|heading| (note.path.as_str(), heading.as_str())))
                .collect();
            let texts: Vec<String> = headings.iter().map(|(_, heading)| heading.to_string()).collect();
            shown.extend(rank(&query, &texts).into_iter().take(15).map(|i| Found::Heading(headings[i].0.to_owned(), headings[i].1.to_owned())));
            let aliases: Vec<(&str, &str)> = index
                .iter()
                .flat_map(|notes| notes.iter())
                .flat_map(|note| note.aliases.iter().map(|alias| (note.path.as_str(), alias.as_str())))
                .collect();
            let words: Vec<String> = aliases.iter().map(|(_, alias)| alias.to_string()).collect();
            shown.extend(rank(&query, &words).into_iter().take(10).map(|i| Found::Alias(aliases[i].0.to_owned(), aliases[i].1.to_owned())));
            let tags = tags();
            shown.extend(rank(&query, &tags).into_iter().take(5).map(|i| Found::Tag(format!("#{}", tags[i]))));
        }
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        for found in &shown {
            let markup = match found {
                Found::File(index) => row_markup(&paths[*index]),
                Found::Heading(path, heading) => {
                    let note = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".md");
                    format!(
                        "<span alpha=\"55%\">#</span> {}  <span alpha=\"55%\">{}</span>",
                        glib::markup_escape_text(heading),
                        glib::markup_escape_text(note)
                    )
                }
                Found::Tag(tag) => glib::markup_escape_text(tag).to_string(),
                Found::Alias(path, alias) => {
                    let note = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".md");
                    format!("{}  <span alpha=\"55%\">\u{2192} {}</span>", glib::markup_escape_text(alias), glib::markup_escape_text(note))
                }
            };
            let label = gtk::Label::builder()
                .use_markup(true)
                .label(markup)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .build();
            self.list.append(&label);
        }
        self.list.set_visible(!shown.is_empty());
        self.list.select_row(self.list.row_at_index(0).as_ref());
        drop((paths, index));
        *self.shown.borrow_mut() = shown;
    }

    fn choose_selected(&self) {
        let Some(row) = self.list.selected_row() else { return };
        let chosen = match self.shown.borrow().get(row.index() as usize) {
            Some(Found::File(index)) => {
                let path = self.paths.borrow()[*index].clone();
                self.root.borrow().as_ref().map(|root| (root.resolve_relative_path(path), None))
            }
            Some(Found::Heading(path, heading)) => {
                self.vault.borrow().as_ref().map(|vault| (gio::File::for_path(vault.join(path)), Some(heading.clone())))
            }
            Some(Found::Alias(path, _)) => self.vault.borrow().as_ref().map(|vault| (gio::File::for_path(vault.join(path)), None)),
            Some(Found::Tag(tag)) => {
                let tag = tag.clone();
                self.hide();
                return (self.tag)(tag);
            }
            None => None,
        };
        if let Some((file, heading)) = chosen {
            self.hide();
            (self.pick)(file, heading);
        }
    }
}

/// "name  folder/", the folder dimmed; ".md" left out like in the sidebar.
pub fn row_markup(path: &str) -> String {
    let (folder, name) = path.rsplit_once('/').map_or(("", path), |(f, n)| (f, n));
    let name = name.strip_suffix(".md").unwrap_or(name);
    let mut markup = glib::markup_escape_text(name).to_string();
    if !folder.is_empty() {
        markup.push_str(&format!("  <span alpha=\"55%\">{}/</span>", glib::markup_escape_text(folder)));
    }
    markup
}

/// Text files under `root` (paths relative to it), skipping hidden folders and not following
/// links to folders, in folder order.
pub fn files_under(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if !listing::shown(&name, is_dir, false) {
                continue;
            }
            if is_dir {
                folders.push(entry.path());
            } else if let Ok(relative) = entry.path().strip_prefix(root) {
                files.push(relative.to_string_lossy().into_owned());
                if files.len() >= MAX_FILES {
                    return files;
                }
            }
        }
    }
    files.sort_by(|a, b| listing::order((a, false), (b, false)));
    files
}
