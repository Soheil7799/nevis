//! Searching the text of the notes in a folder (Ctrl+Shift+F).

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gtk::{gio, glib, pango, prelude::*};

use nevis_core::search::{self, Found, Hit};

use crate::switcher::{files_under, row_markup};
use crate::{devhooks, popup, theme};

/// The popup searching the text of every note under a folder.
pub struct Search {
    pub widget: gtk::Box,
    entry: gtk::Entry,
    status: gtk::Label,
    scroller: gtk::ScrolledWindow,
    list: gtk::ListBox,
    root: RefCell<Option<gio::File>>,
    /// The files under the root, listed by the first search after the popup opens.
    files: RefCell<Option<Arc<Vec<String>>>>,
    /// What the list shows, in order.
    found: RefCell<Vec<Found>>,
    /// Counts searches; one still running stops once a newer one starts.
    searches: Arc<AtomicUsize>,
    /// Which search the list shows.
    shown: Cell<usize>,
    /// Enter came before the results: open the first one when they are in.
    open_when_found: Cell<bool>,
    /// The search waiting for the typing to pause.
    pending: RefCell<Option<glib::SourceId>>,
    pick: Box<dyn Fn(gio::File, usize, Range<usize>)>,
}

impl Search {
    /// `pick` is called with the file, line and place on the line of the hit the user chose.
    pub fn new(pick: impl Fn(gio::File, usize, Range<usize>) + 'static) -> Rc<Self> {
        let entry = gtk::Entry::builder().placeholder_text("Search in folder").build();
        let status = gtk::Label::builder().xalign(0.0).css_classes(["nevis-search-status"]).visible(false).build();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).build();
        list.add_css_class("nevis-switcher-list");
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(480)
            .child(&list)
            .visible(false)
            .build();
        let (widget, card) = popup::card(680);
        card.append(&entry);
        card.append(&status);
        card.append(&scroller);
        popup::browse_with_arrows(&widget, &list, &entry);

        let search = Rc::new(Self {
            widget,
            entry,
            status,
            scroller,
            list,
            root: RefCell::new(None),
            files: RefCell::new(None),
            found: RefCell::new(Vec::new()),
            searches: Arc::new(AtomicUsize::new(0)),
            shown: Cell::new(0),
            open_when_found: Cell::new(false),
            pending: RefCell::new(None),
            pick: Box::new(pick),
        });
        let weak = Rc::downgrade(&search);
        search.entry.connect_changed(move |_| {
            if let Some(search) = weak.upgrade() {
                search.schedule();
            }
        });
        let weak = Rc::downgrade(&search);
        search.entry.connect_activate(move |_| {
            if let Some(search) = weak.upgrade() {
                search.accept();
            }
        });
        let weak = Rc::downgrade(&search);
        search.list.connect_row_activated(move |list, row| {
            list.select_row(Some(row));
            if let Some(search) = weak.upgrade() {
                search.choose_selected();
            }
        });
        search
    }

    pub fn is_open(&self) -> bool {
        self.widget.is_visible()
    }

    /// Opens the search on the notes under `root`, searching again for what was typed last.
    pub fn show(self: &Rc<Self>, root: &gio::File) {
        if self.root.borrow().as_ref().is_none_or(|r| !r.equal(root)) {
            *self.root.borrow_mut() = Some(root.clone());
            self.fill(self.searches.load(Ordering::SeqCst), Vec::new(), false);
        }
        // Notes may have come and gone since the last time.
        self.files.borrow_mut().take();
        self.widget.set_visible(true);
        self.entry.grab_focus();
        self.run();
    }

    pub fn hide(&self) {
        self.widget.set_visible(false);
    }

    /// Puts `text` in the field (searching for it once shown).
    pub fn set_query(self: &Rc<Self>, text: &str) {
        self.entry.set_text(text);
    }

    /// Searches once the typing pauses.
    fn schedule(self: &Rc<Self>) {
        if let Some(waiting) = self.pending.take() {
            waiting.remove();
        }
        let weak = Rc::downgrade(self);
        let waiting = glib::timeout_add_local_once(Duration::from_millis(120), move || {
            if let Some(search) = weak.upgrade() {
                search.pending.take();
                search.run();
            }
        });
        *self.pending.borrow_mut() = Some(waiting);
    }

    /// Searches the files in the background; the list fills in when that's done.
    fn run(self: &Rc<Self>) {
        let query = self.entry.text().to_string();
        let this = self.searches.fetch_add(1, Ordering::SeqCst) + 1;
        let root = self.root.borrow().as_ref().and_then(|root| root.path());
        let (Some(root), false) = (root, query.trim().is_empty()) else {
            self.fill(this, Vec::new(), false);
            return;
        };
        let (files, searches) = (self.files.borrow().clone(), self.searches.clone());
        devhooks::lap("search started");
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let searched = gio::spawn_blocking(move || {
                let files = files.unwrap_or_else(|| Arc::new(files_under(&root)));
                let stale = || searches.load(Ordering::SeqCst) != this;
                let (found, more) = search::run(&root, &files, &query, &stale)?;
                Some((files, found, more))
            });
            let Ok(Some((files, found, more))) = searched.await else { return };
            let Some(search) = weak.upgrade() else { return };
            *search.files.borrow_mut() = Some(files);
            if search.searches.load(Ordering::SeqCst) == this {
                devhooks::lap("search done");
                search.fill(this, found, more);
            }
        });
    }

    /// Lists what search number `this` found; `more` when it stopped before the end.
    fn fill(&self, this: usize, found: Vec<Found>, more: bool) {
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        for (path, hit) in &found {
            let place = gtk::Label::builder()
                .use_markup(true)
                .label(format!("{}  <span alpha=\"55%\">· line {}</span>", row_markup(path), hit.line + 1))
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::Middle)
                .css_classes(["nevis-search-place"])
                .build();
            // Right-to-left lines (Persian, Arabic, Hebrew) sit on the right.
            let rtl = pango::find_base_dir(&hit.snippet) == pango::Direction::Rtl;
            let snippet = gtk::Label::builder()
                .use_markup(true)
                .label(snippet_markup(hit))
                .xalign(if rtl { 1.0 } else { 0.0 })
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
            row.append(&place);
            row.append(&snippet);
            self.list.append(&row);
        }
        let typed = !self.entry.text().trim().is_empty();
        self.status.set_text(&match (found.len(), more) {
            (0, _) => "No matches".to_owned(),
            (count, true) => format!("The first {count} matching lines"),
            (1, false) => "1 matching line".to_owned(),
            (count, false) => format!("{count} matching lines"),
        });
        self.status.set_visible(typed);
        self.scroller.set_visible(!found.is_empty());
        self.list.select_row(self.list.row_at_index(0).as_ref());
        self.scroller.vadjustment().set_value(0.0);
        *self.found.borrow_mut() = found;
        self.shown.set(this);
        // Unless the popup was closed meanwhile.
        if self.open_when_found.replace(false) && self.is_open() {
            self.choose_selected();
        }
    }

    /// Enter in the field: opens the chosen hit, or the first one once the search is done.
    fn accept(self: &Rc<Self>) {
        if let Some(waiting) = self.pending.take() {
            waiting.remove();
            self.run();
        }
        if self.shown.get() == self.searches.load(Ordering::SeqCst) {
            self.choose_selected();
        } else {
            self.open_when_found.set(true);
        }
    }

    fn choose_selected(&self) {
        let Some(row) = self.list.selected_row() else { return };
        let chosen = self.found.borrow().get(row.index() as usize).map(|(path, hit)| (path.clone(), hit.line, hit.in_line.clone()));
        let root = self.root.borrow().clone();
        if let (Some((path, line, in_line)), Some(root)) = (chosen, root) {
            self.hide();
            (self.pick)(root.resolve_relative_path(path), line, in_line);
        }
    }
}

/// The snippet, with the match marked.
fn snippet_markup(hit: &Hit) -> String {
    let (text, Range { start, end }) = (&hit.snippet, hit.matched.clone());
    let escape = |text: &str| glib::markup_escape_text(text).to_string();
    // A background only, so Persian letters still join across the edges of the match.
    format!(
        "{}<span background=\"{}\" bgalpha=\"30%\">{}</span>{}",
        escape(&text[..start]),
        theme::colors().accent.to_hex(),
        escape(&text[start..end]),
        escape(&text[end..]),
    )
}
