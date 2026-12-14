//! Two tables or two schemas compared: every difference as a line, and the statements that
//! take the target to the source.
//!
//! The compare reads the [`Table`] values the driver answered and never reaches a database.
//! A table that only the source has is created in the target, one that only the target has
//! is dropped, and one that both have is turned into the source by
//! [`crate::modify_table::diff_table_ddl`], so a migration reads like the preview of the
//! Modify Table dialog. Both sides may belong to different products and different schemas,
//! and the dialect of the target decides how its statements are written.

use crate::data::Dialect;
use crate::ddl::{drop_statement, table_ddl};
use crate::modify_table::{TableDraft, diff_table_ddl};
use crate::schema::{Column, ForeignKey, Index, Table, TableKind};

/// What happened to one table between the source and the target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompareKind {
    /// The table is in the source only, so the target needs it created.
    Added,
    /// The table is in the target only, so the target needs it dropped.
    Removed,
    /// The table is on both sides, but its columns, key or indexes differ.
    Modified,
    #[default]
    Identical,
}

impl CompareKind {
    /// The sign the window puts before a table of this kind.
    pub fn sign(self) -> &'static str {
        match self {
            Self::Added => "+",
            Self::Removed => "-",
            Self::Modified => "~",
            Self::Identical => "=",
        }
    }

    /// The word of the summary.
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Removed => "Removed",
            Self::Modified => "Modified",
            Self::Identical => "Identical",
        }
    }

    /// Whether the table needs a statement to migrate.
    pub fn is_difference(self) -> bool {
        self != Self::Identical
    }
}

/// Which side of the compare a line of the details speaks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffMark {
    /// The object is in the source only, and the target needs it.
    Added,
    /// The object is in the target only, and the target needs it removed.
    Removed,
    /// The object is on both sides, and the target has to match the source.
    Modified,
}

impl DiffMark {
    /// The sign the window puts before the line.
    pub fn sign(self) -> &'static str {
        match self {
            Self::Added => "+",
            Self::Removed => "-",
            Self::Modified => "~",
        }
    }
}

/// One difference of a table, such as a new column or a changed type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemDiff {
    pub mark: DiffMark,
    /// The change without its sign, such as `column email VARCHAR(160) NOT NULL`.
    pub text: String,
}

impl ItemDiff {
    /// The line as the window draws it: `+ column email VARCHAR(160) NOT NULL`.
    pub fn line(&self) -> String {
        format!("{} {}", self.mark.sign(), self.text)
    }

    fn added(text: impl Into<String>) -> Self {
        Self {
            mark: DiffMark::Added,
            text: text.into(),
        }
    }

    fn removed(text: impl Into<String>) -> Self {
        Self {
            mark: DiffMark::Removed,
            text: text.into(),
        }
    }

    fn modified(text: impl Into<String>) -> Self {
        Self {
            mark: DiffMark::Modified,
            text: text.into(),
        }
    }
}

/// One table of the compare: what the source has, what the target has, and what the target
/// needs to take the shape of the source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableCompareEntry {
    pub schema: String,
    pub name: String,
    pub kind: CompareKind,
    pub source: Option<Table>,
    pub target: Option<Table>,
    pub details: Vec<ItemDiff>,
    /// The statements that create, drop or alter the table, in the order a product takes.
    pub migration_sql: Vec<String>,
}

impl TableCompareEntry {
    /// The name as the list of tables shows it.
    pub fn title(&self) -> String {
        if self.schema.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.schema, self.name)
        }
    }
}

/// The compare of two schemas, as the dialog shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SchemaCompareResult {
    pub source_label: String,
    pub target_label: String,
    /// The tables, the differences first and the identical ones after them.
    pub entries: Vec<TableCompareEntry>,
    /// Every statement of the migration, table by table.
    pub full_migration_sql: String,
    pub added_count: usize,
    pub removed_count: usize,
    pub modified_count: usize,
    pub identical_count: usize,
}

/// The compare of one table of the source with one of the target. A side the other lacks
/// becomes a `CREATE TABLE` or a `DROP TABLE`; two tables that differ become the statements
/// that turn the target into the source.
pub fn compare_tables(
    source: Option<&Table>,
    target: Option<&Table>,
    dialect: Dialect,
) -> TableCompareEntry {
    match (source, target) {
        (Some(source), Some(target)) => compare_present(source, target, dialect),
        (Some(source), None) => TableCompareEntry {
            schema: source.schema.clone(),
            name: source.name.clone(),
            kind: CompareKind::Added,
            source: Some(source.clone()),
            target: None,
            details: Vec::new(),
            migration_sql: vec![table_ddl(source, dialect)],
        },
        (None, Some(target)) => TableCompareEntry {
            schema: target.schema.clone(),
            name: target.name.clone(),
            kind: CompareKind::Removed,
            source: None,
            target: Some(target.clone()),
            details: Vec::new(),
            migration_sql: vec![drop_statement(target, dialect)],
        },
        (None, None) => TableCompareEntry::default(),
    }
}

/// The compare of two tables that both sides have.
fn compare_present(source: &Table, target: &Table, dialect: Dialect) -> TableCompareEntry {
    let mut details = Vec::new();
    if source.kind != target.kind {
        details.push(ItemDiff::modified(format!(
            "kind: {} -> {}",
            table_kind(target.kind),
            table_kind(source.kind)
        )));
    }
    compare_columns(source, target, &mut details);
    compare_indexes(source, target, &mut details);
    compare_foreign_keys(source, target, &mut details);

    // The draft is the source, so the statements turn the table the target described into
    // it. They run on the target, so they name the schema and the name it has there.
    let mut draft = TableDraft::from_table(source);
    draft.schema = target.schema.clone();
    draft.name = target.name.clone();
    let migration_sql = match diff_table_ddl(target, &draft, dialect) {
        Ok(statements) => statements,
        Err(reason) => {
            details.push(ItemDiff::modified(format!("migration: {reason}")));
            Vec::new()
        }
    };
    let kind = if migration_sql.is_empty() && details.is_empty() {
        CompareKind::Identical
    } else {
        CompareKind::Modified
    };
    TableCompareEntry {
        schema: source.schema.clone(),
        name: source.name.clone(),
        kind,
        source: Some(source.clone()),
        target: Some(target.clone()),
        details,
        migration_sql,
    }
}

/// Every column of the source that the target lacks or describes otherwise, then every
/// column the target has and the source does not.
fn compare_columns(source: &Table, target: &Table, details: &mut Vec<ItemDiff>) {
    for column in &source.columns {
        match target
            .columns
            .iter()
            .find(|known| same_name(&known.name, &column.name))
        {
            Some(before) => describe_column(before, column, details),
            None => details.push(ItemDiff::added(column_line(column))),
        }
    }
    for column in &target.columns {
        if !source
            .columns
            .iter()
            .any(|known| same_name(&known.name, &column.name))
        {
            details.push(ItemDiff::removed(column_line(column)));
        }
    }
}

/// What the target column has to change to read like the source column.
fn describe_column(before: &Column, after: &Column, details: &mut Vec<ItemDiff>) {
    let name = after.name.trim();
    if !same_type(&before.type_name, &after.type_name) {
        details.push(ItemDiff::modified(format!(
            "column {name}: {} -> {}",
            type_text(before),
            type_text(after)
        )));
    }
    if before.nullable != after.nullable {
        details.push(ItemDiff::modified(format!(
            "column {name}: nullability {} -> {}",
            nullability(before.nullable),
            nullability(after.nullable)
        )));
    }
    if before.primary_key != after.primary_key {
        details.push(ItemDiff::modified(format!(
            "column {name}: primary key {}",
            if after.primary_key {
                "added"
            } else {
                "removed"
            }
        )));
    }
}

/// The indexes the source adds or describes otherwise, then the ones only the target has.
fn compare_indexes(source: &Table, target: &Table, details: &mut Vec<ItemDiff>) {
    for index in &source.indexes {
        match target
            .indexes
            .iter()
            .find(|known| same_name(&known.name, &index.name))
        {
            Some(before) => {
                if !same_index(before, index) {
                    details.push(ItemDiff::modified(format!(
                        "index {}: {} -> {}",
                        index.name.trim(),
                        index_body(before),
                        index_body(index)
                    )));
                }
            }
            None => details.push(ItemDiff::added(index_line(index))),
        }
    }
    for index in &target.indexes {
        if !source
            .indexes
            .iter()
            .any(|known| same_name(&known.name, &index.name))
        {
            details.push(ItemDiff::removed(index_line(index)));
        }
    }
}

/// The foreign keys the source adds or describes otherwise, then the ones only the target
/// has.
fn compare_foreign_keys(source: &Table, target: &Table, details: &mut Vec<ItemDiff>) {
    for key in &source.foreign_keys {
        match target
            .foreign_keys
            .iter()
            .find(|known| same_name(&known.name, &key.name))
        {
            Some(before) => {
                if !same_foreign_key(before, key) {
                    details.push(ItemDiff::modified(format!(
                        "foreign key {}: {} -> {}",
                        key.name.trim(),
                        foreign_key_body(before),
                        foreign_key_body(key)
                    )));
                }
            }
            None => details.push(ItemDiff::added(foreign_key_line(key))),
        }
    }
    for key in &target.foreign_keys {
        if !source
            .foreign_keys
            .iter()
            .any(|known| same_name(&known.name, &key.name))
        {
            details.push(ItemDiff::removed(foreign_key_line(key)));
        }
    }
}

/// The compare of two lists of tables: every table of the source against the table of the
/// target of the same schema and name, then the tables only the target has. Both lists are
/// read in the order they come; the entries are sorted after the compare.
pub fn compare_schemas(
    source_label: String,
    source_tables: &[Table],
    target_label: String,
    target_tables: &[Table],
    dialect: Dialect,
) -> SchemaCompareResult {
    compare_schemas_with(
        source_label,
        source_tables,
        target_label,
        target_tables,
        dialect,
        false,
    )
}

/// The same compare with a choice of how the tables are paired. `match_by_name_only` pairs
/// a table of the source with a table of the target by name alone, whatever the schema:
/// `dev.public.orders` then meets `prod.app.orders`, which two schemas of the same shape
/// need.
pub fn compare_schemas_with(
    source_label: String,
    source_tables: &[Table],
    target_label: String,
    target_tables: &[Table],
    dialect: Dialect,
    match_by_name_only: bool,
) -> SchemaCompareResult {
    let mut paired = vec![false; target_tables.len()];
    let mut entries = Vec::with_capacity(source_tables.len() + target_tables.len());
    for source in source_tables {
        let found = target_tables
            .iter()
            .enumerate()
            .find(|(index, target)| {
                !paired[*index] && pairs_with(source, target, match_by_name_only)
            })
            .map(|(index, _)| index);
        match found {
            Some(index) => {
                paired[index] = true;
                entries.push(compare_tables(
                    Some(source),
                    Some(&target_tables[index]),
                    dialect,
                ));
            }
            None => entries.push(compare_tables(Some(source), None, dialect)),
        }
    }
    for (index, target) in target_tables.iter().enumerate() {
        if !paired[index] {
            entries.push(compare_tables(None, Some(target), dialect));
        }
    }
    entries.sort_by_key(sort_key);

    let mut added_count = 0;
    let mut removed_count = 0;
    let mut modified_count = 0;
    let mut identical_count = 0;
    let mut blocks: Vec<String> = Vec::new();
    for entry in &entries {
        match entry.kind {
            CompareKind::Added => added_count += 1,
            CompareKind::Removed => removed_count += 1,
            CompareKind::Modified => modified_count += 1,
            CompareKind::Identical => identical_count += 1,
        }
        if !entry.migration_sql.is_empty() {
            blocks.push(entry.migration_sql.join("\n"));
        }
    }
    SchemaCompareResult {
        source_label,
        target_label,
        entries,
        full_migration_sql: blocks.join("\n\n"),
        added_count,
        removed_count,
        modified_count,
        identical_count,
    }
}

/// Whether the table of the source meets the table of the target, by the schema and the
/// name or, when `by_name_only` is set, by the name alone.
fn pairs_with(source: &Table, target: &Table, by_name_only: bool) -> bool {
    same_name(&source.name, &target.name)
        && (by_name_only || same_name(&source.schema, &target.schema))
}

/// The order of the list: the differences first, then the identical tables, each group by
/// schema and name whatever their case.
fn sort_key(entry: &TableCompareEntry) -> (bool, String, String) {
    (
        !entry.kind.is_difference(),
        entry.schema.to_ascii_lowercase(),
        entry.name.to_ascii_lowercase(),
    )
}

fn same_name(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}

fn same_type(left: &str, right: &str) -> bool {
    let (left, right) = (left.trim(), right.trim());
    left.eq_ignore_ascii_case(right)
}

fn same_index(left: &Index, right: &Index) -> bool {
    left.unique == right.unique
        && left.columns.len() == right.columns.len()
        && left
            .columns
            .iter()
            .zip(&right.columns)
            .all(|(left, right)| same_name(left, right))
}

fn same_foreign_key(left: &ForeignKey, right: &ForeignKey) -> bool {
    same_columns(&left.columns, &right.columns)
        && same_name(&left.referenced_table, &right.referenced_table)
        && same_columns(&left.referenced_columns, &right.referenced_columns)
}

fn same_columns(left: &[String], right: &[String]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| same_name(left, right))
}

fn table_kind(kind: TableKind) -> &'static str {
    match kind {
        TableKind::Table => "TABLE",
        TableKind::View => "VIEW",
    }
}

/// The type of a column as the statements write it: a driver that names none still gets
/// the type the product reads.
fn type_text(column: &Column) -> String {
    let name = column.type_name.trim();
    if name.is_empty() {
        "TEXT".to_owned()
    } else {
        name.to_owned()
    }
}

fn nullability(nullable: bool) -> &'static str {
    if nullable { "NULL" } else { "NOT NULL" }
}

fn column_line(column: &Column) -> String {
    let mut line = format!("column {} {}", column.name.trim(), type_text(column));
    if !column.nullable {
        line.push_str(" NOT NULL");
    }
    if column.primary_key {
        line.push_str(" PRIMARY KEY");
    }
    line
}

fn index_body(index: &Index) -> String {
    let unique = if index.unique { "unique " } else { "" };
    format!("{unique}({})", index.columns.join(", "))
}

fn index_line(index: &Index) -> String {
    let unique = if index.unique { "unique " } else { "" };
    format!(
        "{unique}index {} ({})",
        index.name.trim(),
        index.columns.join(", ")
    )
}

fn foreign_key_body(key: &ForeignKey) -> String {
    format!(
        "({}) -> {}({})",
        key.columns.join(", "),
        key.referenced_table.trim(),
        key.referenced_columns.join(", ")
    )
}

fn foreign_key_line(key: &ForeignKey) -> String {
    format!("foreign key {} {}", key.name.trim(), foreign_key_body(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnKind;

    fn column(name: &str, type_name: &str, nullable: bool, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: type_name.into(),
            kind: ColumnKind::Other,
            nullable,
            primary_key,
        }
    }

    fn table(schema: &str, name: &str, columns: Vec<Column>) -> Table {
        Table {
            schema: schema.into(),
            name: name.into(),
            kind: TableKind::Table,
            columns,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            partial: false,
        }
    }

    /// `PUBLIC.OWNERS` with a key and a name.
    fn owners() -> Table {
        table(
            "PUBLIC",
            "OWNERS",
            vec![
                column("ID", "INTEGER", false, true),
                column("NAME", "VARCHAR(40)", false, false),
            ],
        )
    }

    #[test]
    fn a_table_the_target_lacks_is_created() {
        let source = owners();
        let entry = compare_tables(Some(&source), None, Dialect::H2);
        assert_eq!(entry.kind, CompareKind::Added);
        assert_eq!(entry.schema, "PUBLIC");
        assert_eq!(entry.name, "OWNERS");
        assert_eq!(entry.migration_sql, vec![table_ddl(&source, Dialect::H2)]);
        assert!(entry.migration_sql[0].starts_with("CREATE TABLE \"PUBLIC\".\"OWNERS\""));
        assert!(entry.details.is_empty());
        assert_eq!(entry.target, None);
    }

    #[test]
    fn a_table_the_source_lacks_is_dropped() {
        let target = owners();
        let entry = compare_tables(None, Some(&target), Dialect::PostgreSql);
        assert_eq!(entry.kind, CompareKind::Removed);
        assert_eq!(
            entry.migration_sql,
            vec!["DROP TABLE \"PUBLIC\".\"OWNERS\";"]
        );
        assert_eq!(entry.source, None);
    }

    #[test]
    fn the_same_table_twice_is_identical() {
        let entry = compare_tables(Some(&owners()), Some(&owners()), Dialect::H2);
        assert_eq!(entry.kind, CompareKind::Identical);
        assert!(entry.details.is_empty(), "{:?}", entry.details);
        assert!(entry.migration_sql.is_empty(), "{:?}", entry.migration_sql);
    }

    #[test]
    fn changed_columns_become_lines_and_statements() {
        let target = table(
            "PUBLIC",
            "ORDERS",
            vec![
                column("ID", "INTEGER", false, true),
                column("PRICE", "INTEGER", true, false),
                column("NOTE", "VARCHAR(40)", true, false),
            ],
        );
        let source = table(
            "PUBLIC",
            "ORDERS",
            vec![
                column("ID", "INTEGER", false, true),
                column("PRICE", "DECIMAL(10,2)", false, false),
                column("EMAIL", "VARCHAR(160)", false, false),
            ],
        );
        let entry = compare_tables(Some(&source), Some(&target), Dialect::PostgreSql);
        assert_eq!(entry.kind, CompareKind::Modified);
        let lines: Vec<String> = entry.details.iter().map(ItemDiff::line).collect();
        assert!(
            lines.contains(&"~ column PRICE: INTEGER -> DECIMAL(10,2)".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"~ column PRICE: nullability NULL -> NOT NULL".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"+ column EMAIL VARCHAR(160) NOT NULL".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"- column NOTE VARCHAR(40)".to_owned()),
            "{lines:?}"
        );
        assert!(
            entry
                .migration_sql
                .iter()
                .any(|statement| statement.contains("ALTER COLUMN \"PRICE\" TYPE DECIMAL(10,2)")),
            "{:?}",
            entry.migration_sql
        );
        assert!(
            entry
                .migration_sql
                .iter()
                .any(|statement| statement.contains("ADD COLUMN \"EMAIL\" VARCHAR(160) NOT NULL")),
            "{:?}",
            entry.migration_sql
        );
        assert!(
            entry
                .migration_sql
                .iter()
                .any(|statement| statement.contains("DROP COLUMN \"NOTE\"")),
            "{:?}",
            entry.migration_sql
        );
    }

    #[test]
    fn a_changed_key_is_a_line_of_its_column() {
        let mut source = owners();
        let target = owners();
        source.columns[1].primary_key = true;
        let entry = compare_tables(Some(&source), Some(&target), Dialect::H2);
        let lines: Vec<String> = entry.details.iter().map(ItemDiff::line).collect();
        assert!(
            lines.contains(&"~ column NAME: primary key added".to_owned()),
            "{lines:?}"
        );
        assert!(
            entry
                .migration_sql
                .iter()
                .any(|statement| statement.contains("ADD PRIMARY KEY (\"ID\", \"NAME\")")),
            "{:?}",
            entry.migration_sql
        );
    }

    #[test]
    fn changed_and_removed_indexes_are_lines_and_statements() {
        let mut target = owners();
        target.indexes = vec![
            Index {
                name: "IX_OWNERS_NAME".into(),
                unique: false,
                columns: vec!["NAME".into()],
            },
            Index {
                name: "IX_OWNERS_ID".into(),
                unique: false,
                columns: vec!["ID".into()],
            },
            Index {
                name: "IX_OLD".into(),
                unique: false,
                columns: vec!["ID".into()],
            },
        ];
        let mut source = owners();
        source.indexes = vec![
            Index {
                name: "IX_OWNERS_NAME".into(),
                unique: true,
                columns: vec!["NAME".into()],
            },
            Index {
                name: "IX_OWNERS_ID".into(),
                unique: false,
                columns: vec!["ID".into(), "NAME".into()],
            },
            Index {
                name: "IX_OWNERS_EMAIL".into(),
                unique: false,
                columns: vec!["NAME".into()],
            },
        ];
        let entry = compare_tables(Some(&source), Some(&target), Dialect::MySql);
        let lines: Vec<String> = entry.details.iter().map(ItemDiff::line).collect();
        assert!(
            lines.contains(&"~ index IX_OWNERS_NAME: (NAME) -> unique (NAME)".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"~ index IX_OWNERS_ID: (ID) -> (ID, NAME)".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"+ index IX_OWNERS_EMAIL (NAME)".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"- index IX_OLD (ID)".to_owned()),
            "{lines:?}"
        );
        assert_eq!(entry.kind, CompareKind::Modified);
        assert!(
            entry
                .migration_sql
                .iter()
                .any(|statement| statement.contains("CREATE UNIQUE INDEX `IX_OWNERS_NAME`")),
            "{:?}",
            entry.migration_sql
        );
        assert!(
            entry
                .migration_sql
                .iter()
                .any(|statement| statement.contains("CREATE INDEX `IX_OWNERS_EMAIL`")),
            "{:?}",
            entry.migration_sql
        );
    }

    #[test]
    fn added_and_removed_foreign_keys_are_lines() {
        let target = owners();
        let mut source = owners();
        source
            .columns
            .push(column("TYPE_ID", "INTEGER", true, false));
        source.foreign_keys = vec![ForeignKey {
            name: "FK_OWNERS_TYPE".into(),
            columns: vec!["TYPE_ID".into()],
            referenced_table: "TYPES".into(),
            referenced_columns: vec!["ID".into()],
        }];
        let entry = compare_tables(Some(&source), Some(&target), Dialect::H2);
        let lines: Vec<String> = entry.details.iter().map(ItemDiff::line).collect();
        assert!(
            lines.contains(&"+ foreign key FK_OWNERS_TYPE (TYPE_ID) -> TYPES(ID)".to_owned()),
            "{lines:?}"
        );
        assert!(
            entry
                .migration_sql
                .iter()
                .any(|statement| statement.contains("ADD CONSTRAINT \"FK_OWNERS_TYPE\"")),
            "{:?}",
            entry.migration_sql
        );

        let empty = owners();
        let entry = compare_tables(Some(&empty), Some(&source), Dialect::H2);
        let lines: Vec<String> = entry.details.iter().map(ItemDiff::line).collect();
        assert!(
            lines.contains(&"- foreign key FK_OWNERS_TYPE (TYPE_ID) -> TYPES(ID)".to_owned()),
            "{lines:?}"
        );
    }

    #[test]
    fn a_schema_compare_pairs_the_tables_and_counts_them() {
        let mut source_tables = vec![owners()];
        source_tables.push(table(
            "PUBLIC",
            "CITIES",
            vec![column("ID", "INTEGER", false, true)],
        ));
        let mut changed = owners();
        changed
            .columns
            .push(column("EMAIL", "VARCHAR(160)", true, false));
        let mut target_tables = vec![changed];
        target_tables.push(table(
            "PUBLIC",
            "TYPES",
            vec![column("ID", "INTEGER", false, true)],
        ));
        target_tables.push(table(
            "PUBLIC",
            "CITIES",
            vec![column("ID", "INTEGER", false, true)],
        ));

        let result = compare_schemas(
            "dev".into(),
            &source_tables,
            "prod".into(),
            &target_tables,
            Dialect::PostgreSql,
        );
        assert_eq!(result.source_label, "dev");
        assert_eq!(result.target_label, "prod");
        assert_eq!(result.added_count, 0);
        assert_eq!(result.removed_count, 1);
        assert_eq!(result.modified_count, 1);
        assert_eq!(result.identical_count, 1);
        assert_eq!(result.entries.len(), 3);
        assert_eq!(result.entries[2].kind, CompareKind::Identical);
        assert_eq!(result.entries[0].name, "OWNERS");
        assert_eq!(result.entries[1].name, "TYPES");
        assert!(
            result
                .full_migration_sql
                .contains("ALTER TABLE \"PUBLIC\".\"OWNERS\"")
        );
        assert!(
            result
                .full_migration_sql
                .contains("DROP TABLE \"PUBLIC\".\"TYPES\";")
        );
    }

    #[test]
    fn a_table_of_another_schema_meets_its_namesake_only_by_name() {
        let source = table(
            "PUBLIC",
            "ORDERS",
            vec![column("ID", "INTEGER", false, true)],
        );
        let target = table("APP", "ORDERS", vec![column("ID", "INTEGER", false, true)]);

        let by_schema = compare_schemas(
            "dev.public".into(),
            std::slice::from_ref(&source),
            "prod.app".into(),
            std::slice::from_ref(&target),
            Dialect::PostgreSql,
        );
        assert_eq!(by_schema.added_count, 1);
        assert_eq!(by_schema.removed_count, 1);
        assert_eq!(by_schema.identical_count, 0);

        let by_name = compare_schemas_with(
            "dev.public".into(),
            std::slice::from_ref(&source),
            "prod.app".into(),
            std::slice::from_ref(&target),
            Dialect::PostgreSql,
            true,
        );
        assert_eq!(by_name.added_count, 0);
        assert_eq!(by_name.removed_count, 0);
        assert_eq!(by_name.identical_count, 1);
        assert_eq!(by_name.entries.len(), 1);
        assert_eq!(by_name.entries[0].kind, CompareKind::Identical);
    }

    #[test]
    fn a_migration_of_another_schema_names_the_table_of_the_target() {
        let source = table(
            "PUBLIC",
            "ORDERS",
            vec![column("ID", "INTEGER", false, true)],
        );
        let mut target = table("APP", "ORDERS", vec![column("ID", "INTEGER", false, true)]);
        target
            .columns
            .push(column("NOTE", "VARCHAR(40)", true, false));
        let result = compare_schemas_with(
            "dev.public".into(),
            std::slice::from_ref(&source),
            "prod.app".into(),
            std::slice::from_ref(&target),
            Dialect::PostgreSql,
            true,
        );
        assert_eq!(result.modified_count, 1);
        assert!(
            result
                .full_migration_sql
                .contains("ALTER TABLE \"APP\".\"ORDERS\" DROP COLUMN \"NOTE\";"),
            "{}",
            result.full_migration_sql
        );
        assert!(
            !result.full_migration_sql.contains("\"PUBLIC\".\"ORDERS\""),
            "{}",
            result.full_migration_sql
        );
    }

    #[test]
    fn a_created_table_is_written_in_the_quotes_of_each_product() {
        let source = owners();
        for (dialect, create) in [
            (
                Dialect::H2,
                "CREATE TABLE \"PUBLIC\".\"OWNERS\" (\n    \"ID\" INTEGER NOT NULL,",
            ),
            (
                Dialect::PostgreSql,
                "CREATE TABLE \"PUBLIC\".\"OWNERS\" (\n    \"ID\" INTEGER NOT NULL,",
            ),
            (
                Dialect::MySql,
                "CREATE TABLE `PUBLIC`.`OWNERS` (\n    `ID` INTEGER NOT NULL,",
            ),
        ] {
            let entry = compare_tables(Some(&source), None, dialect);
            assert!(
                entry.migration_sql[0].starts_with(create),
                "{dialect:?}: {}",
                entry.migration_sql[0]
            );
        }
    }

    #[test]
    fn the_marks_and_the_kinds_carry_their_signs() {
        assert_eq!(CompareKind::Added.sign(), "+");
        assert_eq!(CompareKind::Removed.sign(), "-");
        assert_eq!(CompareKind::Modified.sign(), "~");
        assert_eq!(CompareKind::Identical.sign(), "=");
        assert!(CompareKind::Added.is_difference());
        assert!(!CompareKind::Identical.is_difference());
        assert_eq!(ItemDiff::added("column EMAIL").line(), "+ column EMAIL");
        assert_eq!(ItemDiff::removed("index IX").line(), "- index IX");
        assert_eq!(ItemDiff::modified("column A").line(), "~ column A");
        assert_eq!(
            TableCompareEntry {
                schema: "PUBLIC".into(),
                name: "OWNERS".into(),
                ..TableCompareEntry::default()
            }
            .title(),
            "PUBLIC.OWNERS"
        );
    }
}
