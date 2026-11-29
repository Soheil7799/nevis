//! Markdown tables as you edit them: Tab and Shift+Tab go from cell to cell, Enter starts a
//! row, columns are added, taken out and aligned, and the columns line up each time.

use crate::markdown::display_width;

/// How a column's cells are aligned, as its divider cell says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    /// `---`: none given.
    None,
    /// `:--`
    Left,
    /// `:-:`
    Center,
    /// `--:`
    Right,
}

/// A table: its rows of cells (the header first), and how each column is aligned.
#[derive(Debug, PartialEq)]
pub struct Table {
    rows: Vec<Vec<String>>,
    aligns: Vec<Align>,
}

/// Where `Table::step` puts the cursor when it leaves the table: on a new line under it.
pub const AFTER: usize = usize::MAX;

/// What is done from a cell: Tab, Shift+Tab, Enter, or a table command.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    /// Tab: to the next cell, and from a row's last to the next row's first (a new row after
    /// the last row).
    Next,
    /// Shift+Tab: to the cell before.
    Previous,
    /// Enter: a new row under the cell's; on an empty last row, the row is taken out and the
    /// cursor leaves the table.
    NewRow,
    /// A column after the cell's.
    AddColumn,
    /// The cell's column taken out (never the last one).
    DeleteColumn,
    /// The cell's column aligned so.
    Align(Align),
}

/// The table's lines around line `at` of `lines`: the first and last (inclusive), when `at`
/// is in a table (lines with pipes, the second its divider, "|---|:-:|").
pub fn around(lines: &[&str], at: usize) -> Option<(usize, usize)> {
    let piped = |i: usize| lines.get(i).is_some_and(|line| !line.trim().is_empty() && line.contains('|'));
    if !piped(at) {
        return None;
    }
    let (mut first, mut last) = (at, at);
    while first > 0 && piped(first - 1) {
        first -= 1;
    }
    while piped(last + 1) {
        last += 1;
    }
    // A run of piped lines may start before the table; its divider tells where the header is.
    let divider = (first + 1..=last).find(|&i| is_divider(lines[i]))?;
    let first = divider - 1;
    (at >= first).then_some((first, last))
}

fn is_divider(line: &str) -> bool {
    let cells = cells(line);
    !cells.is_empty() && cells.iter().all(|cell| {
        let dashes = cell.trim_matches(':');
        !dashes.is_empty() && dashes.chars().all(|c| c == '-')
    })
}

/// A row's cells, trimmed; the pipes at its ends are optional, and `\|` is no pipe.
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = if line.ends_with('|') && !line.ends_with("\\|") { &line[..line.len() - 1] } else { line };
    let mut cells = vec![String::new()];
    let mut escaped = false;
    for c in line.chars() {
        if c == '|' && !escaped {
            cells.push(String::new());
        } else if let Some(cell) = cells.last_mut() {
            cell.push(c);
        }
        escaped = c == '\\' && !escaped;
    }
    cells.into_iter().map(|cell| cell.trim().to_owned()).collect()
}

/// Which cell of `line` the character `column` is in.
pub fn cell_at(line: &str, column: usize) -> usize {
    let lead = line.trim_start().starts_with('|');
    let mut pipes = 0usize;
    let mut escaped = false;
    for c in line.chars().take(column) {
        if c == '|' && !escaped {
            pipes += 1;
        }
        escaped = c == '\\' && !escaped;
    }
    if lead { pipes.saturating_sub(1) } else { pipes }
}

impl Table {
    /// Reads a table from its lines: the header, the divider, then the rows; `None` without a
    /// header and a divider under it. Short rows get empty cells, so all are as wide as the widest.
    pub fn parse(lines: &[&str]) -> Option<Table> {
        let (header, rest) = lines.split_first()?;
        let (divider, body) = rest.split_first()?;
        if !is_divider(divider) {
            return None;
        }
        let aligns: Vec<Align> = cells(divider)
            .iter()
            .map(|cell| match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => Align::Center,
                (true, false) => Align::Left,
                (false, true) => Align::Right,
                (false, false) => Align::None,
            })
            .collect();
        let rows: Vec<Vec<String>> = std::iter::once(header).chain(body).map(|line| cells(line)).collect();
        let width = rows.iter().map(Vec::len).chain([aligns.len()]).max().unwrap_or(1);
        let mut table = Table { rows, aligns };
        table.aligns.resize(width, Align::None);
        for row in &mut table.rows {
            row.resize(width, String::new());
        }
        Some(table)
    }

    /// Its rows of cells, the header first, each as wide as the table.
    pub fn rows(&self) -> &[Vec<String>] {
        &self.rows
    }

    /// How each column is aligned.
    pub fn aligns(&self) -> &[Align] {
        &self.aligns
    }

    /// The table written with its columns lined up: a line for each row, the divider second.
    pub fn lines(&self) -> Vec<String> {
        let widths: Vec<usize> = (0..self.aligns.len())
            .map(|col| self.rows.iter().map(|row| display_width(&row[col])).max().unwrap_or(0).max(3))
            .collect();
        let row = |cells: &[String]| {
            let mut line = String::from("|");
            for ((cell, &width), align) in cells.iter().zip(&widths).zip(&self.aligns) {
                let room = width - display_width(cell);
                let (before, after) = match align {
                    Align::Right => (room, 0),
                    Align::Center => (room / 2, room - room / 2),
                    _ => (0, room),
                };
                line.push_str(&format!(" {}{cell}{} |", " ".repeat(before), " ".repeat(after)));
            }
            line
        };
        let divider = {
            let mut line = String::from("|");
            for (&width, align) in widths.iter().zip(&self.aligns) {
                let (left, right) = match align {
                    Align::Left => (":", "-"),
                    Align::Center => (":", ":"),
                    Align::Right => ("-", ":"),
                    Align::None => ("-", "-"),
                };
                line.push_str(&format!(" {left}{}{right} |", "-".repeat(width - 2)));
            }
            line
        };
        let mut lines = vec![row(&self.rows[0]), divider];
        lines.extend(self.rows[1..].iter().map(|cells| row(cells)));
        lines
    }

    /// The table after `how` from the cell at `line` (of its lines, the divider counted) and
    /// `cell`: its lines, and where the cursor goes, as a line and a character range in it
    /// (the cell's text, to type over); the line is `AFTER` when Enter on an empty last row
    /// takes it out of the table (that row gone), onto a line of its own under it.
    pub fn step(mut self, line: usize, cell: usize, how: Edit) -> (Vec<String>, usize, std::ops::Range<usize>) {
        let columns = self.aligns.len();
        // Rows of `self.rows`: the header is 0 (the divider counts as it), the others follow.
        let row = line.saturating_sub(1).min(self.rows.len() - 1);
        let cell = cell.min(columns - 1);
        let last = row > 0 && row + 1 == self.rows.len();
        if how == Edit::NewRow && last && self.rows[row].iter().all(String::is_empty) {
            self.rows.pop();
            return (self.lines(), AFTER, 0..0);
        }
        let (row, cell) = match how {
            Edit::Next if cell + 1 < columns => (row, cell + 1),
            Edit::Next | Edit::NewRow => {
                if how == Edit::NewRow || row + 1 == self.rows.len() {
                    self.rows.insert(row + 1, vec![String::new(); columns]);
                }
                (row + 1, 0)
            }
            Edit::Previous if cell > 0 => (row, cell - 1),
            Edit::Previous if row > 0 => (row - 1, columns - 1),
            Edit::Previous => (0, 0),
            Edit::AddColumn => {
                self.aligns.insert(cell + 1, Align::None);
                for cells in &mut self.rows {
                    cells.insert(cell + 1, String::new());
                }
                (row, cell + 1)
            }
            Edit::DeleteColumn if columns > 1 => {
                self.aligns.remove(cell);
                for cells in &mut self.rows {
                    cells.remove(cell);
                }
                (row, cell.min(columns - 2))
            }
            Edit::DeleteColumn => (row, cell),
            Edit::Align(align) => {
                self.aligns[cell] = align;
                (row, cell)
            }
        };
        let lines = self.lines();
        let at = if row == 0 { 0 } else { row + 1 };
        let range = cell_text(&lines[at], cell);
        (lines, at, range)
    }
}

/// Where cell `cell`'s text is in a line `lines` wrote: a character range (empty, after its
/// space, for an empty cell).
fn cell_text(line: &str, cell: usize) -> std::ops::Range<usize> {
    let chars: Vec<char> = line.chars().collect();
    let pipes: Vec<usize> = (0..chars.len()).filter(|&i| chars[i] == '|' && (i == 0 || chars[i - 1] != '\\')).collect();
    let (Some(&open), Some(&close)) = (pipes.get(cell), pipes.get(cell + 1)) else { return 0..0 };
    let inside = open + 1..close;
    let start = inside.clone().find(|&i| chars[i] != ' ').unwrap_or(open + 2);
    let end = inside.rev().find(|&i| chars[i] != ' ').map_or(start, |i| i + 1).max(start);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[&str] = &["| Page | Status |", "|---|:-:|", "| Home | done |", "| Blog | moving |"];

    #[test]
    fn a_table_is_found_from_any_of_its_lines_and_text_around_it_is_not() {
        let lines = ["Intro | with a pipe", "", "a | b", "--|--", "1 | 2", "", "after"];
        assert_eq!(around(&lines, 4), Some((2, 4)));
        assert_eq!(around(&lines, 2), Some((2, 4)));
        assert_eq!(around(&lines, 0), None);
        assert_eq!(around(&lines, 6), None);
    }

    #[test]
    fn columns_line_up_and_keep_their_alignment() {
        let table = Table::parse(TABLE).unwrap();
        assert_eq!(table.lines(), ["| Page | Status |", "| ---- | :----: |", "| Home |  done  |", "| Blog | moving |"]);
    }

    #[test]
    fn a_short_row_gets_its_missing_cells_and_escaped_pipes_stay_in_their_cell() {
        let table = Table::parse(&["a | b | c", "---|---|---", "x \\| y"]).unwrap();
        assert_eq!(table.lines()[2], "| x \\| y |     |     |");
    }

    #[test]
    fn tab_goes_to_the_next_cell_then_the_next_row_then_a_new_one() {
        let next = |line, cell| Table::parse(TABLE).unwrap().step(line, cell, Edit::Next);
        let (_, line, range) = next(0, 0);
        assert_eq!((line, range), (0, 9..15));
        let (_, line, range) = next(2, 1);
        assert_eq!((line, range), (3, 2..6));
        let (lines, line, range) = next(3, 1);
        assert_eq!(lines.len(), 5);
        assert_eq!((line, range), (4, 2..2));
    }

    #[test]
    fn shift_tab_goes_back_and_enter_starts_a_row_under_the_cursors() {
        let (_, line, range) = Table::parse(TABLE).unwrap().step(2, 0, Edit::Previous);
        assert_eq!((line, range), (0, 9..15));
        let (lines, line, _) = Table::parse(TABLE).unwrap().step(2, 1, Edit::NewRow);
        assert_eq!(lines[3], "|      |        |");
        assert_eq!(line, 3);
    }

    #[test]
    fn columns_are_added_after_the_cursors_taken_out_and_aligned() {
        let (lines, line, range) = Table::parse(TABLE).unwrap().step(2, 0, Edit::AddColumn);
        assert_eq!(lines[0], "| Page |     | Status |");
        assert_eq!((line, range), (2, 9..9));
        let (lines, _, range) = Table::parse(TABLE).unwrap().step(2, 0, Edit::DeleteColumn);
        assert_eq!(lines, ["| Status |", "| :----: |", "|  done  |", "| moving |"]);
        assert_eq!(range, 3..7);
        let (lines, _, _) = Table::parse(TABLE).unwrap().step(0, 0, Edit::Align(Align::Right));
        assert_eq!(lines[1], "| ---: | :----: |");
        let only = Table::parse(&["| a |", "|---|"]).unwrap().step(0, 0, Edit::DeleteColumn).0;
        assert_eq!(only, ["| a   |", "| --- |"]);
    }

    #[test]
    fn a_table_with_no_rows_yet_gets_its_first_from_the_divider() {
        let head = ["| a | b |", "|---|---|"];
        let (lines, line, range) = Table::parse(&head).unwrap().step(1, 0, Edit::NewRow);
        assert_eq!((lines.len(), line, range), (3, 2, 2..2));
        let (lines, line, _) = Table::parse(&head).unwrap().step(1, 1, Edit::Next);
        assert_eq!((lines.len(), line), (3, 2));
    }

    #[test]
    fn enter_on_an_empty_last_row_leaves_the_table() {
        let lines = ["| a | b |", "|---|---|", "| 1 | 2 |", "|   |   |"];
        let (written, line, _) = Table::parse(&lines).unwrap().step(3, 0, Edit::NewRow);
        assert_eq!(written.len(), 3);
        assert_eq!(line, AFTER);
    }

    #[test]
    fn the_cursors_cell_counts_the_pipes_before_it() {
        assert_eq!(cell_at("| a | b |", 2), 0);
        assert_eq!(cell_at("| a | b |", 6), 1);
        assert_eq!(cell_at("a | b", 4), 1);
        assert_eq!(cell_at("| a \\| b | c |", 8), 0);
    }
}
