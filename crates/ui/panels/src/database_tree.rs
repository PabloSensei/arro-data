//! The tree of the Database window, as IntelliJ IDEA's Database Explorer shows it: the sources
//! are its roots, and the schemas, the groups of tables and views, the tables with their
//! columns, keys and indexes hang below them. The rows are built here from plain values, so
//! the window draws the same rows that the tests read.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use database::{DriverKind, Source, SourceId, Table, TableKind};

/// A node the user folds and opens, other than a table: a source, a schema, the group of
/// tables or of views of a schema, or a part of a table.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Fold {
    Source(SourceId),
    /// One database of a server, shown under its source when the server names more than one.
    Database {
        source: SourceId,
        database: String,
    },
    Schema {
        source: SourceId,
        schema: String,
    },
    /// `tables` or `views` of a schema.
    Group {
        source: SourceId,
        schema: String,
        group: &'static str,
    },
    /// `columns`, `keys` or `indexes` of a table.
    Part {
        source: SourceId,
        schema: String,
        table: String,
        part: &'static str,
    },
}

impl Fold {
    /// Whether the node is open before the user folds or opens it. A source is closed until
    /// the user expands it, which connects it. The keys and the indexes of a table are closed
    /// at first, as they are in the IDE.
    pub(crate) fn open_at_first(&self) -> bool {
        match self {
            Fold::Source(_) => false,
            Fold::Database { .. } => false,
            Fold::Part { part, .. } => *part == "columns",
            _ => true,
        }
    }

    /// The source the node hangs below.
    pub(crate) fn source(&self) -> &SourceId {
        match self {
            Fold::Source(source)
            | Fold::Database { source, .. }
            | Fold::Schema { source, .. }
            | Fold::Group { source, .. }
            | Fold::Part { source, .. } => source,
        }
    }
}

/// Whether a node is open, given what the user has folded and opened.
pub(crate) fn is_open(fold: &Fold, folded: &HashSet<Fold>, unfolded: &HashSet<Fold>) -> bool {
    if fold.open_at_first() {
        !folded.contains(fold)
    } else {
        unfolded.contains(fold)
    }
}

/// What a click on a row does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    /// Selects the source; a double click opens its console and connects it.
    Source(SourceId),
    /// Opens a database of the server; the first open reads its schema through a helper of
    /// its own.
    Database { source: SourceId, database: String },
    /// Folds or opens the node.
    Fold(Fold),
    /// A click opens the table in the tree; a double click opens its rows. A table under a
    /// database node names that database, so its rows and its statements run there.
    Table {
        source: SourceId,
        database: Option<String>,
        table: Table,
    },
    /// A leaf: nothing happens.
    None,
}

impl Action {
    /// The source a row belongs to, when the action names it. A column, a key or an index
    /// names none: it is a leaf of a table.
    pub(crate) fn source(&self) -> Option<&SourceId> {
        match self {
            Action::Source(source)
            | Action::Database { source, .. }
            | Action::Table { source, .. } => Some(source),
            Action::Fold(fold) => Some(fold.source()),
            Action::None => None,
        }
    }
}

/// Where the grey hint of a row stands: right after the label, cut first when the row is
/// narrow, or at the right edge of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HintAt {
    AfterLabel,
    Cut,
    End,
}

/// What a row stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Source,
    /// A database of the server under its source.
    Database,
    Schema,
    Group,
    Table,
    Part,
    Column,
    Key,
    Index,
    /// A line of the tree that says what it waits for; it is not a node.
    Notice,
}

/// One row of the tree.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    /// The element id of the row. A table keeps `database-table-<name>`, which the tests use.
    pub id: String,
    pub kind: Kind,
    pub depth: usize,
    pub label: String,
    /// The grey text: a count after the label, the type of a column, or the target of a key.
    pub hint: Option<String>,
    pub hint_at: HintAt,
    pub icon: &'static str,
    /// Whether the row has a chevron: its children are folded or opened by its state.
    pub expandable: bool,
    pub open: bool,
    pub action: Action,
}

/// What the tree is built from: the sources, what each has read, and the state of the user.
pub(crate) struct Input<'a> {
    pub sources: &'a [Source],
    pub tables: &'a HashMap<SourceId, Vec<Table>>,
    /// The databases the server named for each source, from its last `schema-done`.
    pub databases: &'a HashMap<SourceId, Vec<String>>,
    /// The schemas read for a database other than the one of the source address.
    pub database_tables: &'a HashMap<(SourceId, String), Vec<Table>>,
    /// The databases whose schema is being read now.
    pub database_loading: &'a HashSet<(SourceId, String)>,
    /// The databases whose schema could not be read.
    pub database_errors: &'a HashMap<(SourceId, String), String>,
    pub loading: &'a HashSet<SourceId>,
    pub folded: &'a HashSet<Fold>,
    pub unfolded: &'a HashSet<Fold>,
    pub expanded: &'a HashSet<(SourceId, String, String)>,
    /// Whether the system schemas are listed.
    pub show_system: bool,
    /// The text of the filter: only the tables whose names match it are listed, with the
    /// schemas and the groups that hold them. A query with a dot matches a qualified
    /// `schema.table` as well. Empty when the tree is not filtered.
    pub filter: &'a str,
}

/// The rows of the tree, from the top: every source with its schemas, groups, tables and
/// the parts of the open tables.
pub(crate) fn entries(input: &Input) -> Vec<Entry> {
    let filter = input.filter.trim().to_lowercase();
    let filtered = !filter.is_empty();
    let mut rows = Vec::new();
    for source in input.sources {
        let tables = input.tables.get(&source.id).map_or(&[][..], Vec::as_slice);
        let databases = input
            .databases
            .get(&source.id)
            .map_or(&[][..], Vec::as_slice);
        let current = crate::database_panel::database_name_of_url(&source.url);
        let show_databases = lists_databases(source, databases);
        let hint = if show_databases {
            Some(databases.len().to_string())
        } else {
            let schemas = schemas_of(tables);
            let listed = schemas
                .iter()
                .filter(|schema| input.show_system || !database::is_system_schema(schema))
                .count();
            match (schemas.len(), listed) {
                (0, _) => None,
                (total, shown) if shown < total => Some(format!("{shown} of {total}")),
                (total, _) => Some(total.to_string()),
            }
        };
        let fold = Fold::Source(source.id.clone());
        // A filter opens the branches that hold a matching table, so the match is on screen.
        let open = filtered || is_open(&fold, input.folded, input.unfolded);
        rows.push(Entry {
            id: format!("database-source-{}", source.id),
            kind: Kind::Source,
            depth: 0,
            label: source.name.clone(),
            hint,
            hint_at: HintAt::End,
            icon: crate::database_sources::kind_icon(source.kind),
            expandable: true,
            open,
            action: Action::Source(source.id.clone()),
        });
        // A source that is folded shows nothing below it.
        if !open {
            continue;
        }
        if input.loading.contains(&source.id) && tables.is_empty() {
            rows.push(Entry {
                id: format!("database-reading-{}", source.id),
                kind: Kind::Notice,
                depth: 1,
                label: "Reading the schema…".to_owned(),
                hint: None,
                hint_at: HintAt::AfterLabel,
                icon: "",
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
        if show_databases {
            for database in databases {
                let open = filtered
                    || database_is_open(
                        &source.id,
                        database,
                        current.as_deref(),
                        input.folded,
                        input.unfolded,
                    );
                rows.push(Entry {
                    id: format!("database-database-{database}"),
                    kind: Kind::Database,
                    depth: 1,
                    label: database.clone(),
                    hint: None,
                    hint_at: HintAt::AfterLabel,
                    icon: "databases/schema",
                    expandable: true,
                    open,
                    action: Action::Database {
                        source: source.id.clone(),
                        database: database.clone(),
                    },
                });
                if !open {
                    continue;
                }
                let key = (source.id.clone(), database.clone());
                let tables = match current.as_deref() {
                    Some(current) if current.eq_ignore_ascii_case(database) => tables,
                    _ => input
                        .database_tables
                        .get(&key)
                        .map_or(&[][..], Vec::as_slice),
                };
                if input.database_loading.contains(&key) && tables.is_empty() {
                    push_notice(&mut rows, 2, "Reading the database…");
                    continue;
                }
                if let Some(error) = input.database_errors.get(&key)
                    && tables.is_empty()
                {
                    push_notice(&mut rows, 2, error);
                    continue;
                }
                push_schemas(&mut rows, input, source, Some(database), tables, &filter, 2);
            }
        } else {
            push_schemas(&mut rows, input, source, None, tables, &filter, 1);
        }
    }
    rows
}

/// The tables of every source with the database their rows hang under, as the tree shows
/// them. Every loaded table of every database is listed, whatever the user folded and
/// whatever the filter holds: the Go to Database Object window finds an object of a branch
/// that is not on screen.
pub(crate) fn table_groups(input: &Input) -> Vec<(SourceId, Option<String>, Vec<Table>)> {
    let mut groups = Vec::new();
    for source in input.sources {
        let tables = input.tables.get(&source.id).map_or(&[][..], Vec::as_slice);
        let databases = input
            .databases
            .get(&source.id)
            .map_or(&[][..], Vec::as_slice);
        if lists_databases(source, databases) {
            let current = crate::database_panel::database_name_of_url(&source.url);
            for database in databases {
                let group = match current.as_deref() {
                    Some(current) if current.eq_ignore_ascii_case(database) => tables,
                    _ => input
                        .database_tables
                        .get(&(source.id.clone(), database.clone()))
                        .map_or(&[][..], Vec::as_slice),
                };
                if !group.is_empty() {
                    groups.push((source.id.clone(), Some(database.clone()), group.to_vec()));
                }
            }
        } else if !tables.is_empty() {
            groups.push((source.id.clone(), None, tables.to_vec()));
        }
    }
    groups
}

/// Whether the tree lists the databases of the server under a source: the address names
/// none of them, or the server holds more than one. A source of a single named database
/// keeps its schemas right under it. A product whose address carries the database
/// elsewhere, such as a file or an H2 address, lists no database node.
fn lists_databases(source: &Source, databases: &[String]) -> bool {
    let server = matches!(
        source.kind,
        DriverKind::PostgreSql | DriverKind::MySql | DriverKind::MariaDb | DriverKind::SqlServer
    );
    server
        && (databases.len() > 1
            || (databases.len() == 1
                && crate::database_panel::database_name_of_url(&source.url).is_none()))
}

/// Whether a database node is open. The database of the source address starts open, as its
/// schemas were; the other databases open when the user asks, which reads them.
pub(crate) fn database_is_open(
    source: &SourceId,
    database: &str,
    current: Option<&str>,
    folded: &HashSet<Fold>,
    unfolded: &HashSet<Fold>,
) -> bool {
    let fold = Fold::Database {
        source: source.clone(),
        database: database.to_owned(),
    };
    match current {
        Some(current) if current.eq_ignore_ascii_case(database) => !folded.contains(&fold),
        _ => unfolded.contains(&fold),
    }
}

/// A line of the tree that says what it waits for; it is not a node.
fn push_notice(rows: &mut Vec<Entry>, depth: usize, label: &str) {
    rows.push(Entry {
        id: format!("database-notice-{depth}-{label}"),
        kind: Kind::Notice,
        depth,
        label: label.to_owned(),
        hint: None,
        hint_at: HintAt::AfterLabel,
        icon: "",
        expandable: false,
        open: false,
        action: Action::None,
    });
}

/// The path of every row: the ids of the row and of the rows it hangs below, from its source
/// down. An id alone does not name a row, because two sources can list one table; the keys of
/// the tree compare paths, and a row keeps its path while the rows around it change.
pub(crate) fn paths(rows: &[Entry]) -> Vec<Vec<String>> {
    let mut ancestors: Vec<String> = Vec::new();
    rows.iter()
        .map(|row| {
            // The rows come in the order of the tree, so the last row of each smaller depth is
            // the parent of this one.
            ancestors.truncate(row.depth);
            ancestors.push(row.id.clone());
            ancestors.clone()
        })
        .collect()
}

/// The schemas of a source in the order of the tree: the schemas of the user by name, and the
/// system schemas after them.
fn schemas_of(tables: &[Table]) -> Vec<String> {
    let mut schemas: Vec<String> = Vec::new();
    for table in tables {
        if !schemas.contains(&table.schema) {
            schemas.push(table.schema.clone());
        }
    }
    schemas.sort_by_cached_key(|schema| {
        (
            database::is_system_schema(schema),
            schema.to_ascii_lowercase(),
            schema.clone(),
        )
    });
    schemas
}

/// The schemas of a source, or of one of its databases, at `depth`.
fn push_schemas(
    rows: &mut Vec<Entry>,
    input: &Input,
    source: &Source,
    database: Option<&str>,
    tables: &[Table],
    filter: &str,
    depth: usize,
) {
    let schemas = schemas_of(tables);
    let listed: Vec<&String> = schemas
        .iter()
        .filter(|schema| input.show_system || !database::is_system_schema(schema))
        .filter(|schema| {
            filter.is_empty()
                || tables.iter().any(|table| {
                    table.schema == **schema && table_match_score(table, filter).is_some()
                })
        })
        .collect();
    for schema in listed {
        push_schema(rows, input, source, database, tables, schema, filter, depth);
    }
}

#[allow(clippy::too_many_arguments)]
fn push_schema(
    rows: &mut Vec<Entry>,
    input: &Input,
    source: &Source,
    database: Option<&str>,
    tables: &[Table],
    schema: &str,
    filter: &str,
    depth: usize,
) {
    let fold = Fold::Schema {
        source: source.id.clone(),
        schema: schema.to_owned(),
    };
    // A filter opens the schemas and groups that hold a matching table.
    let open = !filter.is_empty() || is_open(&fold, input.folded, input.unfolded);
    rows.push(Entry {
        id: format!("database-schema-{schema}"),
        kind: Kind::Schema,
        depth,
        label: if schema.is_empty() {
            "(no schema)".to_owned()
        } else {
            schema.to_owned()
        },
        hint: None,
        hint_at: HintAt::AfterLabel,
        icon: "databases/schema",
        expandable: true,
        open,
        action: Action::Fold(fold),
    });
    if !open {
        return;
    }
    for (group, views) in [("tables", false), ("views", true)] {
        let mut members: Vec<(u32, &Table)> = tables
            .iter()
            .filter(|table| table.schema == schema && (table.kind == TableKind::View) == views)
            .filter_map(|table| {
                let score = if filter.is_empty() {
                    Some(0)
                } else {
                    table_match_score(table, filter)
                }?;
                Some((score, table))
            })
            .collect();
        if members.is_empty() {
            continue;
        }
        // A filter puts the best match first; an empty filter keeps the alphabetical order.
        members.sort_by_cached_key(|(score, table)| {
            (
                Reverse(*score),
                table.name.to_ascii_lowercase(),
                table.name.clone(),
            )
        });
        let fold = Fold::Group {
            source: source.id.clone(),
            schema: schema.to_owned(),
            group,
        };
        let open = !filter.is_empty() || is_open(&fold, input.folded, input.unfolded);
        rows.push(Entry {
            id: format!("database-group-{schema}-{group}"),
            kind: Kind::Group,
            depth: depth + 1,
            label: group.to_owned(),
            hint: Some(members.len().to_string()),
            hint_at: HintAt::AfterLabel,
            icon: "nodes/folder",
            expandable: true,
            open,
            action: Action::Fold(fold),
        });
        if !open {
            continue;
        }
        for (_, table) in members {
            push_table(rows, input, &source.id, database, table, depth + 2);
        }
    }
}

/// A table and, when it is open, its parts. Each part is followed by its own rows, so the
/// columns stand right under `columns`, the keys under `keys` and the indexes under `indexes`.
fn push_table(
    rows: &mut Vec<Entry>,
    input: &Input,
    source: &SourceId,
    database: Option<&str>,
    table: &Table,
    depth: usize,
) {
    let open = input
        .expanded
        .contains(&(source.clone(), table.schema.clone(), table.name.clone()));
    rows.push(Entry {
        id: format!("database-table-{}", table.name),
        kind: Kind::Table,
        depth,
        label: table.name.clone(),
        hint: None,
        hint_at: HintAt::AfterLabel,
        icon: if table.kind == TableKind::View {
            "databases/view"
        } else {
            "databases/table"
        },
        expandable: true,
        open,
        action: Action::Table {
            source: source.clone(),
            database: database.map(str::to_owned),
            table: table.clone(),
        },
    });
    if !open {
        return;
    }
    let primary: Vec<&str> = table
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.as_str())
        .collect();
    let keys = usize::from(!primary.is_empty()) + table.foreign_keys.len();
    push_part(
        rows,
        input,
        source,
        table,
        "columns",
        table.columns.len(),
        depth,
    );
    if part_open(input, source, table, "columns") {
        for column in &table.columns {
            rows.push(Entry {
                id: format!("database-column-{}-{}", table.name, column.name),
                kind: Kind::Column,
                depth: depth + 2,
                label: column.name.clone(),
                hint: Some(column.type_name.clone()),
                hint_at: HintAt::Cut,
                icon: if column.primary_key {
                    "databases/primaryKey"
                } else {
                    "databases/column"
                },
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
    }
    if keys > 0 {
        push_part(rows, input, source, table, "keys", keys, depth);
    }
    if keys > 0 && part_open(input, source, table, "keys") {
        if !primary.is_empty() {
            rows.push(Entry {
                id: format!("database-key-{}-primary", table.name),
                kind: Kind::Key,
                depth: depth + 2,
                label: format!("PRIMARY KEY ({})", primary.join(", ")),
                hint: None,
                hint_at: HintAt::AfterLabel,
                icon: "databases/primaryKey",
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
        for key in &table.foreign_keys {
            rows.push(Entry {
                id: format!("database-key-{}-{}", table.name, key.name),
                kind: Kind::Key,
                depth: depth + 2,
                label: format!("{} ({})", key.name, key.columns.join(", ")),
                hint: Some(format!("→ {}", key.referenced_table)),
                hint_at: HintAt::End,
                icon: "databases/foreignKey",
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
    }
    if !table.indexes.is_empty() {
        push_part(
            rows,
            input,
            source,
            table,
            "indexes",
            table.indexes.len(),
            depth,
        );
    }
    if !table.indexes.is_empty() && part_open(input, source, table, "indexes") {
        for index in &table.indexes {
            rows.push(Entry {
                id: format!("database-index-{}-{}", table.name, index.name),
                kind: Kind::Index,
                depth: depth + 2,
                label: index.name.clone(),
                hint: Some(format!(
                    "{}{}",
                    index.columns.join(", "),
                    if index.unique { ", unique" } else { "" }
                )),
                hint_at: HintAt::End,
                icon: "databases/index",
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
    }
}

/// The score of a table for the filter: its name, and a qualified `schema.table` when the
/// filter names both parts. The best of the two matches keeps the table.
fn table_match_score(table: &Table, filter: &str) -> Option<u32> {
    let mut best = database::smart_match(&table.name, filter).map(|found| found.score);
    if filter.contains('.') {
        let schema = table.schema.trim();
        if !schema.is_empty()
            && let Some(found) = database::smart_match(&format!("{schema}.{}", table.name), filter)
        {
            best = Some(best.map_or(found.score, |known| known.max(found.score)));
        }
    }
    best
}

/// Whether a part of a table is open: `columns`, `keys` or `indexes`.
fn part_open(input: &Input, source: &SourceId, table: &Table, part: &'static str) -> bool {
    let fold = Fold::Part {
        source: source.clone(),
        schema: table.schema.clone(),
        table: table.name.clone(),
        part,
    };
    is_open(&fold, input.folded, input.unfolded)
}

fn push_part(
    rows: &mut Vec<Entry>,
    input: &Input,
    source: &SourceId,
    table: &Table,
    part: &'static str,
    count: usize,
    depth: usize,
) {
    let fold = Fold::Part {
        source: source.clone(),
        schema: table.schema.clone(),
        table: table.name.clone(),
        part,
    };
    let open = is_open(&fold, input.folded, input.unfolded);
    rows.push(Entry {
        id: format!("database-part-{}-{part}", table.name),
        kind: Kind::Part,
        depth: depth + 1,
        label: part.to_owned(),
        hint: Some(count.to_string()),
        hint_at: HintAt::AfterLabel,
        icon: "nodes/folder",
        expandable: true,
        open,
        action: Action::Fold(fold),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(schema: &str, name: &str) -> Table {
        Table {
            schema: schema.into(),
            name: name.into(),
            ..Table::default()
        }
    }

    fn rows_for(tables: Vec<Table>, filter: &str) -> Vec<Entry> {
        let source = Source {
            id: SourceId::new("s"),
            name: "Source".into(),
            kind: DriverKind::H2,
            url: "mem:test".into(),
            user: "sa".into(),
            module: None,
            driver_jar: None,
        };
        let sources = vec![source];
        let id = SourceId::new("s");
        let mut table_map = HashMap::new();
        table_map.insert(id.clone(), tables);
        let empty_databases = HashMap::new();
        let empty_database_tables = HashMap::new();
        let empty_loading = HashSet::new();
        let empty_database_errors = HashMap::new();
        let empty_source_loading = HashSet::new();
        let empty_folded = HashSet::new();
        let mut unfolded = HashSet::new();
        unfolded.insert(Fold::Source(id));
        let empty_expanded = HashSet::new();
        let input = Input {
            sources: &sources,
            tables: &table_map,
            databases: &empty_databases,
            database_tables: &empty_database_tables,
            database_loading: &empty_loading,
            database_errors: &empty_database_errors,
            loading: &empty_source_loading,
            folded: &empty_folded,
            unfolded: &unfolded,
            expanded: &empty_expanded,
            show_system: false,
            filter,
        };
        entries(&input)
    }

    fn table_names(rows: &[Entry]) -> Vec<&str> {
        rows.iter()
            .filter(|row| row.kind == Kind::Table)
            .map(|row| row.label.as_str())
            .collect()
    }

    #[test]
    fn the_filter_finds_test_table_in_test_data_base_table() {
        let rows = rows_for(
            vec![
                table("PUBLIC", "ORDERS"),
                table("PUBLIC", "TEST_DATA_BASE_TABLE"),
            ],
            "test_table",
        );
        assert_eq!(table_names(&rows), vec!["TEST_DATA_BASE_TABLE"]);
        assert!(rows.iter().any(|row| row.id == "database-schema-PUBLIC"));
    }

    #[test]
    fn the_best_match_comes_first_when_the_filter_is_not_empty() {
        let rows = rows_for(
            vec![table("PUBLIC", "AA_ORDERS"), table("PUBLIC", "ORDERS")],
            "orders",
        );
        assert_eq!(table_names(&rows), vec!["ORDERS", "AA_ORDERS"]);

        let unfiltered = rows_for(
            vec![table("PUBLIC", "ORDERS"), table("PUBLIC", "AA_ORDERS")],
            "",
        );
        assert_eq!(table_names(&unfiltered), vec!["AA_ORDERS", "ORDERS"]);
    }

    #[test]
    fn a_filter_with_a_dot_matches_the_qualified_table() {
        let rows = rows_for(
            vec![table("PUBLIC", "ORDERS"), table("OTHER", "ORDERS")],
            "public.ord",
        );
        assert_eq!(table_names(&rows), vec!["ORDERS"]);
        assert!(rows.iter().any(|row| row.id == "database-schema-PUBLIC"));
        assert!(!rows.iter().any(|row| row.id == "database-schema-OTHER"));
    }

    #[test]
    fn a_schema_shows_only_the_tables_that_match() {
        let rows = rows_for(
            vec![table("PUBLIC", "ORDERS"), table("PUBLIC", "VETS")],
            "vets",
        );
        assert_eq!(table_names(&rows), vec!["VETS"]);
        let group = rows
            .iter()
            .find(|row| row.id == "database-group-PUBLIC-tables")
            .expect("the group of tables");
        assert_eq!(group.hint.as_deref(), Some("1"));
    }
}
