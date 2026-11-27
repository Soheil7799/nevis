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
    App, AppContext, Context, Entity, Focusable, KeyBinding, MouseButton, SharedString,
    Subscription, Task, Window, actions, div, prelude::*, px,
};
use regex::RegexBuilder;

use super::Editor;
use crate::field::{self, Field};
use crate::theme::{Style, hsla};

actions!(
    find,
    [
        /// Opens the find bar, with the selected text when it is one line.
        Find,
        /// Opens the find bar with the replace field.
        Replace,
        FindNext,
        FindPrevious,
        CloseFind,
        /// Replaces the current match and goes to the next one.
        ReplaceOne,
        ReplaceAll,
        ToggleCase,
        ToggleWholeWords,
        ToggleRegex,
        /// Between the find field and the replace field.
        SwitchField,
    ]
);

pub fn bind_keys(cx: &mut App) {
    field::bind_keys(cx);
    // "Note" is the editor with its bar: these work in either.
    let note = Some("Note");
    let bar = Some("FindBar");
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Find, note),
        KeyBinding::new("ctrl-h", Replace, note),
        KeyBinding::new("f3", FindNext, note),
        KeyBinding::new("ctrl-g", FindNext, note),
        KeyBinding::new("shift-f3", FindPrevious, note),
        KeyBinding::new("ctrl-shift-g", FindPrevious, note),
        KeyBinding::new("escape", CloseFind, bar),
        KeyBinding::new("enter", FindNext, Some("FindBar && !Replacement")),
        KeyBinding::new("shift-enter", FindPrevious, Some("FindBar && !Replacement")),
        KeyBinding::new("enter", ReplaceOne, Some("Replacement")),
        KeyBinding::new("alt-c", ToggleCase, bar),
        KeyBinding::new("alt-w", ToggleWholeWords, bar),
        KeyBinding::new("alt-r", ToggleRegex, bar),
        KeyBinding::new("tab", SwitchField, bar),
        KeyBinding::new("shift-tab", SwitchField, bar),
    ]);
}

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
    // Unicode word boundaries: Persian letters and the zero-width non-joiner are word characters.
    let pattern = if options.word { format!(r"\b(?:{pattern})\b") } else { pattern };
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!options.case)
        .multi_line(true)
        .build()
        .map_err(|err| match err {
            regex::Error::Syntax(text) => text.lines().last().unwrap_or("not a regular expression").to_owned(),
            other => other.to_string(),
        })?;
    Ok(re
        .find_iter(text)
        .filter(|m| !m.is_empty())
        .take(limit)
        .map(|m| m.range())
        .collect())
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
    query: Entity<Field>,
    with: Entity<Field>,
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
    _subscriptions: Vec<Subscription>,
}

impl FindState {
    pub fn new(style: &Style, cx: &mut Context<Editor>) -> Self {
        let query = cx.new(|cx| Field::new("Find", "Find", style.clone(), cx));
        let with = cx.new(|cx| Field::new("Replace with", "Replace with", style.clone(), cx));
        let typed = cx.subscribe(&query, |editor, _, _: &field::Changed, cx| {
            editor.find.select_from = Some(editor.sel.start);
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
    fn find_key(&self, cx: &App) -> Key {
        (self.version, self.find.query.read(cx).text.clone(), self.find.options)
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
        let selected = self.selected_text();
        let query = self.find.query.clone();
        query.update(cx, |field, cx| {
            if !selected.is_empty() && !selected.contains('\n') {
                field.set_text(&selected, cx);
            } else {
                let text = field.text.clone();
                field.set_text(&text, cx);
            }
        });
        self.find.open = true;
        self.find.replacing = replacing;
        window.focus(&query.focus_handle(cx), cx);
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
        if self.find.query.read(cx).text.is_empty() {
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
            let with = self.find.with.read(cx).text.clone();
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
        let with = self.find.with.read(cx).text.clone();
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
        self.find.select_from = Some(self.sel.start);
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
        if self.find.query.read(cx).text.is_empty() || self.find.found.is_none() {
            return String::new();
        }
        let more = if self.find.capped { "+" } else { "" };
        match found.binary_search_by(|m| m.start.cmp(&self.sel.start)) {
            _ if found.is_empty() => "No results".to_owned(),
            Ok(ix) if found[ix] == self.sel => format!("{} of {}{more}", ix + 1, found.len()),
            _ => format!("{}{more} found", found.len()),
        }
    }

    /// The note with its find bar, and the keys for both.
    pub(super) fn with_find_bar(&self, note: impl IntoElement, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let bar = if self.find.open { Some(self.find_bar(window, cx)) } else { None };
        div()
            .key_context("Note")
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|e, _: &Find, w, cx| e.show_find(false, w, cx)))
            .on_action(cx.listener(|e, _: &Replace, w, cx| e.show_find(true, w, cx)))
            .on_action(cx.listener(|e, _: &FindNext, w, cx| e.go(true, w, cx)))
            .on_action(cx.listener(|e, _: &FindPrevious, w, cx| e.go(false, w, cx)))
            .children(bar)
            .child(div().flex_1().min_h_0().child(note))
    }

    fn find_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let c = self.theme.colors.clone();
        let o = self.find.options;
        let in_replacement = self.find.with.focus_handle(cx).contains_focused(window, cx);
        let count = self.count(cx);
        let button = |id: &'static str, label: &'static str, name: &'static str, keys: &'static str| {
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(name)
                .aria_keyshortcuts(keys)
                .px_2()
                .py_1()
                .rounded_md()
                .text_color(hsla(c.text))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(c.surface)))
                .child(label)
        };
        let toggle = |id: &'static str, label: &'static str, name: &'static str, keys: &'static str, on: bool| {
            button(id, label, name, keys)
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .when(on, |b| b.bg(hsla(c.selection)))
        };
        // Wrapping, so a narrow half (side by side) keeps its buttons inside it.
        let row = || div().flex().flex_row().flex_wrap().items_center().gap_1();
        let find_row = row()
            .child(self.find.query.clone())
            .child(button("find-previous", "↑", "Previous match", "Shift+Enter Shift+F3").on_click(cx.listener(|e, _, w, cx| e.go(false, w, cx))))
            .child(button("find-next", "↓", "Next match", "Enter F3").on_click(cx.listener(|e, _, w, cx| e.go(true, w, cx))))
            .child(
                div()
                    .id("find-count")
                    .role(gpui::Role::Status)
                    .aria_label(SharedString::from(count.clone()))
                    .min_w(px(90.))
                    .text_color(hsla(if self.find.error.is_some() { c.error } else { c.dim }))
                    .child(count),
            )
            .child(toggle("find-case", "Aa", "Match case", "Alt+C", o.case).on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.case, cx))))
            .child(toggle("find-word", "ab", "Whole words", "Alt+W", o.word).underline().on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.word, cx))))
            .child(toggle("find-regex", ".*", "Regular expression", "Alt+R", o.regex).on_click(cx.listener(|e, _, _, cx| e.toggle(|o| &mut o.regex, cx))))
            .child(button("find-close", "✕", "Close", "Escape").on_click(cx.listener(|e, _, w, cx| e.close_find(&CloseFind, w, cx))));
        let replace_row = self.find.replacing.then(|| {
            row()
                .child(self.find.with.clone())
                .child(button("replace-one", "Replace", "Replace", "Enter").on_click(cx.listener(|e, _, w, cx| e.replace_one(&ReplaceOne, w, cx))))
                .child(button("replace-all", "Replace All", "Replace all", "").on_click(cx.listener(|e, _, w, cx| e.replace_everywhere(&ReplaceAll, w, cx))))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;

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
        history.record(range.start, old, new, 0..0, false);
        let step = history.undo().unwrap();
        after.replace_range(step.start..step.start + step.new.len(), &step.old);
        assert_eq!(after, text);
        assert!(history.undo().is_none());
    }
}
