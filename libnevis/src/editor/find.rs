//! Find and replace (Ctrl+F, Ctrl+H), as GTK nevis's `src/find.rs`: a bar above the note with
//! the find field, previous and next, the count ("2 of 5"), match case, whole words and regular
//! expressions; Ctrl+H adds the replace field, Replace and Replace All. Every match in view is
//! highlighted; the current one is the selection. Enter and F3 / Ctrl+G go to the next match,
//! Shift+Enter and Shift+F3 / Ctrl+Shift+G to the previous one, wrapping around; Esc closes the
//! bar and gives the note its focus back.
//!
//! The search runs off the UI thread on a copy of the rope (O(1) to clone) and is run again
//! after every change to the text or the query. Replace and Replace All check against the text
//! as it is now, on the UI thread, so they never act on stale matches; Replace All is one undo
//! step.
//! shortcut: the replacement is literal (no `$1` / `\1` group references with regular
//! expressions); add `regex::Captures::expand` if they're missed.

use std::ops::Range;

use gpui::{
    App, AppContext, Context, Entity, Focusable, MouseButton, SharedString,
    Subscription, Task, Window, actions, div, prelude::*, px,
};
use regex::RegexBuilder;
use regex_automata::hybrid::dfa::{Cache, DFA, OverlappingState};
use regex_automata::{Anchored, Input, MatchKind};
use unicode_segmentation::UnicodeSegmentation;

use super::Editor;
use crate::input::{self, InputEvent};
use crate::theme::{Style, hsla};
use crate::tooltip::{Tooltip, TooltipLayer, WithTooltip};

actions!(
    libnevis,
    [
        /// Opens the find bar, with the selected text when it is one line.
        Find,
        /// Opens the find bar with the replace field.
        Replace,
        /// Goes to the next match.
        FindNext,
        /// Goes to the previous match.
        FindPrevious,
        /// Closes the find bar.
        CloseFind,
        /// Replaces the current match and goes to the next one.
        ReplaceOne,
        /// Replaces every match.
        ReplaceAll,
        /// Turns match case on or off.
        ToggleCase,
        /// Turns whole words on or off.
        ToggleWholeWords,
        /// Turns regular expressions on or off.
        ToggleRegex,
        /// Between the find field and the replace field.
        SwitchField,
    ]
);

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Options {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// More matches than this are counted as "N+" and not all highlighted (Replace All still
/// replaces every one).
const SHOWN_MATCHES: usize = 100_000;

/// Every match of `query` in `text` (byte ranges, in order, none empty), at most `limit`; an
/// invalid regular expression is an error to show.
pub fn matches(text: &str, query: &str, options: Options, limit: usize) -> Result<Vec<Range<usize>>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = if options.regex { query.to_owned() } else { regex::escape(query) };
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!options.case)
        .multi_line(true)
        .build()
        .map_err(|err| match err {
            regex::Error::Syntax(text) => text.lines().last().unwrap_or("not a regular expression").to_owned(),
            other => other.to_string(),
        })?;
    // Whole words end on Unicode word bounds (UAX #29, as double-click and Ctrl+arrows), so a
    // Persian word with a zero-width non-joiner is one word and "don" is not found in "don't".
    let bounds = options.word.then(|| {
        let mut at = vec![false; text.len() + 1];
        for (i, _) in text.split_word_bound_indices() {
            at[i] = true;
        }
        at[text.len()] = true;
        at
    });
    // A regular expression's leftmost-first match can end inside a word where another of its
    // matches from the same start ends on a bound (`foo|foobar` in "foobar"): those are looked
    // for with every match end a lazy DFA reaches from that start.
    let mut ends = (options.word && options.regex)
        .then(|| {
            let syntax = regex_automata::util::syntax::Config::new().case_insensitive(!options.case).multi_line(true);
            let config = DFA::config().match_kind(MatchKind::All).unicode_word_boundary(true);
            DFA::builder().configure(config).syntax(syntax).build(&pattern).ok()
        })
        .flatten()
        .map(|dfa| {
            let cache = dfa.create_cache();
            (dfa, cache)
        });
    let after = |i: usize| i + text[i..].chars().next().map_or(1, char::len_utf8);
    let mut out = Vec::new();
    let mut from = 0;
    while out.len() < limit && from <= text.len() {
        let Some(m) = re.find_at(text, from) else { break };
        let whole = match &bounds {
            None => (!m.is_empty()).then(|| m.range()),
            Some(b) if !b[m.start()] => None,
            Some(b) if !m.is_empty() && b[m.end()] => Some(m.range()),
            Some(b) => ends
                .as_mut()
                .and_then(|(dfa, cache)| last_bound_end(dfa, cache, text, m.range(), b))
                .map(|end| m.start()..end),
        };
        if let Some(range) = whole {
            from = range.end;
            out.push(range);
        } else {
            // Not a whole word (or empty): look again one character on.
            from = after(m.start());
        }
    }
    Ok(out)
}

/// The last end on a word bound (`bounds`) of any match of `dfa` starting where `found` (the
/// regular expression's own match) does, none empty, up to the first bound past `found`'s end;
/// the last one reached when the lazy DFA gives up (a `\b` next to non-ASCII text).
///
/// shortcut: a longer match running on past that bound into later words is not looked for, so
/// a whole-word search stays linear on a long line; scan further if that is ever missed.
fn last_bound_end(dfa: &DFA, cache: &mut Cache, text: &str, found: Range<usize>, bounds: &[bool]) -> Option<usize> {
    let start = found.start;
    let limit = (found.end.max(start + 1)..=text.len()).find(|&i| bounds[i])?;
    // Look-around still sees the text past `limit`, as the range leaves the haystack whole.
    let input = Input::new(text).range(start..limit).anchored(Anchored::Yes);
    let mut state = OverlappingState::start();
    let mut last = None;
    loop {
        if dfa.try_search_overlapping_fwd(cache, &input, &mut state).is_err() {
            return last;
        }
        let Some(end) = state.get_match().map(|m| m.offset()) else { return last };
        if end > start && bounds[end] {
            last = Some(end);
        }
    }
}

/// The match to go to forward from `from`: the first starting there or later, else the first.
pub fn next(matches: &[Range<usize>], from: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.partition_point(|m| m.start < from) % matches.len())
}

/// The match to go to back from `from`: the last ending there or before, else the last.
pub fn previous(matches: &[Range<usize>], from: usize) -> Option<usize> {
    let before = matches.partition_point(|m| m.end <= from);
    before.checked_sub(1).or(matches.len().checked_sub(1))
}

/// Where a new query or option starts looking: the caret when it is in `view` (the bytes on
/// screen), else the top of the view, so a search after scrolling away finds what is in sight.
/// As gpui-kit, `crates/base/src/input/editor/search.rs:117-132`.
pub fn anchor(caret: usize, view: Option<Range<usize>>) -> usize {
    match view {
        Some(view) if !(view.start..=view.end).contains(&caret) => view.start,
        _ => caret,
    }
}

/// The replace row, and whether the replace field gets the focus, after Ctrl+F (`replace`
/// false) or Ctrl+H: Ctrl+H in an open bar shows or hides the row and focuses the field to use,
/// as gpui-kit, `crates/component/src/input/search.rs:262-283`.
pub fn bar_after(open: bool, replacing: bool, replace: bool) -> (bool, bool) {
    if open && replace { (!replacing, !replacing) } else { (replace, false) }
}

/// Replace All as one edit: the range from the first match's start to the last one's end, and
/// what it becomes.
pub fn replace_all(text: &str, matches: &[Range<usize>], with: &str) -> Option<(Range<usize>, String)> {
    let span = matches.first()?.start..matches.last()?.end;
    let mut out = String::with_capacity(span.len());
    let mut at = span.start;
    for m in matches {
        out.push_str(&text[at..m.start]);
        out.push_str(with);
        at = m.end;
    }
    Some((span, out))
}

/// What a search was run for: the text's version, the query and the options.
type Key = (u64, String, Options);

pub struct FindState {
    pub open: bool,
    replacing: bool,
    query: Entity<input::Input>,
    with: Entity<input::Input>,
    options: Options,
    /// The matches of the last finished search, and what it was run for.
    pub matches: Vec<Range<usize>>,
    found: Option<Key>,
    /// More than `SHOWN_MATCHES`.
    capped: bool,
    error: Option<String>,
    /// The search under way, and what for.
    task: Option<(Key, Task<()>)>,
    /// Once the search is done, select the first match from here (typing in the field searches
    /// as you type, from the current match or the caret).
    select_from: Option<usize>,
    /// The window's tooltips, for the buttons (`Editor::set_tooltips`).
    tooltips: Option<Entity<TooltipLayer>>,
    _subscriptions: Vec<Subscription>,
}

impl FindState {
    pub fn new(style: &Style, cx: &mut Context<Editor>) -> Self {
        let field = |name: &'static str, cx: &mut Context<Editor>| {
            cx.new(|cx| input::Input::new(cx).label(name).placeholder(name).style(style.clone()))
        };
        let (query, with) = (field("Find", cx), field("Replace with", cx));
        let typed = cx.subscribe(&query, |editor, _, event: &InputEvent, cx| {
            if *event != InputEvent::Changed {
                return;
            }
            editor.find.select_from = Some(anchor(editor.sel.start, editor.view_range()));
            editor.search(cx);
        });
        FindState {
            open: false,
            replacing: false,
            query,
            with,
            options: Options::default(),
            matches: Vec::new(),
            found: None,
            capped: false,
            error: None,
            task: None,
            select_from: None,
            tooltips: None,
            _subscriptions: vec![typed],
        }
    }

    /// The fields draw in `style` from now on.
    pub fn set_style(&self, style: &Style, cx: &mut Context<Editor>) {
        for field in [&self.query, &self.with] {
            field.update(cx, |f, cx| f.set_style(style.clone(), cx));
        }
    }
}

impl Editor {
    /// The window's tooltips (`tooltip::TooltipLayer`), for the find bar's buttons: what each
    /// does and its keys. None (the default): no tooltips.
    pub fn set_tooltips(&mut self, tooltips: Option<Entity<TooltipLayer>>, cx: &mut Context<Self>) {
        self.find.tooltips = tooltips;
        cx.notify();
    }

    /// The bytes of the paragraphs on screen in the last frame; `None` before one.
    fn view_range(&self) -> Option<Range<usize>> {
        let top = self.view_bottom - self.view_height;
        let shown = self.laid_out();
        let first = shown.iter().find(|s| s.top + s.height > top)?;
        let last = shown.iter().rev().find(|s| s.top < self.view_bottom)?;
        Some(first.start..last.start + last.len)
    }

    fn find_key(&self, cx: &App) -> Key {
        (self.version, self.find.query.read(cx).text().to_owned(), self.find.options)
    }

    /// Starts a search for the current query unless one for it is done or under way.
    fn search(&mut self, cx: &mut Context<Self>) {
        let key = self.find_key(cx);
        if self.find.found.as_ref() == Some(&key) && self.find.task.is_none()
            || self.find.task.as_ref().is_some_and(|(k, _)| *k == key)
        {
            return;
        }
        let rope = self.rope.clone();
        let (_, query, options) = key.clone();
        let task = cx.spawn(async move |editor, cx| {
            let found = cx
                .background_spawn(async move { matches(&rope.to_string(), &query, options, SHOWN_MATCHES + 1) })
                .await;
            // Gone with the editor: nothing to show.
            editor.update(cx, |editor, cx| editor.searched(found, cx)).ok();
        });
        self.find.task = Some((key, task));
    }

    fn searched(&mut self, found: Result<Vec<Range<usize>>, String>, cx: &mut Context<Self>) {
        let Some((key, _)) = self.find.task.take() else {
            return;
        };
        let (mut found, error) = match found {
            Ok(found) => (found, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        self.find.capped = found.len() > SHOWN_MATCHES;
        found.truncate(SHOWN_MATCHES);
        self.find.matches = found;
        self.find.error = error;
        self.find.found = Some(key);
        if let Some(from) = self.find.select_from.take()
            && let Some(ix) = next(&self.find.matches, from)
        {
            self.select_match(ix);
        }
        cx.notify();
    }

    /// Finishes the search here and now if it is under way or stale, so a key or a click acts
    /// on the matches of the text and query as they are (a few ms for a 1 MB note).
    fn settle(&mut self, cx: &mut Context<Self>) {
        let key = self.find_key(cx);
        if self.find.task.is_none() && self.find.found.as_ref() == Some(&key) {
            return;
        }
        let found = matches(&self.rope.to_string(), &key.1, key.2, SHOWN_MATCHES + 1);
        self.find.task = Some((key, Task::ready(())));
        self.searched(found, cx);
    }

    /// Every match for the text as it is now, past `SHOWN_MATCHES` too (for a Replace).
    fn current_matches(&mut self, cx: &mut Context<Self>) -> Vec<Range<usize>> {
        self.settle(cx);
        if !self.find.capped {
            return self.find.matches.clone();
        }
        let (_, query, options) = self.find_key(cx);
        matches(&self.rope.to_string(), &query, options, usize::MAX).unwrap_or_default()
    }

    fn select_match(&mut self, ix: usize) {
        if let Some(m) = self.find.matches.get(ix) {
            self.sel = m.clone();
            self.reversed = false;
            self.moved();
        }
    }

    /// Re-runs the search after the text changed (called on render; cheap when nothing did).
    pub(super) fn refresh_find(&mut self, cx: &mut Context<Self>) {
        if self.find.open {
            self.search(cx);
        }
    }

    fn show_find(&mut self, replacing: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Find works on the source, as in GTK nevis.
        self.set_reading(false, cx);
        let query = self.find.query.clone();
        // Ctrl+H in an open bar only shows or hides the replace row.
        if !(self.find.open && replacing) {
            let selected = self.selected_text();
            query.update(cx, |field, cx| {
                if !selected.is_empty() && !selected.contains('\n') {
                    field.set_text(&selected, cx);
                }
                field.select_all(cx);
            });
        }
        let to_replacement;
        (self.find.replacing, to_replacement) = bar_after(self.find.open, self.find.replacing, replacing);
        self.find.open = true;
        let to = if to_replacement { &self.find.with } else { &query };
        window.focus(&to.focus_handle(cx), cx);
        self.search(cx);
        cx.notify();
    }

    fn close_find(&mut self, _: &CloseFind, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        self.find.task = None;
        self.find.select_from = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn go(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.query.read(cx).text().is_empty() {
            return self.show_find(false, window, cx);
        }
        self.settle(cx);
        let ix = if forward {
            next(&self.find.matches, self.sel.end)
        } else {
            previous(&self.find.matches, self.sel.start)
        };
        match ix {
            Some(ix) => self.select_match(ix),
            None => window.play_system_bell(),
        }
        cx.notify();
    }

    fn replace_one(&mut self, _: &ReplaceOne, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.current_matches(cx);
        if found.binary_search_by(|m| m.start.cmp(&self.sel.start)).is_ok_and(|ix| found[ix] == self.sel) {
            let with = self.find.with.read(cx).text().to_owned();
            self.history.seal();
            self.edit(self.sel.clone(), &with, false, window, cx);
            self.history.seal();
        }
        // Then on to the next match, from the caret, once the text is searched again.
        self.find.select_from = Some(self.sel.end);
        self.search(cx);
        cx.notify();
    }

    fn replace_everywhere(&mut self, _: &ReplaceAll, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.current_matches(cx);
        let with = self.find.with.read(cx).text().to_owned();
        let text = self.rope.to_string();
        let Some((range, new)) = replace_all(&text, &found, &with) else {
            return window.play_system_bell();
        };
        self.history.seal();
        self.edit(range, &new, false, window, cx);
        self.history.seal();
        self.search(cx);
    }

    fn toggle(&mut self, option: fn(&mut Options) -> &mut bool, cx: &mut Context<Self>) {
        let on = option(&mut self.find.options);
        *on = !*on;
        self.find.select_from = Some(anchor(self.sel.start, self.view_range()));
        self.search(cx);
        cx.notify();
    }

    fn switch_field(&mut self, _: &SwitchField, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.find.query.focus_handle(cx);
        let to = if self.find.replacing && query.is_focused(window) {
            self.find.with.focus_handle(cx)
        } else {
            query
        };
        window.focus(&to, cx);
    }

    /// "2 of 5", "5 found", "No results", an invalid regular expression, or nothing.
    fn count(&self, cx: &App) -> String {
        if let Some(error) = &self.find.error {
            return error.clone();
        }
        let found = &self.find.matches;
        if self.find.query.read(cx).text().is_empty() || self.find.found.is_none() {
            return String::new();
        }
        let more = if self.find.capped { "+" } else { "" };
        match found.binary_search_by(|m| m.start.cmp(&self.sel.start)) {
            _ if found.is_empty() => "No results".to_owned(),
            Ok(ix) if found[ix] == self.sel => format!("{} of {}{more}", ix + 1, found.len()),
            _ => format!("{}{more} found", found.len()),
        }
    }

    /// The note with its find bar, and the keys for both and for Go to Line.
    pub(super) fn with_find_bar(&self, note: impl IntoElement, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let bar = if self.find.open { Some(self.find_bar(window, cx)) } else { None };
        div()
            .key_context(self.options().key_context())
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|e, _: &Find, w, cx| e.show_find(false, w, cx)))
            .on_action(cx.listener(|e, _: &Replace, w, cx| e.show_find(true, w, cx)))
            .on_action(cx.listener(|e, _: &FindNext, w, cx| e.go(true, w, cx)))
            .on_action(cx.listener(|e, _: &FindPrevious, w, cx| e.go(false, w, cx)))
            // Here, around the find bar too: Ctrl+I works from its fields.
            .on_action(cx.listener(|e, _: &super::goto::GoToLine, w, cx| e.show_go_to(w, cx)))
            .children(bar)
            .child(div().flex_1().min_h_0().child(note))
    }

    fn find_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let c = self.theme.colors.clone();
        let o = self.find.options;
        let in_replacement = self.find.with.focus_handle(cx).contains_focused(window, cx);
        let count = self.count(cx);
        let tooltips = &self.find.tooltips;
        // The keys bound where the field would get them, as hard-coded until a frame has drawn.
        let (query, with) = (self.find.query.focus_handle(cx), self.find.with.focus_handle(cx));
        let keymap = cx.key_bindings();
        let shortcut = |action: &dyn gpui::Action, field: &gpui::FocusHandle, fallback: &str| {
            let mut bound = window.bindings_for_action_in(action, field);
            bound.extend(handed_on(&keymap.borrow(), action, &bound));
            let keys = |text: fn(&[gpui::KeyBinding], &str) -> SharedString| text(&bound, fallback);
            Some((keys(crate::keys::shortcut_text), keys(crate::keys::shortcut_aria)))
        };
        let button = |id: &'static str, label: &'static str, name: &'static str, keys: Option<(SharedString, SharedString)>| {
            let tooltip = match &keys {
                Some((text, _)) => Tooltip::new(name).keys(text.clone()),
                None => Tooltip::new(name),
            };
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(name)
                .when_some(tooltips.as_ref(), |b, layer| b.with_tooltip_label(layer, tooltip))
                // After the tooltip's, which reads its text: chords left out.
                .when_some(keys, |b, (_, aria)| b.aria_keyshortcuts(aria))
                .px_2()
                .py_1()
                .rounded_md()
                .text_color(hsla(c.text))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(c.surface)))
                .child(label)
        };
        let toggle = |id: &'static str, label: &'static str, name: &'static str, keys: Option<(SharedString, SharedString)>, on: bool| {
            button(id, label, name, keys)
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .when(on, |b| b.bg(hsla(c.selection)))
        };
        // Wrapping, so a narrow half (side by side) keeps its buttons inside it.
        let row = || div().flex().flex_row().flex_wrap().items_center().gap_1();
        let find_row = row()
            .child(self.find.query.clone())
            .child(button("find-previous", "↑", "Previous match", shortcut(&FindPrevious, &query, "Shift+Enter Shift+F3")).on_click(cx.listener(|e, _, w, cx| e.go(false, w, cx))))
            .child(button("find-next", "↓", "Next match", shortcut(&FindNext, &query, "Enter F3")).on_click(cx.listener(|e, _, w, cx| e.go(true, w, cx))))
            .child(
                div()
                    .id("find-count")
                    .role(gpui::Role::Status)
                    .aria_label(SharedString::from(count.clone()))
                    .min_w(px(90.))
                    .text_color(hsla(if self.find.error.is_some() { c.error } else { c.dim }))
                    .child(count),
            )
            .child(toggle("find-case", "Aa", "Match case", shortcut(&ToggleCase, &query, "Alt+C"), o.case).on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.case, cx))))
            .child(toggle("find-word", "ab", "Whole words", shortcut(&ToggleWholeWords, &query, "Alt+W"), o.word).underline().on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.word, cx))))
            .child(toggle("find-regex", ".*", "Regular expression", shortcut(&ToggleRegex, &query, "Alt+R"), o.regex).on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.regex, cx))))
            .child(button("find-close", "✕", "Close", shortcut(&CloseFind, &query, "Escape")).on_click(cx.listener(|e, _, w, cx| e.close_find(&CloseFind, w, cx))));
        let replace_row = self.find.replacing.then(|| {
            row()
                .child(self.find.with.clone())
                .child(button("replace-one", "Replace", "Replace", shortcut(&ReplaceOne, &with, "Enter")).on_click(cx.listener(|e, _, w, cx| e.replace_one(&ReplaceOne, w, cx))))
                // No key replaces all.
                .child(button("replace-all", "Replace All", "Replace all", None).on_click(cx.listener(|e, _, w, cx| e.replace_everywhere(&ReplaceAll, w, cx))))
        });
        div()
            .id("find-bar")
            .role(gpui::Role::Search)
            .aria_label("Find in the note")
            .key_context(if in_replacement { "FindBar Replacement" } else { "FindBar" })
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            // As GTK nevis's: a tint of the page, rounded at the top as the page is.
            .bg(hsla(c.text).opacity(0.035))
            .rounded_t(self.theme.radius)
            .border_b_1()
            .border_color(hsla(c.text).opacity(0.07))
            .text_size(px(14.))
            .font_family(self.theme.body.clone())
            // A click on the bar's background keeps the focus where it is.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(Self::close_find))
            .on_action(cx.listener(Self::replace_one))
            .on_action(cx.listener(Self::replace_everywhere))
            .on_action(cx.listener(Self::switch_field))
            .on_action(cx.listener(|e, _: &ToggleCase, _, cx| e.toggle(|o| &mut o.case, cx)))
            .on_action(cx.listener(|e, _: &ToggleWholeWords, _, cx| e.toggle(|o| &mut o.word, cx)))
            .on_action(cx.listener(|e, _: &ToggleRegex, _, cx| e.toggle(|o| &mut o.regex, cx)))
            .child(find_row)
            .children(replace_row)
    }
}

/// The keymap's Enter and Shift+Enter for `action` not in `bound`: a one-line `Input` binds
/// them itself, which hides the bar's from `bindings_for_action_in`, but hands them on.
// shortcut: takes the binding in any context, not only the bar's; check the predicate against
// the bar's context stack if a host ever binds Enter to these actions elsewhere.
fn handed_on(keymap: &gpui::Keymap, action: &dyn gpui::Action, bound: &[gpui::KeyBinding]) -> Vec<gpui::KeyBinding> {
    let enter = |binding: &&gpui::KeyBinding| match binding.keystrokes() {
        [stroke] => stroke.key() == "enter" && (!stroke.modifiers().modified() || *stroke.modifiers() == gpui::Modifiers::shift()),
        _ => false,
    };
    let fresh = |binding: &&gpui::KeyBinding| !bound.iter().any(|b| b.keystrokes() == binding.keystrokes());
    keymap.bindings_for_action(action).filter(enter).filter(fresh).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{History, Intent, Selection};

    fn found<'a>(text: &'a str, query: &str, options: Options) -> Vec<&'a str> {
        matches(text, query, options, usize::MAX)
            .unwrap()
            .into_iter()
            .map(|r| &text[r])
            .collect()
    }

    #[test]
    fn finds_plain_text_ignoring_case_by_default() {
        let o = Options::default();
        assert_eq!(found("Note note NOTE", "note", o), ["Note", "note", "NOTE"]);
        assert_eq!(found("Note note", "note", Options { case: true, ..o }), ["note"]);
        // Special characters are literal unless it's a regular expression.
        assert_eq!(found("a.b axb", "a.b", o), ["a.b"]);
        assert_eq!(found("a.b axb", "a.b", Options { regex: true, ..o }), ["a.b", "axb"]);
        assert!(found("abc", "", o).is_empty());
    }

    #[test]
    fn finds_persian_and_whole_persian_words() {
        let text = "کتاب‌ها و کتاب، کتابخانه book";
        let o = Options::default();
        assert_eq!(found(text, "کتاب", o).len(), 3);
        // A word ends at the comma, but not at the zero-width non-joiner or inside a word.
        let words = found(text, "کتاب", Options { word: true, ..o });
        assert_eq!(words, ["کتاب"]);
        let at = text.find("کتاب،").unwrap();
        assert_eq!(matches(text, "کتاب", Options { word: true, ..o }, 9).unwrap(), vec![at..at + "کتاب".len()]);
        assert_eq!(found(text, "کتاب‌ها", Options { word: true, ..o }), ["کتاب‌ها"]);
    }

    #[test]
    fn whole_words_follow_unicode_word_bounds() {
        let o = Options { word: true, ..Options::default() };
        // UAX #29 keeps "don't" one word; a regex `\b` would split it at the apostrophe.
        assert!(found("don't", "don", o).is_empty());
        assert_eq!(found("don't do", "do", o), ["do"]);
        // A later whole word is found after a part-word match is skipped.
        assert_eq!(found("aaa aa", "aa", o), ["aa"]);
        // Persian digits and letters, and words around Persian punctuation.
        assert_eq!(found("۱۲ کتاب؟ کتاب۱۲", "کتاب", o), ["کتاب"]);
        assert_eq!(found("می‌خواهم خواهم", "خواهم", o), ["خواهم"]);
        // A whole-word regular expression across two words ("a b" ends inside "bc").
        assert_eq!(found("a bc d", r"\w+ \w", Options { regex: true, ..o }), ["bc d"]);
        // Another alternative from the same start ends on a bound: found.
        let re = Options { regex: true, ..o };
        assert_eq!(found("foobar foo", "foo|foobar", re), ["foobar", "foo"]);
        // The lazy DFA gives up at the Persian letter after "foo b": the bound end it reached
        // ("foo") is kept.
        assert_eq!(found("foo bس", r"foo b|foo\b", re), ["foo"]);
        // An end is looked for only up to the first bound past the regex's own match ("fo"),
        // so "foo bar" is not scanned on to.
        assert_eq!(found("foo bar", "fo|foo|foo bar", re), ["foo"]);
        assert_eq!(found("FooBar", "foo|foobar", re), ["FooBar"]);
        assert_eq!(found("کتابخانه کتاب", "کتاب|کتابخانه", re), ["کتابخانه", "کتاب"]);
        assert!(found("foobarx", "foo|foobar", re).is_empty());
    }

    #[test]
    fn ignoring_case_leaves_persian_as_it_is() {
        let text = "يک یک يك یك";
        let any = found(text, "یک", Options::default());
        assert_eq!(any, found(text, "یک", Options { case: true, ..Options::default() }));
        assert_eq!(any, ["یک"]);
        assert_eq!(found("STRASSE straße", "straße", Options::default()), ["straße"]);
    }

    #[test]
    fn a_new_search_starts_at_the_caret_in_view_else_the_view() {
        assert_eq!(anchor(50, Some(40..90)), 50);
        assert_eq!(anchor(90, Some(40..90)), 90);
        assert_eq!(anchor(5, Some(40..90)), 40);
        assert_eq!(anchor(500, Some(40..90)), 40);
        // Before the first frame: the caret.
        assert_eq!(anchor(5, None), 5);
    }

    #[test]
    fn ctrl_h_in_an_open_bar_toggles_the_replace_row() {
        // Closed: Ctrl+F and Ctrl+H open it on the find field.
        assert_eq!(bar_after(false, false, false), (false, false));
        assert_eq!(bar_after(false, false, true), (true, false));
        // Open: Ctrl+H shows the row and focuses it, or hides it again.
        assert_eq!(bar_after(true, false, true), (true, true));
        assert_eq!(bar_after(true, true, true), (false, false));
        // Ctrl+F in an open bar goes back to find only.
        assert_eq!(bar_after(true, true, false), (false, false));
    }

    #[test]
    fn a_bad_regular_expression_is_an_error() {
        assert!(matches("x", "(", Options { regex: true, ..Options::default() }, 9).is_err());
    }

    #[test]
    fn next_and_previous_wrap_around() {
        let m = [2..4, 6..8, 10..12];
        assert_eq!(next(&m, 0), Some(0));
        assert_eq!(next(&m, 4), Some(1));
        assert_eq!(next(&m, 11), Some(0));
        assert_eq!(previous(&m, 10), Some(1));
        assert_eq!(previous(&m, 2), Some(2));
        assert_eq!(next(&[], 0), None);
        assert_eq!(previous(&[], 0), None);
    }

    #[test]
    fn replace_all_is_one_undo_step() {
        let text = "سلام a سلام b سلام";
        let found = matches(text, "سلام", Options::default(), usize::MAX).unwrap();
        let (range, new) = replace_all(text, &found, "درود").unwrap();
        let old = text[range.clone()].to_owned();
        let mut after = text.to_owned();
        after.replace_range(range.clone(), &new);
        assert_eq!(after, "درود a درود b درود");

        let mut history = History::new();
        let _ = history.record(range.start, old, new, Selection::caret(0), Intent::Atomic);
        let step = history.undo().unwrap();
        after.replace_range(step.start..step.start + step.new.len(), &step.old);
        assert_eq!(after, text);
        assert!(history.undo().is_none());
    }

    #[test]
    fn the_enter_keys_the_field_hands_on_are_named() {
        let keymap = gpui::Keymap::new(vec![
            gpui::KeyBinding::new("f3", FindNext, None),
            gpui::KeyBinding::new("enter", FindNext, Some("FindBar")),
            gpui::KeyBinding::new("ctrl-enter", FindNext, None),
            gpui::KeyBinding::new("shift-enter", FindPrevious, Some("FindBar")),
        ]);
        let f3 = [gpui::KeyBinding::new("f3", FindNext, None)];
        let typed = |found: Vec<gpui::KeyBinding>| crate::keys::shortcut_text(&found, "");
        assert_eq!(typed(handed_on(&keymap, &FindNext, &f3)), "Enter");
        assert_eq!(typed(handed_on(&keymap, &FindPrevious, &[])), "Shift+Enter");
        // Not twice when the field's own bindings list it.
        let both = [f3[0].clone(), gpui::KeyBinding::new("enter", FindNext, None)];
        assert!(handed_on(&keymap, &FindNext, &both).is_empty());
    }

    #[test]
    fn enter_and_shift_enter_in_the_find_field_step_through_the_matches() {
        use gpui::{Focusable, Keystroke};
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let heard = seen.clone();
        crate::editor::pointer_tests::with_editor("one two one two".to_owned(), async move |window, cx| {
            cx.update(|cx| crate::bind_default_keys(cx, crate::keys::DEFAULT_CONTEXT).unwrap());
            window
                .update(cx, |e, window, cx| {
                    window.focus(&e.focus_handle(cx), cx);
                    window.dispatch_action(Box::new(Find), cx);
                    e.find.query.update(cx, |f, cx| f.set_text("two", cx));
                })
                .unwrap();
            // The search runs in the background; its first match is selected when it is done.
            for _ in 0..100 {
                cx.background_executor().timer(std::time::Duration::from_millis(5)).await;
                crate::editor::pointer_tests::draw(window, cx);
                if window.read_with(cx, |e, _| e.find.found.is_some()).unwrap() {
                    break;
                }
            }
            let sel = |cx: &mut gpui::AsyncApp| window.read_with(cx, |e, _| e.sel.clone()).unwrap();
            heard.borrow_mut().push(sel(cx));
            for keys in ["enter", "shift-enter"] {
                cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse(keys).unwrap(), cx);
                })
                .unwrap();
                heard.borrow_mut().push(sel(cx));
            }
            let query = window.read_with(cx, |e, cx| e.find.query.read(cx).text().to_owned()).unwrap();
            assert_eq!(query, "two", "the field keeps its query, without a line break");
        });
        assert_eq!(*seen.borrow(), [4..7, 12..15, 4..7]);
    }
}
