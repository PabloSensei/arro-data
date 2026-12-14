//! The SQL text of a trigger the New Trigger window builds: the timing and the event of
//! the trigger over a table, with the body or the trigger function it runs.

use crate::data::Dialect;

/// When a trigger runs relative to the statement that fires it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerTiming {
    Before,
    After,
    InsteadOf,
}

impl TriggerTiming {
    /// The keywords of the timing in a `CREATE TRIGGER` statement.
    pub fn as_sql(self) -> &'static str {
        match self {
            TriggerTiming::Before => "BEFORE",
            TriggerTiming::After => "AFTER",
            TriggerTiming::InsteadOf => "INSTEAD OF",
        }
    }
}

/// The statement on the table that fires a trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerEvent {
    Insert,
    Update,
    Delete,
}

impl TriggerEvent {
    /// The keywords of the event in a `CREATE TRIGGER` statement.
    pub fn as_sql(self) -> &'static str {
        match self {
            TriggerEvent::Insert => "INSERT",
            TriggerEvent::Update => "UPDATE",
            TriggerEvent::Delete => "DELETE",
        }
    }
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

/// The schema and the name of the table as the statement writes them; a table without a
/// schema is named alone.
fn qualified_table(schema: &str, table: &str, dialect: Dialect) -> String {
    let schema = schema.trim();
    if schema.is_empty() {
        dialect.quote_name(table)
    } else {
        format!(
            "{}.{}",
            dialect.quote_name(schema),
            dialect.quote_name(table)
        )
    }
}

/// A `CREATE TRIGGER` statement for a table.
///
/// PostgreSQL runs a trigger function, named by `body` with its parentheses, and has no
/// `BEGIN`/`END` body of its own. MySQL, MariaDB and SQLite put the SQL statements of
/// `body` between `BEGIN` and `END`; MySQL and MariaDB have no `INSTEAD OF` triggers.
/// The other products are refused with a message that names the product.
pub fn create_trigger_statement(
    schema: &str,
    table: &str,
    name: &str,
    timing: TriggerTiming,
    event: TriggerEvent,
    body: &str,
    dialect: Dialect,
) -> Result<String, String> {
    if !matches!(
        dialect,
        Dialect::PostgreSql | Dialect::MySql | Dialect::MariaDb | Dialect::Sqlite
    ) {
        return Err(format!(
            "{} does not support creating triggers with SQL.",
            dialect_name(dialect)
        ));
    }
    let name = name.trim();
    if name.is_empty() {
        return Err("The name of the trigger is empty.".to_owned());
    }
    let table = table.trim();
    if table.is_empty() {
        return Err("The name of the table is empty.".to_owned());
    }
    let body = body.trim();
    if body.is_empty() {
        return Err("The body of the trigger is empty.".to_owned());
    }
    if timing == TriggerTiming::InsteadOf && matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
        return Err(format!(
            "{} does not support INSTEAD OF triggers.",
            dialect_name(dialect)
        ));
    }
    let qualified = qualified_table(schema, table, dialect);
    let name = dialect.quote_name(name);
    let timing = timing.as_sql();
    let event = event.as_sql();
    match dialect {
        Dialect::PostgreSql => Ok(format!(
            "CREATE TRIGGER {name} {timing} {event} ON {qualified} FOR EACH ROW EXECUTE FUNCTION {body};"
        )),
        Dialect::MySql | Dialect::MariaDb | Dialect::Sqlite => Ok(format!(
            "CREATE TRIGGER {name} {timing} {event} ON {qualified} FOR EACH ROW BEGIN\n{body}\nEND;"
        )),
        _ => unreachable!("the dialect was checked above"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_postgres_trigger_runs_a_function() {
        assert_eq!(
            create_trigger_statement(
                "PUBLIC",
                "OWNERS",
                "TRG_OWNERS",
                TriggerTiming::Before,
                TriggerEvent::Insert,
                "my_trigger_function()",
                Dialect::PostgreSql,
            )
            .as_deref(),
            Ok(
                "CREATE TRIGGER \"TRG_OWNERS\" BEFORE INSERT ON \"PUBLIC\".\"OWNERS\" \
                 FOR EACH ROW EXECUTE FUNCTION my_trigger_function();"
            )
        );
        assert_eq!(
            create_trigger_statement(
                "PUBLIC",
                "OWNERS",
                "TRG_OWNERS",
                TriggerTiming::InsteadOf,
                TriggerEvent::Update,
                "my_trigger_function()",
                Dialect::PostgreSql,
            )
            .as_deref(),
            Ok(
                "CREATE TRIGGER \"TRG_OWNERS\" INSTEAD OF UPDATE ON \"PUBLIC\".\"OWNERS\" \
                 FOR EACH ROW EXECUTE FUNCTION my_trigger_function();"
            )
        );
    }

    #[test]
    fn a_mysql_trigger_wraps_its_body_in_begin_and_end() {
        for dialect in [Dialect::MySql, Dialect::MariaDb] {
            assert_eq!(
                create_trigger_statement(
                    "PUBLIC",
                    "OWNERS",
                    "TRG_OWNERS",
                    TriggerTiming::After,
                    TriggerEvent::Update,
                    "SET NEW.NAME = UPPER(NEW.NAME);",
                    dialect,
                )
                .as_deref(),
                Ok(
                    "CREATE TRIGGER `TRG_OWNERS` AFTER UPDATE ON `PUBLIC`.`OWNERS` \
                     FOR EACH ROW BEGIN\nSET NEW.NAME = UPPER(NEW.NAME);\nEND;"
                ),
                "{dialect:?}"
            );
        }
    }

    #[test]
    fn a_sqlite_trigger_wraps_its_body_in_begin_and_end() {
        assert_eq!(
            create_trigger_statement(
                "PUBLIC",
                "OWNERS",
                "TRG_OWNERS",
                TriggerTiming::Before,
                TriggerEvent::Delete,
                "INSERT INTO LOG (ID) VALUES (OLD.ID);",
                Dialect::Sqlite,
            )
            .as_deref(),
            Ok(
                "CREATE TRIGGER \"TRG_OWNERS\" BEFORE DELETE ON \"PUBLIC\".\"OWNERS\" \
                 FOR EACH ROW BEGIN\nINSERT INTO LOG (ID) VALUES (OLD.ID);\nEND;"
            )
        );
        // SQLite is given INSTEAD OF triggers: they are valid on a view.
        assert_eq!(
            create_trigger_statement(
                "PUBLIC",
                "OWNERS",
                "TRG_OWNERS",
                TriggerTiming::InsteadOf,
                TriggerEvent::Insert,
                "SELECT 1;",
                Dialect::Sqlite,
            )
            .as_deref(),
            Ok(
                "CREATE TRIGGER \"TRG_OWNERS\" INSTEAD OF INSERT ON \"PUBLIC\".\"OWNERS\" \
                 FOR EACH ROW BEGIN\nSELECT 1;\nEND;"
            )
        );
    }

    #[test]
    fn a_table_without_a_schema_names_the_table_alone() {
        assert_eq!(
            create_trigger_statement(
                "",
                "OWNERS",
                "TRG_OWNERS",
                TriggerTiming::After,
                TriggerEvent::Insert,
                "my_trigger_function()",
                Dialect::PostgreSql,
            )
            .as_deref(),
            Ok("CREATE TRIGGER \"TRG_OWNERS\" AFTER INSERT ON \"OWNERS\" \
                 FOR EACH ROW EXECUTE FUNCTION my_trigger_function();")
        );
    }

    #[test]
    fn empty_fields_are_refused() {
        let error = create_trigger_statement(
            "PUBLIC",
            "OWNERS",
            " ",
            TriggerTiming::Before,
            TriggerEvent::Insert,
            "my_trigger_function()",
            Dialect::PostgreSql,
        )
        .unwrap_err();
        assert!(error.contains("name") && error.contains("empty"), "{error}");

        let error = create_trigger_statement(
            "PUBLIC",
            "",
            "TRG_OWNERS",
            TriggerTiming::Before,
            TriggerEvent::Insert,
            "my_trigger_function()",
            Dialect::PostgreSql,
        )
        .unwrap_err();
        assert!(
            error.contains("table") && error.contains("empty"),
            "{error}"
        );

        let error = create_trigger_statement(
            "PUBLIC",
            "OWNERS",
            "TRG_OWNERS",
            TriggerTiming::Before,
            TriggerEvent::Insert,
            " ",
            Dialect::PostgreSql,
        )
        .unwrap_err();
        assert!(error.contains("body") && error.contains("empty"), "{error}");
    }

    #[test]
    fn mysql_refuses_instead_of_triggers() {
        for dialect in [Dialect::MySql, Dialect::MariaDb] {
            let error = create_trigger_statement(
                "PUBLIC",
                "OWNERS",
                "TRG_OWNERS",
                TriggerTiming::InsteadOf,
                TriggerEvent::Update,
                "SET NEW.NAME = 'x';",
                dialect,
            )
            .unwrap_err();
            assert!(error.contains("INSTEAD OF"), "{dialect:?}: {error}");
        }
    }

    #[test]
    fn an_unsupported_dialect_is_refused() {
        for (dialect, product) in [
            (Dialect::H2, "H2"),
            (Dialect::Oracle, "Oracle"),
            (Dialect::SqlServer, "SQL Server"),
        ] {
            let error = create_trigger_statement(
                "PUBLIC",
                "OWNERS",
                "TRG_OWNERS",
                TriggerTiming::Before,
                TriggerEvent::Insert,
                "body",
                dialect,
            )
            .unwrap_err();
            assert!(
                error.contains(product) && error.contains("does not support"),
                "{dialect:?}: {error}"
            );
        }
    }
}
