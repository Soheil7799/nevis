//! Searching the text of the notes in a folder: which lines hold the query, Persian and
//! Arabic spellings and digits folded together, and the search across many files.

use std::ops::Range;
use std::path::Path;

/// A line where the query was found.
#[derive(Debug, PartialEq)]
pub struct Hit {
    /// The line, counting from 0.
    pub line: usize,
    /// That line, trimmed around the match.
    pub snippet: String,
    /// Where the match is in `snippet`, in bytes.
    pub matched: Range<usize>,
    /// Where the match is on the line, in bytes.
    pub in_line: Range<usize>,
}

/// Every line of `text` containing `query`, ignoring case.
pub fn hits(query: &str, text: &str) -> Vec<Hit> {
    let query = fold(query.trim(), None);
    // Most files don't have it: those are folded once, without keeping track of where.
    if query.is_empty() || !fold(text, None).contains(&query) {
        return Vec::new();
    }
    let mut map = Vec::with_capacity(text.len() + 1);
    let folded = fold(text, Some(&mut map));
    let mut found: Vec<Hit> = Vec::new();
    // Lines are counted in `text`, as far as `counted`.
    let (mut line, mut counted) = (0, 0);
    for (at, _) in folded.match_indices(&query) {
        let matched = map[at]..map[at + query.len()];
        line += text[counted..matched.start].matches('\n').count();
        counted = matched.start;
        if found.last().is_none_or(|hit| hit.line != line) {
            found.push(hit(text, line, matched));
        }
    }
    found
}

/// `text` the way it is compared; `map` gets, for each of its bytes (and its end), the byte
/// in `text` it came from.
fn fold(text: &str, mut map: Option<&mut Vec<usize>>) -> String {
    let mut folded = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let c = match c {
            c if c.is_ascii() => c.to_ascii_lowercase(),
            // Vowel marks and half-spaces don't change the word.
            '\u{64B}'..='\u{65F}' | '\u{670}' | '\u{200C}' => continue,
            // Arabic yeh and kaf, as an Arabic keyboard types them, are Persian ی and ک.
            '\u{64A}' | '\u{649}' => 'ی',
            '\u{643}' => 'ک',
            // Persian ۰–۹ and Arabic ٠–٩ are the digits 0–9.
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            c => c,
        };
        // Hebrew and Arabic letters have no case; looking that up is most of the time spent.
        if c.is_ascii() || ('\u{590}'..='\u{6FF}').contains(&c) {
            folded.push(c);
        } else {
            folded.extend(c.to_lowercase());
        }
        if let Some(map) = map.as_deref_mut() {
            map.resize(folded.len(), at);
        }
    }
    if let Some(map) = map {
        map.push(text.len());
    }
    folded
}

/// How much of its line a hit shows: characters before the match, and in all.
const BEFORE: usize = 40;
const SHOWN: usize = 120;

/// The hit for `matched` (a range of `text`) on `line`.
fn hit(text: &str, line: usize, matched: Range<usize>) -> Hit {
    let line_start = text[..matched.start].rfind('\n').map_or(0, |newline| newline + 1);
    let line_end = text[matched.end..].find('\n').map_or(text.len(), |newline| matched.end + newline);
    // Indentation and line-end whitespace (a "\r" too) are left out.
    let mut start = matched.start - text[line_start..matched.start].trim_start().len();
    let mut end = matched.end + text[matched.end..line_end].trim_end().len();
    let before = text[start..matched.start].chars().count();
    let cut_front = before > BEFORE;
    if cut_front {
        start += text[start..].char_indices().nth(before - BEFORE).map_or(0, |(at, _)| at);
    }
    let cut_back = text[start..end].chars().count() > SHOWN;
    if cut_back {
        end = text[start..].char_indices().nth(SHOWN).map_or(end, |(at, _)| start + at).max(matched.end);
    }
    let mut snippet = String::from(if cut_front { "…" } else { "" });
    let offset = snippet.len();
    snippet.push_str(&text[start..end]);
    if cut_back {
        snippet.push('…');
    }
    let in_line = matched.start - line_start..matched.end - line_start;
    Hit { line, snippet, matched: matched.start - start + offset..matched.end - start + offset, in_line }
}

/// Most hits listed; the search stops there.
pub const MOST: usize = 200;
/// Files bigger than this aren't notes; they are skipped.
const BIGGEST: u64 = 4 << 20;

/// A hit, and the file it is in (relative to the folder searched).
pub type Found = (String, Hit);

/// Searches `files` (relative to `root`) for `query` on a few threads, their finds kept in
/// order: at most `MOST` hits, and whether there were more. `None` once the search is `stale`.
pub fn run(root: &Path, files: &[String], query: &str, stale: &(dyn Fn() -> bool + Sync)) -> Option<(Vec<Found>, bool)> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let share = files.len().div_ceil(threads).max(1);
    let shares: Vec<Option<Vec<Found>>> = std::thread::scope(|scope| {
        let running: Vec<_> = files.chunks(share).map(|part| scope.spawn(|| search_files(root, part, query, stale))).collect();
        running.into_iter().map(|thread| thread.join().unwrap_or(None)).collect()
    });
    let mut found: Vec<Found> = shares.into_iter().collect::<Option<Vec<_>>>()?.into_iter().flatten().collect();
    let more = found.len() > MOST;
    found.truncate(MOST);
    Some((found, more))
}

/// The hits in `files` (under `root`), stopping after one more than `MOST`, or as soon as the
/// search is `stale`.
fn search_files(root: &Path, files: &[String], query: &str, stale: &dyn Fn() -> bool) -> Option<Vec<Found>> {
    let mut found = Vec::new();
    for path in files {
        if stale() {
            return None;
        }
        let path_on_disk = root.join(path);
        if std::fs::metadata(&path_on_disk).is_ok_and(|m| m.len() > BIGGEST) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path_on_disk) else { continue };
        found.extend(hits(query, &text).into_iter().map(|hit| (path.clone(), hit)));
        if found.len() > MOST {
            break;
        }
    }
    Some(found)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_gives_its_line_and_the_text_around_it() {
        let found = hits("rust", "First line\nI like Rust a lot\nlast");
        let snippet = "I like Rust a lot".to_owned();
        assert_eq!(found, vec![Hit { line: 1, snippet, matched: 7..11, in_line: 7..11 }]);
    }

    /// The text each hit matched, as it is written in the note.
    fn matched(found: &[Hit]) -> Vec<&str> {
        found.iter().map(|hit| &hit.snippet[hit.matched.clone()]).collect::<Vec<_>>()
    }

    #[test]
    fn arabic_letters_vowel_marks_and_half_spaces_do_not_get_in_the_way() {
        // Arabic yeh (U+064A), alef maksura (U+0649) and kaf (U+0643) against Persian ی and ک.
        assert_eq!(matched(&hits("کتابی", "\u{64A}\u{643} \u{643}تاب\u{64A} خوب")), ["\u{643}تاب\u{64A}"]);
        assert_eq!(matched(&hits("\u{643}تاب", "این کتاب")), ["کتاب"]);
        assert_eq!(matched(&hits("علی", "عل\u{649}")), ["عل\u{649}"]);
        // A kasra (U+0650) in the text.
        assert_eq!(matched(&hits("کتاب", "ک\u{650}تاب")), ["ک\u{650}تاب"]);
        // A half-space (U+200C) in the text, or in the query.
        assert_eq!(matched(&hits("میروم", "من می\u{200C}روم")), ["می\u{200C}روم"]);
        assert_eq!(matched(&hits("می\u{200C}روم", "من میروم")), ["میروم"]);
    }

    #[test]
    fn persian_and_arabic_digits_are_the_same_digits() {
        assert_eq!(matched(&hits("1403", "سال ۱۴۰۳ بود")), ["۱۴۰۳"]);
        assert_eq!(matched(&hits("۲۵", "page 25")), ["25"]);
        // Arabic-Indic ٧ (U+0667).
        assert_eq!(matched(&hits("7", "\u{667}")), ["\u{667}"]);
    }

    #[test]
    fn long_lines_are_cut_around_the_match() {
        let found = hits("needle", &format!("{}needle{}", "a".repeat(100), "b".repeat(200)));
        let snippet = format!("…{}needle{}…", "a".repeat(40), "b".repeat(120 - 40 - 6));
        assert_eq!(found[0].snippet, snippet);
        assert_eq!(matched(&found), ["needle"]);
    }

    #[test]
    fn indentation_and_line_ends_are_left_out() {
        let found = hits("item", "    - an item  \r\nnext");
        assert_eq!(found[0].snippet, "- an item");
        assert_eq!(matched(&found), ["item"]);
        // Where the match is on the line itself, to select it there.
        assert_eq!(found[0].in_line, 9..13);
    }

    #[test]
    fn each_line_is_listed_once() {
        let found = hits("ab", "ab ab ab\nxx\nab");
        assert_eq!(found.iter().map(|hit| hit.line).collect::<Vec<_>>(), [0, 2]);
    }

    #[test]
    fn a_blank_query_finds_nothing_and_spaces_around_it_do_not_count() {
        assert!(hits("", "text").is_empty());
        assert!(hits("  ", "a  b").is_empty());
        assert_eq!(matched(&hits(" rust ", "I like rust.")), ["rust"]);
    }
}
