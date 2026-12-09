//! The Quick Documentation of an object of a source: what a table, a view or one of their
//! columns, indexes and foreign keys is made of, and the DDL the product would write for it.
//!
//! The documentation reads the model the driver answered and never asks the database: it is
//! the same text whether the source is connected now or the tree still holds the last
//! answer. A name goes through the quoting of the dialect, so the DDL reads the object the
//! tree stands for.

use crate::data::{Dialect, TableRef};
use crate::ddl;
use crate::schema::{ForeignKey, Index, Table, TableKind};

/// The object whose documentation the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickDocTarget {
    /// The whole table or view.
    Table {
        source_name: String,
        database: Option<String>,
        table: Table,
        dialect: Dialect,
    },
    /// One column of the table.
    Column {
        source_name: String,
        database: Option<String>,
        table: Table,
        column_index: usize,
        dialect: Dialect,
    },
    /// One index of the table.
    Index {
        source_name: String,
        database: Option<String>,
        table: Table,
        index: Index,
        dialect: Dialect,
    },
    /// One foreign key of the table.
    ForeignKey {
        source_name: String,
        database: Option<String>,
        table: Table,
        foreign_key: ForeignKey,
        dialect: Dialect,
    },
}

impl QuickDocTarget {
    /// The table the documentation is about.
    pub fn table(&self) -> &Table {
        match self {
            Self::Table { table, .. }
            | Self::Column { table, .. }
            | Self::Index { table, .. }
            | Self::ForeignKey { table, .. } => table,
        }
    }

    /// The dialect the DDL is written in.
    pub fn dialect(&self) -> Dialect {
        match self {
            Self::Table { dialect, .. }
            | Self::Column { dialect, .. }
            | Self::Index { dialect, .. }
            | Self::ForeignKey { dialect, .. } => *dialect,
        }
    }

    /// The name of the source as the window shows it.
    pub fn source_name(&self) -> &str {
        match self {
            Self::Table { source_name, .. }
            | Self::Column { source_name, .. }
            | Self::Index { source_name, .. }
            | Self::ForeignKey { source_name, .. } => source_name,
        }
    }

    /// The database of the source, when it names one.
    pub fn database(&self) -> Option<&str> {
        match self {
            Self::Table { database, .. }
            | Self::Column { database, .. }
            | Self::Index { database, .. }
            | Self::ForeignKey { database, .. } => database.as_deref(),
        }
    }
}

/// The kind of the object the documentation describes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuickDocKind {
    #[default]
    Table,
    View,
    Column,
    Index,
    ForeignKey,
}

impl QuickDocKind {
    /// The label the window writes over the title.
    pub fn label(self) -> &'static str {
        match self {
            Self::Table => "Table",
            Self::View => "View",
            Self::Column => "Column",
            Self::Index => "Index",
            Self::ForeignKey => "Foreign Key",
        }
    }
}

/// One column of the documented table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnDoc {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub primary_key: bool,
    /// The target of a foreign key the column is a part of, as `table(column)`.
    pub reference: Option<String>,
}

/// One index of the documented table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexDoc {
    pub name: String,
    pub unique: bool,
    pub columns: Vec<String>,
}

impl IndexDoc {
    /// The columns of the index as one line.
    pub fn columns_line(&self) -> String {
        self.columns.join(", ")
    }
}

/// One foreign key of the documented table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForeignKeyDoc {
    pub name: String,
    pub columns: Vec<String>,
    /// The schema of the referenced table, when the product names one.
    pub referenced_schema: Option<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
}

impl ForeignKeyDoc {
    /// The key as the window writes it: `A. B -> schema.table(C, D)`.
    pub fn line(&self) -> String {
        let columns = self.columns.join(", ");
        let referenced = match &self.referenced_schema {
            Some(schema) if !schema.is_empty() => {
                format!("{schema}.{}", self.referenced_table)
            }
            _ => self.referenced_table.clone(),
        };
        format!(
            "{columns} -> {referenced}({})",
            self.referenced_columns.join(", ")
        )
    }
}

/// The counts the window writes under the title.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuickDocSummary {
    pub columns: usize,
    pub primary_keys: usize,
    pub indexes: usize,
    pub foreign_keys: usize,
}

impl QuickDocSummary {
    /// The counts as one line, such as `3 columns, 1 primary key, 2 indexes, 1 foreign key`.
    pub fn line(&self) -> String {
        format!(
            "{}, {}, {}, {}",
            count(self.columns, "column", "columns"),
            count(self.primary_keys, "primary key", "primary keys"),
            count(self.indexes, "index", "indexes"),
            count(self.foreign_keys, "foreign key", "foreign keys"),
        )
    }
}

/// The number with its word, in the singular only for one.
fn count(value: usize, one: &str, many: &str) -> String {
    let word = if value == 1 { one } else { many };
    format!("{value} {word}")
}

/// The documentation of one object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuickDoc {
    /// The name of the object: `schema.table`, `schema.table.column`, or the name of the
    /// index or the foreign key.
    pub title: String,
    pub kind: QuickDocKind,
    /// Where the object lives: `source · database · schema`, without the parts a source
    /// does not name.
    pub subtitle: String,
    /// The columns of the table, in the order of the driver.
    pub columns: Vec<ColumnDoc>,
    pub indexes: Vec<IndexDoc>,
    pub foreign_keys: Vec<ForeignKeyDoc>,
    pub summary: QuickDocSummary,
    /// The DDL the product writes for the object.
    pub ddl: String,
    /// The column the documentation focuses on, when the target is a column.
    pub selected_column: Option<usize>,
}

/// The documentation of `target`, built from the model the driver answered.
pub fn build_quick_doc(target: &QuickDocTarget) -> QuickDoc {
    let table = target.table();
    let dialect = target.dialect();
    let qualified = qualified(table, dialect);
    let (kind, title) = match target {
        QuickDocTarget::Table { .. } => (kind_of(table), qualified.clone()),
        QuickDocTarget::Column { column_index, .. } => {
            let column = table
                .columns
                .get(*column_index)
                .map(|column| dialect.quote_name(&column.name))
                .unwrap_or_else(|| "*".to_owned());
            (QuickDocKind::Column, format!("{qualified}.{column}"))
        }
        QuickDocTarget::Index { index, .. } => {
            let title = if index.name.is_empty() {
                format!("{qualified} (index)")
            } else {
                dialect.quote_name(&index.name)
            };
            (QuickDocKind::Index, title)
        }
        QuickDocTarget::ForeignKey { foreign_key, .. } => {
            let title = if foreign_key.name.is_empty() {
                format!("{qualified} (foreign key)")
            } else {
                dialect.quote_name(&foreign_key.name)
            };
            (QuickDocKind::ForeignKey, title)
        }
    };
    let columns = table
        .columns
        .iter()
        .map(|column| ColumnDoc {
            name: column.name.clone(),
            type_name: column.type_name.clone(),
            nullable: column.nullable,
            primary_key: column.primary_key,
            reference: reference_of(table, &column.name),
        })
        .collect::<Vec<_>>();
    let indexes = table
        .indexes
        .iter()
        .map(|index| IndexDoc {
            name: index.name.clone(),
            unique: index.unique,
            columns: index.columns.clone(),
        })
        .collect::<Vec<_>>();
    let foreign_keys = table
        .foreign_keys
        .iter()
        .map(|key| ForeignKeyDoc {
            name: key.name.clone(),
            columns: key.columns.clone(),
            referenced_schema: (!table.schema.is_empty()).then(|| table.schema.clone()),
            referenced_table: key.referenced_table.clone(),
            referenced_columns: key.referenced_columns.clone(),
        })
        .collect::<Vec<_>>();
    let summary = QuickDocSummary {
        columns: columns.len(),
        primary_keys: columns.iter().filter(|column| column.primary_key).count(),
        indexes: indexes.len(),
        foreign_keys: foreign_keys.len(),
    };
    QuickDoc {
        title,
        kind,
        subtitle: subtitle(target),
        columns,
        indexes,
        foreign_keys,
        summary,
        ddl: ddl_for(target),
        selected_column: match target {
            QuickDocTarget::Column { column_index, .. } => Some(*column_index),
            _ => None,
        },
    }
}

/// Whether the table is a table or a view.
fn kind_of(table: &Table) -> QuickDocKind {
    match table.kind {
        TableKind::Table => QuickDocKind::Table,
        TableKind::View => QuickDocKind::View,
    }
}

/// The schema and the name of the table as the statements write them.
fn qualified(table: &Table, dialect: Dialect) -> String {
    TableRef::new(table.schema.clone(), table.name.clone()).qualified(dialect)
}

/// Where the object lives, without the parts the source leaves out.
fn subtitle(target: &QuickDocTarget) -> String {
    let mut parts = vec![target.source_name().to_owned()];
    if let Some(database) = target.database().filter(|name| !name.is_empty()) {
        parts.push(database.to_owned());
    }
    let schema = target.table().schema.trim();
    if !schema.is_empty() {
        parts.push(schema.to_owned());
    }
    parts.join(" · ")
}

/// The first foreign key of the table that names the column, as `table(column)`.
fn reference_of(table: &Table, column: &str) -> Option<String> {
    table.foreign_keys.iter().find_map(|key| {
        let position = key
            .columns
            .iter()
            .position(|name| name.eq_ignore_ascii_case(column))?;
        let referenced = key
            .referenced_columns
            .get(position)
            .or_else(|| key.referenced_columns.first());
        let referenced = match referenced {
            Some(referenced) => format!("{}({referenced})", key.referenced_table),
            None => key.referenced_table.clone(),
        };
        Some(referenced)
    })
}

/// The DDL of the target. A column shows its own definition over the DDL of the whole table,
/// so the reader sees both the column and where it stands.
fn ddl_for(target: &QuickDocTarget) -> String {
    let table = target.table();
    let dialect = target.dialect();
    match target {
        QuickDocTarget::Table { .. } => ddl::table_ddl(table, dialect),
        QuickDocTarget::Column { column_index, .. } => {
            let Some(column) = table.columns.get(*column_index) else {
                return ddl::table_ddl(table, dialect);
            };
            format!(
                "-- {}\n{}",
                column_definition(column, dialect),
                ddl::table_ddl(table, dialect)
            )
        }
        QuickDocTarget::Index { index, .. } => index_ddl(table, index, dialect),
        QuickDocTarget::ForeignKey { foreign_key, .. } => {
            foreign_key_ddl(table, foreign_key, dialect)
        }
    }
}

/// The line of a column as `CREATE TABLE` writes it, without the indent.
fn column_definition(column: &crate::schema::Column, dialect: Dialect) -> String {
    let mut line = format!("{} {}", dialect.quote_name(&column.name), type_name(column));
    if !column.nullable {
        line.push_str(" NOT NULL");
    }
    if column.primary_key {
        line.push_str(" PRIMARY KEY");
    }
    line
}

/// The type of a column, with the name the DDL uses when the driver names none.
fn type_name(column: &crate::schema::Column) -> &str {
    let name = column.type_name.trim();
    if name.is_empty() { "TEXT" } else { name }
}

/// A `CREATE [UNIQUE] INDEX` of one index of the table.
fn index_ddl(table: &Table, index: &Index, dialect: Dialect) -> String {
    let unique = if index.unique { "UNIQUE " } else { "" };
    format!(
        "CREATE {unique}INDEX {} ON {} ({});",
        dialect.quote_name(&index.name),
        qualified(table, dialect),
        quoted_names(&index.columns, dialect)
    )
}

/// An `ALTER TABLE` that adds one foreign key of the table.
fn foreign_key_ddl(table: &Table, key: &ForeignKey, dialect: Dialect) -> String {
    let name = if key.name.is_empty() {
        String::new()
    } else {
        format!("CONSTRAINT {} ", dialect.quote_name(&key.name))
    };
    let referenced =
        TableRef::new(table.schema.clone(), key.referenced_table.clone()).qualified(dialect);
    format!(
        "ALTER TABLE {} ADD {name}FOREIGN KEY ({}) REFERENCES {referenced}({});",
        qualified(table, dialect),
        quoted_names(&key.columns, dialect),
        quoted_names(&key.referenced_columns, dialect),
    )
}

/// The names of the columns as the quoting of the dialect writes them.
fn quoted_names(names: &[String], dialect: Dialect) -> String {
    names
        .iter()
        .map(|name| dialect.quote_name(name))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Column, ColumnKind};

    fn column(name: &str, type_name: &str, nullable: bool, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: type_name.into(),
            kind: ColumnKind::Other,
            nullable,
            primary_key,
        }
    }

    /// `PUBLIC.OWNERS` with a key, a name, a nullable age and a key into `TYPES`.
    fn owners() -> Table {
        Table {
            schema: "PUBLIC".into(),
            name: "OWNERS".into(),
            kind: TableKind::Table,
            columns: vec![
                column("ID", "INTEGER", false, true),
                column("NAME", "VARCHAR(40)", false, false),
                column("AGE", "INTEGER", true, false),
                column("TYPE_ID", "INTEGER", true, false),
            ],
            indexes: vec![Index {
                name: "IX_OWNERS_NAME".into(),
                unique: false,
                columns: vec!["NAME".into()],
            }],
            foreign_keys: vec![ForeignKey {
                name: "FK_OWNERS_TYPE".into(),
                columns: vec!["TYPE_ID".into()],
                referenced_table: "TYPES".into(),
                referenced_columns: vec!["ID".into()],
            }],
            partial: false,
        }
    }

    fn table_target(dialect: Dialect) -> QuickDocTarget {
        QuickDocTarget::Table {
            source_name: "PetClinic".into(),
            database: Some("petclinic".into()),
            table: owners(),
            dialect,
        }
    }

    #[test]
    fn a_table_lists_its_columns_keys_indexes_and_ddl() {
        let doc = build_quick_doc(&table_target(Dialect::H2));
        assert_eq!(doc.title, "\"PUBLIC\".\"OWNERS\"");
        assert_eq!(doc.kind, QuickDocKind::Table);
        assert_eq!(doc.subtitle, "PetClinic · petclinic · PUBLIC");
        assert_eq!(
            doc.summary.line(),
            "4 columns, 1 primary key, 1 index, 1 foreign key"
        );
        assert_eq!(doc.columns.len(), 4);
        assert_eq!(doc.columns[0].name, "ID");
        assert!(doc.columns[0].primary_key);
        assert!(!doc.columns[0].nullable);
        assert_eq!(doc.columns[3].reference.as_deref(), Some("TYPES(ID)"));
        assert!(doc.columns[1].reference.is_none());
        assert_eq!(doc.indexes[0].name, "IX_OWNERS_NAME");
        assert!(!doc.indexes[0].unique);
        assert_eq!(doc.indexes[0].columns_line(), "NAME");
        assert_eq!(doc.foreign_keys[0].name, "FK_OWNERS_TYPE");
        assert_eq!(doc.foreign_keys[0].line(), "TYPE_ID -> PUBLIC.TYPES(ID)");
        assert!(
            doc.ddl.contains("CREATE TABLE \"PUBLIC\".\"OWNERS\""),
            "{}",
            doc.ddl
        );
        assert!(
            doc.ddl
                .contains("FOREIGN KEY (\"TYPE_ID\") REFERENCES \"TYPES\"(\"ID\")"),
            "{}",
            doc.ddl
        );
        assert!(
            doc.ddl
                .contains("CREATE INDEX \"IX_OWNERS_NAME\" ON \"PUBLIC\".\"OWNERS\" (\"NAME\");"),
            "{}",
            doc.ddl
        );
    }

    #[test]
    fn a_view_names_itself_and_keeps_the_table_ddl_of_its_columns() {
        let table = Table {
            kind: TableKind::View,
            ..owners()
        };
        let doc = build_quick_doc(&QuickDocTarget::Table {
            source_name: "PetClinic".into(),
            database: None,
            table,
            dialect: Dialect::PostgreSql,
        });
        assert_eq!(doc.title, "\"PUBLIC\".\"OWNERS\"");
        assert_eq!(doc.kind, QuickDocKind::View);
        assert_eq!(doc.subtitle, "PetClinic · PUBLIC");
        assert!(doc.ddl.starts_with("CREATE TABLE"), "{}", doc.ddl);
    }

    #[test]
    fn a_column_carries_its_definition_over_the_table_ddl() {
        let doc = build_quick_doc(&QuickDocTarget::Column {
            source_name: "PetClinic".into(),
            database: Some("petclinic".into()),
            table: owners(),
            column_index: 1,
            dialect: Dialect::H2,
        });
        assert_eq!(doc.title, "\"PUBLIC\".\"OWNERS\".\"NAME\"");
        assert_eq!(doc.kind, QuickDocKind::Column);
        assert_eq!(doc.selected_column, Some(1));
        assert!(
            doc.ddl.starts_with("-- \"NAME\" VARCHAR(40) NOT NULL"),
            "{}",
            doc.ddl
        );
        assert!(doc.ddl.contains("CREATE TABLE"), "{}", doc.ddl);
        assert!(doc.summary.line().starts_with("4 columns"));
    }

    #[test]
    fn a_column_out_of_range_still_shows_the_table() {
        let doc = build_quick_doc(&QuickDocTarget::Column {
            source_name: "PetClinic".into(),
            database: None,
            table: owners(),
            column_index: 99,
            dialect: Dialect::H2,
        });
        assert_eq!(doc.kind, QuickDocKind::Column);
        assert_eq!(doc.selected_column, Some(99));
        assert_eq!(doc.ddl, ddl::table_ddl(&owners(), Dialect::H2));
    }

    #[test]
    fn an_index_doc_writes_a_create_index_in_each_dialect() {
        for (dialect, expected) in [
            (
                Dialect::PostgreSql,
                "CREATE INDEX \"IX_OWNERS_NAME\" ON \"PUBLIC\".\"OWNERS\" (\"NAME\");",
            ),
            (
                Dialect::MySql,
                "CREATE INDEX `IX_OWNERS_NAME` ON `PUBLIC`.`OWNERS` (`NAME`);",
            ),
            (
                Dialect::H2,
                "CREATE INDEX \"IX_OWNERS_NAME\" ON \"PUBLIC\".\"OWNERS\" (\"NAME\");",
            ),
        ] {
            let table = owners();
            let index = table.indexes[0].clone();
            let doc = build_quick_doc(&QuickDocTarget::Index {
                source_name: "PetClinic".into(),
                database: None,
                table,
                index,
                dialect,
            });
            assert_eq!(doc.kind, QuickDocKind::Index);
            assert_eq!(doc.title, dialect.quote_name("IX_OWNERS_NAME"));
            assert_eq!(doc.ddl, expected, "{dialect:?}");
        }
    }

    #[test]
    fn a_unique_index_says_so() {
        let mut table = owners();
        table.indexes[0].unique = true;
        let index = table.indexes[0].clone();
        let doc = build_quick_doc(&QuickDocTarget::Index {
            source_name: "PetClinic".into(),
            database: None,
            table,
            index,
            dialect: Dialect::H2,
        });
        assert_eq!(
            doc.ddl,
            "CREATE UNIQUE INDEX \"IX_OWNERS_NAME\" ON \"PUBLIC\".\"OWNERS\" (\"NAME\");"
        );
        assert!(doc.indexes[0].unique);
    }

    #[test]
    fn a_foreign_key_doc_writes_an_alter_table_in_each_dialect() {
        for (dialect, expected) in [
            (
                Dialect::PostgreSql,
                "ALTER TABLE \"PUBLIC\".\"OWNERS\" ADD CONSTRAINT \"FK_OWNERS_TYPE\" \
                 FOREIGN KEY (\"TYPE_ID\") REFERENCES \"PUBLIC\".\"TYPES\"(\"ID\");",
            ),
            (
                Dialect::MySql,
                "ALTER TABLE `PUBLIC`.`OWNERS` ADD CONSTRAINT `FK_OWNERS_TYPE` \
                 FOREIGN KEY (`TYPE_ID`) REFERENCES `PUBLIC`.`TYPES`(`ID`);",
            ),
            (
                Dialect::H2,
                "ALTER TABLE \"PUBLIC\".\"OWNERS\" ADD CONSTRAINT \"FK_OWNERS_TYPE\" \
                 FOREIGN KEY (\"TYPE_ID\") REFERENCES \"PUBLIC\".\"TYPES\"(\"ID\");",
            ),
        ] {
            let table = owners();
            let foreign_key = table.foreign_keys[0].clone();
            let doc = build_quick_doc(&QuickDocTarget::ForeignKey {
                source_name: "PetClinic".into(),
                database: None,
                table,
                foreign_key,
                dialect,
            });
            assert_eq!(doc.kind, QuickDocKind::ForeignKey);
            assert_eq!(doc.title, dialect.quote_name("FK_OWNERS_TYPE"));
            assert_eq!(doc.ddl, expected, "{dialect:?}");
        }
    }

    #[test]
    fn a_foreign_key_without_a_name_keeps_the_constraint_off_the_statement() {
        let mut table = owners();
        table.foreign_keys[0].name.clear();
        let foreign_key = table.foreign_keys[0].clone();
        let doc = build_quick_doc(&QuickDocTarget::ForeignKey {
            source_name: "PetClinic".into(),
            database: None,
            table,
            foreign_key,
            dialect: Dialect::H2,
        });
        assert_eq!(doc.title, "\"PUBLIC\".\"OWNERS\" (foreign key)");
        assert!(
            doc.ddl.contains("ADD FOREIGN KEY (\"TYPE_ID\")"),
            "{}",
            doc.ddl
        );
        assert!(!doc.ddl.contains("CONSTRAINT"), "{}", doc.ddl);
    }

    #[test]
    fn the_subtitle_skips_the_parts_the_source_does_not_name() {
        let table = Table {
            schema: String::new(),
            ..owners()
        };
        let doc = build_quick_doc(&QuickDocTarget::Table {
            source_name: "Reports".into(),
            database: None,
            table,
            dialect: Dialect::Sqlite,
        });
        assert_eq!(doc.title, "\"OWNERS\"");
        assert_eq!(doc.subtitle, "Reports");
        assert_eq!(
            doc.summary.line(),
            "4 columns, 1 primary key, 1 index, 1 foreign key"
        );
    }

    #[test]
    fn a_count_of_one_takes_the_singular_word() {
        assert_eq!(
            QuickDocSummary {
                columns: 0,
                primary_keys: 1,
                indexes: 2,
                foreign_keys: 1,
            }
            .line(),
            "0 columns, 1 primary key, 2 indexes, 1 foreign key"
        );
    }
}
