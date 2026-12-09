//! The SQL text a table of the tree turns into: its DDL and the templates the user starts a
//! statement from.
//!
//! Every name goes through the quoting of the dialect, so a generated statement reads the
//! same table the driver described. The statements carry no value of the user: a template
//! keeps its placeholders for the console to bind.

use crate::data::{Dialect, TableRef};
use crate::schema::{Column, Index, Table, TableKind};

/// The type the window offers when a driver names none.
const UNKNOWN_TYPE: &str = "TEXT";
/// How many rows a SELECT template reads.
const TEMPLATE_ROWS: usize = 100;

/// The schema and the name of the table as the statements write them.
fn qualified(table: &Table, dialect: Dialect) -> String {
    TableRef::new(table.schema.clone(), table.name.clone()).qualified(dialect)
}

/// The name of the product in a message about a statement it cannot generate.
fn dialect_name(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::H2 => "H2",
        Dialect::PostgreSql => "PostgreSQL",
        Dialect::MySql => "MySQL",
        Dialect::MariaDb => "MariaDB",
        Dialect::Sqlite => "SQLite",
        Dialect::Oracle => "Oracle",
        Dialect::SqlServer => "SQL Server",
    }
}

/// A name in the quotes of the product. SQL Server wraps a name in brackets, which the
/// `quote_name` of the dialect does not do, and a closing bracket inside is doubled.
fn quoted(name: &str, dialect: Dialect) -> String {
    match dialect {
        Dialect::SqlServer => format!("[{}]", name.replace(']', "]]")),
        _ => dialect.quote_name(name),
    }
}

/// A single-quoted literal, with a quote inside doubled.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The name the user typed, which a statement cannot be built from when it is empty.
fn required<'a>(name: &'a str, what: &str) -> Result<&'a str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(format!("The name of the {what} is empty."));
    }
    Ok(name)
}

/// The names of the columns that tell a row apart: the primary key, or the first column of a
/// table that has none, because a template needs a condition to be worth editing.
fn key_columns(table: &Table) -> Vec<usize> {
    let primary: Vec<usize> = table
        .columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column.primary_key)
        .map(|(index, _)| index)
        .collect();
    if primary.is_empty() {
        (!table.columns.is_empty())
            .then_some(0)
            .into_iter()
            .collect()
    } else {
        primary
    }
}

/// The name of an index that repeats the primary key of the table: the key is already a part
/// of the CREATE TABLE and must not become a second index.
fn is_primary_index(table: &Table, index: &Index) -> bool {
    let primary: Vec<&str> = table
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.as_str())
        .collect();
    !primary.is_empty()
        && index.columns.len() == primary.len()
        && index
            .columns
            .iter()
            .all(|name| primary.iter().any(|known| known.eq_ignore_ascii_case(name)))
}

/// The type of a column as the driver named it; a driver that names none still gets a type
/// the product reads.
fn type_name(column: &Column) -> &str {
    let name = column.type_name.trim();
    if name.is_empty() { UNKNOWN_TYPE } else { name }
}

/// A `CREATE TABLE` of the table, with its primary key, its foreign keys and its other
/// indexes. A driver that could not describe the keys leaves them out, and the statement
/// keeps the columns it knows.
pub fn table_ddl(table: &Table, dialect: Dialect) -> String {
    let qualified = qualified(table, dialect);
    let mut lines: Vec<String> = Vec::new();
    for column in &table.columns {
        let mut line = format!(
            "    {} {}",
            dialect.quote_name(&column.name),
            type_name(column)
        );
        if !column.nullable {
            line.push_str(" NOT NULL");
        }
        lines.push(line);
    }
    let primary: Vec<String> = table
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| dialect.quote_name(&column.name))
        .collect();
    if !primary.is_empty() {
        lines.push(format!("    PRIMARY KEY ({})", primary.join(", ")));
    }
    for key in &table.foreign_keys {
        let columns = quoted_names(&key.columns, dialect);
        let referenced = quoted_names(&key.referenced_columns, dialect);
        lines.push(format!(
            "    FOREIGN KEY ({columns}) REFERENCES {}({referenced})",
            dialect.quote_name(&key.referenced_table)
        ));
    }
    let mut text = if lines.is_empty() {
        format!("CREATE TABLE {qualified} ();")
    } else {
        format!("CREATE TABLE {qualified} (\n{}\n);", lines.join(",\n"))
    };
    for index in &table.indexes {
        if index.name.is_empty() || index.columns.is_empty() || is_primary_index(table, index) {
            continue;
        }
        let unique = if index.unique { "UNIQUE " } else { "" };
        text.push_str(&format!(
            "\n\nCREATE {unique}INDEX {} ON {qualified} ({});",
            dialect.quote_name(&index.name),
            quoted_names(&index.columns, dialect)
        ));
    }
    text
}

/// A `SELECT` of the columns of the table with a limited number of rows.
pub fn select_template(table: &Table, dialect: Dialect) -> String {
    let columns: Vec<String> = table
        .columns
        .iter()
        .map(|column| dialect.quote_name(&column.name))
        .collect();
    let list = if columns.is_empty() {
        "*".to_owned()
    } else {
        columns.join(", ")
    };
    format!(
        "SELECT {list}\nFROM {}\nLIMIT {TEMPLATE_ROWS};",
        qualified(table, dialect)
    )
}

/// An `INSERT` of every column with a placeholder for each value.
pub fn insert_template(table: &Table, dialect: Dialect) -> String {
    let qualified = qualified(table, dialect);
    if table.columns.is_empty() {
        return format!("INSERT INTO {qualified} DEFAULT VALUES;");
    }
    let columns = quoted_names(
        &table
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect::<Vec<_>>(),
        dialect,
    );
    let values = vec!["?"; table.columns.len()].join(", ");
    format!("INSERT INTO {qualified} ({columns})\nVALUES ({values});")
}

/// An `UPDATE` of the first column that is not a part of the key, with the key in the
/// `WHERE` clause.
pub fn update_template(table: &Table, dialect: Dialect) -> String {
    let qualified = qualified(table, dialect);
    if table.columns.is_empty() {
        return format!("UPDATE {qualified};");
    }
    let key = key_columns(table);
    let column = (0..table.columns.len())
        .find(|index| !key.contains(index))
        .unwrap_or(0);
    let assignment = format!("{} = ?", dialect.quote_name(&table.columns[column].name));
    format!(
        "UPDATE {qualified}\nSET {assignment}\nWHERE {};",
        condition(table, &key, dialect)
    )
}

/// A `DELETE` of the rows its key names.
pub fn delete_template(table: &Table, dialect: Dialect) -> String {
    let qualified = qualified(table, dialect);
    if table.columns.is_empty() {
        return format!("DELETE FROM {qualified};");
    }
    format!(
        "DELETE FROM {qualified}\nWHERE {};",
        condition(table, &key_columns(table), dialect)
    )
}

/// A `TRUNCATE TABLE`, which SQLite does not have: it removes the rows with a `DELETE`.
pub fn truncate_statement(table: &Table, dialect: Dialect) -> String {
    let qualified = qualified(table, dialect);
    match dialect {
        Dialect::Sqlite => format!("DELETE FROM {qualified};"),
        _ => format!("TRUNCATE TABLE {qualified};"),
    }
}

/// A `DROP VIEW` of a view and a `DROP TABLE` of a table.
pub fn drop_statement(table: &Table, dialect: Dialect) -> String {
    let qualified = qualified(table, dialect);
    match table.kind {
        TableKind::View => format!("DROP VIEW {qualified};"),
        TableKind::Table => format!("DROP TABLE {qualified};"),
    }
}

/// The optional settings of a `CREATE DATABASE`: the owner, encoding and template of a
/// PostgreSQL database, and the character set and collation of a MySQL or MariaDB one. A
/// product that takes none of them ignores the fields it was given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreateDatabaseOptions {
    pub owner: String,
    pub encoding: String,
    pub template: String,
    pub charset: String,
    pub collation: String,
}

/// A `CREATE DATABASE` of the name with the settings a product takes. SQLite keeps a
/// database in a file and has no statement for one.
pub fn create_database_statement_with_options(
    dialect: Dialect,
    name: &str,
    options: &CreateDatabaseOptions,
) -> Result<String, String> {
    let name = required(name, "database")?;
    if dialect == Dialect::Sqlite {
        return Err(
            "SQLite does not support creating a database with SQL: a database is a file."
                .to_owned(),
        );
    }
    let base = format!("CREATE DATABASE {}", quoted(name, dialect));
    let mut settings: Vec<String> = Vec::new();
    match dialect {
        Dialect::PostgreSql => {
            let owner = options.owner.trim();
            if !owner.is_empty() {
                settings.push(format!("OWNER = {}", quoted(owner, dialect)));
            }
            let encoding = options.encoding.trim();
            if !encoding.is_empty() {
                settings.push(format!("ENCODING = {}", literal(encoding)));
            }
            let template = options.template.trim();
            if !template.is_empty() {
                settings.push(format!("TEMPLATE = {}", quoted(template, dialect)));
            }
        }
        Dialect::MySql | Dialect::MariaDb => {
            let charset = options.charset.trim();
            if !charset.is_empty() {
                settings.push(format!("CHARACTER SET {charset}"));
            }
            let collation = options.collation.trim();
            if !collation.is_empty() {
                settings.push(format!("COLLATE {collation}"));
            }
        }
        _ => {}
    }
    if settings.is_empty() {
        return Ok(format!("{base};"));
    }
    let with = if dialect == Dialect::PostgreSql {
        " WITH"
    } else {
        ""
    };
    Ok(format!("{base}{with} {};", settings.join(" ")))
}

/// A `CREATE DATABASE` of the name with no settings, for the products that take none.
pub fn create_database_statement(name: &str, dialect: Dialect) -> Result<String, String> {
    create_database_statement_with_options(dialect, name, &CreateDatabaseOptions::default())
}

/// An `ALTER DATABASE` that renames a database. Only PostgreSQL and SQL Server have one.
pub fn rename_database_statement(old: &str, new: &str, dialect: Dialect) -> Result<String, String> {
    let old = required(old, "database")?;
    let new = required(new, "new database")?;
    match dialect {
        Dialect::PostgreSql => Ok(format!(
            "ALTER DATABASE {} RENAME TO {};",
            quoted(old, dialect),
            quoted(new, dialect)
        )),
        Dialect::SqlServer => Ok(format!(
            "ALTER DATABASE {} MODIFY NAME = {};",
            quoted(old, dialect),
            quoted(new, dialect)
        )),
        _ => Err(format!(
            "{} does not support renaming a database with SQL",
            dialect_name(dialect)
        )),
    }
}

/// A `DROP DATABASE`; PostgreSQL closes the active connections of the database first when
/// `force` is set. SQLite has no statement for a database.
pub fn drop_database_statement(
    name: &str,
    force: bool,
    dialect: Dialect,
) -> Result<String, String> {
    let name = required(name, "database")?;
    if dialect == Dialect::Sqlite {
        return Err(
            "SQLite does not support dropping a database with SQL: a database is a file."
                .to_owned(),
        );
    }
    if force && dialect == Dialect::PostgreSql {
        return Ok(format!(
            "DROP DATABASE {} WITH (FORCE);",
            quoted(name, dialect)
        ));
    }
    Ok(format!("DROP DATABASE {};", quoted(name, dialect)))
}

/// A `CREATE SCHEMA` of the name.
pub fn create_schema_statement(name: &str, dialect: Dialect) -> Result<String, String> {
    let name = required(name, "schema")?;
    Ok(format!("CREATE SCHEMA {};", quoted(name, dialect)))
}

/// An `ALTER SCHEMA` that renames a schema, which PostgreSQL and H2 have.
pub fn rename_schema_statement(old: &str, new: &str, dialect: Dialect) -> Result<String, String> {
    let old = required(old, "schema")?;
    let new = required(new, "new schema")?;
    match dialect {
        Dialect::PostgreSql | Dialect::H2 => Ok(format!(
            "ALTER SCHEMA {} RENAME TO {};",
            quoted(old, dialect),
            quoted(new, dialect)
        )),
        _ => Err(format!(
            "{} does not support renaming a schema with SQL",
            dialect_name(dialect)
        )),
    }
}

/// A `DROP SCHEMA`. A product that has `CASCADE` takes the objects of the schema with it
/// when `cascade` is set; the others drop the schema only.
pub fn drop_schema_statement(
    name: &str,
    cascade: bool,
    dialect: Dialect,
) -> Result<String, String> {
    let name = required(name, "schema")?;
    let cascade = cascade && matches!(dialect, Dialect::PostgreSql | Dialect::H2 | Dialect::Oracle);
    if cascade {
        return Ok(format!("DROP SCHEMA {} CASCADE;", quoted(name, dialect)));
    }
    Ok(format!("DROP SCHEMA {};", quoted(name, dialect)))
}

/// The statement that renames a table or a view. MySQL and MariaDB rename it through
/// `RENAME TABLE`, SQL Server through `sp_rename`, and the others through `ALTER TABLE`.
pub fn rename_table_statement(
    table: &Table,
    new_name: &str,
    dialect: Dialect,
) -> Result<String, String> {
    let new_name = required(new_name, "new table")?;
    let old = qualified(table, dialect);
    match dialect {
        Dialect::MySql | Dialect::MariaDb => Ok(format!(
            "RENAME TABLE {old} TO {};",
            TableRef::new(table.schema.clone(), new_name).qualified(dialect)
        )),
        Dialect::SqlServer => {
            let old = if table.schema.is_empty() {
                table.name.clone()
            } else {
                format!("{}.{}", table.schema, table.name)
            };
            Ok(format!(
                "EXEC sp_rename {}, {};",
                literal(&old),
                literal(new_name)
            ))
        }
        _ => Ok(format!(
            "ALTER TABLE {old} RENAME TO {};",
            quoted(new_name, dialect)
        )),
    }
}

/// The names of the columns as the quoting of the dialect writes them.
fn quoted_names(names: &[String], dialect: Dialect) -> String {
    names
        .iter()
        .map(|name| dialect.quote_name(name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The equality conditions that name one row by its key.
fn condition(table: &Table, key: &[usize], dialect: Dialect) -> String {
    key.iter()
        .filter_map(|index| table.columns.get(*index))
        .map(|column| format!("{} = ?", dialect.quote_name(&column.name)))
        .collect::<Vec<_>>()
        .join(" AND ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ColumnKind, ForeignKey};

    fn column(name: &str, type_name: &str, nullable: bool, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: type_name.into(),
            kind: ColumnKind::Other,
            nullable,
            primary_key,
        }
    }

    /// `PUBLIC.OWNERS` with a key, a name and a nullable age.
    fn owners() -> Table {
        Table {
            schema: "PUBLIC".into(),
            name: "OWNERS".into(),
            kind: TableKind::Table,
            columns: vec![
                column("ID", "INTEGER", false, true),
                column("NAME", "VARCHAR(40)", false, false),
                column("AGE", "INTEGER", true, false),
            ],
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            partial: false,
        }
    }

    fn quoted(dialect: Dialect) -> (&'static str, &'static str) {
        match dialect {
            Dialect::MySql | Dialect::MariaDb => ("`PUBLIC`", "`OWNERS`"),
            _ => ("\"PUBLIC\"", "\"OWNERS\""),
        }
    }

    #[test]
    fn a_create_table_carries_the_columns_the_key_and_its_nullability() {
        let table = owners();
        assert_eq!(
            table_ddl(&table, Dialect::H2),
            "CREATE TABLE \"PUBLIC\".\"OWNERS\" (\n    \"ID\" INTEGER NOT NULL,\n    \
             \"NAME\" VARCHAR(40) NOT NULL,\n    \"AGE\" INTEGER,\n    PRIMARY KEY (\"ID\")\n);"
        );
        assert_eq!(
            table_ddl(&table, Dialect::PostgreSql),
            "CREATE TABLE \"PUBLIC\".\"OWNERS\" (\n    \"ID\" INTEGER NOT NULL,\n    \
             \"NAME\" VARCHAR(40) NOT NULL,\n    \"AGE\" INTEGER,\n    PRIMARY KEY (\"ID\")\n);"
        );
        assert_eq!(
            table_ddl(&table, Dialect::MySql),
            "CREATE TABLE `PUBLIC`.`OWNERS` (\n    `ID` INTEGER NOT NULL,\n    \
             `NAME` VARCHAR(40) NOT NULL,\n    `AGE` INTEGER,\n    PRIMARY KEY (`ID`)\n);"
        );
        assert_eq!(
            table_ddl(&table, Dialect::Sqlite),
            "CREATE TABLE \"PUBLIC\".\"OWNERS\" (\n    \"ID\" INTEGER NOT NULL,\n    \
             \"NAME\" VARCHAR(40) NOT NULL,\n    \"AGE\" INTEGER,\n    PRIMARY KEY (\"ID\")\n);"
        );
    }

    #[test]
    fn a_create_table_adds_the_foreign_keys_and_the_other_indexes() {
        let mut table = owners();
        table.foreign_keys = vec![ForeignKey {
            name: "FK_OWNERS_TYPE".into(),
            columns: vec!["TYPE_ID".into()],
            referenced_table: "TYPES".into(),
            referenced_columns: vec!["ID".into()],
        }];
        table
            .columns
            .push(column("TYPE_ID", "INTEGER", true, false));
        table.indexes = vec![
            Index {
                name: "IX_OWNERS_NAME".into(),
                unique: false,
                columns: vec!["NAME".into()],
            },
            Index {
                name: "UQ_OWNERS_NAME".into(),
                unique: true,
                columns: vec!["NAME".into(), "AGE".into()],
            },
            // The index of the primary key is the PRIMARY KEY line, not a second index.
            Index {
                name: "PRIMARY_KEY_OWNERS".into(),
                unique: true,
                columns: vec!["ID".into()],
            },
        ];

        let ddl = table_ddl(&table, Dialect::PostgreSql);
        assert!(
            ddl.contains("    FOREIGN KEY (\"TYPE_ID\") REFERENCES \"TYPES\"(\"ID\")"),
            "{ddl}"
        );
        assert!(
            ddl.contains("CREATE INDEX \"IX_OWNERS_NAME\" ON \"PUBLIC\".\"OWNERS\" (\"NAME\");"),
            "{ddl}"
        );
        assert!(
            ddl.contains(
                "CREATE UNIQUE INDEX \"UQ_OWNERS_NAME\" ON \"PUBLIC\".\"OWNERS\" \
                 (\"NAME\", \"AGE\");"
            ),
            "{ddl}"
        );
        assert!(!ddl.contains("PRIMARY_KEY_OWNERS"), "{ddl}");
    }

    #[test]
    fn a_create_table_of_a_product_with_quotes_of_its_own_quotes_the_index() {
        let mut table = owners();
        table.indexes = vec![Index {
            name: "IX_AGE".into(),
            unique: false,
            columns: vec!["AGE".into()],
        }];
        let ddl = table_ddl(&table, Dialect::MySql);
        assert!(
            ddl.contains("CREATE INDEX `IX_AGE` ON `PUBLIC`.`OWNERS` (`AGE`);"),
            "{ddl}"
        );
    }

    #[test]
    fn a_select_lists_the_columns_and_limits_the_rows() {
        let table = owners();
        for dialect in [
            Dialect::H2,
            Dialect::PostgreSql,
            Dialect::MySql,
            Dialect::Sqlite,
        ] {
            let (schema, name) = quoted(dialect);
            let (quote, close) = match dialect {
                Dialect::MySql | Dialect::MariaDb => ("`", "`"),
                _ => ("\"", "\""),
            };
            assert_eq!(
                select_template(&table, dialect),
                format!(
                    "SELECT {quote}ID{close}, {quote}NAME{close}, {quote}AGE{close}\nFROM \
                     {schema}.{name}\nLIMIT 100;"
                ),
                "{dialect:?}"
            );
        }
    }

    #[test]
    fn a_select_of_a_table_without_columns_takes_every_column() {
        let table = Table {
            columns: Vec::new(),
            ..owners()
        };
        assert_eq!(
            select_template(&table, Dialect::H2),
            "SELECT *\nFROM \"PUBLIC\".\"OWNERS\"\nLIMIT 100;"
        );
    }

    #[test]
    fn an_insert_has_a_placeholder_for_every_column() {
        let table = owners();
        assert_eq!(
            insert_template(&table, Dialect::H2),
            "INSERT INTO \"PUBLIC\".\"OWNERS\" (\"ID\", \"NAME\", \"AGE\")\nVALUES (?, ?, ?);"
        );
        assert_eq!(
            insert_template(&table, Dialect::MySql),
            "INSERT INTO `PUBLIC`.`OWNERS` (`ID`, `NAME`, `AGE`)\nVALUES (?, ?, ?);"
        );
    }

    #[test]
    fn an_update_sets_a_column_that_is_not_the_key_and_names_the_key() {
        let table = owners();
        assert_eq!(
            update_template(&table, Dialect::H2),
            "UPDATE \"PUBLIC\".\"OWNERS\"\nSET \"NAME\" = ?\nWHERE \"ID\" = ?;"
        );
        assert_eq!(
            update_template(&table, Dialect::PostgreSql),
            "UPDATE \"PUBLIC\".\"OWNERS\"\nSET \"NAME\" = ?\nWHERE \"ID\" = ?;"
        );
        assert_eq!(
            update_template(&table, Dialect::MySql),
            "UPDATE `PUBLIC`.`OWNERS`\nSET `NAME` = ?\nWHERE `ID` = ?;"
        );
    }

    #[test]
    fn an_update_and_a_delete_name_every_column_of_a_composite_key() {
        let mut table = owners();
        table.columns[2].primary_key = true;
        assert_eq!(
            update_template(&table, Dialect::Sqlite),
            "UPDATE \"PUBLIC\".\"OWNERS\"\nSET \"NAME\" = ?\nWHERE \"ID\" = ? AND \"AGE\" = ?;"
        );
        assert_eq!(
            delete_template(&table, Dialect::Sqlite),
            "DELETE FROM \"PUBLIC\".\"OWNERS\"\nWHERE \"ID\" = ? AND \"AGE\" = ?;"
        );
    }

    #[test]
    fn a_table_without_a_key_leaves_the_first_column_in_the_condition() {
        let mut table = owners();
        for column in &mut table.columns {
            column.primary_key = false;
        }
        assert_eq!(
            delete_template(&table, Dialect::H2),
            "DELETE FROM \"PUBLIC\".\"OWNERS\"\nWHERE \"ID\" = ?;"
        );
    }

    #[test]
    fn a_truncate_is_a_delete_on_sqlite() {
        let table = owners();
        assert_eq!(
            truncate_statement(&table, Dialect::H2),
            "TRUNCATE TABLE \"PUBLIC\".\"OWNERS\";"
        );
        assert_eq!(
            truncate_statement(&table, Dialect::PostgreSql),
            "TRUNCATE TABLE \"PUBLIC\".\"OWNERS\";"
        );
        assert_eq!(
            truncate_statement(&table, Dialect::MySql),
            "TRUNCATE TABLE `PUBLIC`.`OWNERS`;"
        );
        assert_eq!(
            truncate_statement(&table, Dialect::Sqlite),
            "DELETE FROM \"PUBLIC\".\"OWNERS\";"
        );
    }

    #[test]
    fn a_drop_names_a_table_or_a_view() {
        let table = owners();
        assert_eq!(
            drop_statement(&table, Dialect::H2),
            "DROP TABLE \"PUBLIC\".\"OWNERS\";"
        );
        assert_eq!(
            drop_statement(&table, Dialect::MySql),
            "DROP TABLE `PUBLIC`.`OWNERS`;"
        );
        let view = Table {
            kind: TableKind::View,
            ..owners()
        };
        assert_eq!(
            drop_statement(&view, Dialect::PostgreSql),
            "DROP VIEW \"PUBLIC\".\"OWNERS\";"
        );
        assert_eq!(
            drop_statement(&view, Dialect::Sqlite),
            "DROP VIEW \"PUBLIC\".\"OWNERS\";"
        );
    }

    #[test]
    fn a_table_without_a_schema_names_the_table_alone() {
        let table = Table {
            schema: String::new(),
            ..owners()
        };
        assert_eq!(
            drop_statement(&table, Dialect::H2),
            "DROP TABLE \"OWNERS\";"
        );
        assert_eq!(
            delete_template(&table, Dialect::H2),
            "DELETE FROM \"OWNERS\"\nWHERE \"ID\" = ?;"
        );
    }

    #[test]
    fn a_create_database_quotes_the_name_and_sqlite_has_no_statement() {
        for dialect in [Dialect::H2, Dialect::PostgreSql, Dialect::Oracle] {
            assert_eq!(
                create_database_statement("OWNERS", dialect).as_deref(),
                Ok("CREATE DATABASE \"OWNERS\";"),
                "{dialect:?}"
            );
        }
        for dialect in [Dialect::MySql, Dialect::MariaDb] {
            assert_eq!(
                create_database_statement("OWNERS", dialect).as_deref(),
                Ok("CREATE DATABASE `OWNERS`;"),
                "{dialect:?}"
            );
        }
        assert_eq!(
            create_database_statement("OWNERS", Dialect::SqlServer).as_deref(),
            Ok("CREATE DATABASE [OWNERS];")
        );
        assert_eq!(
            create_database_statement("a]b", Dialect::SqlServer).as_deref(),
            Ok("CREATE DATABASE [a]]b];")
        );
        let error = create_database_statement("OWNERS", Dialect::Sqlite).unwrap_err();
        assert!(error.contains("SQLite"), "{error}");
        let error = create_database_statement("  ", Dialect::H2).unwrap_err();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn a_create_database_takes_the_settings_of_its_product() {
        let postgres = CreateDatabaseOptions {
            owner: "admin".into(),
            encoding: "UTF8".into(),
            template: "template0".into(),
            ..CreateDatabaseOptions::default()
        };
        assert_eq!(
            create_database_statement_with_options(Dialect::PostgreSql, "OWNERS", &postgres)
                .as_deref(),
            Ok(
                r#"CREATE DATABASE "OWNERS" WITH OWNER = "admin" ENCODING = 'UTF8' TEMPLATE = "template0";"#
            )
        );
        let owner_only = CreateDatabaseOptions {
            owner: "admin".into(),
            ..CreateDatabaseOptions::default()
        };
        assert_eq!(
            create_database_statement_with_options(Dialect::PostgreSql, "OWNERS", &owner_only)
                .as_deref(),
            Ok(r#"CREATE DATABASE "OWNERS" WITH OWNER = "admin";"#)
        );
        let mysql = CreateDatabaseOptions {
            charset: "utf8mb4".into(),
            collation: "utf8mb4_bin".into(),
            ..CreateDatabaseOptions::default()
        };
        assert_eq!(
            create_database_statement_with_options(Dialect::MySql, "OWNERS", &mysql).as_deref(),
            Ok("CREATE DATABASE `OWNERS` CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;")
        );
        assert_eq!(
            create_database_statement_with_options(Dialect::MariaDb, "OWNERS", &mysql).as_deref(),
            Ok("CREATE DATABASE `OWNERS` CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;")
        );
        // A product without the settings keeps the statement it had.
        assert_eq!(
            create_database_statement_with_options(Dialect::H2, "OWNERS", &postgres).as_deref(),
            Ok("CREATE DATABASE \"OWNERS\";")
        );
        // An empty field does not reach the statement.
        let empty = CreateDatabaseOptions {
            owner: "  ".into(),
            encoding: String::new(),
            template: " ".into(),
            charset: " ".into(),
            collation: String::new(),
        };
        assert_eq!(
            create_database_statement_with_options(Dialect::PostgreSql, "OWNERS", &empty)
                .as_deref(),
            Ok("CREATE DATABASE \"OWNERS\";")
        );
        let error = create_database_statement_with_options(
            Dialect::PostgreSql,
            " ",
            &CreateDatabaseOptions::default(),
        )
        .unwrap_err();
        assert!(error.contains("empty"), "{error}");
        let error = create_database_statement_with_options(
            Dialect::Sqlite,
            "OWNERS",
            &CreateDatabaseOptions::default(),
        )
        .unwrap_err();
        assert!(error.contains("SQLite"), "{error}");
    }

    #[test]
    fn a_rename_database_is_a_postgres_or_a_sql_server_statement() {
        assert_eq!(
            rename_database_statement("OWNERS", "NEIGHBOURS", Dialect::PostgreSql).as_deref(),
            Ok("ALTER DATABASE \"OWNERS\" RENAME TO \"NEIGHBOURS\";")
        );
        assert_eq!(
            rename_database_statement("OWNERS", "NEIGHBOURS", Dialect::SqlServer).as_deref(),
            Ok("ALTER DATABASE [OWNERS] MODIFY NAME = [NEIGHBOURS];")
        );
        for dialect in [
            Dialect::H2,
            Dialect::MySql,
            Dialect::MariaDb,
            Dialect::Sqlite,
            Dialect::Oracle,
        ] {
            let error = rename_database_statement("OWNERS", "NEIGHBOURS", dialect).unwrap_err();
            assert!(
                error.contains("does not support renaming a database"),
                "{dialect:?}: {error}"
            );
        }
        let error = rename_database_statement("OWNERS", "", Dialect::PostgreSql).unwrap_err();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn a_drop_database_takes_force_on_postgres_and_no_statement_on_sqlite() {
        assert_eq!(
            drop_database_statement("OWNERS", false, Dialect::PostgreSql).as_deref(),
            Ok("DROP DATABASE \"OWNERS\";")
        );
        assert_eq!(
            drop_database_statement("OWNERS", true, Dialect::PostgreSql).as_deref(),
            Ok("DROP DATABASE \"OWNERS\" WITH (FORCE);")
        );
        assert_eq!(
            drop_database_statement("OWNERS", false, Dialect::MySql).as_deref(),
            Ok("DROP DATABASE `OWNERS`;")
        );
        assert_eq!(
            drop_database_statement("OWNERS", true, Dialect::MySql).as_deref(),
            Ok("DROP DATABASE `OWNERS`;"),
            "only PostgreSQL takes Force"
        );
        assert_eq!(
            drop_database_statement("OWNERS", false, Dialect::SqlServer).as_deref(),
            Ok("DROP DATABASE [OWNERS];")
        );
        let error = drop_database_statement("OWNERS", false, Dialect::Sqlite).unwrap_err();
        assert!(error.contains("SQLite"), "{error}");
        let error = drop_database_statement("", false, Dialect::PostgreSql).unwrap_err();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn a_create_schema_quotes_the_name_for_every_product() {
        for dialect in [
            Dialect::H2,
            Dialect::PostgreSql,
            Dialect::Sqlite,
            Dialect::Oracle,
        ] {
            assert_eq!(
                create_schema_statement("APP", dialect).as_deref(),
                Ok("CREATE SCHEMA \"APP\";"),
                "{dialect:?}"
            );
        }
        assert_eq!(
            create_schema_statement("APP", Dialect::MySql).as_deref(),
            Ok("CREATE SCHEMA `APP`;")
        );
        assert_eq!(
            create_schema_statement("APP", Dialect::SqlServer).as_deref(),
            Ok("CREATE SCHEMA [APP];")
        );
        let error = create_schema_statement(" ", Dialect::H2).unwrap_err();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn a_rename_schema_is_a_postgres_or_an_h2_statement() {
        for dialect in [Dialect::PostgreSql, Dialect::H2] {
            assert_eq!(
                rename_schema_statement("PUBLIC", "APP", dialect).as_deref(),
                Ok("ALTER SCHEMA \"PUBLIC\" RENAME TO \"APP\";"),
                "{dialect:?}"
            );
        }
        for dialect in [
            Dialect::MySql,
            Dialect::MariaDb,
            Dialect::Sqlite,
            Dialect::Oracle,
            Dialect::SqlServer,
        ] {
            let error = rename_schema_statement("PUBLIC", "APP", dialect).unwrap_err();
            assert!(
                error.contains("does not support renaming a schema"),
                "{dialect:?}: {error}"
            );
        }
        let error = rename_schema_statement("PUBLIC", " ", Dialect::H2).unwrap_err();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn a_drop_schema_takes_cascade_where_the_product_has_it() {
        for dialect in [Dialect::PostgreSql, Dialect::H2, Dialect::Oracle] {
            assert_eq!(
                drop_schema_statement("APP", true, dialect).as_deref(),
                Ok("DROP SCHEMA \"APP\" CASCADE;"),
                "{dialect:?}"
            );
            assert_eq!(
                drop_schema_statement("APP", false, dialect).as_deref(),
                Ok("DROP SCHEMA \"APP\";"),
                "{dialect:?}"
            );
        }
        assert_eq!(
            drop_schema_statement("APP", true, Dialect::MySql).as_deref(),
            Ok("DROP SCHEMA `APP`;"),
            "MySQL drops the schema only"
        );
        assert_eq!(
            drop_schema_statement("APP", true, Dialect::SqlServer).as_deref(),
            Ok("DROP SCHEMA [APP];")
        );
        let error = drop_schema_statement("", true, Dialect::H2).unwrap_err();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn a_rename_table_follows_the_product() {
        let table = owners();
        assert_eq!(
            rename_table_statement(&table, "NEIGHBOURS", Dialect::MySql).as_deref(),
            Ok("RENAME TABLE `PUBLIC`.`OWNERS` TO `PUBLIC`.`NEIGHBOURS`;")
        );
        assert_eq!(
            rename_table_statement(&table, "NEIGHBOURS", Dialect::MariaDb).as_deref(),
            Ok("RENAME TABLE `PUBLIC`.`OWNERS` TO `PUBLIC`.`NEIGHBOURS`;")
        );
        assert_eq!(
            rename_table_statement(&table, "NEIGHBOURS", Dialect::SqlServer).as_deref(),
            Ok("EXEC sp_rename 'PUBLIC.OWNERS', 'NEIGHBOURS';")
        );
        for dialect in [
            Dialect::H2,
            Dialect::PostgreSql,
            Dialect::Sqlite,
            Dialect::Oracle,
        ] {
            assert_eq!(
                rename_table_statement(&table, "NEIGHBOURS", dialect).as_deref(),
                Ok("ALTER TABLE \"PUBLIC\".\"OWNERS\" RENAME TO \"NEIGHBOURS\";"),
                "{dialect:?}"
            );
        }
        let bare = Table {
            schema: String::new(),
            ..owners()
        };
        assert_eq!(
            rename_table_statement(&bare, "NEIGHBOURS", Dialect::SqlServer).as_deref(),
            Ok("EXEC sp_rename 'OWNERS', 'NEIGHBOURS';")
        );
        assert_eq!(
            rename_table_statement(&bare, "NEIGHBOURS", Dialect::MySql).as_deref(),
            Ok("RENAME TABLE `OWNERS` TO `NEIGHBOURS`;")
        );
        let error = rename_table_statement(&table, "", Dialect::PostgreSql).unwrap_err();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn a_sql_server_name_with_quotes_is_escaped_in_a_rename() {
        let table = Table {
            schema: "PUBLIC".into(),
            name: "O'W".into(),
            ..owners()
        };
        assert_eq!(
            rename_table_statement(&table, "N'W", Dialect::SqlServer).as_deref(),
            Ok("EXEC sp_rename 'PUBLIC.O''W', 'N''W';")
        );
    }
}
