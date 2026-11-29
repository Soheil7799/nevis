//! Writing aids, as GTK nevis has them: its own (Markdown lists and quotes continue on Enter,
//! table cells by Tab / Shift+Tab / Enter, Ctrl+K links; `src/editor.rs`) and GtkSourceView
//! 5.22's, which GTK nevis turns on (auto-indent, Tab to the next stop in spaces, Tab and
//! Shift+Tab indent and unindent lines, smart Backspace and Ctrl+Backspace in the indent,
//! Alt+↑ ↓ move lines). Each aid is one `Change`, so one undo step.
//!
//! From gpui-kit (`crates/base/src/input`) come the ones GTK nevis lacks: brackets and quotes
//! typed in pairs (`auto_close`, `pair_backspace`), Enter splitting a bracket pair in code,
//! Ctrl+Delete stopping at a line break or blanks, and Tab nesting a list item. The bracket
//! table and its rules are adapted from gpui-kit under the Apache License 2.0 (the notice is
//! above `AutoClosed`).
//!
//! Offsets are bytes in the rope; tab stops are 4 columns wide, a tab counting to the next one.

use std::ops::Range;

use nevis_core::{links, lists, tables};
use ropey::Rope;

const TAB: usize = 4;

/// An aid's edit: `range` becomes `text`, then `sel` is selected (the caret at its start when
/// `reversed`, else at its end).
#[derive(Debug, PartialEq)]
pub struct Change {
    /// The bytes replaced.
    pub range: Range<usize>,
    /// What replaces them.
    pub text: String,
    /// The selection after the edit.
    pub sel: Range<usize>,
    /// The caret is at `sel`'s start.
    pub reversed: bool,
}

impl Change {
    /// `text` over `range`, the caret after it.
    fn typed(range: Range<usize>, text: String) -> Self {
        let at = range.start + text.len();
        Change { range, text, sel: at..at, reversed: false }
    }
}

fn line_text(rope: &Rope, ix: usize) -> String {
    let mut text = rope.line(ix).to_string();
    if text.ends_with('\n') {
        text.pop();
    }
    text
}

/// Where line `ix` starts, and its text.
fn line(rope: &Rope, ix: usize) -> (usize, String) {
    (rope.line_to_byte(ix), line_text(rope, ix))
}

fn leading_space(text: &str) -> &str {
    &text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
}

/// How many columns `text` takes, tabs to the next stop.
/// One indent level for a line indented by `indent`: a tab where it starts with one, else
/// `TAB` spaces.
fn indent_unit(indent: &str) -> String {
    if indent.starts_with('\t') { "\t".into() } else { " ".repeat(TAB) }
}

fn columns(text: &str) -> usize {
    text.chars().fold(0, |col, c| if c == '\t' { col + TAB - col % TAB } else { col + 1 })
}

/// Whether line `ix` is in the front matter or a fenced code block, where the Markdown aids
/// stay off (as GTK nevis's `in_code`).
///
/// shortcut: scans the fences from the top on each key; ask Live Preview's `style::spans`
/// once ticket 08 keeps them for the note.
pub fn in_code(rope: &Rope, ix: usize) -> bool {
    let lines = rope.len_lines();
    let mut from = 0;
    if line_text(rope, 0).trim_end() == "---"
        && let Some(end) = (1..lines).find(|&i| matches!(line_text(rope, i).trim_end(), "---" | "..."))
    {
        if ix <= end {
            return true;
        }
        from = end + 1;
    }
    // The open fence: its character and length.
    let mut open: Option<(char, usize)> = None;
    for i in from..=ix.min(lines - 1) {
        let text = line_text(rope, i);
        let indent = text.len() - text.trim_start_matches(' ').len();
        let rest = &text[indent..];
        let mark = rest.chars().next().filter(|c| indent <= 3 && matches!(c, '`' | '~'));
        let run = mark.map_or(0, |c| rest.chars().take_while(|&d| d == c).count());
        match (open, mark) {
            (None, Some(c)) if run >= 3 && !(c == '`' && rest[run..].contains('`')) => open = Some((c, run)),
            (Some((c, length)), Some(d)) if c == d && run >= length && rest[run..].trim().is_empty() => {
                if i == ix {
                    return true;
                }
                open = None;
            }
            _ => {}
        }
    }
    open.is_some()
}

/// The table step from the caret's cell (Tab, Shift+Tab, Enter or a table command): the table
/// written again with its columns lined up, and the next cell's text selected to type over;
/// `None` when the caret is not in a table.
pub fn table(rope: &Rope, caret: usize, how: tables::Edit) -> Option<Change> {
    let ix = rope.byte_to_line(caret);
    let piped = |i: usize| {
        let text = line_text(rope, i);
        !text.trim().is_empty() && text.contains('|')
    };
    if !piped(ix) {
        return None;
    }
    let (mut low, mut high) = (ix, ix);
    while low > 0 && piped(low - 1) {
        low -= 1;
    }
    while high + 1 < rope.len_lines() && piped(high + 1) {
        high += 1;
    }
    let texts: Vec<String> = (low..=high).map(|i| line_text(rope, i)).collect();
    let lines: Vec<&str> = texts.iter().map(String::as_str).collect();
    let (first, last) = tables::around(&lines, ix - low)?;
    let table = tables::Table::parse(lines.get(first..=last)?)?;
    let here = lines[ix - low];
    let column = here.get(..caret - rope.line_to_byte(ix))?.chars().count();
    let (written, at, cells) = table.step((ix - low).checked_sub(first)?, tables::cell_at(here, column), how);
    // A table in a list item keeps its indent.
    let indent = leading_space(lines[first]);
    let written: Vec<String> = written.iter().map(|line| format!("{indent}{line}")).collect();
    let start = rope.line_to_byte(low + first);
    let range = start..rope.line_to_byte(low + last) + lines[last].len();
    let mut text = written.join("\n");
    if at == tables::AFTER {
        // Out of the table (Enter on an empty last row): onto a new line under it.
        text.push('\n');
        text.push_str(indent);
        return Some(Change::typed(range, text));
    }
    let row_start = start + written.get(..at)?.iter().map(|line| line.len() + 1).sum::<usize>();
    let row = written.get(at)?;
    let byte = |chars: usize| {
        row.char_indices().nth(indent.chars().count() + chars).map_or(row.len(), |(i, _)| i)
    };
    let sel = row_start + byte(cells.start)..row_start + byte(cells.end);
    Some(Change { range, text, sel, reversed: false })
}

/// Enter: a new table row, a list or quote continued (or ended on an empty item) in Markdown
/// outside code; else a line break taking the line's indent, as GtkSourceView's auto-indent.
/// `code`: the file has a syntax (a code file, not plain text).
pub fn enter(rope: &Rope, sel: Range<usize>, caret: usize, markdown: bool, code: bool, continue_lists: bool) -> Change {
    let ix = rope.byte_to_line(caret);
    let (start, text) = line(rope, ix);
    let fenced = markdown && in_code(rope, ix);
    let markdown = markdown && !fenced;
    if markdown && let Some(change) = table(rope, caret, tables::Edit::NewRow) {
        return change;
    }
    if !sel.is_empty() {
        return Change::typed(sel, "\n".into());
    }
    let (before, after) = text.split_at(caret - start);
    if markdown && continue_lists {
        match lists::on_enter(before, after) {
            Some(lists::Enter::Continue(prefix)) => return Change::typed(caret..caret, format!("\n{prefix}")),
            Some(lists::Enter::Replace(line)) => return Change::typed(start..start + text.len(), line),
            None => {}
        }
    }
    if caret == start {
        return Change::typed(sel, "\n".into());
    }
    let indent = leading_space(before);
    // In a code file or a fenced code block, between a bracket pair: the closer on a line of its
    // own, the caret on an indented line between (gpui-kit `enter`, base/state.rs:2552-2600).
    let split = (fenced || (code && !markdown))
        && BRACKETS.iter().any(|&(open, close)| before.ends_with(open) && after.starts_with(close));
    if split {
        let inner = format!("\n{indent}{}", indent_unit(indent));
        let at = caret + inner.len();
        return Change { range: caret..caret, text: format!("{inner}\n{indent}"), sel: at..at, reversed: false };
    }
    // The indent of the line so far, and the spaces after the caret dropped.
    let skipped = leading_space(after).len();
    Change::typed(caret..caret + skipped, format!("\n{indent}"))
}

/// The lines a selection covers: its first and last, less a last one it only reaches the start of.
fn covered(rope: &Rope, sel: &Range<usize>) -> (usize, usize) {
    let first = rope.byte_to_line(sel.start);
    let last = rope.byte_to_line(sel.end);
    if last > first && rope.line_to_byte(last) == sel.end { (first, last - 1) } else { (first, last) }
}

/// Lines `first..=last` rewritten by `each` (a line to its new text and the edit made in it:
/// at a byte, so many bytes taken out and so many put in), the selection following the text
/// as GTK's marks do.
fn rewrite_lines(
    rope: &Rope,
    sel: Range<usize>,
    reversed: bool,
    (first, last): (usize, usize),
    each: impl Fn(&str) -> (String, usize, usize, usize),
) -> Option<Change> {
    let start = rope.line_to_byte(first);
    let mut text = String::new();
    let mut edits = Vec::new();
    let mut old_end = start;
    for ix in first..=last {
        let (line_start, line) = line(rope, ix);
        let (new, at, removed, added) = each(&line);
        if removed + added > 0 {
            edits.push((line_start + at, removed, added));
        }
        if ix > first {
            text.push('\n');
        }
        text.push_str(&new);
        old_end = line_start + line.len();
    }
    if edits.is_empty() {
        return None;
    }
    let follow = |p: usize| {
        let mut moved = p;
        for &(at, removed, added) in &edits {
            if p >= at + removed {
                moved = moved + added - removed;
            } else if p > at {
                moved -= p - at;
            }
        }
        moved
    };
    Some(Change { range: start..old_end, text, sel: follow(sel.start)..follow(sel.end), reversed })
}

/// Tab (`back`: Shift+Tab): the next or previous table cell in Markdown outside code, where Tab
/// with the caret in a list item nests it; else Shift+Tab takes one indent off the lines, and
/// Tab indents the lines of a selection that holds whole lines or more than one, or puts
/// spaces to the next tab stop.
///
/// A numbered item nested or taken out at the caret is numbered again, with the items around
/// it (`lists::renumber`).
pub fn tab(rope: &Rope, sel: Range<usize>, reversed: bool, markdown: bool, back: bool) -> Option<Change> {
    let caret = if reversed { sel.start } else { sel.end };
    let ix = rope.byte_to_line(caret);
    let item = markdown && sel.is_empty() && lists::is_item(&line_text(rope, ix)) && !in_code(rope, ix);
    let change = tab_lines(rope, sel, reversed, markdown, back)?;
    let (start, text) = line(rope, ix);
    if item && change.range == (start..start + text.len()) {
        return Some(renumbered(rope, change, ix));
    }
    Some(change)
}

/// `change`, which indented or outdented list item `ix`, with the numbered items it
/// renumbers; the caret follows a number that grew or shrank.
///
/// shortcut: looks only within the lines around `ix` up to a blank one, so a loose list (blank
/// lines between items) is renumbered up to its first blank line; scan further if missed.
fn renumbered(rope: &Rope, change: Change, ix: usize) -> Change {
    let was = columns(leading_space(&line_text(rope, ix)));
    let blank = |i: usize| line_text(rope, i).trim().is_empty();
    let (mut low, mut high) = (ix, ix);
    while low > 0 && !blank(low - 1) {
        low -= 1;
    }
    while high + 1 < rope.len_lines() && !blank(high + 1) {
        high += 1;
    }
    let mut texts: Vec<String> = (low..=high).map(|i| line_text(rope, i)).collect();
    texts[ix - low].clone_from(&change.text);
    let lines: Vec<&str> = texts.iter().map(String::as_str).collect();
    let changed = lists::renumber(&lines, ix - low, was);
    // Every line renumbered is `ix` or after it.
    let Some(last) = changed.last().map(|&(i, _)| low + i) else {
        return change;
    };
    for (i, text) in changed {
        texts[i] = text;
    }
    let start = rope.line_to_byte(ix);
    let marker_end = start + leading_space(&change.text).len() + change.text.trim_start_matches([' ', '\t']).bytes().take_while(u8::is_ascii_digit).count();
    let now = &texts[ix - low];
    let delta = now.len() as isize - change.text.len() as isize;
    let follow = |p: usize| if p >= marker_end { p.saturating_add_signed(delta) } else { p.min(start + now.len()) };
    let range = start..rope.line_to_byte(last) + line_text(rope, last).len();
    let sel = follow(change.sel.start)..follow(change.sel.end);
    Change { range, text: texts[ix - low..=last - low].join("\n"), sel, reversed: change.reversed }
}

/// `tab` without the renumbering.
fn tab_lines(rope: &Rope, sel: Range<usize>, reversed: bool, markdown: bool, back: bool) -> Option<Change> {
    let caret = if reversed { sel.start } else { sel.end };
    if markdown && !in_code(rope, rope.byte_to_line(caret)) {
        let how = if back { tables::Edit::Previous } else { tables::Edit::Next };
        if let Some(change) = table(rope, caret, how) {
            return Some(change);
        }
        // Tab with the caret in a list item nests it a level, as Shift+Tab takes it out one.
        let ix = rope.byte_to_line(caret);
        if !back && sel.is_empty() && lists::is_item(&line_text(rope, ix)) {
            let indent = indent_unit(leading_space(&line_text(rope, ix)));
            return rewrite_lines(rope, sel, reversed, (ix, ix), |line| (format!("{indent}{line}"), 0, 0, indent.len()));
        }
    }
    let lines = covered(rope, &sel);
    if back {
        return rewrite_lines(rope, sel, reversed, lines, |line| {
            let (mut taken, mut col) = (0, 0);
            for c in line.chars() {
                match c {
                    '\t' if col < TAB => col += TAB - col % TAB,
                    ' ' if col < TAB => col += 1,
                    _ => break,
                }
                taken += 1;
            }
            (line[taken..].to_owned(), 0, taken, 0)
        });
    }
    let (start, text) = line(rope, lines.0);
    let end_line = rope.byte_to_line(sel.end);
    let ends_line = sel.end == rope.line_to_byte(end_line) + line_text(rope, end_line).len();
    if !sel.is_empty() && ((sel.start == start && ends_line) || end_line != lines.0) {
        // Empty lines stay empty; the indent goes after a line's tabs.
        return rewrite_lines(rope, sel, reversed, lines, |line| {
            if line.is_empty() {
                return (String::new(), 0, 0, 0);
            }
            let tabs = line.len() - line.trim_start_matches('\t').len();
            (format!("{}{}{}", &line[..tabs], " ".repeat(TAB), &line[tabs..]), tabs, 0, TAB)
        });
    }
    let col = columns(&text[..sel.start - start]);
    Some(Change::typed(sel, " ".repeat(TAB - col % TAB)))
}

/// Backspace with only spaces before the caret, at a tab stop: back to the stop before
/// (GtkSourceView's smart Backspace); with `pairs` (`Options::auto_close`), in an empty pair,
/// both its halves (`pair_backspace`).
pub fn backspace(rope: &Rope, caret: usize, pairs: bool) -> Option<Change> {
    if pairs && let Some(change) = pair_backspace(rope, caret) {
        return Some(change);
    }
    let (start, text) = line(rope, rope.byte_to_line(caret));
    let before = &text[..caret - start];
    let col = columns(before);
    if leading_space(before).len() != before.len() || col < TAB || !col.is_multiple_of(TAB) {
        return None;
    }
    let target = col - TAB;
    let mut cut = before.len();
    while columns(&before[..cut]) > target {
        cut -= 1;
    }
    Some(Change::typed(start + cut..caret, " ".repeat(target - columns(&before[..cut]))))
}

/// What Ctrl+Backspace takes at the start of a line (only its line break) or in its indent
/// (the indent before the caret), as GtkSourceView; `None` elsewhere (a word goes).
pub fn word_back(rope: &Rope, caret: usize) -> Option<Range<usize>> {
    let (start, text) = line(rope, rope.byte_to_line(caret));
    if caret == start {
        return (caret > 0).then(|| caret - 1..caret);
    }
    let before = &text[..caret - start];
    (leading_space(before).len() == before.len()).then_some(start..caret)
}

/// What Ctrl+Delete takes at the end of a line (only its line break) or before blanks (only
/// those, to the line's end at most), as gpui-kit on Linux (`next_word_delete_end_at`,
/// base/state.rs:2488-2512); `None` elsewhere (a word goes).
pub fn word_forward(rope: &Rope, caret: usize) -> Option<Range<usize>> {
    let (start, text) = line(rope, rope.byte_to_line(caret));
    let after = &text[caret - start..];
    if after.is_empty() {
        return (caret < rope.len_bytes()).then(|| caret..caret + 1);
    }
    let blanks = leading_space(after).len();
    (blanks > 0).then(|| caret..caret + blanks)
}

/// Alt+↑ / Alt+↓: the selection's lines (or the caret's) swap with the line above or below,
/// and stay selected, as GtkSourceView's `move-lines`.
pub fn move_lines(rope: &Rope, sel: Range<usize>, down: bool) -> Option<Change> {
    let (first, last) = covered(rope, &sel);
    if (!down && first == 0) || (down && last + 1 >= rope.len_lines()) {
        return None;
    }
    let block: Vec<String> = (first..=last).map(|ix| line_text(rope, ix)).collect();
    let block = block.join("\n");
    let other = if down { last + 1 } else { first - 1 };
    let (other_start, other_text) = line(rope, other);
    let (start, end) = if down {
        (rope.line_to_byte(first), other_start + other_text.len())
    } else {
        (other_start, rope.line_to_byte(last) + line_text(rope, last).len())
    };
    let (text, at) = if down {
        (format!("{other_text}\n{block}"), start + other_text.len() + 1)
    } else {
        (format!("{block}\n{other_text}"), start)
    };
    // The moved lines with their line break, when one follows them.
    let after = at + block.len();
    let has_break = !down || rope.line(other).to_string().ends_with('\n');
    let sel = at..after + usize::from(has_break);
    Some(Change { range: start..end, text, sel, reversed: true })
}

/// Brackets and quotes typed in pairs, and what each opener closes with. The ASCII apostrophe
/// is left out: in prose it is mostly in a word (don't), not a quote.
const PAIRS: &[(char, char)] = &[BRACKETS[0], BRACKETS[1], BRACKETS[2], ('"', '"'), ('«', '»')];

/// The bracket pairs, which smart Enter splits in code (quotes it does not).
const BRACKETS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// Markdown's marks, which only wrap a selection: typed at a caret they often stand alone (a
/// `*` bullet, a `snake_case` name, a code fence's backticks).
const MARKS: &[char] = &['*', '_', '~', '`'];

/// The characters before which an opener is typed in pairs, besides blanks and the line's end
/// (gpui-kit `auto_close_before`, editor/language_config.rs:113, with Persian's `»`, `!`, `?`).
const PAIR_BEFORE: &str = ")]}>»;:.,=!?";

/// The character before `at`, if any.
fn char_before(rope: &Rope, at: usize) -> Option<char> {
    rope.byte_to_char(at).checked_sub(1).map(|i| rope.char(i))
}

/// Whether the character at `at` is escaped by an odd run of backslashes before it.
fn escaped(rope: &Rope, at: usize) -> bool {
    let at = rope.byte_to_char(at);
    (0..at).rev().take_while(|&i| rope.char(i) == '\\').count() % 2 == 1
}

// Adapted from gpui-kit (Longbridge, <https://github.com/longbridge/gpui-component>), commit
// 1c59d66, crates/base/src/input/editor/auto_close.rs. Licensed under the Apache License,
// Version 2.0.
/// The pairs auto-close typed (opener and closer, bytes), followed through edits: only their
/// closers are stepped over by a closer typed, so one typed by hand stays typed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutoClosed {
    pairs: Vec<(Range<usize>, Range<usize>)>,
}

impl AutoClosed {
    /// `text` was typed at `range` by `auto_close`: a pair (an opener and its closer at a
    /// caret) is tracked.
    pub fn record(&mut self, range: &Range<usize>, text: &str) {
        let mut chars = text.chars();
        if let (true, Some(open), Some(close), None) = (range.is_empty(), chars.next(), chars.next(), chars.next())
            && PAIRS.contains(&(open, close))
        {
            let at = range.start + open.len_utf8();
            self.pairs.push((range.start..at, at..at + close.len_utf8()));
        }
    }

    /// `edit` became `new_len` bytes: the pairs after it move, a pair whose halves it touched
    /// is forgotten (gpui-kit `AutoClosedPairs::adjust`).
    pub fn adjust(&mut self, edit: &Range<usize>, new_len: usize) {
        let delta = new_len as isize - edit.len() as isize;
        let shift = |range: &mut Range<usize>| {
            range.start = range.start.saturating_add_signed(delta);
            range.end = range.end.saturating_add_signed(delta);
        };
        self.pairs.retain_mut(|(open, close)| {
            if edit.end <= open.start {
                shift(open);
                shift(close);
            } else if edit.start >= open.end && edit.end <= close.start {
                shift(close);
            } else if edit.start < close.end {
                return false;
            }
            true
        });
    }

    /// The caret moved to `caret`: the pairs it left are forgotten.
    pub fn keep_around(&mut self, caret: usize) {
        self.pairs.retain(|(open, close)| open.end <= caret && caret <= close.start);
    }

    /// A tracked closer starts at `at`.
    fn closes_at(&self, at: usize) -> bool {
        self.pairs.iter().any(|(_, close)| close.start == at)
    }
}

/// One character `typed` over `sel`, as gpui-kit's auto-close (`auto_close_target` and
/// `skip_over_target`, base/state.rs:2239-2345): a selection is wrapped in an opener and its
/// closer (in Markdown outside code, in `*`, `_`, `~` and backticks too), and stays selected;
/// at a caret an opener gets its closer after it when a blank, a closer or the line's end
/// follows, and a closer typed before the same closer auto-close put there (`closers`) steps
/// over it. A quote (`"`) pairs only
/// after no letter or digit, so it can close a word. `None`: type it as it is.
pub fn auto_close(rope: &Rope, sel: Range<usize>, typed: &str, markdown: bool, closers: &AutoClosed) -> Option<Change> {
    let mut chars = typed.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let pair = PAIRS.iter().find(|&&(open, _)| open == c).map(|&(_, close)| close);
    let at = sel.start;
    if !sel.is_empty() {
        let mark = markdown && MARKS.contains(&c) && !in_code(rope, rope.byte_to_line(at));
        let close = pair.or(mark.then_some(c))?;
        let inner = rope.byte_slice(sel.clone()).to_string();
        let start = at + c.len_utf8();
        let end = start + inner.len();
        return Some(Change { range: sel, text: format!("{c}{inner}{close}"), sel: start..end, reversed: false });
    }
    if escaped(rope, at) {
        return None;
    }
    let next = rope.get_char(rope.byte_to_char(at));
    if next == Some(c) && closers.closes_at(at) && PAIRS.iter().any(|&(_, close)| close == c) {
        let after = at + c.len_utf8();
        return Some(Change { range: at..at, text: String::new(), sel: after..after, reversed: false });
    }
    let close = pair?;
    if next.is_some_and(|n| !n.is_whitespace() && !PAIR_BEFORE.contains(n)) {
        return None;
    }
    if c == close && char_before(rope, at).is_some_and(|b| b.is_alphanumeric() || b == '_') {
        return None;
    }
    let inside = at + c.len_utf8();
    Some(Change { range: at..at, text: format!("{c}{close}"), sel: inside..inside, reversed: false })
}

/// Backspace between an opener and its closer: both go (gpui-kit `backspace`,
/// base/state.rs:2360-2390).
pub fn pair_backspace(rope: &Rope, caret: usize) -> Option<Change> {
    let open = char_before(rope, caret)?;
    let &(_, close) = PAIRS.iter().find(|&&(o, _)| o == open)?;
    let start = caret - open.len_utf8();
    (rope.get_char(rope.byte_to_char(caret)) == Some(close) && !escaped(rope, start))
        .then(|| Change::typed(start..caret + close.len_utf8(), String::new()))
}

/// Ctrl+K: the selected words become a link's text with the caret where its address goes; a
/// selected web address becomes the address, the caret in the empty text; with nothing
/// selected an empty link waits for its text.
pub fn make_link(selected: &str, sel: Range<usize>) -> Change {
    let (words, address) = match selected.trim() {
        address if links::is_web_address(address) => ("", address),
        _ => (selected, ""),
    };
    let inside = if words.is_empty() { 1 } else { words.len() + 3 };
    let at = sel.start + inside;
    Change { text: format!("[{words}]({address})"), range: sel, sel: at..at, reversed: false }
}

/// A web address pasted over selected words links them: `[words](address)`.
pub fn paste_link(selected: &str, pasted: &str, sel: Range<usize>) -> Option<Change> {
    let address = pasted.trim();
    (!selected.is_empty() && links::is_web_address(address)).then(|| Change::typed(sel, format!("[{selected}]({address})")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with the caret at `^`, or the selection between `{` and `}`.
    fn at(text: &str) -> (Rope, Range<usize>) {
        let plain: String = text.chars().filter(|c| !"^{}".contains(*c)).collect();
        let sel = match (text.find('^'), text.find('{'), text.find('}')) {
            (Some(caret), _, _) => caret..caret,
            (None, Some(open), Some(close)) => open..close - 1,
            _ => 0..0,
        };
        (Rope::from_str(&plain), sel)
    }

    /// The text after `change`, its caret marked `^` (or its selection by `{` and `}`).
    fn after(rope: &Rope, change: Change) -> String {
        let mut rope = rope.clone();
        let (from, to) = (rope.byte_to_char(change.range.start), rope.byte_to_char(change.range.end));
        rope.remove(from..to);
        rope.insert(from, &change.text);
        let mut text = rope.to_string();
        if change.sel.is_empty() {
            text.insert(change.sel.start, '^');
        } else {
            text.insert(change.sel.end, '}');
            text.insert(change.sel.start, '{');
        }
        text
    }

    fn enter_in(text: &str, markdown: bool, continue_lists: bool) -> String {
        let (rope, sel) = at(text);
        after(&rope, enter(&rope, sel.clone(), sel.end, markdown, !markdown, continue_lists))
    }

    #[test]
    fn enter_continues_a_list_and_ends_it_on_an_empty_item() {
        assert_eq!(enter_in("- milk^", true, true), "- milk\n- ^");
        assert_eq!(enter_in("1. one^\nnext", true, true), "1. one\n2. ^\nnext");
        assert_eq!(enter_in("- [x] done^", true, true), "- [x] done\n- [ ] ^");
        assert_eq!(enter_in("> quote^", true, true), "> quote\n> ^");
        // An empty item: out of the list, or one level out when nested.
        assert_eq!(enter_in("- a\n- ^", true, true), "- a\n^");
        assert_eq!(enter_in("- a\n    - ^", true, true), "- a\n- ^");
        // Not in a code block, and not when lists don't continue: the indent only.
        assert_eq!(enter_in("```\n- a^\n```", true, true), "```\n- a\n^\n```");
        assert_eq!(enter_in("  - a^", true, false), "  - a\n  ^");
        // A selection is replaced by a line break.
        assert_eq!(enter_in("- {milk}", true, true), "- \n^");
    }

    #[test]
    fn enter_takes_the_lines_indent_as_gtksourceview() {
        assert_eq!(enter_in("    code^", false, true), "    code\n    ^");
        assert_eq!(enter_in("\tab^  cd", false, true), "\tab\n\t^cd");
        // At a line's start: a plain break, the indent moving down with the line.
        assert_eq!(enter_in("^    x", false, true), "\n^    x");
        // A list in a code file is not continued.
        assert_eq!(enter_in("- a^", false, true), "- a\n^");
    }

    #[test]
    fn enter_splits_a_bracket_pair_in_code_only() {
        assert_eq!(enter_in("  f(^)", false, true), "  f(\n      ^\n  )");
        assert_eq!(enter_in("[^]", false, true), "[\n    ^\n]");
        assert_eq!(enter_in("```\nx = [^]\n```", true, true), "```\nx = [\n    ^\n]\n```");
        // In prose: the indent only.
        assert_eq!(enter_in("see (^)", true, true), "see (\n^)");
        // A quote pair is not split.
        assert_eq!(enter_in("s = \"^\"", false, true), "s = \"\n^\"");
        // A tab-indented line nests by a tab.
        assert_eq!(enter_in("\tf(^)", false, true), "\tf(\n\t\t^\n\t)");
        // In plain text (no syntax, a .txt note): the indent only.
        let (rope, sel) = at("see (^)");
        assert_eq!(after(&rope, enter(&rope, sel.clone(), sel.end, false, false, true)), "see (\n^)");
    }

    #[test]
    fn code_blocks_and_front_matter_are_found() {
        let rope = Rope::from_str("---\ntitle: x\n---\ntext\n~~~~\ncode\n~~~\nstill\n~~~~\nout");
        let code: Vec<bool> = (0..rope.len_lines()).map(|ix| in_code(&rope, ix)).collect();
        assert_eq!(code, [true, true, true, false, true, true, true, true, true, false]);
        // An unclosed "---" is a rule, not front matter.
        assert!(!in_code(&Rope::from_str("---\ntext"), 1));
    }

    const TABLE: &str = "| a | b |\n|---|---|\n| 1 | 2 |";
    const LINED_UP: &str = "| a   | b   |\n| --- | --- |\n";

    fn table_step(text: &str, how: tables::Edit) -> String {
        let (rope, sel) = at(text);
        after(&rope, table(&rope, sel.end, how).expect("in a table"))
    }

    #[test]
    fn table_keys_go_from_cell_to_cell_and_add_rows() {
        let in_one = TABLE.replace("| 1 |", "| 1^ |");
        // Tab: the next cell's text selected, the columns lined up.
        assert_eq!(table_step(&in_one, tables::Edit::Next), format!("{LINED_UP}| 1   | {{2}}   |"));
        // Shift+Tab from a row's first cell: the last cell of the row above (the header).
        assert_eq!(table_step(&in_one, tables::Edit::Previous), "| a   | {b}   |\n| --- | --- |\n| 1   | 2   |");
        // Tab in the last cell: a new row, the caret in its first cell.
        let in_two = TABLE.replace("2 |", "2^ |");
        assert_eq!(table_step(&in_two, tables::Edit::Next), format!("{LINED_UP}| 1   | 2   |\n| ^    |     |"));
        // Enter on an empty last row: out of the table, the row gone.
        let empty = format!("{TABLE}\n| ^| |");
        assert_eq!(table_step(&empty, tables::Edit::NewRow), format!("{LINED_UP}| 1   | 2   |\n^"));
        // Not a table: nothing.
        let (rope, _) = at("a | b");
        assert_eq!(table(&rope, 1, tables::Edit::Next), None);
    }

    #[test]
    fn tab_and_enter_in_a_markdown_table_are_table_keys() {
        let (rope, sel) = at("| a^ | b |\n|---|---|");
        assert_eq!(after(&rope, tab(&rope, sel, false, true, false).unwrap()), "| a   | {b}   |\n| --- | --- |");
        // A table in a list item keeps its indent.
        assert_eq!(enter_in("  | a^ |\n  |---|", true, true), "  | a   |\n  | --- |\n  | ^    |");
        // In a code file, Tab is Tab.
        let (rope, sel) = at("| a^ | b |\n|---|---|");
        assert_eq!(after(&rope, tab(&rope, sel, false, false, false).unwrap()), "| a ^ | b |\n|---|---|");
    }

    fn tab_at(text: &str, back: bool) -> String {
        let (rope, sel) = at(text);
        tab(&rope, sel, false, false, back).map_or_else(|| text.to_owned(), |change| after(&rope, change))
    }

    #[test]
    fn tab_puts_spaces_to_the_next_stop_and_indents_lines() {
        assert_eq!(tab_at("ab^", false), "ab  ^");
        assert_eq!(tab_at("\tx^", false), "\tx   ^");
        // A selection inside a line is replaced.
        assert_eq!(tab_at("a{bc}d", false), "a   ^d");
        // Whole lines or several: indented (not the empty ones), the selection following the
        // text as GtkSourceView's marks do.
        assert_eq!(tab_at("{one\n\ntwo}", false), "    {one\n\n    two}");
        assert_eq!(tab_at("o{ne\nt}wo", false), "    o{ne\n    t}wo");
        assert_eq!(tab_at("{one\n}two", false), "    {one\n}two");
        // The indent goes after a line's tabs.
        assert_eq!(tab_at("{\tx}", false), "{\t    x}");
    }

    #[test]
    fn tab_nests_a_list_item_in_markdown() {
        let nest = |text: &str, markdown: bool| {
            let (rope, sel) = at(text);
            after(&rope, tab(&rope, sel, false, markdown, false).unwrap())
        };
        assert_eq!(nest("- a\n- b^", true), "- a\n    - b^");
        // A numbered item is numbered again where it went, and the ones after it close the gap.
        assert_eq!(nest("1. one\n2. ^", true), "1. one\n    1. ^");
        assert_eq!(nest("1. a\n2. b^\n3. c", true), "1. a\n    1. b^\n2. c");
        let ten = (1..=11).map(|n| format!("{n}. x")).collect::<Vec<_>>().join("\n").replace("10. x", "10. x^");
        assert!(nest(&ten, true).ends_with("9. x\n    1. x^\n10. x"), "the caret follows a shorter number");
        assert_eq!(nest("  - [ ] t^ask", true), "      - [ ] t^ask");
        // Not in a code file, a code block or a quote, and not for plain text: spaces.
        assert_eq!(nest("- b^", false), "- b ^");
        assert_eq!(nest("```\n- b^\n```", true), "```\n- b ^\n```");
        assert_eq!(nest("> - b^", true), "> - b   ^");
        assert_eq!(nest("text^", true), "text    ^");
        // A tab-indented item nests by a tab.
        assert_eq!(nest("- a\n\t- b^", true), "- a\n\t\t- b^");
    }

    #[test]
    fn shift_tab_on_a_numbered_item_numbers_it_again() {
        let (rope, sel) = at("1. a\n    1. b^\n    2. c\n2. d");
        let change = tab(&rope, sel, false, true, true).unwrap();
        assert_eq!(after(&rope, change), "1. a\n2. b^\n    1. c\n3. d");
    }

    #[test]
    fn shift_tab_takes_one_indent_off() {
        assert_eq!(tab_at("      a^", true), "  a^");
        assert_eq!(tab_at("\t\ta^", true), "\ta^");
        assert_eq!(tab_at("  ^a", true), "^a");
        assert_eq!(tab_at("{    one\n  two}", true), "{one\ntwo}");
        assert_eq!(tab_at("none^", true), "none^");
    }

    #[test]
    fn backspace_in_the_indent_goes_back_a_stop() {
        let back = |text: &str| {
            let (rope, sel) = at(text);
            backspace(&rope, sel.end, true).map(|change| after(&rope, change))
        };
        assert_eq!(back("        ^x").as_deref(), Some("    ^x"));
        assert_eq!(back("    ^").as_deref(), Some("^"));
        assert_eq!(back("  \t^").as_deref(), Some("^"));
        // Off a stop, or after text: an ordinary Backspace.
        assert_eq!(back("     ^"), None);
        assert_eq!(back("ab  ^"), None);
        assert_eq!(back("^x"), None);
    }

    #[test]
    fn ctrl_backspace_at_a_line_start_or_in_the_indent() {
        let rope = Rope::from_str("ab\n    cd");
        assert_eq!(word_back(&rope, 3), Some(2..3));
        assert_eq!(word_back(&rope, 5), Some(3..5));
        assert_eq!(word_back(&rope, 9), None);
        assert_eq!(word_back(&rope, 0), None);
    }

    #[test]
    fn ctrl_delete_at_a_line_end_or_before_blanks() {
        let rope = Rope::from_str("ab  cd\nef");
        assert_eq!(word_forward(&rope, 2), Some(2..4));
        assert_eq!(word_forward(&rope, 6), Some(6..7));
        assert_eq!(word_forward(&rope, 0), None);
        assert_eq!(word_forward(&rope, rope.len_bytes()), None);
    }

    fn typed(text: &str, key: &str, markdown: bool) -> String {
        let (rope, sel) = at(text);
        auto_close(&rope, sel, key, markdown, &AutoClosed::default())
            .map_or_else(|| "as typed".to_owned(), |change| after(&rope, change))
    }

    /// `keys` typed one by one at the caret in Markdown, as the editor does: through
    /// `auto_close` with the pairs it typed tracked; `None` a caret move to the text's start.
    fn type_keys(text: &str, keys: &[Option<&str>]) -> String {
        let (mut rope, sel) = at(text);
        let mut caret = sel.end;
        let mut closers = AutoClosed::default();
        for key in keys {
            let Some(key) = key else {
                caret = 0;
                closers.keep_around(caret);
                continue;
            };
            let change = auto_close(&rope, caret..caret, key, true, &closers)
                .unwrap_or_else(|| Change::typed(caret..caret, (*key).to_owned()));
            closers.adjust(&change.range, change.text.len());
            let (from, to) = (rope.byte_to_char(change.range.start), rope.byte_to_char(change.range.end));
            rope.remove(from..to);
            rope.insert(from, &change.text);
            closers.record(&change.range, &change.text);
            caret = change.sel.start;
            if change.range.is_empty() && change.text.is_empty() {
                // Stepped over: a caret move.
                closers.keep_around(caret);
            }
        }
        let mut text = rope.to_string();
        text.insert(caret, '^');
        text
    }

    #[test]
    fn brackets_and_quotes_close_before_blanks_and_closers() {
        assert_eq!(typed("f^", "(", false), "f(^)");
        assert_eq!(typed("a ^ b", "[", true), "a [^] b");
        assert_eq!(typed("(^)", "{", true), "({^})");
        assert_eq!(typed("گفت ^", "«", true), "گفت «^»");
        assert_eq!(typed("say ^.", "\"", true), "say \"^\".");
        // Before a word, after a backslash, or more than one character: as typed.
        assert_eq!(typed("^word", "(", true), "as typed");
        assert_eq!(typed("\\^", "(", true), "as typed");
        assert_eq!(typed("^", "()", true), "as typed");
        // A quote right after a letter closes it; apostrophes and Markdown marks never pair.
        assert_eq!(typed("word^", "\"", true), "as typed");
        assert_eq!(typed("سلام^", "\"", true), "as typed");
        assert_eq!(typed("don^", "'", true), "as typed");
        assert_eq!(typed("^", "*", true), "as typed");
        assert_eq!(typed("^", "`", true), "as typed");
    }

    #[test]
    fn a_closer_typed_before_the_closer_auto_close_put_there_steps_over_it() {
        assert_eq!(type_keys("f^", &[Some("("), Some("x"), Some(")")]), "f(x)^");
        assert_eq!(type_keys("^", &[Some("\""), Some("hi"), Some("\"")]), "\"hi\"^");
        assert_eq!(type_keys("گفت ^", &[Some("«"), Some("سلام"), Some("»")]), "گفت «سلام»^");
        // Nested pairs: each closer in turn.
        assert_eq!(type_keys("^", &[Some("("), Some("["), Some("]"), Some(")")]), "([])^");
        // A closer typed by hand is not stepped over, nor one the caret has left.
        assert_eq!(type_keys("say ^\"quoted\"", &[Some("\"")]), "say \"^\"quoted\"");
        assert_eq!(type_keys("f(a, g(b^)", &[Some(")")]), "f(a, g(b)^)");
        assert_eq!(type_keys("«سلام^»", &[Some("»")]), "«سلام»^»");
        assert_eq!(typed("x^]", ")", true), "as typed");
    }

    #[test]
    fn tracked_pairs_follow_edits_and_go_with_their_halves() {
        let mut closers = AutoClosed::default();
        closers.record(&(2..2), "()");
        // Typed inside: the closer moves on; before the pair: both do.
        closers.adjust(&(3..3), 1);
        assert!(closers.closes_at(4));
        closers.adjust(&(0..0), 2);
        assert!(closers.closes_at(6) && !closers.closes_at(4));
        // The closer deleted: forgotten.
        closers.adjust(&(6..7), 0);
        assert!(!closers.closes_at(6));
    }

    #[test]
    fn a_selection_is_wrapped_and_stays_selected() {
        assert_eq!(typed("a {word} b", "(", false), "a ({word}) b");
        assert_eq!(typed("{word}", "\"", false), "\"{word}\"");
        // `*` twice: bold.
        let once = typed("{word}", "*", true);
        assert_eq!(once, "*{word}*");
        assert_eq!(typed(&once, "*", true), "**{word}**");
        assert_eq!(typed("{x}", "`", true), "`{x}`");
        // Markdown marks only in Markdown prose; other keys replace the selection.
        assert_eq!(typed("{x}", "*", false), "as typed");
        assert_eq!(typed("```\n{x}\n```", "_", true), "as typed");
        assert_eq!(typed("{x}", "a", true), "as typed");
    }

    #[test]
    fn backspace_in_an_empty_pair_takes_both_halves() {
        let back = |text: &str, pairs: bool| {
            let (rope, sel) = at(text);
            backspace(&rope, sel.end, pairs).map(|change| after(&rope, change))
        };
        assert_eq!(back("f(^)", true).as_deref(), Some("f^"));
        assert_eq!(back("«^»", true).as_deref(), Some("^"));
        assert_eq!(back("\"^\"", true).as_deref(), Some("^"));
        assert_eq!(back("f(^)", false), None);
        assert_eq!(back("(^]", true), None);
        assert_eq!(back("\\(^)", true), None);
    }

    #[test]
    fn alt_arrows_move_lines_and_keep_them_selected() {
        let moved = |text: &str, down: bool| {
            let (rope, sel) = at(text);
            move_lines(&rope, sel, down).map(|change| after(&rope, change))
        };
        assert_eq!(moved("one\ntw^o\nthree", false).as_deref(), Some("{two\n}one\nthree"));
        assert_eq!(moved("one\ntw^o\nthree", true).as_deref(), Some("one\nthree\n{two}"));
        assert_eq!(moved("{one\ntwo\n}three", true).as_deref(), Some("three\n{one\ntwo}"));
        assert_eq!(moved("on^e\ntwo", false), None);
        assert_eq!(moved("one\ntw^o", true), None);
    }

    #[test]
    fn ctrl_k_and_pasted_addresses_make_links() {
        let link = |selected: &str| after(&Rope::from_str(selected), make_link(selected, 0..selected.len()));
        assert_eq!(link(""), "[^]()");
        assert_eq!(link("words"), "[words](^)");
        assert_eq!(link("https://x.org"), "[^](https://x.org)");
        let change = paste_link("words", " https://x.org\n", 4..9).unwrap();
        assert_eq!((change.text.as_str(), change.sel), ("[words](https://x.org)", 26..26));
        assert_eq!(paste_link("words", "not an address", 0..5), None);
        assert_eq!(paste_link("", "https://x.org", 0..0), None);
    }
}

