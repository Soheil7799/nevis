//! Find and replace (Ctrl+F, Ctrl+H), as GTK nevis's `src/find.rs`: a bar above the note with
//! the find field, previous and next, the count ("2 of 5"), match case, whole words and regular
//! expressions; Ctrl+H adds the replace field, Replace and Replace All. Every match in view is
//! highlighted; the current one is the selection. Enter and F3 / Ctrl+G go to the next match,
//! Shift+Enter and Shift+F3 / Ctrl+Shift+G to the previous one, wrapping around; Esc closes the
//! bar and gives the note its focus back.
//!
//! Tab and Shift+Tab go through the fields, then the buttons, as GNOME Text Editor's search
//! bar: the find field, the replace field, then ↑ ↓, the toggles, Close, Replace and Replace
//! All, round again. A focused button shows its tooltip and Enter or Space presses it; a click
//! on one leaves the focus where it was, so typing goes on in the field.
//!
//! The search runs off the UI thread on a copy of the rope (O(1) to clone) and is run again
//! after every change to the text or the query. Replace and Replace All check against the text
//! as it is now, on the UI thread, so they never act on stale matches; Replace All is one undo
//! step. With regular expressions the replacement takes the match's groups: `$1`, `${name}`
//! (`$$` is a `$`), as `regex::Captures::expand`. In selection (Alt+L) limits the search to the
//! selection made when it was turned on, followed through edits.

use std::ops::Range;

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, MouseButton, SharedString,
    Subscription, Task, Window, actions, div, prelude::*, px,
};
use regex::{Regex, RegexBuilder};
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
        /// Limits the search to the selection, or to the whole note again.
        ToggleInSelection,
        /// To the find bar's next field or button (Tab), round again after the last.
        NextControl,
        /// To the find bar's previous field or button (Shift+Tab).
        PreviousControl,
    ]
);

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Options {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    /// Only in the selection made when it was turned on.
    pub in_selection: bool,
}

/// The bar's buttons (their element ids), in the order Tab reaches them after the fields.
const BUTTONS: [&str; 9] =
    ["find-previous", "find-next", "find-case", "find-word", "find-regex", "find-in-selection", "find-close", "replace-one", "replace-all"];
/// How many of `BUTTONS` are on the find row; the rest show with the replace field.
const FIND_ROW: usize = 7;

/// More matches than this are counted as "N+" and not all highlighted (Replace All still
/// replaces every one).
const SHOWN_MATCHES: usize = 100_000;

/// Every match of `query` in `text` (byte ranges, in order, none empty), at most `limit`; an
/// invalid regular expression is an error to show.
#[cfg(test)]
pub fn matches(text: &str, query: &str, options: Options, limit: usize) -> Result<Vec<Range<usize>>, String> {
    matches_in(text, query, options, limit, 0..text.len())
}

/// `pattern` compiled with `options`' case; an error to show.
fn compile(pattern: &str, options: Options) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .case_insensitive(!options.case)
        .multi_line(true)
        .build()
        .map_err(|err| match err {
            regex::Error::Syntax(text) => text.lines().last().unwrap_or("not a regular expression").to_owned(),
            other => other.to_string(),
        })
}

/// `matches`, only those inside `within` (a selection); the text around it still counts for
/// `^`, `\b` and whole words.
pub fn matches_in(text: &str, query: &str, options: Options, limit: usize, within: Range<usize>) -> Result<Vec<Range<usize>>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = if options.regex { query.to_owned() } else { regex::escape(query) };
    let re = compile(&pattern, options)?;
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
            let dfa = DFA::builder().configure(config).syntax(syntax).build(&pattern).ok()?;
            // The longest any match can be (`foo|foobar`: 6 bytes), so the scan stops there.
            let longest = regex_automata::util::syntax::parse_with(&pattern, &syntax).ok().and_then(|hir| hir.properties().maximum_len());
            Some((dfa, longest))
        })
        .flatten()
        .map(|(dfa, longest)| {
            let cache = dfa.create_cache();
            (dfa, cache, longest)
        });
    let after = |i: usize| i + text[i..].chars().next().map_or(1, char::len_utf8);
    let mut out = Vec::new();
    let within = within.start.min(text.len())..within.end.min(text.len());
    let mut from = within.start;
    while out.len() < limit && from <= text.len() {
        let Some(m) = re.find_at(text, from).filter(|m| m.start() < within.end) else { break };
        let whole = match &bounds {
            None => (!m.is_empty()).then(|| m.range()),
            Some(b) if !b[m.start()] => None,
            Some(b) if !m.is_empty() && b[m.end()] => Some(m.range()),
            Some(b) => ends
                .as_mut()
                .and_then(|(dfa, cache, longest)| last_bound_end(dfa, cache, text, m.range(), *longest, b))
                .map(|end| m.start()..end),
        };
        if let Some(range) = whole.filter(|r| r.end <= within.end) {
            from = range.end;
            out.push(range);
        } else {
            // Not a whole word (or empty, or past the selection): look again one character on.
            from = after(m.start());
        }
    }
    Ok(out)
}

/// How far past the regular expression's own match a whole-word match running on into later
/// words is looked for, in bytes, when its matches have no longest length (`fo+ end`): each
/// start that fails scans at most this much more, so a whole-word search stays linear on a
/// long line. A match running on further than that is not found. Most patterns have a longest
/// length (`foo|foobar`, `\d{4}`) and scan only that far from the start.
const LONGER_MATCH: usize = 1024;

/// The last end on a word bound (`bounds`) of any match of `dfa` starting where `found` (the
/// regular expression's own match) does, none empty, up to the first bound past the longest a
/// match can be (`longest` bytes from the start), or [`LONGER_MATCH`] bytes past `found`'s end
/// when unbounded (so the longest such match, which may run into later words); the last one
/// reached when the lazy DFA gives up (a `\b` next to non-ASCII text).
fn last_bound_end(dfa: &DFA, cache: &mut Cache, text: &str, found: Range<usize>, longest: Option<usize>, bounds: &[bool]) -> Option<usize> {
    let start = found.start;
    let reach = longest.map_or(found.end + LONGER_MATCH, |n| (start + n).min(found.end + LONGER_MATCH));
    let reach = reach.min(text.len()).max(start + 1);
    let limit = (reach..=text.len()).find(|&i| bounds[i])?;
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

/// What replaces a match: the replacement as written, or with regular expressions, with the
/// match's groups (`$1`, `${name}`) filled in.
pub struct Replacer {
    with: String,
    /// The regular expression, and the same held to a whole match (`\A(?:…)\z`), for the groups
    /// of a whole-word match that ends past the regular expression's own. That copy is `None`
    /// where it does not compile (a `(?x)` comment would swallow the closing `)`).
    regex: Option<(Regex, Option<Regex>)>,
}

impl Replacer {
    /// `with` for matches of `query` with `options`.
    pub fn new(query: &str, options: Options, with: &str) -> Self {
        let regex = options
            .regex
            .then(|| Some((compile(query, options).ok()?, compile(&format!(r"\A(?:{query})\z"), options).ok())))
            .flatten();
        Replacer { with: with.to_owned(), regex }
    }

    /// What replaces `range`, a match in `text`: itself (the match left as it is) when its
    /// groups cannot be found, never nothing.
    pub fn replacement(&self, text: &str, range: Range<usize>) -> String {
        let Some((re, whole)) = &self.regex else {
            return self.with.clone();
        };
        let caps = re
            .captures_at(text, range.start)
            .filter(|c| c.get(0).is_some_and(|m| m.range() == range))
            .or_else(|| whole.as_ref()?.captures(&text[range.clone()]));
        let Some(caps) = caps else {
            return text[range].to_owned();
        };
        let mut out = String::new();
        caps.expand(&self.with, &mut out);
        out
    }
}

/// Replace All as one edit: the range from the first match's start to the last one's end, and
/// what it becomes.
pub fn replace_all(text: &str, matches: &[Range<usize>], with: &Replacer) -> Option<(Range<usize>, String)> {
    let span = matches.first()?.start..matches.last()?.end;
    let mut out = String::with_capacity(span.len());
    let mut at = span.start;
    for m in matches {
        out.push_str(&text[at..m.start]);
        out.push_str(&with.replacement(text, m.clone()));
        at = m.end;
    }
    Some((span, out))
}

/// `scope` once `edit` became `new_len` bytes: text put at its start or replaced in it is in
/// it, text put at its end is not.
fn followed(scope: Range<usize>, edit: &Range<usize>, new_len: usize) -> Range<usize> {
    let delta = new_len as isize - edit.len() as isize;
    let follow = |p: usize| match p {
        p if p <= edit.start => p,
        p if p >= edit.end => p.saturating_add_signed(delta),
        _ => edit.start + new_len,
    };
    follow(scope.start)..follow(scope.end)
}

/// What a search was run for: the text's version, the query, the options and the selection
/// searched in.
type Key = (u64, String, Options, Option<Range<usize>>);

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
    /// The selection In selection searches, followed through edits.
    scope: Option<Range<usize>>,
    /// The selection when the bar was opened, followed through edits: what In selection
    /// searches while the selection is a match the bar selected (typing selects one).
    opened_on: Option<Range<usize>>,
    /// The match the bar last selected.
    selected: Option<Range<usize>>,
    /// Replace's step gets the selection the background search picks, for Redo.
    redo_after_search: bool,
    /// The focus of each of `BUTTONS`.
    buttons: [FocusHandle; BUTTONS.len()],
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
            scope: None,
            opened_on: None,
            selected: None,
            redo_after_search: false,
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            _subscriptions: vec![typed],
        }
    }

    /// `edit` became `new_len` bytes: the selection searched in follows it.
    pub(super) fn follow_edit(&mut self, edit: &Range<usize>, new_len: usize) {
        if let Some(scope) = self.scope.take() {
            self.scope = Some(followed(scope, edit, new_len));
        }
        if let Some(opened_on) = self.opened_on.take() {
            self.opened_on = Some(followed(opened_on, edit, new_len));
        }
        self.selected = None;
        // Another edit (an Undo) is the last step now, its selection to keep.
        self.redo_after_search = false;
        self.select_from = None;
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
        let scope = self.find.scope.clone().filter(|_| self.find.options.in_selection);
        (self.version, self.find.query.read(cx).text().to_owned(), self.find.options, scope)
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
        let (_, query, options, scope) = key.clone();
        let task = cx.spawn(async move |editor, cx| {
            let found = cx
                .background_spawn(async move { search_text(&rope.to_string(), &query, options, scope, SHOWN_MATCHES + 1) })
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
        if std::mem::take(&mut self.find.redo_after_search) {
            // Redo comes back to it, as Replace left it.
            self.history.set_after(self.selection());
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
        let found = search_text(&self.rope.to_string(), &key.1, key.2, key.3.clone(), SHOWN_MATCHES + 1);
        self.find.task = Some((key, Task::ready(())));
        self.searched(found, cx);
    }

    /// Every match for the text as it is now, past `SHOWN_MATCHES` too (for a Replace).
    fn current_matches(&mut self, cx: &mut Context<Self>) -> Vec<Range<usize>> {
        self.settle(cx);
        if !self.find.capped {
            return self.find.matches.clone();
        }
        let (_, query, options, scope) = self.find_key(cx);
        search_text(&self.rope.to_string(), &query, options, scope, usize::MAX).unwrap_or_default()
    }

    /// Selects match `ix`, shown with rows around it.
    fn select_match(&mut self, ix: usize) {
        if let Some(m) = self.find.matches.get(ix) {
            self.find.selected = Some(m.clone());
            self.sel = m.clone();
            self.reversed = false;
            self.moved();
            self.reveal_padded = true;
        }
    }

    /// The replacer for the query, options and replacement as they are.
    fn replacer(&self, cx: &App) -> Replacer {
        Replacer::new(self.find.query.read(cx).text(), self.find.options, self.find.with.read(cx).text())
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
        if self.find.selected.as_ref() != Some(&self.sel) {
            self.find.opened_on = Some(self.sel.clone());
        }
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
        self.find.options.in_selection = false;
        self.find.scope = None;
        self.find.opened_on = None;
        self.find.selected = None;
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
        let mut recorded = false;
        if found.binary_search_by(|m| m.start.cmp(&self.sel.start)).is_ok_and(|ix| found[ix] == self.sel) {
            let with = self.replacer(cx).replacement(&self.rope.to_string(), self.sel.clone());
            recorded = self.edit(self.sel.clone(), &with, false, window, cx);
        }
        if recorded {
            // Then on to the next match, from the caret, once the text is searched again.
            self.find.select_from = Some(self.sel.end);
            self.find.redo_after_search = true;
            self.search(cx);
        } else if let Some(ix) = next(&self.find.matches, self.sel.end) {
            // Nothing replaced (not on a match, or the match left as it is): on to the next.
            self.select_match(ix);
        }
        cx.notify();
    }

    fn replace_everywhere(&mut self, _: &ReplaceAll, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.current_matches(cx);
        let text = self.rope.to_string();
        let Some((range, new)) = replace_all(&text, &found, &self.replacer(cx)) else {
            return window.play_system_bell();
        };
        self.edit(range, &new, false, window, cx);
        self.search(cx);
    }

    fn toggle(&mut self, option: fn(&mut Options) -> &mut bool, cx: &mut Context<Self>) {
        let on = option(&mut self.find.options);
        *on = !*on;
        self.find.select_from = Some(anchor(self.sel.start, self.view_range()));
        self.search(cx);
        cx.notify();
    }

    /// In selection on, for the selection as it is now (a bell when nothing is selected), or off.
    /// A match the bar selected stands for the selection the bar was opened on.
    fn toggle_in_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sel = match &self.find.opened_on {
            Some(opened_on) if self.find.selected.as_ref() == Some(&self.sel) => opened_on.clone(),
            _ => self.sel.clone(),
        };
        if self.find.options.in_selection {
            self.find.scope = None;
        } else if sel.is_empty() {
            return window.play_system_bell();
        } else {
            self.find.scope = Some(sel);
        }
        self.toggle(|o| &mut o.in_selection, cx);
    }

    /// The find bar's fields, then its buttons, in Tab's order; none while the bar is closed.
    /// A host moving the focus between the parts of its window (F6) takes them as one part,
    /// entered at the first (the find field).
    pub fn find_bar_controls(&self, cx: &App) -> Vec<FocusHandle> {
        if self.find.open { self.bar_controls(cx) } else { Vec::new() }
    }

    /// The fields, then the buttons shown, in Tab's order.
    fn bar_controls(&self, cx: &App) -> Vec<FocusHandle> {
        let mut controls = vec![self.find.query.focus_handle(cx)];
        if self.find.replacing {
            controls.push(self.find.with.focus_handle(cx));
        }
        let shown = if self.find.replacing { BUTTONS.len() } else { FIND_ROW };
        controls.extend(self.find.buttons[..shown].iter().cloned());
        controls
    }

    /// The focus to the bar's next control (`forward`) or its previous one, round again.
    fn step_control(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let controls = self.bar_controls(cx);
        let count = controls.len();
        let next = match controls.iter().position(|c| c.contains_focused(window, cx)) {
            Some(at) if forward => (at + 1) % count,
            Some(at) => (at + count - 1) % count,
            None => 0,
        };
        window.focus(&controls[next], cx);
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
        let bar_context = if in_replacement { "FindBar Replacement" } else { "FindBar" };
        let contexts: Vec<gpui::KeyContext> = [self.options().key_context(), bar_context]
            .into_iter()
            .filter_map(|c| gpui::KeyContext::parse(c).ok())
            .collect();
        let shortcut = |action: &dyn gpui::Action, field: &gpui::FocusHandle, fallback: &str| {
            let mut bound = window.bindings_for_action_in(action, field);
            bound.extend(handed_on(&keymap.borrow(), action, &bound, &contexts));
            let keys = |text: fn(&[gpui::KeyBinding], &str) -> SharedString| text(&bound, fallback);
            Some((keys(crate::keys::shortcut_text), keys(crate::keys::shortcut_aria)))
        };
        let accent = hsla(c.accent);
        // `ix` in `BUTTONS`.
        let button = |ix: usize, label: &'static str, name: &'static str, keys: Option<(SharedString, SharedString)>| {
            let focus = &self.find.buttons[ix];
            let tooltip = match &keys {
                Some((text, _)) => Tooltip::new(name).keys(text.clone()),
                None => Tooltip::new(name),
            }
            .focus(focus);
            // Enter and Space press it (`keys.rs` takes the bar's Enter away in "Button"), and a
            // click leaves the focus in the field.
            crate::theme::focus_button(div().id(BUTTONS[ix]), focus, accent.opacity(0.7))
                .role(gpui::Role::Button)
                .aria_label(name)
                .when_some(tooltips.as_ref(), |b, layer| b.with_tooltip_label(layer, tooltip))
                // After the tooltip's, which reads its text: chords left out.
                .when_some(keys, |b, (_, aria)| b.aria_keyshortcuts(aria))
                // The focus ring's border inside the padding it replaces.
                .px(px(6.))
                .py(px(2.))
                .rounded_md()
                .text_color(hsla(c.text))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(c.surface)))
                .child(label)
        };
        let toggle = |ix: usize, label: &'static str, name: &'static str, keys: Option<(SharedString, SharedString)>, on: bool| {
            button(ix, label, name, keys)
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .when(on, |b| b.bg(hsla(c.selection)))
        };
        // Wrapping, so a narrow half (side by side) keeps its buttons inside it.
        let row = || div().flex().flex_row().flex_wrap().items_center().gap_1();
        let find_row = row()
            .child(self.find.query.clone())
            .child(button(0, "↑", "Previous match", shortcut(&FindPrevious, &query, "Shift+Enter Shift+F3")).on_click(cx.listener(|e, _, w, cx| e.go(false, w, cx))))
            .child(button(1, "↓", "Next match", shortcut(&FindNext, &query, "Enter F3")).on_click(cx.listener(|e, _, w, cx| e.go(true, w, cx))))
            .child(
                div()
                    .id("find-count")
                    .role(gpui::Role::Status)
                    .aria_label(SharedString::from(count.clone()))
                    .min_w(px(90.))
                    .text_color(hsla(if self.find.error.is_some() { c.error } else { c.dim }))
                    .child(count),
            )
            .child(toggle(2, "Aa", "Match case", shortcut(&ToggleCase, &query, "Alt+C"), o.case).on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.case, cx))))
            .child(toggle(3, "ab", "Whole words", shortcut(&ToggleWholeWords, &query, "Alt+W"), o.word).underline().on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.word, cx))))
            .child(toggle(4, ".*", "Regular expression", shortcut(&ToggleRegex, &query, "Alt+R"), o.regex).on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.regex, cx))))
            .child(toggle(5, "Sel", "In selection", shortcut(&ToggleInSelection, &query, "Alt+L"), o.in_selection).on_click(cx.listener(|e, _, w, cx| e.toggle_in_selection(w, cx))))
            .child(button(6, "✕", "Close", shortcut(&CloseFind, &query, "Escape")).on_click(cx.listener(|e, _, w, cx| e.close_find(&CloseFind, w, cx))));
        let replace_row = self.find.replacing.then(|| {
            row()
                .child(self.find.with.clone())
                .child(button(7, "Replace", "Replace", shortcut(&ReplaceOne, &with, "Enter")).on_click(cx.listener(|e, _, w, cx| e.replace_one(&ReplaceOne, w, cx))))
                // No key replaces all.
                .child(button(8, "Replace All", "Replace all", None).on_click(cx.listener(|e, _, w, cx| e.replace_everywhere(&ReplaceAll, w, cx))))
        });
        div()
            .id("find-bar")
            .role(gpui::Role::Search)
            .aria_label("Find in the note")
            .key_context(bar_context)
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
            .on_action(cx.listener(|e, _: &NextControl, w, cx| e.step_control(true, w, cx)))
            .on_action(cx.listener(|e, _: &PreviousControl, w, cx| e.step_control(false, w, cx)))
            .on_action(cx.listener(|e, _: &ToggleCase, _, cx| e.toggle(|o| &mut o.case, cx)))
            .on_action(cx.listener(|e, _: &ToggleWholeWords, _, cx| e.toggle(|o| &mut o.word, cx)))
            .on_action(cx.listener(|e, _: &ToggleRegex, _, cx| e.toggle(|o| &mut o.regex, cx)))
            .on_action(cx.listener(|e, _: &ToggleInSelection, w, cx| e.toggle_in_selection(w, cx)))
            .child(find_row)
            .children(replace_row)
    }
}

/// The search `matches_in` runs: in `scope` when there is one, else in the whole text.
fn search_text(text: &str, query: &str, options: Options, scope: Option<Range<usize>>, limit: usize) -> Result<Vec<Range<usize>>, String> {
    matches_in(text, query, options, limit, scope.unwrap_or(0..text.len()))
}

/// The keymap's Enter and Shift+Enter for `action` not in `bound` that work in the bar
/// (`contexts`, the editor's and the bar's): a one-line `Input` binds them itself, which hides
/// the bar's from `bindings_for_action_in`, but hands them on.
fn handed_on(keymap: &gpui::Keymap, action: &dyn gpui::Action, bound: &[gpui::KeyBinding], contexts: &[gpui::KeyContext]) -> Vec<gpui::KeyBinding> {
    let enter = |binding: &&gpui::KeyBinding| match binding.keystrokes() {
        [stroke] => stroke.key() == "enter" && (!stroke.modifiers().modified() || *stroke.modifiers() == gpui::Modifiers::shift()),
        _ => false,
    };
    let fresh = |binding: &&gpui::KeyBinding| !bound.iter().any(|b| b.keystrokes() == binding.keystrokes());
    let here = |binding: &&gpui::KeyBinding| binding.predicate().is_none_or(|p| p.eval(contexts));
    keymap.bindings_for_action(action).filter(enter).filter(fresh).filter(here).cloned().collect()
}

/// A click on a find-bar button presses it and leaves the focus in the find field, where
/// typing goes on (the button's mouse down prevents the focus moving).
#[cfg(test)]
#[test]
fn a_click_on_a_bar_button_leaves_the_focus_in_the_field() {
    use super::pointer_tests::{draw, with_editor};
    use gpui::{Keystroke, Modifiers, MouseDownEvent, MouseUpEvent, PlatformInput};
    with_editor("one two three\n".to_owned(), async |window, cx| {
        window
            .update(cx, |e, w, cx| {
                w.focus(&e.focus, cx);
                e.show_find(false, w, cx);
                e.find.query.update(cx, |f, cx| f.set_text("zzq", cx));
                e.find.options.case = true;
            })
            .unwrap();
        draw(window, cx);
        // Match case is on: its button is the bar's one small square in the selection colour.
        let selection = window.read_with(cx, |e, _| hsla(e.theme.colors.selection)).unwrap();
        let toggle = cx
            .update_window(window.into(), |_, w, _| {
                let scale = w.scale_factor();
                w.rendered_scene()
                    .quads
                    .iter()
                    .filter(|q| q.background.as_solid() == Some(selection) && q.bounds.size.height.0 < 40. * scale)
                    .map(|q| q.bounds.center())
                    .map(|c| gpui::point(px(c.x.0 / scale), px(c.y.0 / scale)))
                    .next_back()
            })
            .unwrap()
            .expect("the Match case button drawn");
        for event in [
            PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: toggle, modifiers: Modifiers::none(), click_count: 1, first_mouse: false }),
            PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: toggle, modifiers: Modifiers::none(), click_count: 1 }),
        ] {
            cx.update_window(window.into(), |_, w, cx| { w.dispatch_event(event, cx); }).unwrap();
        }
        draw(window, cx);
        cx.update_window(window.into(), |_, w, cx| { w.dispatch_keystroke(Keystroke::parse("x").unwrap(), cx); }).unwrap();
        window
            .update(cx, |e, w, cx| {
                assert!(!e.find.options.case, "the click pressed Match case");
                assert!(e.find.query.focus_handle(cx).is_focused(w), "the find field keeps the focus");
                assert_eq!(e.find.query.read(cx).text(), "zzqx", "typing goes on in the field");
            })
            .unwrap();
    });
}

#[cfg(test)]
// A list of one match is a list of byte ranges, not a range to collect.
#[allow(clippy::single_range_in_vec_init)]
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
        // The longest whole-word match from that start, running on into later words.
        assert_eq!(found("foo bar", "fo|foo|foo bar", re), ["foo bar"]);
        assert_eq!(found("foo bar baz qux", "f|foo bar baz", re), ["foo bar baz"]);
        // Not further than `LONGER_MATCH` bytes past the regex's own match.
        let far = format!("fo{} end", "o".repeat(LONGER_MATCH + 10));
        assert!(found(&far, "f|fo+ end", re).is_empty());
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
        let (range, new) = replace_all(text, &found, &Replacer::new("سلام", Options::default(), "درود")).unwrap();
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
    fn regular_expression_replacements_take_the_groups() {
        let re = Options { regex: true, ..Options::default() };
        let text = "2026-11-29 and 2025-01-02";
        let found = matches(text, r"(\d+)-(?<month>\d+)-(\d+)", re, usize::MAX).unwrap();
        let with = Replacer::new(r"(\d+)-(?<month>\d+)-(\d+)", re, "$3.${month}.$1 $$");
        let (range, new) = replace_all(text, &found, &with).unwrap();
        assert_eq!(new, "29.11.2026 $ and 02.01.2025 $");
        assert_eq!(range, 0..text.len());
        // Persian groups; literal search keeps `$1` as written.
        assert_eq!(Replacer::new("(کتاب)", re, "${1}‌ها").replacement("کتاب", 0.."کتاب".len()), "کتاب‌ها");
        assert_eq!(Replacer::new("a", Options::default(), "$1").replacement("a", 0..1), "$1");
        // A whole-word match ending past the regex's own: its groups from the match alone.
        let word = Options { word: true, ..re };
        let text = "foobar";
        let m = matches(text, "(foo)|(foo)(bar)", word, 9).unwrap();
        assert_eq!(m, [0..6]);
        assert_eq!(Replacer::new("(foo)|(foo)(bar)", word, "$3$2").replacement(text, m[0].clone()), "barfoo");
        // A `(?x)` comment swallows the whole-match copy's `)`: the groups still fill in, and a
        // match whose groups are not found stays as it is, never emptied.
        assert_eq!(Replacer::new("(?x) (f)oo # a comment", re, "${1}x").replacement("foo", 0..3), "fx");
        assert_eq!(Replacer::new("(?x) (foo)|(foo)(bar) # c", word, "$3$2").replacement(text, 0..6), "foobar");
    }

    #[test]
    fn in_selection_finds_only_inside_it_and_follows_edits() {
        let o = Options::default();
        let text = "one two one two one";
        assert_eq!(matches_in(text, "one", o, usize::MAX, 4..15).unwrap(), [8..11]);
        // A match running past the selection's end is not in it.
        assert!(matches_in(text, "one", o, usize::MAX, 4..10).unwrap().is_empty());
        // Whole words still see the text around the selection: "ne" in "one" is no word.
        assert!(matches_in(text, "ne", Options { word: true, ..o }, 9, 1..3).unwrap().is_empty());
        let state = [(0..0, 3), (8..11, 5), (20..30, 0)].map(|(edit, len)| followed(4..15, &edit, len));
        // Text put before it moves it; a match inside it replaced grows it; after it, nothing.
        assert_eq!(state, [7..18, 4..17, 4..15]);
    }

    #[test]
    fn the_enter_keys_the_field_hands_on_are_named() {
        let keymap = gpui::Keymap::new(vec![
            gpui::KeyBinding::new("f3", FindNext, None),
            gpui::KeyBinding::new("enter", FindNext, Some("Editor > FindBar")),
            gpui::KeyBinding::new("ctrl-enter", FindNext, None),
            gpui::KeyBinding::new("shift-enter", FindPrevious, Some("FindBar")),
            // Enter for the action somewhere else (a host's terminal): not the bar's.
            gpui::KeyBinding::new("enter", FindPrevious, Some("Terminal")),
        ]);
        let bar = ["Editor", "FindBar"].map(|c| gpui::KeyContext::parse(c).unwrap());
        let f3 = [gpui::KeyBinding::new("f3", FindNext, None)];
        let typed = |found: Vec<gpui::KeyBinding>| crate::keys::shortcut_text(&found, "");
        assert_eq!(typed(handed_on(&keymap, &FindNext, &f3, &bar)), "Enter");
        assert_eq!(typed(handed_on(&keymap, &FindPrevious, &[], &bar)), "Shift+Enter");
        // Not twice when the field's own bindings list it.
        let both = [f3[0].clone(), gpui::KeyBinding::new("enter", FindNext, None)];
        assert!(handed_on(&keymap, &FindNext, &both, &bar).is_empty());
    }

    /// The bar open on `query` (and `with` to replace with), its search settled.
    fn find_in(e: &mut Editor, query: &str, with: &str, window: &mut gpui::Window, cx: &mut gpui::Context<Editor>) {
        e.show_find(!with.is_empty(), window, cx);
        e.find.query.update(cx, |f, cx| f.set_text(query, cx));
        e.find.with.update(cx, |f, cx| f.set_text(with, cx));
        e.settle(cx);
    }

    #[test]
    fn redo_after_replace_puts_back_the_next_match_selected() {
        crate::editor::pointer_tests::with_editor("a x a x a".to_owned(), async move |window, cx| {
            window
                .update(cx, |e, window, cx| {
                    find_in(e, "a", "bb", window, cx);
                    e.select_match(0);
                    e.replace_one(&ReplaceOne, window, cx);
                    assert!(e.find.task.is_some(), "the text searched again in the background");
                    e.settle(cx);
                    assert_eq!((e.text().as_str(), e.sel.clone()), ("bb x a x a", 5..6), "on to the next match");
                    e.undo(&super::super::Undo, window, cx);
                    assert_eq!((e.text().as_str(), e.sel.clone()), ("a x a x a", 0..1));
                    e.redo(&super::super::Redo, window, cx);
                    assert_eq!((e.text().as_str(), e.sel.clone()), ("bb x a x a", 5..6), "as Replace left it");
                })
                .unwrap();
        });
    }

    #[test]
    fn in_selection_searches_the_selection_it_was_turned_on_with() {
        crate::editor::pointer_tests::with_editor("one two one two one".to_owned(), async move |window, cx| {
            window
                .update(cx, |e, window, cx| {
                    e.select(4, 15, cx);
                    find_in(e, "one", "1", window, cx);
                    e.toggle_in_selection(window, cx);
                    e.settle(cx);
                    assert_eq!(e.find.matches, [8..11]);
                    assert_eq!(e.sel, 8..11, "its first match selected");
                    // Replace All replaces only there; the selection searched follows the edit.
                    e.replace_everywhere(&ReplaceAll, window, cx);
                    assert_eq!(e.text(), "one two 1 two one");
                    assert_eq!(e.find.scope, Some(4..13));
                    // Off: the whole note again.
                    e.toggle_in_selection(window, cx);
                    e.settle(cx);
                    assert_eq!(e.find.matches, [0..3, 14..17]);
                })
                .unwrap();
        });
    }

    #[test]
    fn in_selection_after_typing_searches_the_selection_the_bar_opened_on() {
        crate::editor::pointer_tests::with_editor("one two one two one".to_owned(), async move |window, cx| {
            window
                .update(cx, |e, window, cx| {
                    e.select(4, 15, cx);
                    e.show_find(false, window, cx);
                    e.find.query.update(cx, |f, cx| f.set_text("one", cx));
                })
                .unwrap();
            // Typing (the field's change, heard once the update ends) selected its first match.
            window
                .update(cx, |e, window, cx| {
                    e.settle(cx);
                    assert_eq!(e.sel, 8..11, "typing selected a match");
                    e.toggle_in_selection(window, cx);
                    assert_eq!(e.find.scope, Some(4..15), "the selection from before typing");
                    // A selection made since is the one searched.
                    e.toggle_in_selection(window, cx);
                    e.select(0, 7, cx);
                    e.toggle_in_selection(window, cx);
                    assert_eq!(e.find.scope, Some(0..7));
                })
                .unwrap();
        });
    }

    #[test]
    fn a_match_found_below_shows_with_rows_under_it() {
        let lines: Vec<String> = (0..300).map(|i| format!("line {i}")).collect();
        crate::editor::pointer_tests::with_editor(lines.join("\n"), async move |window, cx| {
            window
                .update(cx, |e, _, _| {
                    let at = e.line_start(150);
                    e.find.matches = vec![at..at + 4];
                    e.select_match(0);
                })
                .unwrap();
            crate::editor::pointer_tests::draw(window, cx);
            window
                .read_with(cx, |e, _| {
                    let shown = e.laid_out().iter().find(|s| s.line == 150).expect("line 150 drawn");
                    let below = e.view_bottom - (shown.top + shown.height);
                    assert!(below >= shown.line_height - px(0.5), "a row under the match: {below:?}");
                })
                .unwrap();
        });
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

    /// Tab through the replace bar: the fields, then every button, round again; Shift+Tab
    /// back. A button the keys reached shows its tooltip and its ring, and Enter or Space
    /// presses it (not Find Next).
    #[test]
    fn tab_goes_through_the_fields_then_the_buttons_and_enter_presses_one() {
        use gpui::{AsyncApp, Keystroke, PlatformInput, WindowHandle};
        use std::time::Duration;
        fn press(window: WindowHandle<Editor>, keys: &'static str, cx: &mut AsyncApp) {
            let keystroke = Keystroke::parse(keys).unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(keystroke.clone(), cx);
                window.dispatch_event(PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
            })
            .unwrap();
            crate::editor::pointer_tests::draw(window, cx);
        }
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();
        crate::editor::pointer_tests::with_editor("one two one".to_owned(), async move |window, cx| {
            cx.update(|cx| crate::bind_default_keys(cx, crate::keys::DEFAULT_CONTEXT).unwrap());
            window
                .update(cx, |e, window, cx| {
                    let style = e.theme.clone();
                    let layer = cx.new(|cx| {
                        let mut layer = TooltipLayer::new(style, window, cx);
                        layer.set_timing(crate::tooltip::Timing { show_delay: Duration::from_millis(50), ..Default::default() });
                        layer
                    });
                    e.set_tooltips(Some(layer), cx);
                    window.focus(&e.focus_handle(cx), cx);
                    window.dispatch_action(Box::new(Replace), cx);
                })
                .unwrap();
            crate::editor::pointer_tests::draw(window, cx);
            // Which control has the focus: 0 the find field, 1 the replace field, 2.. `BUTTONS`.
            let focused = |cx: &mut AsyncApp| {
                window
                    .update(cx, |e, window, cx| e.bar_controls(cx).iter().position(|c| c.contains_focused(window, cx)))
                    .unwrap()
            };
            let mut order = vec![focused(cx)];
            for _ in 0..BUTTONS.len() + 2 {
                press(window, "tab", cx);
                order.push(focused(cx));
            }
            press(window, "shift-tab", cx);
            order.push(focused(cx));
            log.borrow_mut().push(order);

            // Back to Match case (the third button), whose tooltip shows.
            for _ in 0..6 {
                press(window, "shift-tab", cx);
            }
            assert_eq!(focused(cx), Some(4), "Match case");
            cx.background_executor().timer(Duration::from_millis(120)).await;
            crate::editor::pointer_tests::draw(window, cx);
            let tip = window.read_with(cx, |e, cx| e.find.tooltips.as_ref().and_then(|t| t.read(cx).shown().cloned())).unwrap();
            assert_eq!(tip.as_deref(), Some("Match case"));
            let before = window.read_with(cx, |e, _| e.sel.clone()).unwrap();
            press(window, "enter", cx);
            window
                .read_with(cx, |e, _| {
                    assert!(e.find.options.case, "Enter pressed it");
                    assert_eq!(e.sel, before, "and went to no match");
                })
                .unwrap();
            press(window, "space", cx);
            window.read_with(cx, |e, _| assert!(!e.find.options.case, "Space pressed it again")).unwrap();
            assert_eq!(focused(cx), Some(4), "the focus stays on it");
        });
        let mut all: Vec<Option<usize>> = (0..BUTTONS.len() + 2).map(Some).collect();
        all.extend([Some(0), Some(BUTTONS.len() + 1)]);
        assert_eq!(*seen.borrow(), [all]);
    }
}
