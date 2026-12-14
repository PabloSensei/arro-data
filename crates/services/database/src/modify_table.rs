//! The structure of a table as the Modify Table dialog edits it, and the statements that
//! take the table from what the driver described to what the user asks for.
//!
//! A draft is a plain value: the columns, the foreign keys and the indexes of the table,
//! with the name a column or a key had before the edit. [`diff_table_ddl`] compares the
//! draft with the table and returns the `ALTER TABLE`, `CREATE INDEX` and `DROP INDEX`
//! statements in the order a product can run them. Nothing here reaches a database; the
//! window decides when the statements go.
//!
//! The driver describes no default value and no auto-increment flag of a column, so a
//! draft begins with an empty default and no auto-increment. A default the user types is
//! set; one the user clears is not dropped, because the statements cannot tell a column
//! that never had a default from one whose default the user removed.

use std::collections::HashSet;

use crate::data::Dialect;
use crate::schema::{Column, ForeignKey, Index, Table};

/// One column of a table as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnDraft {
    /// The name the column had in the table; `None` for a column the user adds.
    pub original_name: Option<String>,
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    /// The `DEFAULT` expression of the column, as the user typed it; empty for none.
    pub default_value: String,
    pub auto_increment: bool,
}

/// What a foreign key does to the rows of the table when the row it names changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReferentialAction {
    #[default]
    NoAction,
    Cascade,
    SetNull,
    Restrict,
}

impl ReferentialAction {
    /// The text that follows `ON DELETE` or `ON UPDATE`.
    pub fn as_sql(self) -> &'static str {
        match self {
            Self::NoAction => "NO ACTION",
            Self::Cascade => "CASCADE",
            Self::SetNull => "SET NULL",
            Self::Restrict => "RESTRICT",
        }
    }
}

/// One foreign key of a table as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForeignKeyDraft {
    /// The name the key had in the table; `None` for a key the user adds.
    pub original_name: Option<String>,
    pub name: String,
    pub columns: Vec<String>,
    pub target_schema: String,
    pub target_table: String,
    pub target_columns: Vec<String>,
    pub on_delete: ReferentialAction,
    pub on_update: ReferentialAction,
}

/// One index of a table as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexDraft {
    /// The name the index had in the table; `None` for an index the user adds.
    pub original_name: Option<String>,
    pub name: String,
    pub unique: bool,
    pub columns: Vec<String>,
}

/// The whole table as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableDraft {
    pub schema: String,
    pub name: String,
    pub columns: Vec<ColumnDraft>,
    pub foreign_keys: Vec<ForeignKeyDraft>,
    pub indexes: Vec<IndexDraft>,
}

impl TableDraft {
    /// The draft of a table the driver described. The default value and the
    /// auto-increment flag are empty because the schema carries neither.
    pub fn from_table(table: &Table) -> Self {
        Self {
            schema: table.schema.clone(),
            name: table.name.clone(),
            columns: table
                .columns
                .iter()
                .map(|column| ColumnDraft {
                    original_name: Some(column.name.clone()),
                    name: column.name.clone(),
                    data_type: column.type_name.clone(),
                    nullable: column.nullable,
                    primary_key: column.primary_key,
                    default_value: String::new(),
                    auto_increment: false,
                })
                .collect(),
            foreign_keys: table
                .foreign_keys
                .iter()
                .map(|key| ForeignKeyDraft {
                    original_name: Some(key.name.clone()),
                    name: key.name.clone(),
                    columns: key.columns.clone(),
                    target_schema: table.schema.clone(),
                    target_table: key.referenced_table.clone(),
                    target_columns: key.referenced_columns.clone(),
                    on_delete: ReferentialAction::NoAction,
                    on_update: ReferentialAction::NoAction,
                })
                .collect(),
            indexes: table
                .indexes
                .iter()
                .map(|index| IndexDraft {
                    original_name: Some(index.name.clone()),
                    name: index.name.clone(),
                    unique: index.unique,
                    columns: index.columns.clone(),
                })
                .collect(),
        }
    }
}

/// The statements that turn `original` into `draft`, or the reason the draft cannot be
/// carried by a statement. The order is the one a product accepts: the indexes and the
/// foreign keys that go are dropped first, then the columns that go, then the columns that
/// are renamed and changed, then the new columns, the primary key, the new foreign keys,
/// the new indexes, and the rename of the table itself last.
pub fn diff_table_ddl(
    original: &Table,
    draft: &TableDraft,
    dialect: Dialect,
) -> Result<Vec<String>, String> {
    validate(original, draft)?;

    let table = qualified_table(&draft.schema, &original.name, dialect);
    let mut statements: Vec<String> = Vec::new();
    let (dropped_indexes, added_indexes) = diff_indexes(original, draft)?;
    let (dropped_keys, added_keys) = diff_foreign_keys(original, draft)?;

    for index in dropped_indexes {
        statements.push(drop_index(&table, &index, dialect));
    }
    for key in dropped_keys {
        statements.push(drop_foreign_key(&table, &key, dialect));
    }

    let removed: Vec<&Column> = original
        .columns
        .iter()
        .filter(|column| {
            !draft.columns.iter().any(|draft_column| {
                draft_column
                    .original_name
                    .as_deref()
                    .is_some_and(|name| name == column.name)
            })
        })
        .collect();
    for column in removed {
        statements.push(format!(
            "ALTER TABLE {table} DROP COLUMN {};",
            quoted(&column.name, dialect)
        ));
    }

    for column in &draft.columns {
        let Some(existing) = original_column(original, column) else {
            continue;
        };
        statements.extend(alter_columns(&table, existing, column, dialect));
    }

    for column in &draft.columns {
        if original_column(original, column).is_none() {
            statements.push(format!(
                "ALTER TABLE {table} ADD COLUMN {};",
                column_definition(column, dialect)
            ));
        }
    }

    if let Some(statement) = primary_key_statement(original, draft, &table, dialect) {
        statements.push(statement);
    }

    for key in added_keys {
        statements.push(add_foreign_key(&table, &key, dialect));
    }
    for index in added_indexes {
        statements.push(add_index(&table, &index, dialect));
    }

    let new_name = draft.name.trim();
    if new_name != original.name.trim() {
        statements.push(crate::ddl::rename_table_statement(
            original, new_name, dialect,
        )?);
    }

    Ok(statements)
}

/// The `CREATE TABLE` of a table the user builds from nothing, with its keys and its
/// indexes, or the reason the draft cannot become the table. The columns come first, then
/// the foreign keys, then the primary key, as a product reads a table definition.
pub fn create_table_ddl(draft: &TableDraft, dialect: Dialect) -> Result<Vec<String>, String> {
    validate_new(draft)?;
    let table = qualified_table(draft.schema.trim(), draft.name.trim(), dialect);
    let mut lines: Vec<String> = Vec::new();
    let mut primary: Vec<String> = Vec::new();
    for column in &draft.columns {
        lines.push(column_definition(column, dialect));
        if column.primary_key {
            primary.push(quoted(column.name.trim(), dialect));
        }
    }
    for key in &draft.foreign_keys {
        let target = qualified_table(key.target_schema.trim(), key.target_table.trim(), dialect);
        let mut line = format!(
            "CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {target}({})",
            quoted(key.name.trim(), dialect),
            quoted_names(&key.columns, dialect),
            quoted_names(&key.target_columns, dialect)
        );
        if key.on_delete != ReferentialAction::NoAction {
            line.push_str(&format!(" ON DELETE {}", key.on_delete.as_sql()));
        }
        if key.on_update != ReferentialAction::NoAction {
            line.push_str(&format!(" ON UPDATE {}", key.on_update.as_sql()));
        }
        lines.push(line);
    }
    if !primary.is_empty() {
        lines.push(format!("PRIMARY KEY ({})", primary.join(", ")));
    }
    let mut statements = vec![format!(
        "CREATE TABLE {table} (\n    {}\n);",
        lines.join(",\n    ")
    )];
    for index in &draft.indexes {
        statements.push(add_index(&table, index, dialect));
    }
    Ok(statements)
}

/// The checks of a table the user builds from nothing: it is named, it has at least one
/// column, no two columns share a name, and every key and index names itself and its rows.
fn validate_new(draft: &TableDraft) -> Result<(), String> {
    if draft.name.trim().is_empty() {
        return Err("The name of the table is empty.".to_owned());
    }
    if draft.columns.is_empty() {
        return Err("The table has no columns.".to_owned());
    }
    let mut names: HashSet<String> = HashSet::new();
    for column in &draft.columns {
        let name = column.name.trim();
        if name.is_empty() {
            return Err("The name of a column is empty.".to_owned());
        }
        if column.data_type.trim().is_empty() {
            return Err(format!("The type of the column {name} is empty."));
        }
        if !names.insert(name.to_lowercase()) {
            return Err(format!("The table has two columns named {name}."));
        }
    }
    for key in &draft.foreign_keys {
        if key.name.trim().is_empty() {
            return Err("The name of a foreign key is empty.".to_owned());
        }
        if key.columns.is_empty() {
            return Err(format!(
                "The foreign key {} names no column.",
                key.name.trim()
            ));
        }
        if key.target_table.trim().is_empty() {
            return Err(format!(
                "The foreign key {} names no target table.",
                key.name.trim()
            ));
        }
        if key.target_columns.is_empty() {
            return Err(format!(
                "The foreign key {} names no target column.",
                key.name.trim()
            ));
        }
    }
    for index in &draft.indexes {
        if index.name.trim().is_empty() {
            return Err("The name of an index is empty.".to_owned());
        }
        if index.columns.is_empty() {
            return Err(format!("The index {} names no column.", index.name.trim()));
        }
    }
    Ok(())
}

/// A name in the quotes of the product. SQL Server wraps a name in brackets, which the
/// `quote_name` of the dialect does not do, and a closing bracket inside is doubled.
fn quoted(name: &str, dialect: Dialect) -> String {
    match dialect {
        Dialect::SqlServer => format!("[{}]", name.replace(']', "]]")),
        _ => dialect.quote_name(name),
    }
}

fn quoted_names(names: &[String], dialect: Dialect) -> String {
    names
        .iter()
        .map(|name| quoted(name, dialect))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The schema and the name of the table as the statements write them, with the brackets of
/// SQL Server when the product has them.
fn qualified_table(schema: &str, name: &str, dialect: Dialect) -> String {
    if schema.is_empty() {
        quoted(name, dialect)
    } else {
        format!("{}.{}", quoted(schema, dialect), quoted(name, dialect))
    }
}

/// The column of the draft in the table, by the name it had there.
fn original_column<'a>(original: &'a Table, column: &ColumnDraft) -> Option<&'a Column> {
    let name = column.original_name.as_deref()?;
    original
        .columns
        .iter()
        .find(|existing| existing.name == name)
        .or_else(|| {
            original
                .columns
                .iter()
                .find(|existing| existing.name.eq_ignore_ascii_case(name))
        })
}

/// The checks of the form: a table and its columns are named and typed, no two columns
/// share a name, and a key or an index that the edit adds or changes names itself and its
/// rows. A key or an index the edit leaves as the driver described it is not checked: a
/// partial schema may already hold one the product cannot write.
fn validate(original: &Table, draft: &TableDraft) -> Result<(), String> {
    if draft.name.trim().is_empty() {
        return Err("The name of the table is empty.".to_owned());
    }
    let mut names: HashSet<String> = HashSet::new();
    for column in &draft.columns {
        let name = column.name.trim();
        if name.is_empty() {
            return Err("The name of a column is empty.".to_owned());
        }
        if column.data_type.trim().is_empty() {
            return Err(format!("The type of the column {name} is empty."));
        }
        if !names.insert(name.to_lowercase()) {
            return Err(format!("The table has two columns named {name}."));
        }
    }
    for key in &draft.foreign_keys {
        let unchanged = key.original_name.as_deref().is_some_and(|name| {
            original.foreign_keys.iter().any(|known| {
                known.name == name
                    && key.name.trim() == known.name
                    && key.columns == known.columns
                    && key.target_table == known.referenced_table
                    && key.target_columns == known.referenced_columns
                    && key.on_delete == ReferentialAction::NoAction
                    && key.on_update == ReferentialAction::NoAction
            })
        });
        if unchanged {
            continue;
        }
        if key.name.trim().is_empty() {
            return Err("The name of a foreign key is empty.".to_owned());
        }
        if key.columns.is_empty() {
            return Err(format!(
                "The foreign key {} names no column.",
                key.name.trim()
            ));
        }
        if key.target_table.trim().is_empty() {
            return Err(format!(
                "The foreign key {} names no target table.",
                key.name.trim()
            ));
        }
        if key.target_columns.is_empty() {
            return Err(format!(
                "The foreign key {} names no target column.",
                key.name.trim()
            ));
        }
    }
    for index in &draft.indexes {
        let unchanged = index.original_name.as_deref().is_some_and(|name| {
            original.indexes.iter().any(|known| {
                known.name == name
                    && index.name.trim() == known.name
                    && index.unique == known.unique
                    && index.columns == known.columns
            })
        });
        if unchanged {
            continue;
        }
        if index.name.trim().is_empty() {
            return Err("The name of an index is empty.".to_owned());
        }
        if index.columns.is_empty() {
            return Err(format!("The index {} names no column.", index.name.trim()));
        }
    }
    Ok(())
}

/// The indexes the edit removes, as the table described them, and the ones it adds.
fn diff_indexes(
    original: &Table,
    draft: &TableDraft,
) -> Result<(Vec<Index>, Vec<IndexDraft>), String> {
    let mut dropped: Vec<Index> = Vec::new();
    let mut added: Vec<IndexDraft> = Vec::new();
    for index in &original.indexes {
        let kept = draft.indexes.iter().find(|draft_index| {
            draft_index
                .original_name
                .as_deref()
                .is_some_and(|name| name == index.name)
        });
        let unchanged = kept.is_some_and(|kept| {
            kept.name.trim() == index.name
                && kept.unique == index.unique
                && kept.columns == index.columns
        });
        if !unchanged {
            dropped.push(index.clone());
        }
    }
    for index in &draft.indexes {
        let existed = index
            .original_name
            .as_deref()
            .is_some_and(|name| original.indexes.iter().any(|known| known.name == name));
        let changed = index.original_name.as_deref().is_some_and(|name| {
            original.indexes.iter().any(|known| {
                known.name == name
                    && (index.name.trim() != known.name
                        || index.unique != known.unique
                        || index.columns != known.columns)
            })
        });
        if !existed || changed {
            added.push(index.clone());
        }
    }
    Ok((dropped, added))
}

/// The foreign keys the edit removes, as the table described them, and the ones it adds.
fn diff_foreign_keys(
    original: &Table,
    draft: &TableDraft,
) -> Result<(Vec<ForeignKey>, Vec<ForeignKeyDraft>), String> {
    let mut dropped: Vec<ForeignKey> = Vec::new();
    let mut added: Vec<ForeignKeyDraft> = Vec::new();
    for key in &original.foreign_keys {
        let kept = draft.foreign_keys.iter().find(|draft_key| {
            draft_key
                .original_name
                .as_deref()
                .is_some_and(|name| name == key.name)
        });
        let unchanged = kept.is_some_and(|kept| {
            kept.name.trim() == key.name
                && kept.columns == key.columns
                && kept.target_table == key.referenced_table
                && kept.target_columns == key.referenced_columns
                && kept.on_delete == ReferentialAction::NoAction
                && kept.on_update == ReferentialAction::NoAction
        });
        if !unchanged {
            dropped.push(key.clone());
        }
    }
    for key in &draft.foreign_keys {
        let existed = key
            .original_name
            .as_deref()
            .is_some_and(|name| original.foreign_keys.iter().any(|known| known.name == name));
        let changed = key.original_name.as_deref().is_some_and(|name| {
            original.foreign_keys.iter().any(|known| {
                known.name == name
                    && (key.name.trim() != known.name
                        || key.columns != known.columns
                        || key.target_table != known.referenced_table
                        || key.target_columns != known.referenced_columns
                        || key.on_delete != ReferentialAction::NoAction
                        || key.on_update != ReferentialAction::NoAction)
            })
        });
        if !existed || changed {
            added.push(key.clone());
        }
    }
    Ok((dropped, added))
}

/// The full definition of a column: its name, type, nullability, default and
/// auto-increment, as `ADD COLUMN`, `MODIFY COLUMN` and `CHANGE COLUMN` write it.
fn column_definition(column: &ColumnDraft, dialect: Dialect) -> String {
    let mut definition = format!(
        "{} {}",
        quoted(column.name.trim(), dialect),
        column.data_type.trim()
    );
    if !column.nullable {
        definition.push_str(" NOT NULL");
    }
    let default = column.default_value.trim();
    if !default.is_empty() {
        definition.push_str(&format!(" DEFAULT {default}"));
    }
    if column.auto_increment {
        definition.push_str(match dialect {
            Dialect::MySql | Dialect::MariaDb | Dialect::H2 => " AUTO_INCREMENT",
            Dialect::PostgreSql | Dialect::Oracle => " GENERATED BY DEFAULT AS IDENTITY",
            Dialect::SqlServer => " IDENTITY(1,1)",
            Dialect::Sqlite => "",
        });
    }
    definition
}

/// The statements that bring an existing column to the draft: its rename, its type, its
/// nullability and its default. MySQL and MariaDB change a column with one statement.
fn alter_columns(
    table: &str,
    original: &Column,
    column: &ColumnDraft,
    dialect: Dialect,
) -> Vec<String> {
    let name = column.name.trim();
    let renamed = name != original.name;
    let type_changed = column.data_type.trim() != original.type_name.trim();
    let null_changed = column.nullable != original.nullable;
    let default_set = !column.default_value.trim().is_empty();
    let auto_set = column.auto_increment;
    if !(renamed || type_changed || null_changed || default_set || auto_set) {
        return Vec::new();
    }
    if matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
        if renamed {
            return vec![format!(
                "ALTER TABLE {table} CHANGE COLUMN {} {};",
                quoted(&original.name, dialect),
                column_definition(column, dialect)
            )];
        }
        return vec![format!(
            "ALTER TABLE {table} MODIFY COLUMN {};",
            column_definition(column, dialect)
        )];
    }
    let mut statements = Vec::new();
    if renamed {
        statements.push(format!(
            "ALTER TABLE {table} RENAME COLUMN {} TO {};",
            quoted(&original.name, dialect),
            quoted(name, dialect)
        ));
    }
    let column_name = quoted(name, dialect);
    if type_changed {
        let type_name = column.data_type.trim();
        statements.push(match dialect {
            Dialect::H2 => {
                format!("ALTER TABLE {table} ALTER COLUMN {column_name} SET DATA TYPE {type_name};")
            }
            _ => format!("ALTER TABLE {table} ALTER COLUMN {column_name} TYPE {type_name};"),
        });
    }
    if null_changed {
        let nullability = if column.nullable {
            "DROP NOT NULL"
        } else {
            "SET NOT NULL"
        };
        statements.push(format!(
            "ALTER TABLE {table} ALTER COLUMN {column_name} {nullability};"
        ));
    }
    let default = column.default_value.trim();
    if default_set {
        statements.push(format!(
            "ALTER TABLE {table} ALTER COLUMN {column_name} SET DEFAULT {default};"
        ));
    }
    statements
}

/// The statement that changes the primary key when the columns of the key changed.
fn primary_key_statement(
    original: &Table,
    draft: &TableDraft,
    table: &str,
    dialect: Dialect,
) -> Option<String> {
    let before: Vec<String> = original
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.to_lowercase())
        .collect();
    let after: Vec<String> = draft
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.trim().to_lowercase())
        .collect();
    if after.is_empty() && !before.is_empty() {
        return match dialect {
            Dialect::MySql | Dialect::MariaDb => {
                Some(format!("ALTER TABLE {table} DROP PRIMARY KEY;"))
            }
            _ => None,
        };
    }
    let mut sorted_before = before.clone();
    let mut sorted_after = after.clone();
    sorted_before.sort();
    sorted_after.sort();
    if after.is_empty() || sorted_before == sorted_after {
        return None;
    }
    let columns: Vec<String> = draft
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.trim().to_owned())
        .collect();
    Some(format!(
        "ALTER TABLE {table} ADD PRIMARY KEY ({});",
        quoted_names(&columns, dialect)
    ))
}

/// A `DROP INDEX`. MySQL and SQL Server name the table the index belongs to.
fn drop_index(table: &str, index: &Index, dialect: Dialect) -> String {
    let name = quoted(&index.name, dialect);
    match dialect {
        Dialect::MySql | Dialect::MariaDb | Dialect::SqlServer => {
            format!("DROP INDEX {name} ON {table};")
        }
        _ => format!("DROP INDEX {name};"),
    }
}

/// A `CREATE [UNIQUE] INDEX`.
fn add_index(table: &str, index: &IndexDraft, dialect: Dialect) -> String {
    let unique = if index.unique { "UNIQUE " } else { "" };
    format!(
        "CREATE {unique}INDEX {} ON {table} ({});",
        quoted(index.name.trim(), dialect),
        quoted_names(&index.columns, dialect)
    )
}

/// A `DROP CONSTRAINT`, or `DROP FOREIGN KEY` on MySQL and MariaDB.
fn drop_foreign_key(table: &str, key: &ForeignKey, dialect: Dialect) -> String {
    let name = quoted(&key.name, dialect);
    match dialect {
        Dialect::MySql | Dialect::MariaDb => {
            format!("ALTER TABLE {table} DROP FOREIGN KEY {name};")
        }
        _ => format!("ALTER TABLE {table} DROP CONSTRAINT {name};"),
    }
}

/// An `ADD CONSTRAINT ... FOREIGN KEY ... REFERENCES ...`, with the actions that the user
/// chose. `NO ACTION` is the default of every product and is left out.
fn add_foreign_key(table: &str, key: &ForeignKeyDraft, dialect: Dialect) -> String {
    let target = qualified_table(key.target_schema.trim(), key.target_table.trim(), dialect);
    let mut statement = format!(
        "ALTER TABLE {table} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {target}({})",
        quoted(key.name.trim(), dialect),
        quoted_names(&key.columns, dialect),
        quoted_names(&key.target_columns, dialect)
    );
    if key.on_delete != ReferentialAction::NoAction {
        statement.push_str(&format!(" ON DELETE {}", key.on_delete.as_sql()));
    }
    if key.on_update != ReferentialAction::NoAction {
        statement.push_str(&format!(" ON UPDATE {}", key.on_update.as_sql()));
    }
    statement.push(';');
    statement
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ColumnKind, TableKind};

    fn column(name: &str, type_name: &str, nullable: bool, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: type_name.into(),
            kind: ColumnKind::Other,
            nullable,
            primary_key,
        }
    }

    fn customers() -> Table {
        Table {
            schema: "PUBLIC".into(),
            name: "CUSTOMERS".into(),
            kind: TableKind::Table,
            columns: vec![
                column("ID", "INTEGER", false, true),
                column("NAME", "VARCHAR(40)", false, false),
            ],
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            partial: false,
        }
    }

    fn draft() -> TableDraft {
        TableDraft::from_table(&customers())
    }

    fn statements(original: &Table, draft: &TableDraft, dialect: Dialect) -> Vec<String> {
        diff_table_ddl(original, draft, dialect).expect("the draft is valid")
    }

    #[test]
    fn an_unchanged_table_makes_no_statement() {
        let table = customers();
        let draft = draft();
        for dialect in [
            Dialect::H2,
            Dialect::PostgreSql,
            Dialect::MySql,
            Dialect::MariaDb,
            Dialect::Sqlite,
            Dialect::Oracle,
            Dialect::SqlServer,
        ] {
            assert!(
                statements(&table, &draft, dialect).is_empty(),
                "{dialect:?}"
            );
        }
    }

    #[test]
    fn a_new_column_is_added_with_its_type_and_not_null() {
        let table = customers();
        let mut draft = draft();
        draft.columns.push(ColumnDraft {
            original_name: None,
            name: "PHONE".into(),
            data_type: "VARCHAR(32)".into(),
            nullable: false,
            ..ColumnDraft::default()
        });
        assert_eq!(
            statements(&table, &draft, Dialect::H2),
            vec!["ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD COLUMN \"PHONE\" VARCHAR(32) NOT NULL;"]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec!["ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD COLUMN \"PHONE\" VARCHAR(32) NOT NULL;"]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::MySql),
            vec!["ALTER TABLE `PUBLIC`.`CUSTOMERS` ADD COLUMN `PHONE` VARCHAR(32) NOT NULL;"]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::Sqlite),
            vec!["ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD COLUMN \"PHONE\" VARCHAR(32) NOT NULL;"]
        );
    }

    #[test]
    fn a_removed_column_is_dropped_before_the_new_columns() {
        let table = customers();
        let mut draft = draft();
        draft.columns.retain(|column| column.name == "ID");
        draft.columns.push(ColumnDraft {
            original_name: None,
            name: "EMAIL".into(),
            data_type: "VARCHAR(120)".into(),
            nullable: true,
            ..ColumnDraft::default()
        });
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec![
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" DROP COLUMN \"NAME\";",
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD COLUMN \"EMAIL\" VARCHAR(120);",
            ]
        );
    }

    #[test]
    fn a_renamed_column_is_renamed_for_each_product() {
        let table = customers();
        let mut draft = draft();
        draft.columns[1].name = "FULL_NAME".into();
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec!["ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" RENAME COLUMN \"NAME\" TO \"FULL_NAME\";"]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::H2),
            vec!["ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" RENAME COLUMN \"NAME\" TO \"FULL_NAME\";"]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::MySql),
            vec![
                "ALTER TABLE `PUBLIC`.`CUSTOMERS` CHANGE COLUMN `NAME` `FULL_NAME` \
                 VARCHAR(40) NOT NULL;"
            ]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::Sqlite),
            vec!["ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" RENAME COLUMN \"NAME\" TO \"FULL_NAME\";"]
        );
    }

    #[test]
    fn a_changed_type_and_nullability_alter_the_column() {
        let table = customers();
        let mut draft = draft();
        draft.columns[1].data_type = "VARCHAR(120)".into();
        draft.columns[1].nullable = true;
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec![
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ALTER COLUMN \"NAME\" TYPE VARCHAR(120);",
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ALTER COLUMN \"NAME\" DROP NOT NULL;",
            ]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::H2),
            vec![
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ALTER COLUMN \"NAME\" SET DATA TYPE \
                 VARCHAR(120);",
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ALTER COLUMN \"NAME\" DROP NOT NULL;",
            ]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::MySql),
            vec!["ALTER TABLE `PUBLIC`.`CUSTOMERS` MODIFY COLUMN `NAME` VARCHAR(120);"]
        );
    }

    #[test]
    fn a_default_that_the_user_types_is_set() {
        let table = customers();
        let mut draft = draft();
        draft.columns[1].default_value = "'none'".into();
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec!["ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ALTER COLUMN \"NAME\" SET DEFAULT 'none';"]
        );
    }

    #[test]
    fn a_changed_primary_key_adds_the_new_key() {
        let table = customers();
        let mut draft = draft();
        draft.columns[0].primary_key = false;
        draft.columns[1].primary_key = true;
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec!["ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD PRIMARY KEY (\"NAME\");"]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::MySql),
            vec!["ALTER TABLE `PUBLIC`.`CUSTOMERS` ADD PRIMARY KEY (`NAME`);"]
        );
    }

    #[test]
    fn a_foreign_key_is_added_with_the_actions_of_the_user() {
        let table = customers();
        let mut draft = draft();
        draft.foreign_keys.push(ForeignKeyDraft {
            original_name: None,
            name: "FK_CUSTOMERS_CITY".into(),
            columns: vec!["CITY_ID".into()],
            target_schema: "PUBLIC".into(),
            target_table: "CITIES".into(),
            target_columns: vec!["ID".into()],
            on_delete: ReferentialAction::Cascade,
            on_update: ReferentialAction::Restrict,
        });
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec![
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD CONSTRAINT \"FK_CUSTOMERS_CITY\" \
                 FOREIGN KEY (\"CITY_ID\") REFERENCES \"PUBLIC\".\"CITIES\"(\"ID\") ON DELETE \
                 CASCADE ON UPDATE RESTRICT;"
            ]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::MySql),
            vec![
                "ALTER TABLE `PUBLIC`.`CUSTOMERS` ADD CONSTRAINT `FK_CUSTOMERS_CITY` FOREIGN \
                 KEY (`CITY_ID`) REFERENCES `PUBLIC`.`CITIES`(`ID`) ON DELETE CASCADE ON UPDATE \
                 RESTRICT;"
            ]
        );
    }

    #[test]
    fn a_removed_foreign_key_is_dropped_and_a_new_one_is_added() {
        let mut table = customers();
        table.foreign_keys = vec![ForeignKey {
            name: "FK_CUSTOMERS_CITY".into(),
            columns: vec!["CITY_ID".into()],
            referenced_table: "CITIES".into(),
            referenced_columns: vec!["ID".into()],
        }];
        table
            .columns
            .push(column("CITY_ID", "INTEGER", true, false));
        let mut draft = TableDraft::from_table(&table);
        draft.foreign_keys.clear();
        draft.foreign_keys.push(ForeignKeyDraft {
            original_name: None,
            name: "FK_CUSTOMERS_AREA".into(),
            columns: vec!["CITY_ID".into()],
            target_schema: "PUBLIC".into(),
            target_table: "AREAS".into(),
            target_columns: vec!["ID".into()],
            on_delete: ReferentialAction::SetNull,
            on_update: ReferentialAction::NoAction,
        });
        assert_eq!(
            statements(&table, &draft, Dialect::H2),
            vec![
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" DROP CONSTRAINT \"FK_CUSTOMERS_CITY\";",
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD CONSTRAINT \"FK_CUSTOMERS_AREA\" \
                 FOREIGN KEY (\"CITY_ID\") REFERENCES \"PUBLIC\".\"AREAS\"(\"ID\") ON DELETE SET \
                 NULL;",
            ]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::MySql),
            vec![
                "ALTER TABLE `PUBLIC`.`CUSTOMERS` DROP FOREIGN KEY `FK_CUSTOMERS_CITY`;",
                "ALTER TABLE `PUBLIC`.`CUSTOMERS` ADD CONSTRAINT `FK_CUSTOMERS_AREA` FOREIGN KEY \
                 (`CITY_ID`) REFERENCES `PUBLIC`.`AREAS`(`ID`) ON DELETE SET NULL;",
            ]
        );
    }

    #[test]
    fn a_unique_index_is_created_and_a_removed_one_is_dropped() {
        let mut table = customers();
        table.indexes = vec![Index {
            name: "IX_CUSTOMERS_NAME".into(),
            unique: false,
            columns: vec!["NAME".into()],
        }];
        let mut draft = draft();
        draft.indexes.clear();
        draft.indexes.push(IndexDraft {
            original_name: None,
            name: "UQ_CUSTOMERS_NAME".into(),
            unique: true,
            columns: vec!["NAME".into()],
        });
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec![
                "DROP INDEX \"IX_CUSTOMERS_NAME\";",
                "CREATE UNIQUE INDEX \"UQ_CUSTOMERS_NAME\" ON \"PUBLIC\".\"CUSTOMERS\" (\"NAME\");",
            ]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::MySql),
            vec![
                "DROP INDEX `IX_CUSTOMERS_NAME` ON `PUBLIC`.`CUSTOMERS`;",
                "CREATE UNIQUE INDEX `UQ_CUSTOMERS_NAME` ON `PUBLIC`.`CUSTOMERS` (`NAME`);",
            ]
        );
    }

    #[test]
    fn a_renamed_table_is_renamed_last() {
        let table = customers();
        let mut draft = draft();
        draft.name = "CLIENTS".into();
        draft.columns.push(ColumnDraft {
            original_name: None,
            name: "PHONE".into(),
            data_type: "VARCHAR(32)".into(),
            nullable: true,
            ..ColumnDraft::default()
        });
        assert_eq!(
            statements(&table, &draft, Dialect::PostgreSql),
            vec![
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD COLUMN \"PHONE\" VARCHAR(32);",
                "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" RENAME TO \"CLIENTS\";",
            ]
        );
        assert_eq!(
            statements(&table, &draft, Dialect::MySql),
            vec![
                "ALTER TABLE `PUBLIC`.`CUSTOMERS` ADD COLUMN `PHONE` VARCHAR(32);",
                "RENAME TABLE `PUBLIC`.`CUSTOMERS` TO `PUBLIC`.`CLIENTS`;",
            ]
        );
    }

    #[test]
    fn a_draft_without_a_table_name_or_a_column_name_is_refused() {
        let table = customers();
        let mut unnamed_table = draft();
        unnamed_table.name = "  ".into();
        let error = diff_table_ddl(&table, &unnamed_table, Dialect::H2).unwrap_err();
        assert!(error.contains("table is empty"), "{error}");

        let mut unnamed_column = draft();
        unnamed_column.columns[1].name = String::new();
        let error = diff_table_ddl(&table, &unnamed_column, Dialect::H2).unwrap_err();
        assert!(error.contains("column is empty"), "{error}");

        let mut untyped_column = draft();
        untyped_column.columns[1].data_type = " ".into();
        let error = diff_table_ddl(&table, &untyped_column, Dialect::H2).unwrap_err();
        assert!(error.contains("type of the column"), "{error}");
    }

    #[test]
    fn two_columns_of_one_name_are_refused() {
        let table = customers();
        let mut draft = draft();
        draft.columns[1].name = "id".into();
        let error = diff_table_ddl(&table, &draft, Dialect::H2).unwrap_err();
        assert!(error.contains("two columns named"), "{error}");
    }

    #[test]
    fn an_added_key_or_index_without_its_rows_is_refused() {
        let table = customers();
        let mut draft = draft();
        draft.indexes.push(IndexDraft {
            original_name: None,
            name: "IX_EMPTY".into(),
            unique: false,
            columns: Vec::new(),
        });
        let error = diff_table_ddl(&table, &draft, Dialect::H2).unwrap_err();
        assert!(error.contains("names no column"), "{error}");
    }

    #[test]
    fn a_sql_server_name_is_wrapped_in_brackets() {
        let table = customers();
        let mut draft = draft();
        draft.columns.push(ColumnDraft {
            original_name: None,
            name: "a]b".into(),
            data_type: "INTEGER".into(),
            nullable: true,
            ..ColumnDraft::default()
        });
        assert_eq!(
            statements(&table, &draft, Dialect::SqlServer),
            vec!["ALTER TABLE [PUBLIC].[CUSTOMERS] ADD COLUMN [a]]b] INTEGER;"]
        );
    }

    #[test]
    fn the_referential_actions_have_their_sql() {
        assert_eq!(ReferentialAction::NoAction.as_sql(), "NO ACTION");
        assert_eq!(ReferentialAction::Cascade.as_sql(), "CASCADE");
        assert_eq!(ReferentialAction::SetNull.as_sql(), "SET NULL");
        assert_eq!(ReferentialAction::Restrict.as_sql(), "RESTRICT");
    }

    #[test]
    fn a_draft_begins_with_the_table_the_driver_described() {
        let mut table = customers();
        table.indexes = vec![Index {
            name: "IX_CUSTOMERS_NAME".into(),
            unique: true,
            columns: vec!["NAME".into()],
        }];
        table.foreign_keys = vec![ForeignKey {
            name: "FK_CUSTOMERS_CITY".into(),
            columns: vec!["CITY_ID".into()],
            referenced_table: "CITIES".into(),
            referenced_columns: vec!["ID".into()],
        }];
        let draft = TableDraft::from_table(&table);
        assert_eq!(draft.name, "CUSTOMERS");
        assert_eq!(draft.columns.len(), 2);
        assert_eq!(draft.columns[0].original_name.as_deref(), Some("ID"));
        assert_eq!(
            draft.indexes[0].original_name.as_deref(),
            Some("IX_CUSTOMERS_NAME")
        );
        let key = &draft.foreign_keys[0];
        assert_eq!(key.original_name.as_deref(), Some("FK_CUSTOMERS_CITY"));
        assert_eq!(key.target_schema, "PUBLIC");
        assert_eq!(key.on_delete, ReferentialAction::NoAction);
    }

    #[test]
    fn a_new_table_is_created_with_its_columns_keys_and_indexes() {
        let draft = TableDraft {
            schema: "PUBLIC".into(),
            name: "PETS".into(),
            columns: vec![
                ColumnDraft {
                    name: "ID".into(),
                    data_type: "INTEGER".into(),
                    primary_key: true,
                    ..ColumnDraft::default()
                },
                ColumnDraft {
                    name: "NAME".into(),
                    data_type: "VARCHAR(40)".into(),
                    nullable: false,
                    default_value: "'pet'".into(),
                    ..ColumnDraft::default()
                },
            ],
            foreign_keys: vec![ForeignKeyDraft {
                name: "FK_PETS_OWNER".into(),
                columns: vec!["OWNER_ID".into()],
                target_schema: "PUBLIC".into(),
                target_table: "OWNERS".into(),
                target_columns: vec!["ID".into()],
                on_delete: ReferentialAction::Cascade,
                on_update: ReferentialAction::NoAction,
                ..ForeignKeyDraft::default()
            }],
            indexes: vec![IndexDraft {
                name: "IX_PETS_NAME".into(),
                unique: true,
                columns: vec!["NAME".into()],
                ..IndexDraft::default()
            }],
        };
        assert_eq!(
            create_table_ddl(&draft, Dialect::PostgreSql).expect("the draft is valid"),
            vec![
                "CREATE TABLE \"PUBLIC\".\"PETS\" (\n    \"ID\" INTEGER NOT NULL,\n    \"NAME\" VARCHAR(40) NOT NULL DEFAULT 'pet',\n    CONSTRAINT \"FK_PETS_OWNER\" FOREIGN KEY (\"OWNER_ID\") REFERENCES \"PUBLIC\".\"OWNERS\"(\"ID\") ON DELETE CASCADE,\n    PRIMARY KEY (\"ID\")\n);",
                "CREATE UNIQUE INDEX \"IX_PETS_NAME\" ON \"PUBLIC\".\"PETS\" (\"NAME\");",
            ]
        );
    }

    #[test]
    fn a_new_table_needs_a_name_and_a_column() {
        let mut draft = TableDraft {
            schema: "PUBLIC".into(),
            name: String::new(),
            ..TableDraft::default()
        };
        assert_eq!(
            create_table_ddl(&draft, Dialect::H2).unwrap_err(),
            "The name of the table is empty."
        );
        draft.name = "PETS".into();
        assert_eq!(
            create_table_ddl(&draft, Dialect::H2).unwrap_err(),
            "The table has no columns."
        );
        draft.columns.push(ColumnDraft {
            name: "ID".into(),
            data_type: String::new(),
            ..ColumnDraft::default()
        });
        assert_eq!(
            create_table_ddl(&draft, Dialect::H2).unwrap_err(),
            "The type of the column ID is empty."
        );
    }

    #[test]
    fn the_auto_increment_of_a_new_column_reads_as_its_product_writes_it() {
        let draft = TableDraft {
            schema: "PUBLIC".into(),
            name: "PETS".into(),
            columns: vec![ColumnDraft {
                name: "ID".into(),
                data_type: "INTEGER".into(),
                primary_key: true,
                auto_increment: true,
                ..ColumnDraft::default()
            }],
            ..TableDraft::default()
        };
        assert!(
            create_table_ddl(&draft, Dialect::MySql).unwrap()[0].contains("AUTO_INCREMENT"),
            "MySQL writes AUTO_INCREMENT"
        );
        assert!(
            create_table_ddl(&draft, Dialect::PostgreSql).unwrap()[0]
                .contains("GENERATED BY DEFAULT AS IDENTITY"),
            "PostgreSQL writes an identity"
        );
    }
}
