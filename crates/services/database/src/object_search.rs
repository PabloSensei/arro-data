//! Go to Database Object: the flat list of the databases, schemas, tables, views and columns
//! the tree of every source holds, and the search over that list.
//!
//! The list is built from the model the driver answered and never reaches a database; the
//! search is a pure function over it, so the window that shows it can rank the whole list on
//! every keystroke. An empty query keeps the order of the tree with the tables and views
//! before the columns, and a query ranks an exact name above a prefix, a word start, a
//! substring and the letters scattered over the name. A query with a dot may name a column
//! as `table.column` or a table as `schema.table`.

use crate::schema::{Column, Table, TableKind};
use crate::sources::SourceId;

/// What kind of object one row of the list stands for.
///
/// The order of the variants is the order of the rows that match equally well: a table comes
/// before a view, both before a column, and the database and the schema close the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjectKind {
    #[default]
    Table,
    View,
    Column,
    Database,
    Schema,
}

/// One object of one source, as the search shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectEntry {
    /// The source the object belongs to.
    pub source_id: SourceId,
    /// The name of the source as the tree shows it.
    pub source_name: String,
    /// The database or catalog of the source, when it names one.
    pub database: Option<String>,
    pub schema: String,
    /// The table or view the entry belongs to; empty for a database and a schema.
    pub table: String,
    /// The name of the object itself: the database, the schema, the table, the view or the
    /// column.
    pub name: String,
    /// The line under the name: the type of a column with its table and `[PK]`, or the
    /// number of the columns of a table or a view.
    pub detail: String,
    pub kind: ObjectKind,
}

/// One entry the query kept, with the place of its score and the characters of the name the
/// query matched for the highlight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectMatch {
    pub entry: ObjectEntry,
    /// Higher is better.
    pub score: u32,
    /// The character indices of the name the query matched, in order. A match of a
    /// qualified `table.column` marks the part of the name only.
    pub positions: Vec<usize>,
}

/// The tier of an exact name: the query is the whole name.
const EXACT_TIER: u32 = 5_000;
/// The tier of a name that begins with the query.
const PREFIX_TIER: u32 = 4_000;
/// The tier of a name where a word begins with the query, as `sessions` in `user_sessions`.
const WORD_TIER: u32 = 3_000;
/// The tier of a name that holds the query anywhere.
const SUBSTRING_TIER: u32 = 2_000;
/// The tier of a name that holds the letters of the query with others between them.
const SUBSEQUENCE_TIER: u32 = 1_000;
/// The bonus of a `table.column` and `schema.table` match over the name alone, so a query
/// that names both parts reaches the object it meant.
const QUALIFIED_BONUS: u32 = 200;

/// Every database, schema, table, view and column of one source, in tree order.
///
/// The database comes first when the source names one, then the schemas in the order they
/// appear among the tables, then every table or view followed by its columns. The detail of
/// a column is its type, its table and `[PK]` when it is part of the primary key.
pub fn collect_object_entries(
    source_id: &SourceId,
    source_name: &str,
    database: Option<&str>,
    tables: &[Table],
) -> Vec<ObjectEntry> {
    let database = database.map(str::trim).filter(|name| !name.is_empty());
    let mut entries = Vec::new();
    let entry = |schema: &str, table: &str, name: String, detail: String, kind| ObjectEntry {
        source_id: source_id.clone(),
        source_name: source_name.to_owned(),
        database: database.map(str::to_owned),
        schema: schema.to_owned(),
        table: table.to_owned(),
        name,
        detail,
        kind,
    };
    if let Some(database) = database {
        entries.push(entry(
            "",
            "",
            database.to_owned(),
            "Database".to_owned(),
            ObjectKind::Database,
        ));
    }
    let mut schemas: Vec<&str> = Vec::new();
    for table in tables {
        let schema = table.schema.trim();
        if schema.is_empty()
            || schemas
                .iter()
                .any(|known| known.eq_ignore_ascii_case(schema))
        {
            continue;
        }
        schemas.push(schema);
        entries.push(entry(
            schema,
            "",
            schema.to_owned(),
            "Schema".to_owned(),
            ObjectKind::Schema,
        ));
    }
    for table in tables {
        let kind = match table.kind {
            TableKind::Table => ObjectKind::Table,
            TableKind::View => ObjectKind::View,
        };
        entries.push(entry(
            &table.schema,
            &table.name,
            table.name.clone(),
            column_count(table.columns.len()),
            kind,
        ));
        for column in &table.columns {
            entries.push(entry(
                &table.schema,
                &table.name,
                column.name.clone(),
                column_detail(column, &table.schema, &table.name),
                ObjectKind::Column,
            ));
        }
    }
    entries
}

/// The best `limit` entries the query and the kind keep, best first: by score, then by kind,
/// then alphabetically. An empty query keeps the first entries of the tree order with the
/// tables and views before the columns.
pub fn search_database_objects(
    entries: &[ObjectEntry],
    query: &str,
    kind_filter: Option<ObjectKind>,
    limit: usize,
) -> Vec<ObjectMatch> {
    if limit == 0 {
        return Vec::new();
    }
    let query = query.trim();
    let kept = entries
        .iter()
        .filter(|entry| !entry.name.is_empty())
        .filter(|entry| kind_filter.is_none_or(|kind| entry.kind == kind));
    if query.is_empty() {
        let mut rows: Vec<ObjectMatch> = kept
            .cloned()
            .map(|entry| ObjectMatch {
                entry,
                score: 0,
                positions: Vec::new(),
            })
            .collect();
        rows.sort_by(|left, right| {
            left.entry
                .kind
                .cmp(&right.entry.kind)
                .then_with(|| lower_key(&left.entry.name).cmp(&lower_key(&right.entry.name)))
                .then_with(|| left.entry.schema.cmp(&right.entry.schema))
                .then_with(|| left.entry.source_name.cmp(&right.entry.source_name))
        });
        rows.truncate(limit);
        return rows;
    }
    let wanted: Vec<char> = lower_chars(query);
    // A qualified match only helps a query that names both parts: a plain word never ranks
    // the columns of a table above the table itself.
    let qualified = query.contains('.');
    let mut rows: Vec<ObjectMatch> = Vec::new();
    for entry in kept {
        let mut best: Option<(u32, Vec<usize>)> = None;
        for (text, offset) in candidates(entry) {
            if offset > 0 && !qualified {
                continue;
            }
            let Some(found) = match_name(&text, &wanted) else {
                continue;
            };
            let mut score = found.score();
            if offset > 0 {
                score = score.saturating_add(QUALIFIED_BONUS);
            }
            if best.as_ref().is_none_or(|(known, _)| score > *known) {
                best = Some((score, found.within(offset)));
            }
        }
        if let Some((score, positions)) = best {
            rows.push(ObjectMatch {
                entry: entry.clone(),
                score,
                positions,
            });
        }
    }
    rows.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.entry.kind.cmp(&right.entry.kind))
            .then_with(|| lower_key(&left.entry.name).cmp(&lower_key(&right.entry.name)))
            .then_with(|| left.entry.schema.cmp(&right.entry.schema))
            .then_with(|| left.entry.source_name.cmp(&right.entry.source_name))
    });
    rows.truncate(limit);
    rows
}

/// The number of the columns of a table or a view, with the singular word for one.
fn column_count(count: usize) -> String {
    if count == 1 {
        "1 column".to_owned()
    } else {
        format!("{count} columns")
    }
}

/// The line of a column: its type, the table it belongs to, and the mark of a primary key.
fn column_detail(column: &Column, schema: &str, table: &str) -> String {
    let type_name = column.type_name.trim();
    let type_name = if type_name.is_empty() {
        "unknown"
    } else {
        type_name
    };
    let mut detail = format!("{type_name} in {}", qualified(schema, table));
    if column.primary_key {
        detail.push_str(" [PK]");
    }
    detail
}

/// `schema.table`, or the table alone when the schema has no name.
fn qualified(schema: &str, table: &str) -> String {
    let schema = schema.trim();
    if schema.is_empty() {
        table.to_owned()
    } else {
        format!("{schema}.{table}")
    }
}

/// The texts a query may match, with the place of the name in each of them: the name
/// itself, and the qualified forms the tree stands for.
fn candidates(entry: &ObjectEntry) -> Vec<(String, usize)> {
    let mut out = vec![(entry.name.clone(), 0)];
    let schema = entry.schema.trim();
    let table = entry.table.trim();
    match entry.kind {
        ObjectKind::Column => {
            if !table.is_empty() {
                out.push((format!("{table}.{}", entry.name), char_len(table) + 1));
            }
            if !schema.is_empty() && !table.is_empty() {
                out.push((
                    format!("{schema}.{table}.{}", entry.name),
                    char_len(schema) + char_len(table) + 2,
                ));
            }
        }
        ObjectKind::Table | ObjectKind::View => {
            if !schema.is_empty() {
                out.push((format!("{schema}.{}", entry.name), char_len(schema) + 1));
            }
        }
        ObjectKind::Database | ObjectKind::Schema => {}
    }
    out
}

/// The number of the characters of a text, which is what the positions count.
fn char_len(text: &str) -> usize {
    text.chars().count()
}

/// One match of a query in a text.
struct Found {
    tier: u32,
    positions: Vec<usize>,
    start: usize,
    span: usize,
    len: usize,
}

impl Found {
    /// The score of the match: its tier, less the room the letters take and the place they
    /// start at, so that a tight match on a short name comes first.
    fn score(&self) -> u32 {
        let tight = 80u32.saturating_sub(self.span.min(80) as u32);
        let short = 40u32.saturating_sub(self.len.min(40) as u32);
        self.tier + tight + short - self.start.min(40) as u32
    }

    /// The positions of the match that fall inside a name that starts at `offset` of the
    /// matched text, counted from the name.
    fn within(&self, offset: usize) -> Vec<usize> {
        self.positions
            .iter()
            .filter(|at| **at >= offset)
            .map(|at| at - offset)
            .collect()
    }
}

/// The best place the query matches `text` in, or `None` when it does not match at all.
fn match_name(text: &str, wanted: &[char]) -> Option<Found> {
    if wanted.is_empty() {
        return None;
    }
    let chars = lower_chars(text);
    let len = chars.len();
    let mut at = find_from(&chars, wanted, 0);
    let mut best: Option<Found> = None;
    while let Some(start) = at {
        let tier = if start == 0 && wanted.len() == len {
            EXACT_TIER
        } else if start == 0 {
            PREFIX_TIER
        } else if starts_word(&chars, start) {
            WORD_TIER
        } else {
            SUBSTRING_TIER
        };
        let found = Found {
            tier,
            positions: (start..start + wanted.len()).collect(),
            start,
            span: wanted.len(),
            len,
        };
        if best
            .as_ref()
            .is_none_or(|known| found.score() > known.score())
        {
            best = Some(found);
        }
        at = find_from(&chars, wanted, start + 1);
    }
    best.or_else(|| subsequence(&chars, wanted))
}

/// The letters of the query in the text in order, with the other letters between them.
fn subsequence(chars: &[char], wanted: &[char]) -> Option<Found> {
    let mut positions = Vec::with_capacity(wanted.len());
    let mut at = 0;
    for letter in wanted {
        let found = chars[at..].iter().position(|known| known == letter)?;
        positions.push(at + found);
        at += found + 1;
    }
    let (first, last) = (positions[0], positions[positions.len() - 1]);
    Some(Found {
        tier: SUBSEQUENCE_TIER,
        positions,
        start: first,
        span: last - first + 1,
        len: chars.len(),
    })
}

/// Whether the query stands at the start of a word of the text: the start of the text or the
/// letter after a separator.
fn starts_word(chars: &[char], start: usize) -> bool {
    match start.checked_sub(1).map(|before| chars[before]) {
        None => true,
        Some(before) => matches!(before, '_' | '.' | '-' | ' ' | '/'),
    }
}

/// The first place `wanted` stands in `chars` at or after `from`.
fn find_from(chars: &[char], wanted: &[char], from: usize) -> Option<usize> {
    if wanted.is_empty() || wanted.len() > chars.len() {
        return None;
    }
    let last = chars.len() - wanted.len();
    (from..=last).find(|&start| &chars[start..start + wanted.len()] == wanted)
}

/// The characters of a text in lower case, one for one, so a position of a match counts the
/// characters of the original text.
fn lower_chars(text: &str) -> Vec<char> {
    text.chars()
        .map(|character| character.to_lowercase().next().unwrap_or(character))
        .collect()
}

/// The name in lower case, for the alphabetical order of the rows that match equally well.
fn lower_key(name: &str) -> String {
    name.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ColumnKind, Table};

    fn column(name: &str, type_name: &str, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: type_name.into(),
            kind: ColumnKind::Other,
            nullable: true,
            primary_key,
        }
    }

    fn table(name: &str, schema: &str, kind: TableKind, columns: Vec<Column>) -> Table {
        Table {
            schema: schema.into(),
            name: name.into(),
            kind,
            columns,
            ..Table::default()
        }
    }

    /// Two tables and a view of one source, with the columns the search ranks.
    fn entries() -> Vec<ObjectEntry> {
        let users = table(
            "users",
            "public",
            TableKind::Table,
            vec![
                column("id", "INTEGER", true),
                column("email", "VARCHAR(80)", false),
            ],
        );
        let sessions = table(
            "user_sessions",
            "public",
            TableKind::Table,
            vec![column("user_id", "INTEGER", true)],
        );
        let report = table(
            "user_report",
            "reporting",
            TableKind::View,
            vec![column("total", "NUMERIC(12,2)", false)],
        );
        collect_object_entries(
            &SourceId::new("petclinic"),
            "PetClinic",
            Some("petclinic"),
            &[users, sessions, report],
        )
    }

    fn found_kinds(query: &str, kind: Option<ObjectKind>) -> Vec<ObjectKind> {
        search_database_objects(&entries(), query, kind, 50)
            .into_iter()
            .map(|found| found.entry.kind)
            .collect()
    }

    #[test]
    fn the_entries_of_a_source_hold_its_database_schemas_tables_views_and_columns() {
        let entries = entries();
        assert_eq!(
            entries[0],
            ObjectEntry {
                source_id: SourceId::new("petclinic"),
                source_name: "PetClinic".into(),
                database: Some("petclinic".into()),
                schema: String::new(),
                table: String::new(),
                name: "petclinic".into(),
                detail: "Database".into(),
                kind: ObjectKind::Database,
            }
        );
        assert_eq!(entries[1].name, "public");
        assert_eq!(entries[1].kind, ObjectKind::Schema);
        assert_eq!(entries[2].name, "reporting");
        assert_eq!(entries[2].kind, ObjectKind::Schema);

        let users = entries
            .iter()
            .find(|entry| entry.name == "users")
            .expect("the table of the source");
        assert_eq!(users.kind, ObjectKind::Table);
        assert_eq!(users.schema, "public");
        assert_eq!(users.table, "users");
        assert_eq!(users.database.as_deref(), Some("petclinic"));
        assert_eq!(users.detail, "2 columns");

        let report = entries
            .iter()
            .find(|entry| entry.name == "user_report")
            .expect("the view of the source");
        assert_eq!(report.kind, ObjectKind::View);
        assert_eq!(report.detail, "1 column");

        let id = entries
            .iter()
            .find(|entry| entry.kind == ObjectKind::Column && entry.name == "id")
            .expect("the column of the table");
        assert_eq!(id.table, "users");
        assert_eq!(id.detail, "INTEGER in public.users [PK]");
        let email = entries
            .iter()
            .find(|entry| entry.name == "email")
            .expect("the column without a key");
        assert_eq!(email.detail, "VARCHAR(80) in public.users");
    }

    #[test]
    fn the_search_ranks_the_exact_name_the_prefix_and_the_letters_of_a_name() {
        let rows = search_database_objects(&entries(), "users", None, 10);
        assert_eq!(
            rows[0].entry.name, "users",
            "the exact name comes first: {rows:?}"
        );
        assert_eq!(rows[0].entry.kind, ObjectKind::Table);
        assert_eq!(rows[0].positions, vec![0, 1, 2, 3, 4]);
        assert_eq!(
            rows[1].entry.name, "user_sessions",
            "the prefix follows the exact name"
        );

        let rows = search_database_objects(&entries(), "user", None, 10);
        assert_eq!(rows[0].entry.name, "users");
        let names: Vec<&str> = rows.iter().map(|row| row.entry.name.as_str()).collect();
        assert!(names.contains(&"user_report"), "{names:?}");
        assert!(names.contains(&"user_sessions"), "{names:?}");

        // `usr` is spread over `user_sessions`: u, s and the r of `user`.
        let rows = search_database_objects(&entries(), "usr", None, 10);
        let sessions = rows
            .iter()
            .find(|row| row.entry.name == "user_sessions")
            .expect("the scattered letters keep the table");
        assert_eq!(sessions.positions, vec![0, 1, 3]);
        assert!(
            rows.iter().all(|row| row.entry.kind != ObjectKind::Schema),
            "the schema does not hold the letters"
        );
    }

    #[test]
    fn the_filter_keeps_one_kind_and_the_empty_query_puts_tables_before_columns() {
        let all = found_kinds("", None);
        let first_column = all
            .iter()
            .position(|kind| *kind == ObjectKind::Column)
            .expect("the columns are listed");
        assert!(
            all[..first_column]
                .iter()
                .all(|kind| matches!(kind, ObjectKind::Table | ObjectKind::View)),
            "an empty query lists the tables and the views first: {all:?}"
        );

        let tables = found_kinds("", Some(ObjectKind::Table));
        assert!(!tables.is_empty());
        assert!(tables.iter().all(|kind| *kind == ObjectKind::Table));
        let columns = found_kinds("", Some(ObjectKind::Column));
        assert_eq!(columns.len(), 4);
        assert!(columns.iter().all(|kind| *kind == ObjectKind::Column));
        assert!(!found_kinds("user", Some(ObjectKind::View)).is_empty());
        assert!(
            found_kinds("user", Some(ObjectKind::View))
                .iter()
                .all(|kind| *kind == ObjectKind::View)
        );
    }

    #[test]
    fn a_dotted_query_names_a_column_or_a_table() {
        let rows = search_database_objects(&entries(), "user_sessions.user_id", None, 10);
        assert_eq!(rows[0].entry.name, "user_id");
        assert_eq!(rows[0].entry.table, "user_sessions");
        assert_eq!(
            rows[0].positions,
            vec![0, 1, 2, 3, 4, 5, 6],
            "the highlight covers the name and not the table"
        );

        let rows = search_database_objects(&entries(), "public.users", None, 10);
        assert_eq!(rows[0].entry.name, "users");
        assert_eq!(rows[0].entry.kind, ObjectKind::Table);
    }

    #[test]
    fn the_limit_and_a_query_without_a_match_are_empty_lists() {
        assert!(search_database_objects(&entries(), "", None, 0).is_empty());
        assert!(search_database_objects(&entries(), "zzzz", None, 10).is_empty());
        assert_eq!(search_database_objects(&entries(), "", None, 3).len(), 3);
    }
}
