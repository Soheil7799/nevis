//! Markdown lists continue as you type: Enter after "- item" starts "- ", after "3. item"
//! starts "4. ", and Enter on an empty item ends the list.

/// What Enter does on a list item or a quote line.
#[derive(Debug, PartialEq)]
pub enum Enter {
    /// Start the new line with this.
    Continue(String),
    /// The item was empty: the line becomes this instead (a level out, or nothing).
    Replace(String),
}

/// What Enter does on a line, given the text before the cursor and after it; nothing special
/// when the line isn't a list item or a quote.
pub fn on_enter(before: &str, after: &str) -> Option<Enter> {
    let start = Start::read(before)?;
    if !start.text.trim().is_empty() || !after.trim().is_empty() {
        return Some(Enter::Continue(start.next()));
    }
    // An empty item: out one level when nested, else out of the list (a quote stays).
    let line = match &start.item {
        Some(item) if !start.indent.is_empty() => {
            let task = if item.task { "[ ] " } else { "" };
            format!("{}{}{} {task}", outdent(start.indent), start.quote, item.marker)
        }
        Some(_) => start.quote.to_owned(),
        None => String::new(),
    };
    Some(Enter::Replace(line))
}

/// Whether `line` is a list item outside a quote, which Tab nests a level deeper.
pub fn is_item(line: &str) -> bool {
    Start::read(line).is_some_and(|start| start.quote.is_empty() && start.item.is_some())
}

/// The ordered items whose numbers change once line `ix` of `lines` (a block of lines with no
/// blank one) moved from an indent `was` columns wide to its own, as Tab and Shift+Tab move an
/// item: it follows the item before it at its new level (or is 1 there, the first), the items
/// after it there follow it, and those after it at the old level close the gap it left (as
/// Obsidian and Typora renumber). Each as (line, its new text); none when `ix` is no
/// numbered item.
pub fn renumber(lines: &[&str], ix: usize, was: usize) -> Vec<(usize, String)> {
    let Some((_, old_number, delimiter)) = lines.get(ix).and_then(|line| Numbered::read(line)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let before = siblings(lines, ix, width(lines[ix]), delimiter, true).next();
    let first = before.and_then(|i| Numbered::read(lines[i])).map_or(1, |(_, n, _)| n + 1);
    number(lines, std::iter::once(ix).chain(siblings(lines, ix, width(lines[ix]), delimiter, false)), first, &mut out);
    if was != width(lines[ix]) {
        // The items after it at its old level, which it no longer counts among.
        let left = (ix + 1..lines.len()).find(|&i| width(lines[i]) <= was);
        if let Some(next) = left.filter(|&i| width(lines[i]) == was && Numbered::read(lines[i]).is_some_and(|(_, _, d)| d == delimiter)) {
            let before = siblings(lines, next, was, delimiter, true).next();
            let first = before.and_then(|i| Numbered::read(lines[i])).map_or(old_number, |(_, n, _)| n + 1);
            number(lines, std::iter::once(next).chain(siblings(lines, next, was, delimiter, false)), first, &mut out);
        }
    }
    out.sort_by_key(|&(i, _)| i);
    out
}

/// The items `run` numbered from `first` on, those that change pushed to `out`.
fn number(lines: &[&str], run: impl Iterator<Item = usize>, first: u64, out: &mut Vec<(usize, String)>) {
    for (k, i) in run.enumerate() {
        let Some((digits, number, _)) = Numbered::read(lines[i]) else { break };
        let wanted = first + k as u64;
        if number != wanted {
            let indent = lines[i].len() - lines[i].trim_start_matches([' ', '\t']).len();
            out.push((i, format!("{}{wanted}{}", &lines[i][..indent], &lines[i][indent + digits..])));
        }
    }
}

/// The numbered items at indent `depth` with `delimiter` next to line `from` (up when `up`,
/// nearest first), past deeper lines, up to a shallower line or another kind of item.
fn siblings<'a>(lines: &'a [&str], from: usize, depth: usize, delimiter: char, up: bool) -> impl Iterator<Item = usize> + 'a {
    let order: Box<dyn Iterator<Item = usize>> = if up { Box::new((0..from).rev()) } else { Box::new(from + 1..lines.len()) };
    order
        .filter(move |&i| width(lines[i]) <= depth)
        .map_while(move |i| (width(lines[i]) == depth && Numbered::read(lines[i]).is_some_and(|(_, _, d)| d == delimiter)).then_some(i))
}

/// How wide a line's indent is, a tab to the next stop of 4.
fn width(line: &str) -> usize {
    line.chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .fold(0, |col, c| if c == '\t' { col + 4 - col % 4 } else { col + 1 })
}

/// A numbered item's marker: how many digits, the number, the delimiter ('.' or ')').
struct Numbered;

impl Numbered {
    fn read(line: &str) -> Option<(usize, u64, char)> {
        let start = Start::read(line)?;
        let item = start.item.as_ref().filter(|_| start.quote.is_empty())?;
        let delimiter = item.marker.chars().last().filter(|c| matches!(c, '.' | ')'))?;
        let digits = item.marker.len() - 1;
        Some((digits, item.marker[..digits].parse().ok()?, delimiter))
    }
}

/// `indent` one level less: a tab or up to four spaces fewer.
fn outdent(indent: &str) -> &str {
    match indent.strip_prefix('\t') {
        Some(rest) => rest,
        None => &indent[indent.len().min(4)..],
    }
}

/// How a line starts: its indent, its quote marks and its list marker.
struct Start<'a> {
    indent: &'a str,
    quote: &'a str,
    item: Option<Item>,
    /// What the line says after all that.
    text: &'a str,
}

/// A list item's marker.
struct Item {
    /// As written: "-", "3.".
    marker: String,
    /// What the next item gets: the same bullet, or the next number.
    next: String,
    /// It has a checkbox.
    task: bool,
}

impl<'a> Start<'a> {
    /// The start of a quote or list line; nothing for other lines.
    fn read(line: &'a str) -> Option<Self> {
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let rest = &line[indent.len()..];
        // Quote marks: each ">" maybe followed by a space.
        let bytes = rest.as_bytes();
        let mut quoted = 0;
        while bytes.get(quoted) == Some(&b'>') {
            quoted += 1;
            if bytes.get(quoted) == Some(&b' ') {
                quoted += 1;
            }
        }
        let (quote, rest) = rest.split_at(quoted);
        let (item, text) = match Item::read(rest) {
            Some((item, text)) => (Some(item), text),
            None => (None, rest),
        };
        (!quote.is_empty() || item.is_some()).then_some(Start { indent, quote, item, text })
    }

    /// What the next line starts with.
    fn next(&self) -> String {
        match &self.item {
            Some(item) => {
                let task = if item.task { "[ ] " } else { "" };
                format!("{}{}{} {task}", self.indent, self.quote, item.next)
            }
            None => format!("{}{}", self.indent, self.quote),
        }
    }
}

impl Item {
    /// The marker at the start of `text` ("- ", "* ", "+ ", "3. ", "3) ", maybe with a
    /// box), and the text after it.
    fn read(text: &str) -> Option<(Self, &str)> {
        let (marker, next, after) = match text.get(..1) {
            Some(bullet @ ("-" | "*" | "+")) => (bullet.to_owned(), bullet.to_owned(), &text[1..]),
            _ => {
                let digits = text.bytes().take_while(u8::is_ascii_digit).count();
                let delimiter = text[digits..].chars().next().filter(|c| matches!(c, '.' | ')'))?;
                let number: u64 = text[..digits.min(9)].parse().ok().filter(|_| digits <= 9)?;
                (text[..=digits].to_owned(), format!("{}{delimiter}", number + 1), &text[digits + 1..])
            }
        };
        let rest = after.strip_prefix([' ', '\t'])?;
        let task = matches!(rest.get(..3), Some("[ ]" | "[x]" | "[X]"))
            && rest[3..].chars().next().is_none_or(|c| c == ' ' || c == '\t');
        let text = if task { rest[3..].trim_start_matches([' ', '\t']) } else { rest };
        Some((Item { marker, next, task }, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_items_are_told_from_quotes_and_text() {
        for item in ["- a", "  * ", "3. three", "- [ ] task"] {
            assert!(is_item(item), "{item}");
        }
        for other in ["-a", "> - quoted", "text", ""] {
            assert!(!is_item(other), "{other}");
        }
    }

    fn renumbered(lines: &[&str], ix: usize, was: usize) -> Vec<String> {
        let mut out: Vec<String> = lines.iter().map(|&l| l.to_owned()).collect();
        for (i, text) in renumber(lines, ix, was) {
            out[i] = text;
        }
        out
    }

    #[test]
    fn an_item_nested_or_taken_out_is_numbered_again() {
        // Tab on "3. c": the first of a new level is 1, the next one at the top closes the gap.
        assert_eq!(renumbered(&["1. a", "2. b", "    3. c", "4. d"], 2, 0), ["1. a", "2. b", "    1. c", "3. d"]);
        // Nested under a level that has items: it follows them, and the ones after it follow it.
        assert_eq!(
            renumbered(&["1. a", "    1. x", "    2. b", "    2. y"], 2, 0),
            ["1. a", "    1. x", "    2. b", "    3. y"]
        );
        // Shift+Tab: back among the top items, the rest of its old level from where it was.
        assert_eq!(
            renumbered(&["1. a", "1. b", "    2. c", "2. d"], 1, 4),
            ["1. a", "2. b", "    1. c", "3. d"]
        );
        assert_eq!(renumbered(&["1. a", "\t1. b", "2. c"], 1, 0), ["1. a", "\t1. b", "2. c"]);
        // Other kinds of item and bullets are left alone; Persian text after the marker kept.
        assert_eq!(renumbered(&["1) a", "    5. ب", "2) c"], 1, 0), ["1) a", "    1. ب", "2) c"]);
        assert!(renumber(&["- a", "    - b"], 1, 0).is_empty());
    }

    fn continues(before: &str) -> Option<Enter> {
        on_enter(before, "")
    }

    fn with(prefix: &str) -> Option<Enter> {
        Some(Enter::Continue(prefix.to_owned()))
    }

    #[test]
    fn bullets_continue_with_their_marker_and_indent() {
        assert_eq!(continues("- milk"), with("- "));
        assert_eq!(continues("* eggs"), with("* "));
        assert_eq!(continues("+ bread"), with("+ "));
        assert_eq!(continues("    - nested"), with("    - "));
        // Not list items.
        assert_eq!(continues("plain text"), None);
        assert_eq!(continues("-no space"), None);
        assert_eq!(continues("**bold** start"), None);
    }

    #[test]
    fn numbers_count_up_and_tasks_start_unticked() {
        assert_eq!(continues("1. first"), with("2. "));
        assert_eq!(continues("  9) ninth"), with("  10) "));
        assert_eq!(continues("1.5 kg of flour"), None);
        assert_eq!(continues("- [x] done"), with("- [ ] "));
        assert_eq!(continues("3. [ ] todo"), with("4. [ ] "));
    }

    #[test]
    fn quotes_continue_and_so_do_lists_inside_them() {
        assert_eq!(continues("> wise words"), with("> "));
        assert_eq!(continues("> > deeper"), with("> > "));
        assert_eq!(continues(">no space"), with(">"));
        assert_eq!(continues("> - quoted item"), with("> - "));
    }

    fn replaced(line: &str) -> Option<Enter> {
        Some(Enter::Replace(line.to_owned()))
    }

    #[test]
    fn an_empty_item_ends_the_list_or_steps_out_a_level() {
        assert_eq!(on_enter("- ", ""), replaced(""));
        assert_eq!(on_enter("3. [ ] ", ""), replaced(""));
        assert_eq!(on_enter("    - ", ""), replaced("- "));
        assert_eq!(on_enter("\t\t2. [ ] ", ""), replaced("\t2. [ ] "));
        // In a quote, an empty item leaves the list but not the quote; an empty quote ends.
        assert_eq!(on_enter("> - ", ""), replaced("> "));
        assert_eq!(on_enter("> ", " "), replaced(""));
        // Text after the cursor: the item isn't empty, it moves down as a new item.
        assert_eq!(on_enter("- ", "milk"), with("- "));
    }
}
