//! Fuzzy ranking: the letters typed, in order, anywhere in a name (the quick switcher, the
//! command palette, the outline, completion), shared by the GTK app and nevis-gpui.

/// Indices of `paths` matching `query`, best match first; an empty query keeps them all,
/// in the order given.
pub fn rank(query: &str, paths: &[String]) -> Vec<usize> {
    if query.is_empty() {
        return (0..paths.len()).collect();
    }
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let mut scored: Vec<(usize, i64)> =
        (0..paths.len()).filter_map(|i| score(&query, &lower(&paths[i])).map(|s| (i, s))).collect();
    // Best score first; on a tie the shorter path, then the listing order (the sort is stable).
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| paths[a.0].len().cmp(&paths[b.0].len())));
    scored.into_iter().map(|(i, _)| i).collect()
}

/// Bonus for a query found entirely in the file's name rather than spread over its folders.
const IN_NAME: i64 = 1000;

/// How well `query` matches `path`, if at all; higher is better.
fn score(query: &[char], path: &[char]) -> Option<i64> {
    let name_start = path.iter().rposition(|&c| c == '/').map_or(0, |slash| slash + 1);
    match fit(query, &path[name_start..]) {
        Some(fit) => Some(IN_NAME + fit),
        None => fit(query, path),
    }
}

/// How tightly the query's letters sit in `text`: each letter counts, letters next to the
/// previous one count extra. Tries every place the first letter occurs and keeps the best.
fn fit(query: &[char], text: &[char]) -> Option<i64> {
    let Some(&first) = query.first() else { return Some(0) };
    (0..text.len())
        .filter(|&start| text[start] == first)
        .filter_map(|start| {
            let mut total = 10;
            let mut at = start;
            for &letter in &query[1..] {
                let next = at + 1 + text[at + 1..].iter().position(|&c| c == letter)?;
                total += if next == at + 1 { 25 } else { 10 };
                at = next;
            }
            Some(total)
        })
        .max()
}

fn lower(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn leaves_out_paths_that_do_not_match_and_ignores_case() {
        assert_eq!(rank("rdm", &paths(&["README.md", "notes/todo.md"])), vec![0]);
    }

    #[test]
    fn a_match_in_the_name_beats_one_in_the_folders() {
        assert_eq!(rank("todo", &paths(&["todo/a.md", "notes/todo.md"])), vec![1, 0]);
    }

    #[test]
    fn letters_typed_together_rank_higher() {
        assert_eq!(rank("note", &paths(&["n-o-t-e.md", "notes.md"])), vec![1, 0]);
    }

    #[test]
    fn on_a_tie_the_shorter_path_wins() {
        assert_eq!(rank("a", &paths(&["folder/a.md", "a.md"])), vec![1, 0]);
    }

    #[test]
    fn persian_queries_match_persian_names() {
        assert_eq!(rank("یاد", &paths(&["کتاب.md", "یادداشت.md"])), vec![1]);
    }

    #[test]
    fn an_empty_query_lists_everything_in_folder_order() {
        assert_eq!(rank("", &paths(&["notes/long.md", "a.md"])), vec![0, 1]);
    }
}
