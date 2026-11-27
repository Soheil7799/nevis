//! Spell checking (Settings → Writing → Check spelling), as GTK nevis's `src/spelling.rs` with
//! libspelling, here with `spellbook` (decision D1) and the system's Hunspell dictionaries
//! (`/usr/share/hunspell`, `/usr/share/myspell`; never bundled). Misspelled words get a wavy
//! underline in the theme's error colour.
//!
//! What is checked matches GTK nevis: in Markdown, everything except code, links' addresses
//! and written-out ones, front matter, HTML and #tags (`nevis_core::style::unspelled`); in code
//! files only comments and strings (GtkSourceView's `no-spell-check` class); plain text whole,
//! less written-out addresses. Arabic-script words (Persian) are skipped as in GTK nevis unless
//! a Persian dictionary (`fa*`) is installed; then they are checked with it, beside the
//! language picked for the rest. The language is the one last picked (kept in
//! `$XDG_CONFIG_HOME/nevis/spell-language`, the GTK app's file), else the system locale's.
//! Words added to the dictionary go to enchant's personal word list for that language
//! (`$XDG_CONFIG_HOME/enchant/<language>.dic`, where libspelling put them); ignored words last
//! until nevis quits.
//!
//! Checking runs off the UI thread, on the paragraphs in view and `MARGIN` around them; results
//! are kept by each paragraph's text and what of it is skipped, so an edit re-checks only its
//! own paragraph. Right after an edit the word at the caret isn't underlined until the caret
//! leaves it (libspelling's "not while typing").
//!
//! Right-click, or Shift+F10 / the Menu key at the caret, opens the note's menu, as GTK nevis's:
//! on a misspelled word its corrections, Add to Dictionary and Ignore first; then Cut, Copy,
//! Paste, Select All and Make Link, the window's file commands, and with spell checking on the
//! languages installed. A correction is one undo step.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::{
    AppContext, Context, KeyBinding, MouseButton, MouseDownEvent, Pixels, Point, Task,
    UnderlineStyle, Window, actions, anchored, deferred, div, point, prelude::*, px,
};
use spellbook::Dictionary;
use unicode_segmentation::UnicodeSegmentation;

use super::Editor;
use crate::syntax::Token;
use crate::theme::hsla;
use nevis_core::style;

actions!(
    spelling,
    [
        /// Turns spell checking on or off (Settings → Check spelling).
        ToggleSpellCheck,
        /// The note's menu at the caret: corrections for its word, editing and file commands.
        SpellMenu,
        SpellMenuUp,
        SpellMenuDown,
        SpellMenuPick,
        SpellMenuClose,
    ]
);

pub fn bind_keys(cx: &mut gpui::App) {
    let note = Some("Editor");
    // Bound after the editor's keys: in the open menu these win over the caret's moves.
    let menu = Some("SpellMenu");
    cx.bind_keys([
        KeyBinding::new("shift-f10", SpellMenu, note),
        KeyBinding::new("menu", SpellMenu, note),
        KeyBinding::new("up", SpellMenuUp, menu),
        KeyBinding::new("down", SpellMenuDown, menu),
        KeyBinding::new("enter", SpellMenuPick, menu),
        KeyBinding::new("escape", SpellMenuClose, menu),
    ]);
}

/// Paragraphs checked above and below the ones in view, so a short scroll finds them done.
const MARGIN: usize = 30;
/// Results kept; past this many they are dropped and the view's checked again.
/// shortcut: drop-all rather than least-recently-used; fine for notes, revisit if it shows.
const KEPT: usize = 20_000;
/// Corrections offered, as libspelling's menu.
const CORRECTIONS: usize = 8;

/// The dictionaries in use.
pub struct Dictionaries {
    /// The language picked (a dictionary's name, `en_US`), and every one installed.
    language: String,
    installed: Vec<String>,
    /// For words in other scripts than Arabic's (none when the language is Persian or Arabic).
    main: Option<Arc<Dictionary>>,
    /// For Arabic-script words, with its name (a Persian dictionary, if one is installed).
    arabic: Option<(String, Arc<Dictionary>)>,
}

impl Dictionaries {
    /// Whether `word` is spelled right (or not checked: no dictionary for its script).
    fn check(&self, word: &str, known: &HashSet<String>) -> bool {
        let dictionary = if is_arabic(word) {
            self.arabic.as_ref().map(|(_, d)| d)
        } else {
            self.main.as_ref()
        };
        dictionary.is_none_or(|d| d.check(word)) || known.contains(word)
    }

    /// The language `word` is checked in, for its personal word list.
    fn language_of(&self, word: &str) -> &str {
        match &self.arabic {
            Some((name, _)) if is_arabic(word) => name,
            _ => &self.language,
        }
    }
}

/// An open corrections menu.
struct Menu {
    /// Where it opens, in the window.
    at: Point<Pixels>,
    /// The misspelled word (bytes of the note) and its text, if the menu is for one.
    word: Option<(Range<usize>, String)>,
    /// `None` while being looked for.
    corrections: Option<Vec<String>>,
    /// The item the keyboard is on.
    chosen: usize,
    /// The text's version it opened on: any edit closes it.
    version: u64,
    _looking: Option<Task<()>>,
}

#[derive(Clone, PartialEq)]
enum Item {
    Correct(String),
    Add,
    Ignore,
    /// A command: its label, its action's name, and its group (a line between groups).
    Run(&'static str, &'static str, u8),
    Language(String),
}

impl Item {
    /// Items of one group are listed together, a line between groups.
    fn group(&self) -> u8 {
        match self {
            Item::Correct(_) => 0,
            Item::Add | Item::Ignore => 1,
            Item::Run(_, _, group) => *group,
            Item::Language(_) => 9,
        }
    }
}

/// The menu's commands, as GTK nevis's text menu and its extra items have them.
/// shortcut: Export, Print and the reading views join once nevis-gpui has them (#11, #19).
const COMMANDS: [(&str, &str, u8); 13] = [
    ("Cut", "editor::Cut", 2),
    ("Copy", "editor::Copy", 2),
    ("Paste", "editor::Paste", 2),
    ("Select All", "editor::SelectAll", 2),
    ("Make Link", "editor::MakeLink", 2),
    ("New Tab", "tabs::NewTab", 3),
    ("Open…", "tabs::Open", 3),
    ("Open Folder…", "tabs::OpenFolder", 3),
    ("Save", "editor::Save", 3),
    ("Save As…", "editor::SaveAs", 3),
    ("Find…", "find::Find", 4),
    ("Keyboard Shortcuts", "commands::ShowHelp", 5),
    ("About nevis", "commands::About", 5),
];

/// The commands the menu offers: Cut and Copy only with a selection, Make Link in Markdown.
/// shortcut: left out rather than shown greyed as GTK does.
fn commands(selected: bool, markdown: bool) -> impl Iterator<Item = Item> {
    COMMANDS
        .into_iter()
        .filter(move |(label, _, _)| match *label {
            "Cut" | "Copy" => selected,
            "Make Link" => markdown,
            _ => true,
        })
        .map(|(label, action, group)| Item::Run(label, action, group))
}

pub struct SpellState {
    pub on: bool,
    dictionaries: Option<Arc<Dictionaries>>,
    /// Words added to the dictionary, and ignored ones.
    known: Arc<HashSet<String>>,
    loading: Option<Task<()>>,
    /// Turned on by the user (not at startup): a missing dictionary is told.
    tell_missing: bool,
    /// No dictionary was found after the user turned it on: the message is due.
    missing: bool,
    /// Misspelled byte ranges by paragraph key (`key`), and the keys being checked.
    checked: HashMap<u64, Arc<[Range<usize>]>>,
    queued: HashSet<u64>,
    checking: Option<Task<()>>,
    /// What was drawn on each paragraph in view, kept while an edited one is checked again.
    last: HashMap<usize, Arc<[Range<usize>]>>,
    /// The caret after the last edit, while it stays there; the text's version seen.
    typing: Option<usize>,
    version: u64,
    menu: Option<Menu>,
}

impl SpellState {
    pub fn new() -> Self {
        SpellState {
            // shortcut: libnevis 03, nevis's settings file; the host is to pass `Options`.
            on: nevis_core::settings::get().spell_check,
            dictionaries: None,
            known: Arc::default(),
            loading: None,
            tell_missing: false,
            missing: false,
            checked: HashMap::new(),
            queued: HashSet::new(),
            checking: None,
            last: HashMap::new(),
            typing: None,
            version: 0,
            menu: None,
        }
    }

    /// Turned on or off from Settings (or another window): no menu left over.
    pub fn follow(&mut self, on: bool) {
        self.on = on;
        self.menu = None;
    }

    /// Forgets every result (the dictionaries or the known words changed).
    fn forget(&mut self) {
        self.checked.clear();
        self.queued.clear();
        self.last.clear();
        self.checking = None;
    }
}

impl Editor {
    /// What spell checking skips in paragraph `ix` (its text `text`), as sorted byte ranges;
    /// `None` until it can tell (the note's styling or the code's colours not there yet).
    fn spell_skip(&self, ix: usize, text: &str) -> Option<Vec<Range<usize>>> {
        let bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).chain([text.len()]).collect();
        let byte = |c: usize| bytes.get(c).copied().unwrap_or(text.len());
        let mut skip: Vec<Range<usize>> = style::written_addresses(text)
            .into_iter()
            .map(|r| byte(r.start)..byte(r.end))
            .collect();
        if self.markdown {
            let first = self.rope.line_to_char(ix);
            let chars = bytes.len() - 1;
            let kinds = self.styled.as_ref()?.kinds_in(&style::UNSPELLED, first..first + chars);
            skip.extend(kinds.into_iter().map(|r| byte(r.start - first)..byte(r.end - first)));
        } else if self.syntax.is_code() {
            // Only comments and strings are prose.
            let mut at = 0;
            let tokens = self.syntax.tokens(ix)?;
            for (i, &(len, token)) in tokens.iter().enumerate() {
                let end = if i + 1 == tokens.len() { text.len() } else { (at + len).min(text.len()) };
                if !matches!(token, Token::Comment | Token::String) && end > at {
                    skip.push(at..end);
                }
                at = end;
            }
            if tokens.is_empty() {
                skip.push(0..text.len());
            }
        }
        skip.sort_by_key(|r| r.start);
        Some(skip)
    }

    /// The misspelled words to underline in paragraph `ix` (source bytes), from the last check.
    fn misspelled_in(&self, ix: usize, text: &str) -> Arc<[Range<usize>]> {
        let s = &self.spell;
        let found = self
            .spell_skip(ix, text)
            .and_then(|skip| s.checked.get(&key(text, &skip)).cloned())
            .or_else(|| s.last.get(&ix).cloned());
        let Some(found) = found else { return Arc::from([]) };
        // Right after an edit, not the word being typed.
        let typing = s.typing.and_then(|at| {
            let start = self.line_start(ix);
            (at >= start && at <= start + text.len()).then(|| at - start)
        });
        found
            .iter()
            .filter(|r| r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
            .filter(|r| typing.is_none_or(|at| at < r.start || at > r.end))
            .cloned()
            .collect()
    }

    /// The wavy underlines of the misspelled words in view, from the last layout. Drawn here
    /// rather than by GPUI's text runs, whose decorations go wrong in right-to-left text.
    pub(super) fn squiggles(&self) -> Vec<(Point<Pixels>, Pixels, UnderlineStyle)> {
        if !self.spell.on || self.spell.dictionaries.is_none() || self.reading.on {
            return Vec::new();
        }
        let style = UnderlineStyle { color: Some(hsla(self.theme.colors.error)), thickness: px(1.), wavy: true };
        let mut out = Vec::new();
        for s in &self.shown {
            let text = self.line_text(s.line);
            for r in self.misspelled_in(s.line, &text).iter() {
                let (lo, hi) = (s.view.to_view(r.start), s.view.to_view(r.end));
                for b in s.lines.spans(lo, hi).into_iter().filter(|b| b.size.width > px(0.)) {
                    // Under the letters: a row's text sits in the middle of its line height
                    // (1.6 times the font size).
                    let y = s.top + b.origin.y + b.size.height * 0.8;
                    out.push((point(self.text_left + b.origin.x, y), b.size.width, style));
                }
            }
        }
        out
    }

    /// After a layout: checks what is in view and around it that isn't yet, off the UI thread.
    pub(super) fn check_spelling(&mut self, cx: &mut Context<Self>) {
        // The rendered view is read, not written: no spelling marked there (as GTK nevis).
        if !self.spell.on || self.reading.on {
            return;
        }
        if self.spell.menu.as_ref().is_some_and(|m| m.version != self.version) {
            self.spell.menu = None;
        }
        let caret = self.cursor();
        if self.spell.version != self.version {
            self.spell.version = self.version;
            self.spell.typing = Some(caret);
        } else if self.spell.typing != Some(caret) {
            self.spell.typing = None;
        }
        let Some(dictionaries) = self.spell.dictionaries.clone() else {
            return self.load_dictionaries(cx);
        };
        let (Some(first), Some(last)) = (self.shown.first(), self.shown.last()) else { return };
        let (first, last) = (first.line, last.line);
        let lines = first.saturating_sub(MARGIN)..(last + 1 + MARGIN).min(self.rope.len_lines());
        let mut jobs = Vec::new();
        for ix in lines {
            let text = self.line_text(ix);
            let Some(skip) = self.spell_skip(ix, &text) else { continue };
            let key = key(&text, &skip);
            match self.spell.checked.get(&key) {
                Some(found) if (first..=last).contains(&ix) => {
                    self.spell.last.insert(ix, found.clone());
                }
                Some(_) => {}
                None if self.spell.checking.is_none() && self.spell.queued.insert(key) => {
                    jobs.push((key, text, skip));
                }
                None => {}
            }
        }
        self.spell.last.retain(|ix, _| (first..=last).contains(ix));
        if jobs.is_empty() {
            return;
        }
        let known = self.spell.known.clone();
        self.spell.checking = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    jobs.into_iter()
                        .map(|(key, text, skip)| (key, misspelled(&text, &skip, &dictionaries, &known).into()))
                        .collect::<Vec<(u64, Arc<[Range<usize>]>)>>()
                })
                .await;
            // Fails only when the editor is gone.
            this.update(cx, |editor, cx| {
                let s = &mut editor.spell;
                if s.checked.len() > KEPT {
                    s.checked.clear();
                }
                for (key, ranges) in found {
                    s.queued.remove(&key);
                    s.checked.insert(key, ranges);
                }
                s.checking = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Loads the dictionaries off the UI thread (once; again after the language changes).
    fn load_dictionaries(&mut self, cx: &mut Context<Self>) {
        if self.spell.loading.is_some() {
            return;
        }
        self.spell.loading = Some(cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async move { load(saved_language().as_deref()) }).await;
            this.update(cx, |editor, cx| {
                editor.spell.loading = None;
                match loaded {
                    Ok((dictionaries, known)) => {
                        editor.spell.dictionaries = Some(Arc::new(dictionaries));
                        editor.spell.known = Arc::new(known);
                        editor.spell.forget();
                    }
                    Err(err) => {
                        eprintln!("nevis-gpui: spell checking: {err}");
                        editor.spell.on = false;
                        if std::mem::take(&mut editor.spell.tell_missing) {
                            // shortcut: libnevis 05, writes nevis's settings; the host is to hear an `Event`.
                            crate::prefs::change(|s| s.spell_check = false, cx);
                            editor.spell.missing = true;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn toggle_spell_check(&mut self, _: &ToggleSpellCheck, window: &mut Window, cx: &mut Context<Self>) {
        self.set_spell_check(!self.spell.on, window, cx);
    }

    /// Turns spell checking on or off for this note, and in the settings.
    pub fn set_spell_check(&mut self, on: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.spell.on = on;
        self.spell.tell_missing = on;
        self.spell.menu = None;
        // shortcut: libnevis 05, writes nevis's settings; the host is to hear an `Event`.
        crate::prefs::change(|s| s.spell_check = on, cx);
        cx.notify();
    }

    /// Shows the missing-dictionary message once the load found none.
    fn tell_missing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.spell.missing) {
            self.alert(
                "Spell checking needs a dictionary",
                "Install one or two, then turn this on again:\n\nsudo pacman -S hunspell-en_us",
                window,
                cx,
            );
        }
    }

    /// Right-click: the caret goes there (unless it is in a selection), and the menu opens.
    fn spell_click(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let at = self.index_at(e.position);
        if self.sel.is_empty() {
            self.place(at, false);
        }
        self.open_spell_menu(at, e.position, cx);
    }

    /// Shift+F10 / Menu: the menu for the word at the caret, under it.
    fn spell_menu_key(&mut self, _: &SpellMenu, _: &mut Window, cx: &mut Context<Self>) {
        let caret = self.cursor();
        let Some((at, height)) = self.caret_point(caret) else { return };
        self.open_spell_menu(caret, point(at.x, at.y + height), cx);
    }

    fn open_spell_menu(&mut self, at: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        let dictionaries = self.spell.dictionaries.clone().filter(|_| self.spell.on);
        let ix = self.rope.byte_to_line(at);
        let start = self.line_start(ix);
        let text = self.line_text(ix);
        let word = dictionaries.clone().zip(self.spell_skip(ix, &text)).and_then(|(dictionaries, skip)| {
            let local = at - start;
            words(&text)
                .find(|r| r.start <= local && local <= r.end)
                .filter(|r| !overlaps(&skip, r))
                .filter(|r| !dictionaries.check(&text[r.clone()], &self.spell.known))
                .map(|r| (start + r.start..start + r.end, text[r].to_owned()))
        });
        let looking = word.clone().zip(dictionaries).map(|((_, word), dictionaries)| {
            cx.spawn(async move |this, cx| {
                let corrections = cx
                    .background_spawn(async move {
                        let mut out = Vec::new();
                        let dictionary = if is_arabic(&word) {
                            dictionaries.arabic.as_ref().map(|(_, d)| d)
                        } else {
                            dictionaries.main.as_ref()
                        };
                        if let Some(d) = dictionary {
                            d.suggest(&word, &mut out);
                        }
                        out.truncate(CORRECTIONS);
                        out
                    })
                    .await;
                this.update(cx, |editor, cx| {
                    if let Some(menu) = &mut editor.spell.menu {
                        menu.corrections = Some(corrections);
                        cx.notify();
                    }
                })
                .ok();
            })
        });
        self.spell.menu = Some(Menu {
            at: position,
            corrections: if word.is_some() { None } else { Some(Vec::new()) },
            word,
            chosen: 0,
            version: self.version,
            _looking: looking,
        });
        cx.notify();
    }

    /// The open menu's items, in order.
    fn spell_items(&self) -> Vec<Item> {
        let Some(menu) = &self.spell.menu else { return Vec::new() };
        let mut items: Vec<Item> = menu.corrections.iter().flatten().cloned().map(Item::Correct).collect();
        if menu.word.is_some() {
            items.extend([Item::Add, Item::Ignore]);
        }
        items.extend(commands(!self.sel.is_empty(), self.markdown));
        if let Some(d) = self.spell.dictionaries.as_ref().filter(|_| self.spell.on) {
            items.extend(d.installed.iter().cloned().map(Item::Language));
        }
        items
    }

    fn spell_menu_move(&mut self, down: bool, cx: &mut Context<Self>) {
        let n = self.spell_items().len();
        if let Some(menu) = &mut self.spell.menu
            && n > 0
        {
            menu.chosen = if down { (menu.chosen + 1) % n } else { (menu.chosen + n - 1) % n };
            cx.notify();
        }
    }

    fn spell_menu_pick(&mut self, _: &SpellMenuPick, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.spell.menu.as_ref().map_or(0, |m| m.chosen);
        if let Some(item) = self.spell_items().get(chosen).cloned() {
            self.spell_pick(item, window, cx);
        }
    }

    fn spell_pick(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.spell.menu.take() else { return };
        cx.notify();
        match item {
            Item::Correct(with) => {
                let Some((range, word)) = menu.word else { return };
                // Only if the word is still there as it was.
                if range.end <= self.rope.len_bytes() && self.rope.byte_slice(range.clone()) == word.as_str() {
                    self.history.seal();
                    self.edit(range, &with, false, window, cx);
                    self.history.seal();
                }
            }
            Item::Add | Item::Ignore => {
                let Some((_, word)) = menu.word else { return };
                if item == Item::Add
                    && let Some(d) = &self.spell.dictionaries
                    && let Err(err) = add_word(d.language_of(&word), &word)
                {
                    self.alert("The word wasn't added to the dictionary", &err, window, cx);
                }
                let mut known = (*self.spell.known).clone();
                known.insert(word);
                self.spell.known = Arc::new(known);
                self.spell.forget();
            }
            Item::Run(_, action, _) => match cx.build_action(action, None) {
                Ok(action) => window.dispatch_action(action, cx),
                Err(err) => eprintln!("nevis-gpui: no command {action}: {err}"),
            },
            Item::Language(language) => {
                if let Err(err) = save_language(&language) {
                    eprintln!("nevis-gpui: spell language not kept: {err}");
                }
                self.spell.dictionaries = None;
                self.spell.forget();
            }
        }
    }

    /// The note with spell checking's actions, right-click and menu.
    pub(super) fn with_spelling(&mut self, note: gpui::Stateful<gpui::Div>, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        self.tell_missing(window, cx);
        let note = note
            .on_action(cx.listener(Self::toggle_spell_check))
            .on_action(cx.listener(Self::spell_menu_key))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::spell_click));
        let Some(menu) = &self.spell.menu else { return note };
        let c = &self.theme.colors;
        let language = self.spell.dictionaries.as_ref().map(|d| d.language.clone()).unwrap_or_default();
        let row = |id: usize, label: String| {
            div()
                .id(("spell-item", id))
                .px_3()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .text_color(hsla(c.text))
                .hover(|s| s.bg(hsla(c.selection)))
                .when(id == menu.chosen, |s| s.bg(hsla(c.selection)))
                .aria_selected(id == menu.chosen)
                .aria_label(label.clone())
                .child(label)
        };
        let note_line = |text: &'static str| div().px_3().py_1().text_color(hsla(c.dim)).child(text);
        let separator = || div().my_1().h(px(1.)).bg(hsla(c.border));
        let mut list = div()
            .id("spell-menu")
            .role(gpui::Role::Menu)
            .aria_label("Note")
            .flex()
            .flex_col()
            .min_w(px(200.))
            .p_1()
            .bg(hsla(c.surface))
            .border_1()
            .border_color(hsla(c.border))
            .rounded_md()
            .shadow_md()
            .text_size(px(14.))
            .font_family(self.theme.body.clone())
            .on_mouse_down_out(cx.listener(|e, _, _, cx| {
                e.spell.menu = None;
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if menu.word.is_some() {
            match &menu.corrections {
                None => list = list.child(note_line("Looking for corrections…")),
                Some(none) if none.is_empty() => list = list.child(note_line("No corrections")),
                Some(_) => {}
            }
        }
        let items = self.spell_items();
        for (id, item) in items.iter().cloned().enumerate() {
            let label = match &item {
                Item::Correct(word) => word.clone(),
                Item::Add => "Add to Dictionary".to_owned(),
                Item::Ignore => "Ignore".to_owned(),
                Item::Run(label, ..) => (*label).to_owned(),
                Item::Language(name) => name.clone(),
            };
            if id.checked_sub(1).and_then(|before| items.get(before)).is_some_and(|before| before.group() != item.group()) {
                list = list.child(separator());
            }
            let row = match &item {
                Item::Language(name) => row(id, label)
                    .role(gpui::Role::MenuItemRadio)
                    .aria_toggled(if *name == language { gpui::Toggled::True } else { gpui::Toggled::False })
                    .when(*name == language, |s| s.font_weight(gpui::FontWeight::BOLD)),
                _ => row(id, label).role(gpui::Role::MenuItem),
            };
            list = list.child(row.on_click(cx.listener(move |e, _, w, cx| e.spell_pick(item.clone(), w, cx))));
        }
        note.key_context("Editor SpellMenu")
            .on_action(cx.listener(|e, _: &SpellMenuUp, _, cx| e.spell_menu_move(false, cx)))
            .on_action(cx.listener(|e, _: &SpellMenuDown, _, cx| e.spell_menu_move(true, cx)))
            .on_action(cx.listener(Self::spell_menu_pick))
            .on_action(cx.listener(|e, _: &SpellMenuClose, _, cx| {
                e.spell.menu = None;
                cx.notify();
            }))
            .child(deferred(anchored().position(menu.at).snap_to_window().child(list)))
    }
}

/// A paragraph's key: its text and what of it is skipped.
fn key(text: &str, skip: &[Range<usize>]) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    skip.hash(&mut h);
    h.finish()
}

fn overlaps(sorted: &[Range<usize>], r: &Range<usize>) -> bool {
    sorted.iter().any(|s| s.start < r.end && r.start < s.end)
}

/// Arabic-script letters (Persian, Arabic, Urdu) and the zero-width non-joiner.
fn is_arabic(word: &str) -> bool {
    word.chars().any(|c| {
        matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{08A0}'..='\u{08FF}'
            | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
    })
}

/// The words of `text` to check, as byte ranges: Unicode words (so "don't" and a Persian word
/// with a zero-width non-joiner are one word) without apostrophes or underscores at their ends;
/// none with digits or an underscore inside (names in code, `snake_case`).
pub fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.unicode_word_indices().filter_map(|(at, word)| {
        let edge = |c: char| matches!(c, '\'' | '\u{2019}' | '_');
        let trimmed = word.trim_start_matches(edge);
        let start = at + word.len() - trimmed.len();
        let trimmed = trimmed.trim_end_matches(edge);
        let ok = trimmed.chars().any(char::is_alphabetic)
            && !trimmed.chars().any(|c| c.is_numeric() || c == '_');
        ok.then(|| start..start + trimmed.len())
    })
}

/// The misspelled words of `text` (byte ranges), skipping words that touch `skip`.
fn misspelled(text: &str, skip: &[Range<usize>], dictionaries: &Dictionaries, known: &HashSet<String>) -> Vec<Range<usize>> {
    words(text)
        .filter(|r| !overlaps(skip, r))
        .filter(|r| !dictionaries.check(&text[r.clone()], known))
        .collect()
}

// shortcut: libnevis 03, XDG_* and the locale read from the environment (here, `locales`,
// `config_dir`); the host is to pass dictionaries in `Options`.
/// Where Hunspell dictionaries are looked for: the user's, then the system's.
fn dictionary_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::home_dir().unwrap_or_default();
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"));
    dirs.push(data_home.join("hunspell"));
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    for dir in data_dirs.split(':').filter(|d| d.starts_with('/')) {
        for sub in ["hunspell", "myspell", "myspell/dicts"] {
            dirs.push(Path::new(dir).join(sub));
        }
    }
    dirs
}

/// The dictionaries installed: name and `.dic` path, sorted; the first found of each name, and
/// of each file (`en_US` is a link to `en_US-large` on Arch: listed once, by the shorter name).
fn installed() -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    for dir in dictionary_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !path.extension().is_some_and(|e| e == "dic") || !path.with_extension("aff").is_file() {
                continue;
            }
            match found.iter_mut().find(|(n, _, r)| n == name || *r == real) {
                Some(same) if same.2 == real && name.len() < same.0.len() => *same = (name.to_owned(), path, real),
                Some(_) => {}
                None => found.push((name.to_owned(), path, real)),
            }
        }
    }
    let mut found: Vec<(String, PathBuf)> = found.into_iter().map(|(n, p, _)| (n, p)).collect();
    found.sort();
    found
}

/// Persian and Arabic dictionaries: used for Arabic-script words beside the language picked.
fn is_arabic_name(name: &str) -> bool {
    ["fa", "ar"].iter().any(|code| name == *code || name.starts_with(&format!("{code}_")))
}

/// The language to use, of those `installed`: the one `saved` (picked last), else the first of
/// the system's `locales` installed (`en_US.UTF-8` matches `en_US`, else any `en_*`), else
/// `en_US`, else the first installed.
pub fn pick_language(installed: &[String], saved: Option<&str>, locales: &[String]) -> Option<String> {
    let has = |name: &str| installed.iter().any(|n| n == name);
    if let Some(saved) = saved.filter(|s| has(s)) {
        return Some(saved.to_owned());
    }
    for locale in locales {
        let code = locale.split(['.', '@']).next().unwrap_or_default();
        if code.is_empty() || code == "C" || code == "POSIX" {
            continue;
        }
        if has(code) {
            return Some(code.to_owned());
        }
        let language = code.split('_').next().unwrap_or(code);
        if let Some(name) = installed.iter().find(|n| n.as_str() == language || n.starts_with(&format!("{language}_"))) {
            return Some(name.clone());
        }
    }
    if has("en_US") {
        return Some("en_US".to_owned());
    }
    installed.first().cloned()
}

/// The system's languages, in GLib's order (`LANGUAGE` is a list).
fn locales() -> Vec<String> {
    let mut out = Vec::new();
    for name in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(name) {
            out.extend(value.split(':').filter(|v| !v.is_empty()).map(str::to_owned));
        }
    }
    out
}

/// A dictionary, parsed once for every editor.
fn dictionary(path: &Path) -> Result<Arc<Dictionary>, String> {
    static PARSED: Mutex<Vec<(PathBuf, Arc<Dictionary>)>> = Mutex::new(Vec::new());
    // Held while parsing: a second editor waits for the first one's parse.
    let mut parsed = PARSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, d)) = parsed.iter().find(|(p, _)| p == path) {
        return Ok(d.clone());
    }
    // shortcut: UTF-8 dictionaries only (all of Arch's); transcode `SET ISO8859-*` ones if needed.
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let (aff, dic) = (read(&path.with_extension("aff"))?, read(path)?);
    let d = Arc::new(Dictionary::new(&aff, &dic).map_err(|e| format!("{}: {e}", path.display()))?);
    parsed.push((path.to_owned(), d.clone()));
    Ok(d)
}

/// The dictionaries for `saved` (or the system's language), and the personal words of both.
fn load(saved: Option<&str>) -> Result<(Dictionaries, HashSet<String>), String> {
    let installed = installed();
    // The languages to pick from; a Persian one is always used for Persian words.
    let names: Vec<String> = installed.iter().map(|(n, _)| n.clone()).filter(|n| !is_arabic_name(n)).collect();
    let arabic_language = installed
        .iter()
        .map(|(n, _)| n)
        .find(|n| n.as_str() == "fa" || n.starts_with("fa_"))
        .or_else(|| installed.iter().map(|(n, _)| n).find(|n| is_arabic_name(n)))
        .cloned();
    let language = pick_language(&names, saved, &locales())
        .or_else(|| arabic_language.clone())
        .ok_or("no Hunspell dictionary in /usr/share/hunspell or /usr/share/myspell")?;
    let path_of = |name: &str| installed.iter().find(|(n, _)| n == name).map(|(_, p)| p.clone());
    let main = match is_arabic_name(&language) {
        true => None,
        false => Some(dictionary(&path_of(&language).ok_or("the dictionary went away")?)?),
    };
    let arabic = match arabic_language.as_deref().and_then(|n| Some((n, path_of(n)?))) {
        Some((name, path)) => match dictionary(&path) {
            Ok(d) => Some((name.to_owned(), d)),
            Err(err) => {
                eprintln!("nevis-gpui: spell checking: {err}");
                None
            }
        },
        None => None,
    };
    let mut known = HashSet::new();
    for name in std::iter::once(language.as_str()).chain(arabic.as_ref().map(|(n, _)| n.as_str())) {
        if let Ok(text) = std::fs::read_to_string(personal_file(name)) {
            known.extend(text.lines().map(str::trim).filter(|w| !w.is_empty()).map(str::to_owned));
        }
    }
    Ok((Dictionaries { language, installed: names, main, arabic }, known))
}

fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".config"))
}

/// Enchant's personal word list for `language`, where libspelling added words for GTK nevis.
fn personal_file(language: &str) -> PathBuf {
    config_dir().join("enchant").join(format!("{language}.dic"))
}

fn add_word(language: &str, word: &str) -> Result<(), String> {
    use std::io::Write;
    let path = personal_file(language);
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(fail)?;
    writeln!(file, "{word}").map_err(fail)
}

/// The GTK app's file for the language picked last.
fn language_file() -> PathBuf {
    config_dir().join("nevis").join("spell-language")
}

fn saved_language() -> Option<String> {
    let text = std::fs::read_to_string(language_file()).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn save_language(language: &str) -> std::io::Result<()> {
    let path = language_file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, language)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words_of(text: &str) -> Vec<&str> {
        words(text).map(|r| &text[r]).collect()
    }

    #[test]
    fn words_keep_apostrophes_and_the_zero_width_non_joiner() {
        assert_eq!(words_of("don't 'quoted' it’s"), ["don't", "quoted", "it’s"]);
        assert_eq!(words_of("من می\u{200C}خواهم بروم"), ["من", "می\u{200C}خواهم", "بروم"]);
        assert_eq!(words_of("abc123 snake_case _it_ 42 done."), ["it", "done"]);
        assert!(is_arabic("می\u{200C}خواهم") && !is_arabic("word"));
    }

    /// A tiny Hunspell dictionary.
    fn dictionary(words: &str) -> Arc<Dictionary> {
        let dic = format!("{}\n{words}\n", words.lines().count());
        Arc::new(Dictionary::new("SET UTF-8\n", &dic).unwrap())
    }

    #[test]
    fn persian_is_checked_only_with_a_persian_dictionary() {
        let mut d = Dictionaries {
            language: "en_US".into(),
            installed: vec!["en_US".into()],
            main: Some(dictionary("hello\nworld")),
            arabic: None,
        };
        let known = HashSet::new();
        let text = "hello wrold سلام دنیاا";
        let found = |d: &Dictionaries| -> Vec<String> {
            misspelled(text, &[], d, &known).into_iter().map(|r| text[r].to_owned()).collect()
        };
        assert_eq!(found(&d), ["wrold"]);
        d.arabic = Some(("fa_IR".into(), dictionary("سلام\nدنیا")));
        assert_eq!(found(&d), ["wrold", "دنیاا"]);
        // Skipped ranges and known words are never underlined.
        #[allow(clippy::single_range_in_vec_init)] // one skipped range, not the numbers 6 to 11
        let skip = [6..11];
        assert!(misspelled("hello wrold", &skip, &d, &known).is_empty());
        let known = HashSet::from(["wrold".to_owned()]);
        assert!(misspelled("hello wrold", &[], &d, &known).is_empty());
        assert_eq!(d.language_of("دنیاا"), "fa_IR");
    }

    #[test]
    fn the_language_follows_the_pick_then_the_locale() {
        let installed: Vec<String> = ["en_GB", "en_US", "it_IT"].map(String::from).to_vec();
        let locale = |l: &str| vec![l.to_owned()];
        assert_eq!(pick_language(&installed, Some("it_IT"), &locale("en_US.UTF-8")).as_deref(), Some("it_IT"));
        assert_eq!(pick_language(&installed, Some("de_DE"), &locale("en_US.UTF-8")).as_deref(), Some("en_US"));
        assert_eq!(pick_language(&installed, None, &locale("it_CH.UTF-8")).as_deref(), Some("it_IT"));
        assert_eq!(pick_language(&installed, None, &locale("C.UTF-8")).as_deref(), Some("en_US"));
        assert_eq!(pick_language(&[], None, &locale("en_US")), None);
    }
}
