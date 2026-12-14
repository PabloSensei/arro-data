//! The parts of a console file that Execute may run: the statement under the caret, the
//! subqueries it holds and the whole script.
//!
//! DataGrip asks which part to run when a console holds several statements, or when the
//! caret stands inside a subquery. The scan reads the text the way [`split_statements`]
//! does: a semicolon or a parenthesis inside a string or a comment is text, not syntax.

use crate::console::split_statements;

/// How many characters of the SQL a preview keeps.
const PREVIEW_CHARS: usize = 72;

/// The part of a console a candidate would run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionScopeKind {
    /// A parenthesized query of the statement, or the body of a CTE.
    Subquery,
    /// The statement the caret stands in.
    Statement,
    /// Every statement of the console.
    Script,
}

/// One part of a console the chooser offers: what it is, how it reads and where it lies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionScope {
    pub kind: ExecutionScopeKind,
    /// The name of the row in the chooser.
    pub label: String,
    /// The first line of the SQL, shortened for the row.
    pub preview: String,
    /// The SQL the candidate would run.
    pub sql: String,
    /// The byte range of `sql` in the text of the console.
    pub start_byte: usize,
    pub end_byte: usize,
    /// The number of statements the candidate runs.
    pub statement_count: usize,
}

/// The byte offset of a position counted from zero: `line` counts the newlines of the text,
/// `column` counts the characters of the line. A position past the text, or past the end of
/// its line, clamps to the end of the text, so the offset always stands on a character
/// boundary.
pub fn byte_offset_at(text: &str, line: usize, column: usize) -> usize {
    let mut offset = 0;
    let mut at_line = 0;
    for (index, character) in text.char_indices() {
        if at_line == line {
            break;
        }
        if character == '\n' {
            at_line += 1;
            offset = index + 1;
        }
    }
    if at_line < line {
        return text.len();
    }
    let start = offset;
    for (taken, (index, character)) in text[start..].char_indices().enumerate() {
        if taken == column || character == '\n' {
            break;
        }
        offset = start + index + character.len_utf8();
    }
    offset
}

/// The parts of a console the Execute action may run, in the order the chooser offers them:
/// the statement under the caret, then the subqueries of it from the innermost to the
/// outermost, then the whole script while the console holds at least two statements. A
/// console with one statement and no subquery under the caret gives the statement alone.
pub fn execution_candidates(text: &str, caret_byte: usize) -> Vec<ExecutionScope> {
    let caret = caret_byte.min(text.len());
    let scan = scan(text);
    let statements = statements(text, &scan);
    let mut candidates = Vec::new();
    if let Some((start, end)) = statement_under_caret(&statements, caret) {
        let sql = text[start..end].to_owned();
        candidates.push(ExecutionScope {
            kind: ExecutionScopeKind::Statement,
            label: "Statement at Caret".to_owned(),
            preview: preview_of(&sql),
            statement_count: split_statements(&sql).len(),
            sql,
            start_byte: start,
            end_byte: end,
        });
    }
    for &(open, close) in &scan.parentheses {
        if !(open <= caret && caret <= close) {
            continue;
        }
        let inner = &text[open + 1..close];
        if !is_query(inner) {
            continue;
        }
        let sql = inner.trim();
        if sql.is_empty() {
            continue;
        }
        let start = open + 1 + (inner.len() - inner.trim_start().len());
        candidates.push(ExecutionScope {
            kind: ExecutionScopeKind::Subquery,
            label: if follows_as(text, open) {
                "CTE Subquery".to_owned()
            } else {
                "Subquery at Caret".to_owned()
            },
            preview: preview_of(sql),
            statement_count: split_statements(sql).len(),
            sql: sql.to_owned(),
            start_byte: start,
            end_byte: start + sql.len(),
        });
    }
    let script = split_statements(text);
    if script.len() >= 2 {
        let sql = text.trim();
        let start = text.len() - text.trim_start().len();
        candidates.push(ExecutionScope {
            kind: ExecutionScopeKind::Script,
            label: format!("All {} statements in console", script.len()),
            preview: preview_of(sql),
            sql: sql.to_owned(),
            start_byte: start,
            end_byte: start + sql.len(),
            statement_count: script.len(),
        });
    }
    candidates
}

/// The statement that holds the caret, or the nearest one: the next statement when the
/// caret stands between two of them, and the last one when it stands past every statement.
fn statement_under_caret(statements: &[(usize, usize)], caret: usize) -> Option<(usize, usize)> {
    if let Some((start, end)) = statements
        .iter()
        .copied()
        .find(|(start, end)| *start <= caret && caret <= *end)
    {
        return Some((start, end));
    }
    if let Some(found) = statements.iter().copied().find(|(start, _)| *start > caret) {
        return Some(found);
    }
    statements.last().copied()
}

/// The semicolons that end a statement, the pairs of parentheses and the quotes of the
/// text, read once for every candidate.
struct Scan {
    /// The semicolons outside a string and a comment, at the top level of the text.
    semicolons: Vec<usize>,
    /// The pairs of parentheses, each at the byte of its `(` and of its `)`.
    parentheses: Vec<(usize, usize)>,
}

fn scan(text: &str) -> Scan {
    let mut found = Scan {
        semicolons: Vec::new(),
        parentheses: Vec::new(),
    };
    let mut open: Vec<usize> = Vec::new();
    let mut state = State::Code;
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        match state {
            State::Code => match character {
                '\'' | '"' | '`' => state = State::Quoted(character),
                '-' => {
                    if characters.peek().is_some_and(|(_, next)| *next == '-') {
                        characters.next();
                        state = State::LineComment;
                    }
                }
                '#' => state = State::LineComment,
                '/' => {
                    if characters.peek().is_some_and(|(_, next)| *next == '*') {
                        characters.next();
                        state = State::BlockComment;
                    }
                }
                '(' => open.push(index),
                ')' => {
                    if let Some(start) = open.pop() {
                        found.parentheses.push((start, index));
                    }
                }
                ';' if open.is_empty() => found.semicolons.push(index),
                _ => {}
            },
            State::Quoted(quote) => {
                if character == quote {
                    if quote != '`' && characters.peek().is_some_and(|(_, next)| *next == quote) {
                        characters.next();
                    } else {
                        state = State::Code;
                    }
                }
            }
            State::LineComment => {
                if character == '\n' {
                    state = State::Code;
                }
            }
            State::BlockComment => {
                if character == '*' && characters.peek().is_some_and(|(_, next)| *next == '/') {
                    characters.next();
                    state = State::Code;
                }
            }
        }
    }
    found
}

#[derive(Clone, Copy)]
enum State {
    Code,
    Quoted(char),
    LineComment,
    BlockComment,
}

/// The trimmed byte ranges of the statements of the text, in the order they stand.
fn statements(text: &str, scan: &Scan) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for &semicolon in &scan.semicolons {
        push_range(&mut ranges, text, start, semicolon);
        start = semicolon + 1;
    }
    push_range(&mut ranges, text, start, text.len());
    ranges
}

fn push_range(ranges: &mut Vec<(usize, usize)>, text: &str, start: usize, end: usize) {
    let slice = &text[start..end];
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return;
    }
    let trimmed_start = start + (slice.len() - slice.trim_start().len());
    ranges.push((trimmed_start, trimmed_start + trimmed.len()));
}

/// Whether the text inside a pair of parentheses reads as a query after its blanks and
/// comments: `SELECT`, `WITH` or `VALUES`.
fn is_query(inner: &str) -> bool {
    matches!(first_word(inner).as_str(), "SELECT" | "WITH" | "VALUES")
}

/// The first word of the text after its blanks and comments, in upper case.
fn first_word(text: &str) -> String {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, next)| next);
        } else if let Some(after) = rest.strip_prefix('#') {
            rest = after.split_once('\n').map_or("", |(_, next)| next);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, next)| next);
        } else {
            break;
        }
    }
    rest.split(|character: char| !character.is_alphabetic())
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
}

/// Whether the word before the `(` at `open` is `AS`: the parentheses hold the body of a CTE.
fn follows_as(text: &str, open: usize) -> bool {
    last_word(&text[..open]).eq_ignore_ascii_case("AS")
}

/// The last word before the blanks and comments that end the text.
fn last_word(text: &str) -> &str {
    let mut rest = text.trim_end();
    loop {
        if let Some(head) = rest.strip_suffix("*/")
            && let Some(at) = head.rfind("/*")
        {
            rest = head[..at].trim_end();
            continue;
        }
        if let Some((head, line)) = rest.rsplit_once('\n') {
            let line = line.trim_start();
            if line.starts_with("--") || line.starts_with('#') {
                rest = head.trim_end();
                continue;
            }
        }
        break;
    }
    let start = rest
        .rfind(|character: char| !character.is_alphanumeric() && character != '_')
        .map_or(0, |at| at + 1);
    &rest[start..]
}

/// The first line of the SQL as a row of the chooser shows it: the runs of white space of
/// the line become one space, and a longer line is cut at [`PREVIEW_CHARS`] characters.
fn preview_of(sql: &str) -> String {
    let line = sql.lines().next().unwrap_or("");
    let mut preview = String::new();
    for word in line.split_whitespace() {
        if !preview.is_empty() {
            preview.push(' ');
        }
        preview.push_str(word);
    }
    if preview.chars().count() > PREVIEW_CHARS {
        let mut cut: String = preview.chars().take(PREVIEW_CHARS - 1).collect();
        cut.push('…');
        preview = cut;
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_and_a_column_become_a_byte_offset() {
        let text = "a\nПривет\nz";

        assert_eq!(byte_offset_at(text, 0, 0), 0);
        assert_eq!(byte_offset_at(text, 1, 0), 2, "the line after the newline");
        assert_eq!(
            byte_offset_at(text, 1, 3),
            8,
            "the column counts characters"
        );
        assert_eq!(
            byte_offset_at(text, 1, 6),
            14,
            "the column stops at the newline"
        );
        assert_eq!(
            byte_offset_at(text, 1, 99),
            14,
            "a column past the line stops at it"
        );
        assert_eq!(byte_offset_at(text, 2, 0), 15);
        assert_eq!(byte_offset_at(text, 9, 4), text.len());
        assert_eq!(byte_offset_at("", 0, 3), 0);
    }

    #[test]
    fn a_console_with_one_statement_offers_the_statement_alone() {
        let text = "SELECT * FROM users WHERE id = 1";
        let found = execution_candidates(text, 0);

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, ExecutionScopeKind::Statement);
        assert_eq!(found[0].sql, text);
        assert_eq!(found[0].start_byte, 0);
        assert_eq!(found[0].end_byte, text.len());
        assert_eq!(found[0].statement_count, 1);
        assert!(execution_candidates("  \n\t\n", 0).is_empty());
        // A comment is a statement to the console, as `split_statements` reads it.
        let found = execution_candidates("-- nothing\n", 0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].sql, "-- nothing");
    }

    #[test]
    fn two_statements_offer_the_one_under_the_caret_and_the_script() {
        let text = "SELECT 'Привет; мир' AS greeting;\n-- комментарий; тут\nSELECT 2;\n";
        let caret = text.rfind("SELECT 2").unwrap();

        let found = execution_candidates(text, caret);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].kind, ExecutionScopeKind::Statement);
        assert_eq!(
            found[0].sql, "-- комментарий; тут\nSELECT 2",
            "the semicolon of the string and of the comment ends no statement"
        );
        assert_eq!(&text[found[0].start_byte..found[0].end_byte], found[0].sql);
        assert_eq!(found[1].kind, ExecutionScopeKind::Script);
        assert_eq!(found[1].statement_count, 2);
        assert_eq!(found[1].label, "All 2 statements in console");
        assert_eq!(found[1].sql, text.trim());

        // The caret of the first statement names it, and the script stays the last row.
        let found = execution_candidates(text, text.find("Привет").unwrap());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind, ExecutionScopeKind::Statement);
        assert_eq!(found[0].sql, "SELECT 'Привет; мир' AS greeting");
        assert_eq!(found[1].kind, ExecutionScopeKind::Script);
    }

    #[test]
    fn three_statements_count_the_script_and_pick_the_neighbour_at_a_boundary() {
        let text = "SELECT 1;\nSELECT 2;\nSELECT 3;";
        let found = execution_candidates(text, text.find("SELECT 3").unwrap());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].sql, "SELECT 3");
        assert_eq!(found[1].statement_count, 3);

        // The caret on the blanks after a semicolon runs the next statement.
        let found = execution_candidates(text, 9);
        assert_eq!(found[0].sql, "SELECT 2");
        // The caret past the last statement runs the last one.
        let found = execution_candidates(text, text.len());
        assert_eq!(found[0].sql, "SELECT 3");
    }

    #[test]
    fn the_subquery_under_the_caret_keeps_its_byte_range() {
        let text = "SELECT * FROM users WHERE id IN (SELECT user_id FROM orders)";
        let inner = "SELECT user_id FROM orders";
        let caret = text.find(inner).unwrap() + 5;

        let found = execution_candidates(text, caret);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].kind, ExecutionScopeKind::Statement);
        assert_eq!(found[0].sql, text);
        assert_eq!(found[1].kind, ExecutionScopeKind::Subquery);
        assert_eq!(found[1].label, "Subquery at Caret");
        assert_eq!(found[1].sql, inner);
        assert_eq!(found[1].start_byte, text.find(inner).unwrap());
        assert_eq!(found[1].end_byte, text.find(inner).unwrap() + inner.len());
        assert_eq!(&text[found[1].start_byte..found[1].end_byte], inner);
    }

    #[test]
    fn the_body_of_a_cte_is_a_subquery_of_its_own() {
        let text = "WITH cte AS (SELECT id FROM items) SELECT * FROM cte";
        let inner = "SELECT id FROM items";
        let caret = text.find("items").unwrap();

        let found = execution_candidates(text, caret);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[1].kind, ExecutionScopeKind::Subquery);
        assert_eq!(found[1].label, "CTE Subquery");
        assert_eq!(found[1].sql, inner);
        assert_eq!(found[1].start_byte, text.find(inner).unwrap());
        assert_eq!(found[1].end_byte, text.find(inner).unwrap() + inner.len());
    }

    #[test]
    fn the_nested_subqueries_run_from_the_innermost_to_the_outermost() {
        let text = "SELECT * FROM t WHERE id IN (SELECT id FROM (SELECT id FROM u) x)";
        let innermost = "SELECT id FROM u";
        let middle = "SELECT id FROM (SELECT id FROM u) x";
        let caret = text.find(innermost).unwrap() + 4;

        let found = execution_candidates(text, caret);
        assert_eq!(found.len(), 3, "{found:?}");
        assert_eq!(found[1].kind, ExecutionScopeKind::Subquery);
        assert_eq!(found[1].sql, innermost);
        assert_eq!(found[2].kind, ExecutionScopeKind::Subquery);
        assert_eq!(found[2].sql, middle);
    }

    #[test]
    fn a_parenthesis_that_holds_no_query_is_no_candidate() {
        let text = "SELECT * FROM users WHERE id IN (1, 2, 3)";
        let caret = text.find("2, 3").unwrap();

        let found = execution_candidates(text, caret);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, ExecutionScopeKind::Statement);

        // Parentheses, semicolons and the words of a string are text.
        let text = "SELECT ')' AS a, '(' AS b, 'SELECT' AS c;\nSELECT 2";
        let found = execution_candidates(text, text.find("2").unwrap());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].sql, "SELECT 2");
        assert_eq!(found[1].statement_count, 2);
    }
}
