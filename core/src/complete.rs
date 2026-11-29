//! Completion while typing a note, as GTK nevis's `src/complete.rs`: `[[` offers the vault's
//! notes and files (and today's, tomorrow's and yesterday's daily notes), their aliases,
//! `[[Note#` its headings, `#` the vault's tags, `> [!` the callout types. What is being typed
//! and what fits it, best first; the toolkit draws the list.

use std::collections::HashMap;

use crate::fuzzy::rank;
use crate::listing;
use crate::vault::Note;

/// What is being typed where the cursor is.
#[derive(Clone, Debug, PartialEq)]
pub enum Context {
    /// A link's note: `[[pla`.
    Link(String),
    /// A heading of the note before the `#`: `[[Plans#bud` (an empty note: this one).
    Heading(String, String),
    /// A tag: `#proj`.
    Tag(String),
    /// A callout type: `> [!war`.
    Callout(String),
}

/// What is being typed at the end of `before` (the line up to the cursor), and how many
/// characters back it starts: those a choice replaces.
pub fn context(before: &str) -> Option<(Context, usize)> {
    if let Some(open) = before.rfind("[[") {
        let inside = &before[open + 2..];
        if !inside.contains("]]") && !inside.contains('|') {
            return Some(match inside.split_once('#') {
                Some((note, heading)) => (Context::Heading(note.to_owned(), heading.to_owned()), heading.chars().count()),
                None => (Context::Link(inside.to_owned()), inside.chars().count()),
            });
        }
    }
    let quoted = before.trim_start();
    if quoted.starts_with('>') {
        let marker = quoted.trim_start_matches(['>', ' ']);
        if let Some(kind) = marker.strip_prefix("[!")
            && !kind.contains(']')
            && kind.chars().all(|c| c.is_alphanumeric() || c == '-')
        {
            return Some((Context::Callout(kind.to_owned()), kind.chars().count()));
        }
    }
    let hash = before.rfind('#')?;
    let word = &before[hash + 1..];
    let after_space = before[..hash].chars().last().is_none_or(char::is_whitespace);
    let tag_like = word.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | '\u{200C}'));
    (after_space && !word.is_empty() && tag_like).then(|| (Context::Tag(word.to_owned()), word.chars().count()))
}

/// The callout types Obsidian knows, and their other names.
pub const CALLOUTS: [&str; 27] = [
    "note", "abstract", "summary", "tldr", "info", "todo", "tip", "hint", "important", "success", "check", "done",
    "question", "help", "faq", "warning", "caution", "attention", "failure", "fail", "missing", "danger", "error",
    "bug", "example", "quote", "cite",
];

/// Most rows shown.
pub const ROWS: usize = 10;

/// One choice: what is shown (a name, and a dimmed hint beside it) and what it puts in.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// What the row shows.
    pub label: String,
    /// What is shown dimmed beside it (a folder, a count); empty for none.
    pub hint: String,
    /// What choosing it puts in.
    pub text: String,
}

fn offer(label: &str, hint: &str, text: String) -> Offer {
    Offer { label: label.to_owned(), hint: hint.to_owned(), text }
}

/// Notes and files of the vault (`files`, relative to it; `notes` with their aliases) for a
/// `[[` link: by name, with the folders when another has that name too; aliases, which put in
/// "note|alias"; and `days` (a word, "today", and the daily note's path it names) once two
/// letters of the word are typed.
pub fn links(query: &str, files: &[String], notes: &[Note], days: &[(&str, String)]) -> Vec<Offer> {
    let entries: Vec<(&str, &str, &str)> = files
        .iter()
        .map(|path| {
            let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
            let name = if listing::is_note(file) { file.rsplit_once('.').map_or(file, |(stem, _)| stem) } else { file };
            (name, folder, path.as_str())
        })
        .collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (name, _, _) in &entries {
        *seen.entry(name.to_lowercase()).or_default() += 1;
    }
    let shared = |name: &str| seen.get(&name.to_lowercase()).copied().unwrap_or(0) > 1;
    let mut offers = Vec::new();
    let lower = query.to_lowercase();
    if lower.chars().count() >= 2 {
        for (word, path) in days.iter().filter(|(word, _)| word.starts_with(&lower)) {
            let name = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".md");
            offers.push(offer(name, word, name.to_owned()));
        }
    }
    let names: Vec<String> = entries.iter().map(|(name, _, _)| name.to_string()).collect();
    for i in rank(query, &names).into_iter().take(ROWS) {
        let (name, folder, path) = entries[i];
        let text = if shared(name) { path.trim_end_matches(".md").to_owned() } else { name.to_owned() };
        offers.push(offer(name, folder, text));
    }
    let aliases: Vec<(&str, &str)> =
        notes.iter().flat_map(|note| note.aliases.iter().map(|alias| (alias.as_str(), note.path.as_str()))).collect();
    let words: Vec<String> = aliases.iter().map(|(alias, _)| alias.to_string()).collect();
    for i in rank(query, &words).into_iter().take(ROWS) {
        let (alias, path) = aliases[i];
        let name = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".md");
        let note = if shared(name) { path.trim_end_matches(".md") } else { name };
        offers.push(offer(alias, &format!("\u{2192} {name}"), format!("{note}|{alias}")));
    }
    offers.truncate(ROWS);
    offers
}

/// The note's `headings` that fit.
pub fn headings(query: &str, headings: &[String]) -> Vec<Offer> {
    rank(query, headings).into_iter().take(ROWS).map(|i| offer(&headings[i], "", headings[i].clone())).collect()
}

/// The vault's tags that fit (most used first on a tie, with their counts), the one typed in
/// full left out.
pub fn tags(query: &str, notes: &[Note]) -> Vec<Offer> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for tag in notes.iter().flat_map(|note| note.tags.iter()) {
        *counts.entry(tag.trim_start_matches('#').to_owned()).or_default() += 1;
    }
    let mut tags: Vec<(String, usize)> = counts.into_iter().collect();
    tags.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let names: Vec<String> = tags.iter().map(|(tag, _)| tag.clone()).collect();
    rank(query, &names)
        .into_iter()
        .filter(|&i| names[i] != query)
        .take(ROWS)
        .map(|i| offer(&format!("#{}", names[i]), &tags[i].1.to_string(), names[i].clone()))
        .collect()
}

/// The callout types that fit; each puts in "type] ".
pub fn callouts(query: &str) -> Vec<Offer> {
    let kinds: Vec<String> = CALLOUTS.iter().map(|kind| kind.to_string()).collect();
    rank(query, &kinds).into_iter().take(ROWS).map(|i| offer(&kinds[i], "", format!("{}] ", kinds[i]))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(path: &str, tags: &[&str], aliases: &[&str]) -> Note {
        let own = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        Note { path: path.into(), headings: Vec::new(), tags: own(tags), aliases: own(aliases) }
    }

    fn texts(offers: &[Offer]) -> Vec<&str> {
        offers.iter().map(|o| o.text.as_str()).collect()
    }

    #[test]
    fn what_is_typed_is_a_link_a_heading_a_tag_or_a_callout() {
        assert_eq!(context("See [[pla"), Some((Context::Link("pla".into()), 3)));
        assert_eq!(context("[[Plans#bud"), Some((Context::Heading("Plans".into(), "bud".into()), 3)));
        assert_eq!(context("[[#"), Some((Context::Heading(String::new(), String::new()), 0)));
        assert_eq!(context("a #proj"), Some((Context::Tag("proj".into()), 4)));
        assert_eq!(context("> [!war"), Some((Context::Callout("war".into()), 3)));
        // A closed link, an alias being typed, a heading's "#", an address's: nothing.
        assert_eq!(context("[[Plans]] and"), None);
        assert_eq!(context("[[Plans|my pl"), None);
        assert_eq!(context("# Head"), None);
        assert_eq!(context("site.org/#top"), None);
        assert_eq!(context("سلام #پروژ"), Some((Context::Tag("پروژ".into()), 4)));
    }

    #[test]
    fn links_rank_names_with_folders_only_for_a_shared_name_then_aliases() {
        let files: Vec<String> = ["Trips/Plan.md", "Work/Plan.md", "Planets.md", "plan.png", "Other.md"].map(String::from).to_vec();
        let notes = [note("Other.md", &[], &["Plan B"])];
        let offers = links("plan", &files, &notes, &[]);
        assert_eq!(texts(&offers), ["Trips/Plan", "Work/Plan", "Planets", "plan.png", "Other|Plan B"]);
        assert_eq!((offers[0].label.as_str(), offers[0].hint.as_str()), ("Plan", "Trips"));
        assert_eq!(offers[4].hint, "\u{2192} Other");
    }

    #[test]
    fn todays_note_is_offered_by_its_word_from_two_letters() {
        let days = [("today", "Daily/2026-11-26.md".to_owned()), ("tomorrow", "Daily/2026-11-27.md".to_owned())];
        assert_eq!(texts(&links("to", &[], &[], &days)), ["2026-11-26", "2026-11-27"]);
        assert_eq!(texts(&links("tod", &[], &[], &days)), ["2026-11-26"]);
        assert!(links("t", &[], &[], &days).is_empty());
    }

    #[test]
    fn tags_most_used_first_without_the_one_typed_in_full() {
        let notes = [note("a.md", &["#ink", "#idea"], &[]), note("b.md", &["#ink"], &[])];
        let offers = tags("i", &notes);
        assert_eq!(texts(&offers), ["ink", "idea"]);
        assert_eq!((offers[0].label.as_str(), offers[0].hint.as_str()), ("#ink", "2"));
        assert_eq!(texts(&tags("ink", &notes)), Vec::<&str>::new());
    }

    #[test]
    fn callouts_and_headings_fit_what_is_typed() {
        assert_eq!(texts(&callouts("warn")), ["warning] "]);
        let heads = vec!["Budget".to_owned(), "Plans".to_owned()];
        assert_eq!(texts(&headings("bud", &heads)), ["Budget"]);
    }
}
