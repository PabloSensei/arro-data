//! Two results of a console compared row by row and cell by cell.
//!
//! The compare reads the [`ResultSet`] values the console already holds and never reaches a
//! database. Rows are paired by the primary key both sides carry when that key is unique on
//! each side, and by their position otherwise. The window of the Database tool shows the
//! pairs, and [`format_diff_markdown`] writes them for the clipboard.

use std::collections::{HashMap, HashSet};

use crate::protocol::Value;
use crate::schema::ResultSet;

/// What happened to one row between the two results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultRowDiffKind {
    Same,
    Modified,
    LeftOnly,
    RightOnly,
}

impl ResultRowDiffKind {
    /// The sign the window and the report put before a row.
    pub fn sign(self) -> &'static str {
        match self {
            Self::Same => "=",
            Self::Modified => "~",
            Self::LeftOnly => "-",
            Self::RightOnly => "+",
        }
    }

    /// The word of a badge and of the summary line.
    pub fn label(self) -> &'static str {
        match self {
            Self::Same => "Same",
            Self::Modified => "Modified",
            Self::LeftOnly => "Left Only",
            Self::RightOnly => "Right Only",
        }
    }

    /// Whether the row tells the two results apart.
    pub fn is_difference(self) -> bool {
        self != Self::Same
    }
}

/// One cell of a pair: the value of the left result, the value of the right one and whether
/// they differ. `None` is a column the side does not have, not a missing value, which reads
/// as `NULL`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultCellDiff {
    pub left: Option<String>,
    pub right: Option<String>,
    pub changed: bool,
}

/// One row of the compare: the rows it takes from each side and the cells of the pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultRowDiff {
    pub left_row: Option<usize>,
    pub right_row: Option<usize>,
    pub kind: ResultRowDiffKind,
    pub cells: Vec<ResultCellDiff>,
}

/// How many rows of each kind the compare found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResultDiffSummary {
    pub same: usize,
    pub modified: usize,
    pub left_only: usize,
    pub right_only: usize,
}

/// Two results compared: the labels the caller gave them, the columns of both and the rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResultDiff {
    pub left_label: String,
    pub right_label: String,
    pub columns: Vec<String>,
    pub rows: Vec<ResultRowDiff>,
    pub summary: ResultDiffSummary,
}

/// The key of a row: the values of the key columns, with a missing value kept apart from the
/// text `NULL`.
type Key = Vec<(bool, String)>;

/// Compares two results. The columns keep the order of the left result, and the columns only
/// the right one has follow them, matched by name whatever their case. The rows are paired by
/// a shared primary key when both sides have one that is unique in each side, and by their
/// position otherwise; a row of one side only becomes `LeftOnly` or `RightOnly`.
pub fn compare_results(
    left: &ResultSet,
    right: &ResultSet,
    left_label: &str,
    right_label: &str,
) -> ResultDiff {
    let (columns, left_of, right_of) = columns_of(left, right);
    let rows = match shared_keys(left, right) {
        Some((left_keys, right_keys)) if unique(left, &left_keys) && unique(right, &right_keys) => {
            by_key(left, right, &left_keys, &right_keys, &left_of, &right_of)
        }
        _ => by_position(left, right, &left_of, &right_of),
    };
    let mut summary = ResultDiffSummary::default();
    for row in &rows {
        match row.kind {
            ResultRowDiffKind::Same => summary.same += 1,
            ResultRowDiffKind::Modified => summary.modified += 1,
            ResultRowDiffKind::LeftOnly => summary.left_only += 1,
            ResultRowDiffKind::RightOnly => summary.right_only += 1,
        }
    }
    ResultDiff {
        left_label: left_label.to_owned(),
        right_label: right_label.to_owned(),
        columns,
        rows,
        summary,
    }
}

/// A Markdown report of the compare: the labels, the counts and a table of the rows. With
/// `only_differences` the rows that match are left out, as the window hides them.
pub fn format_diff_markdown(diff: &ResultDiff, only_differences: bool) -> String {
    let mut out = format!("# {} vs {}\n\n", diff.left_label, diff.right_label);
    let summary = &diff.summary;
    out.push_str(&format!(
        "{}: {} · {}: {} · {}: {} · {}: {}\n\n",
        ResultRowDiffKind::Same.label(),
        summary.same,
        ResultRowDiffKind::Modified.label(),
        summary.modified,
        ResultRowDiffKind::LeftOnly.label(),
        summary.left_only,
        ResultRowDiffKind::RightOnly.label(),
        summary.right_only,
    ));
    let mut header = vec!["Status".to_owned()];
    header.extend(diff.columns.iter().cloned());
    push_row(&mut out, &header);
    let rule: Vec<String> = header.iter().map(|_| "---".to_owned()).collect();
    push_row(&mut out, &rule);
    for row in &diff.rows {
        if only_differences && !row.kind.is_difference() {
            continue;
        }
        let mut cells = vec![row.kind.sign().to_owned()];
        cells.extend(row.cells.iter().map(cell_markdown));
        push_row(&mut out, &cells);
    }
    out
}

/// The union of the columns and, for each of them, the column of the left result and the
/// column of the right one, when that side has it.
fn columns_of(
    left: &ResultSet,
    right: &ResultSet,
) -> (Vec<String>, Vec<Option<usize>>, Vec<Option<usize>>) {
    let mut columns = Vec::new();
    let mut left_of: Vec<Option<usize>> = Vec::new();
    let mut right_of: Vec<Option<usize>> = Vec::new();
    for (index, column) in left.columns.iter().enumerate() {
        columns.push(column.name.clone());
        left_of.push(Some(index));
        right_of.push(None);
    }
    for (index, column) in right.columns.iter().enumerate() {
        match columns
            .iter()
            .position(|name| name.eq_ignore_ascii_case(&column.name))
        {
            Some(position) => right_of[position] = Some(index),
            None => {
                columns.push(column.name.clone());
                left_of.push(None);
                right_of.push(Some(index));
            }
        }
    }
    (columns, left_of, right_of)
}

/// The primary key columns both results carry, as the column index of each side. The compare
/// pairs the rows by them only when this is not empty.
fn shared_keys(left: &ResultSet, right: &ResultSet) -> Option<(Vec<usize>, Vec<usize>)> {
    let mut left_keys = Vec::new();
    let mut right_keys = Vec::new();
    for (left_index, column) in left.columns.iter().enumerate() {
        if !column.primary_key {
            continue;
        }
        let found = right
            .columns
            .iter()
            .position(|other| other.primary_key && other.name.eq_ignore_ascii_case(&column.name));
        if let Some(right_index) = found {
            left_keys.push(left_index);
            right_keys.push(right_index);
        }
    }
    (!left_keys.is_empty()).then_some((left_keys, right_keys))
}

/// Whether every row of the result has its own key, so that a key names one row.
fn unique(result: &ResultSet, key_columns: &[usize]) -> bool {
    let mut seen = HashSet::with_capacity(result.rows.len());
    result
        .rows
        .iter()
        .enumerate()
        .all(|(row, _)| seen.insert(row_key(result, row, key_columns)))
}

/// The key of one row: the values of the key columns, with a missing value kept apart from
/// the text `NULL`.
fn row_key(result: &ResultSet, row: usize, key_columns: &[usize]) -> Key {
    key_columns
        .iter()
        .map(|column| {
            cell_of(result, Some(row), Some(*column)).unwrap_or_else(|| (true, "NULL".to_owned()))
        })
        .collect()
}

/// The rows paired by the shared primary key: the left rows in their order, then the right
/// rows the key did not pair.
fn by_key(
    left: &ResultSet,
    right: &ResultSet,
    left_keys: &[usize],
    right_keys: &[usize],
    left_of: &[Option<usize>],
    right_of: &[Option<usize>],
) -> Vec<ResultRowDiff> {
    let mut taken = vec![false; right.rows.len()];
    let mut positions: HashMap<Key, usize> = HashMap::with_capacity(right.rows.len());
    for row in 0..right.rows.len() {
        positions.insert(row_key(right, row, right_keys), row);
    }
    let mut rows = Vec::with_capacity(left.rows.len().max(right.rows.len()));
    for row in 0..left.rows.len() {
        match positions
            .get(&row_key(left, row, left_keys))
            .copied()
            .filter(|right_row| !taken[*right_row])
        {
            Some(right_row) => {
                taken[right_row] = true;
                rows.push(pair(left, right, row, right_row, left_of, right_of));
            }
            None => rows.push(single(left, right, Some(row), None, left_of, right_of)),
        }
    }
    for (row, taken) in taken.iter().enumerate() {
        if !taken {
            rows.push(single(left, right, None, Some(row), left_of, right_of));
        }
    }
    rows
}

/// The rows paired by their position, as two results without a shared unique key are.
fn by_position(
    left: &ResultSet,
    right: &ResultSet,
    left_of: &[Option<usize>],
    right_of: &[Option<usize>],
) -> Vec<ResultRowDiff> {
    let count = left.rows.len().max(right.rows.len());
    let mut rows = Vec::with_capacity(count);
    for position in 0..count {
        let left_row = (position < left.rows.len()).then_some(position);
        let right_row = (position < right.rows.len()).then_some(position);
        rows.push(match (left_row, right_row) {
            (Some(left_row), Some(right_row)) => {
                pair(left, right, left_row, right_row, left_of, right_of)
            }
            _ => single(left, right, left_row, right_row, left_of, right_of),
        });
    }
    rows
}

/// One row of both results, with a cell for every column of the union.
fn pair(
    left: &ResultSet,
    right: &ResultSet,
    left_row: usize,
    right_row: usize,
    left_of: &[Option<usize>],
    right_of: &[Option<usize>],
) -> ResultRowDiff {
    let mut cells = Vec::with_capacity(left_of.len());
    let mut changed = false;
    for position in 0..left_of.len() {
        let left_cell = cell_of(left, Some(left_row), left_of[position]);
        let right_cell = cell_of(right, Some(right_row), right_of[position]);
        let cell = cell_diff(left_cell, right_cell, true);
        changed |= cell.changed;
        cells.push(cell);
    }
    ResultRowDiff {
        left_row: Some(left_row),
        right_row: Some(right_row),
        kind: if changed {
            ResultRowDiffKind::Modified
        } else {
            ResultRowDiffKind::Same
        },
        cells,
    }
}

/// One row of a single side: the other side has no such row, so no cell counts as changed.
fn single(
    left: &ResultSet,
    right: &ResultSet,
    left_row: Option<usize>,
    right_row: Option<usize>,
    left_of: &[Option<usize>],
    right_of: &[Option<usize>],
) -> ResultRowDiff {
    let cells = (0..left_of.len())
        .map(|position| {
            cell_diff(
                cell_of(left, left_row, left_of[position]),
                cell_of(right, right_row, right_of[position]),
                false,
            )
        })
        .collect();
    ResultRowDiff {
        left_row,
        right_row,
        kind: if left_row.is_some() {
            ResultRowDiffKind::LeftOnly
        } else {
            ResultRowDiffKind::RightOnly
        },
        cells,
    }
}

/// One cell as the compare reads it: whether it is a missing value and its text, or `None`
/// when the column is not on that side at all. A row shorter than the column reads as a
/// missing value, as the grid reads it.
fn cell_of(
    result: &ResultSet,
    row: Option<usize>,
    column: Option<usize>,
) -> Option<(bool, String)> {
    let row = row?;
    let column = column?;
    Some(match result.rows.get(row).and_then(|row| row.get(column)) {
        Some(Value::Null) | None => (true, "NULL".to_owned()),
        Some(value) => (false, value.text()),
    })
}

/// One cell of a pair. A missing value and the text `NULL` have the same text and differ, so
/// the pair is compared with the flag that says which one it is.
fn cell_diff(
    left: Option<(bool, String)>,
    right: Option<(bool, String)>,
    paired: bool,
) -> ResultCellDiff {
    ResultCellDiff {
        changed: paired && left != right,
        left: left.map(|(_, text)| text),
        right: right.map(|(_, text)| text),
    }
}

/// The cell as the report writes it: `left -> right` for a changed cell of a pair.
fn cell_markdown(cell: &ResultCellDiff) -> String {
    match (&cell.left, &cell.right) {
        (Some(left), Some(right)) if cell.changed => format!("{left} -> {right}"),
        (Some(text), _) => text.clone(),
        (None, Some(text)) => text.clone(),
        (None, None) => String::new(),
    }
}

/// One line of the Markdown table, with the cells escaped so that a `|` of a value does not
/// split it.
fn push_row(out: &mut String, cells: &[String]) {
    out.push('|');
    for cell in cells {
        out.push(' ');
        out.push_str(&escape(cell));
        out.push_str(" |");
    }
    out.push('\n');
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Column, ColumnKind};

    fn column(name: &str, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: if primary_key {
                "INTEGER"
            } else {
                "VARCHAR(40)"
            }
            .into(),
            kind: if primary_key {
                ColumnKind::Integer
            } else {
                ColumnKind::Text
            },
            nullable: !primary_key,
            primary_key,
        }
    }

    fn result(columns: Vec<Column>, rows: Vec<Vec<Value>>) -> ResultSet {
        ResultSet {
            columns,
            rows,
            update_count: None,
            truncated: false,
        }
    }

    fn text(value: &str) -> Value {
        Value::Text(value.into())
    }

    /// `ID | NAME | NOTE`, with the key as the first column.
    fn keyed() -> ResultSet {
        result(
            vec![
                column("ID", true),
                column("NAME", false),
                column("NOTE", false),
            ],
            vec![
                vec![Value::Integer(1), text("Ann"), text("first")],
                vec![Value::Integer(2), text("Bob"), Value::Null],
                vec![Value::Integer(3), text("Cid"), text("gone")],
            ],
        )
    }

    /// The same columns without the key.
    fn unkeyed() -> ResultSet {
        let mut result = keyed();
        result.columns[0] = column("ID", false);
        result
    }

    #[test]
    fn two_equal_results_have_no_difference() {
        let left = keyed();
        let right = keyed();
        let diff = compare_results(&left, &right, "Before", "After");

        assert_eq!(diff.columns, vec!["ID", "NAME", "NOTE"]);
        assert_eq!(diff.rows.len(), 3);
        assert!(
            diff.rows
                .iter()
                .all(|row| row.kind == ResultRowDiffKind::Same)
        );
        assert!(
            diff.rows
                .iter()
                .all(|row| row.cells.iter().all(|cell| !cell.changed))
        );
        assert_eq!(
            diff.summary,
            ResultDiffSummary {
                same: 3,
                modified: 0,
                left_only: 0,
                right_only: 0,
            }
        );
    }

    #[test]
    fn a_changed_cell_keeps_the_key_of_the_row() {
        let left = keyed();
        let mut right = keyed();
        right.rows[1][1] = text("Bobby");

        let diff = compare_results(&left, &right, "Before", "After");

        assert_eq!(diff.rows.len(), 3);
        assert_eq!(diff.rows[1].kind, ResultRowDiffKind::Modified);
        assert_eq!(diff.rows[1].left_row, Some(1));
        assert_eq!(diff.rows[1].right_row, Some(1));
        assert!(
            !diff.rows[1].cells[0].changed,
            "the key itself did not change"
        );
        assert_eq!(
            diff.rows[1].cells[1],
            ResultCellDiff {
                left: Some("Bob".into()),
                right: Some("Bobby".into()),
                changed: true,
            }
        );
        assert_eq!(diff.summary.modified, 1);
        assert_eq!(diff.summary.same, 2);
    }

    #[test]
    fn rows_of_one_side_are_left_only_and_right_only_by_key() {
        let left = keyed();
        let mut right = keyed();
        right.rows.remove(2);
        right
            .rows
            .push(vec![Value::Integer(4), text("Dan"), text("new")]);

        let diff = compare_results(&left, &right, "Before", "After");

        let kinds: Vec<ResultRowDiffKind> = diff.rows.iter().map(|row| row.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ResultRowDiffKind::Same,
                ResultRowDiffKind::Same,
                ResultRowDiffKind::LeftOnly,
                ResultRowDiffKind::RightOnly,
            ]
        );
        assert_eq!(diff.rows[2].left_row, Some(2));
        assert_eq!(diff.rows[2].right_row, None);
        assert_eq!(diff.rows[3].left_row, None);
        assert_eq!(diff.rows[3].right_row, Some(2));
        assert_eq!(
            diff.summary,
            ResultDiffSummary {
                same: 2,
                modified: 0,
                left_only: 1,
                right_only: 1,
            }
        );
    }

    #[test]
    fn without_a_shared_key_the_rows_are_paired_by_position() {
        let left = unkeyed();
        let mut right = unkeyed();
        right.rows[1][1] = text("Bobby");
        right
            .rows
            .push(vec![Value::Integer(4), text("Dan"), text("new")]);

        let diff = compare_results(&left, &right, "Before", "After");

        let kinds: Vec<ResultRowDiffKind> = diff.rows.iter().map(|row| row.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ResultRowDiffKind::Same,
                ResultRowDiffKind::Modified,
                ResultRowDiffKind::Same,
                ResultRowDiffKind::RightOnly,
            ]
        );
        assert_eq!(diff.rows[1].left_row, Some(1));
        assert_eq!(diff.rows[1].right_row, Some(1));
        assert_eq!(diff.rows[3].left_row, None);
        assert_eq!(diff.rows[3].right_row, Some(3));
    }

    #[test]
    fn a_key_that_repeats_falls_back_to_the_position() {
        let mut left = keyed();
        left.rows[2][0] = Value::Integer(2);
        let mut right = keyed();
        right.rows[2][0] = Value::Integer(2);
        right.rows[2][1] = text("Zoe");

        let diff = compare_results(&left, &right, "Before", "After");

        // By position the third pair differs in its name; by the repeated key it would have
        // been a single modified row of the second key and a leftover one.
        assert_eq!(
            diff.rows[2].kind,
            ResultRowDiffKind::Modified,
            "{:?}",
            diff.rows
        );
        assert_eq!(diff.rows.len(), 3);
    }

    #[test]
    fn the_columns_of_both_results_are_merged_whatever_their_case() {
        let left = result(
            vec![column("ID", true), column("NAME", false)],
            vec![vec![Value::Integer(1), text("Ann")]],
        );
        let right = result(
            vec![
                column("id", true),
                column("EMAIL", false),
                column("name", false),
            ],
            vec![vec![
                Value::Integer(1),
                text("ann@example.com"),
                text("Ann"),
            ]],
        );

        let diff = compare_results(&left, &right, "Before", "After");

        assert_eq!(diff.columns, vec!["ID", "NAME", "EMAIL"]);
        assert_eq!(diff.rows.len(), 1);
        assert_eq!(diff.rows[0].kind, ResultRowDiffKind::Modified);
        assert_eq!(
            diff.rows[0].cells,
            vec![
                ResultCellDiff {
                    left: Some("1".into()),
                    right: Some("1".into()),
                    changed: false,
                },
                ResultCellDiff {
                    left: Some("Ann".into()),
                    right: Some("Ann".into()),
                    changed: false,
                },
                ResultCellDiff {
                    left: None,
                    right: Some("ann@example.com".into()),
                    changed: true,
                },
            ]
        );
    }

    #[test]
    fn the_missing_value_and_the_text_null_are_different() {
        let left = result(
            vec![column("NOTE", false)],
            vec![vec![Value::Null], vec![text("NULL")]],
        );
        let right = result(
            vec![column("NOTE", false)],
            vec![vec![text("NULL")], vec![Value::Null]],
        );

        let diff = compare_results(&left, &right, "Before", "After");

        assert_eq!(diff.rows[0].kind, ResultRowDiffKind::Modified);
        assert_eq!(diff.rows[1].kind, ResultRowDiffKind::Modified);
        assert!(diff.rows[0].cells[0].changed);
    }

    #[test]
    fn the_markdown_table_writes_the_changes_and_leaves_out_the_same_rows() {
        let left = keyed();
        let mut right = keyed();
        right.rows[1][1] = text("Bobby");
        right.rows.remove(2);
        right
            .rows
            .push(vec![Value::Integer(4), text("Dan"), text("new")]);

        let diff = compare_results(&left, &right, "Before", "After");
        let full = format_diff_markdown(&diff, false);
        let changed = format_diff_markdown(&diff, true);

        assert!(full.starts_with("# Before vs After\n\n"), "{full}");
        assert!(full.contains("| Status | ID | NAME | NOTE |"), "{full}");
        assert!(full.contains("| --- | --- | --- | --- |"), "{full}");
        assert!(full.contains("| = | 1 | Ann | first |"), "{full}");
        assert!(full.contains("| ~ | 2 | Bob -> Bobby | NULL |"), "{full}");
        assert!(full.contains("| - | 3 | Cid | gone |"), "{full}");
        assert!(full.contains("| + | 4 | Dan | new |"), "{full}");
        assert!(full.contains("Same: 1 · Modified: 1"), "{full}");
        assert!(!changed.contains("| = |"), "{changed}");
        assert!(
            changed.contains("| ~ | 2 | Bob -> Bobby | NULL |"),
            "{changed}"
        );
    }

    #[test]
    fn the_markdown_table_escapes_a_pipe_of_a_value() {
        let left = result(vec![column("NOTE", false)], vec![vec![text("a|b")]]);
        let right = result(vec![column("NOTE", false)], vec![vec![text("a|b")]]);

        let diff = compare_results(&left, &right, "Before", "After");
        let markdown = format_diff_markdown(&diff, false);

        assert!(markdown.contains("| a\\|b |"), "{markdown}");
    }
}
