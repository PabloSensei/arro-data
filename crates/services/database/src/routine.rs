//! The SQL text the New Function and New Procedure windows build: a function or a
//! procedure of a schema, with its parameters, return type, language and body.
//!
//! Every name goes through the quoting of the dialect, so a generated statement reads the
//! same object the driver described. Products that have no statement for a routine say so
//! in the error the window shows in place of the preview.

use crate::data::Dialect;

/// Which routine the window builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutineKind {
    Function,
    Procedure,
}

impl RoutineKind {
    /// The word the messages and the window use for the routine.
    fn noun(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Procedure => "procedure",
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

/// Whether the text is a plain identifier: a letter or an underscore, then letters, digits,
/// underscores or dollar signs.
fn is_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_')
        && characters.all(|character| character.is_alphanumeric() || matches!(character, '_' | '$'))
}

/// The name the user typed, trimmed and checked as an identifier.
fn checked_name<'a>(name: &'a str, what: &str) -> Result<&'a str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(format!("The name of the {what} is empty."));
    }
    if !is_identifier(name) {
        return Err(format!(
            "The name of the {what} is not a valid identifier: {name}."
        ));
    }
    Ok(name)
}

/// The statement that creates a function or a procedure:
/// PostgreSQL builds `CREATE OR REPLACE FUNCTION … RETURNS … LANGUAGE … AS $$ … $$;` or
/// `CREATE OR REPLACE PROCEDURE … LANGUAGE … AS $$ … $$;`, and MySQL and MariaDB wrap the
/// body in `BEGIN … END`. The other products have no statement here and return an error.
#[allow(clippy::too_many_arguments)]
pub fn create_routine_statement(
    kind: RoutineKind,
    schema: &str,
    name: &str,
    parameters: &str,
    returns: &str,
    language: &str,
    body: &str,
    dialect: Dialect,
) -> Result<String, String> {
    if !matches!(
        dialect,
        Dialect::PostgreSql | Dialect::MySql | Dialect::MariaDb
    ) {
        return Err(format!(
            "{} does not support creating a {} with SQL.",
            dialect_name(dialect),
            kind.noun()
        ));
    }
    let noun = kind.noun();
    let name = checked_name(name, noun)?;
    let schema = schema.trim();
    if !schema.is_empty() && !is_identifier(schema) {
        return Err(format!(
            "The name of the schema is not a valid identifier: {schema}."
        ));
    }
    let parameters = parameters.trim();
    let parameters = if parameters.is_empty() {
        "()".to_owned()
    } else {
        format!("({parameters})")
    };
    let returns = returns.trim();
    if kind == RoutineKind::Function && returns.is_empty() {
        return Err(format!("The return type of the {noun} is empty."));
    }
    let language = language.trim();
    if dialect == Dialect::PostgreSql && language.is_empty() {
        return Err(format!("The language of the {noun} is empty."));
    }
    let body = body.trim();
    if body.is_empty() {
        return Err(format!("The body of the {noun} is empty."));
    }
    let qualified = if schema.is_empty() {
        dialect.quote_name(name)
    } else {
        format!(
            "{}.{}",
            dialect.quote_name(schema),
            dialect.quote_name(name)
        )
    };
    match (dialect, kind) {
        (Dialect::PostgreSql, RoutineKind::Function) => Ok(format!(
            "CREATE OR REPLACE FUNCTION {qualified}{parameters} RETURNS {returns} LANGUAGE {language} AS $$\n{body}\n$$;"
        )),
        (Dialect::PostgreSql, RoutineKind::Procedure) => Ok(format!(
            "CREATE OR REPLACE PROCEDURE {qualified}{parameters} LANGUAGE {language} AS $$\n{body}\n$$;"
        )),
        (Dialect::MySql | Dialect::MariaDb, RoutineKind::Function) => Ok(format!(
            "CREATE FUNCTION {qualified}{parameters} RETURNS {returns}\nBEGIN\n{body}\nEND;"
        )),
        (Dialect::MySql | Dialect::MariaDb, RoutineKind::Procedure) => Ok(format!(
            "CREATE PROCEDURE {qualified}{parameters}\nBEGIN\n{body}\nEND;"
        )),
        _ => unreachable!("the dialect was checked above"),
    }
}

#[cfg(test)]
mod tests {
    use super::{RoutineKind, create_routine_statement};
    use crate::data::Dialect;

    #[test]
    fn postgresql_builds_a_function_and_a_procedure() {
        assert_eq!(
            create_routine_statement(
                RoutineKind::Function,
                "PUBLIC",
                "ADD_NUMBERS",
                "a integer, b integer",
                "integer",
                "plpgsql",
                "BEGIN\n  RETURN a + b;\nEND;",
                Dialect::PostgreSql,
            )
            .as_deref(),
            Ok(
                "CREATE OR REPLACE FUNCTION \"PUBLIC\".\"ADD_NUMBERS\"(a integer, b integer) RETURNS integer LANGUAGE plpgsql AS $$\nBEGIN\n  RETURN a + b;\nEND;\n$$;"
            )
        );
        assert_eq!(
            create_routine_statement(
                RoutineKind::Procedure,
                "PUBLIC",
                "RESET_DATA",
                "",
                "ignored",
                "plpgsql",
                "BEGIN\n  DELETE FROM OWNERS;\nEND;",
                Dialect::PostgreSql,
            )
            .as_deref(),
            Ok(
                "CREATE OR REPLACE PROCEDURE \"PUBLIC\".\"RESET_DATA\"() LANGUAGE plpgsql AS $$\nBEGIN\n  DELETE FROM OWNERS;\nEND;\n$$;"
            )
        );
        assert_eq!(
            create_routine_statement(
                RoutineKind::Function,
                "",
                "NOW_TEXT",
                "",
                "text",
                "sql",
                "SELECT 'now'",
                Dialect::PostgreSql,
            )
            .as_deref(),
            Ok(
                "CREATE OR REPLACE FUNCTION \"NOW_TEXT\"() RETURNS text LANGUAGE sql AS $$\nSELECT 'now'\n$$;"
            )
        );
    }

    #[test]
    fn mysql_and_mariadb_wrap_the_body_in_begin_end() {
        for dialect in [Dialect::MySql, Dialect::MariaDb] {
            assert_eq!(
                create_routine_statement(
                    RoutineKind::Function,
                    "PUBLIC",
                    "DOUBLE_IT",
                    "value INT",
                    "INT",
                    "SQL",
                    "RETURN value * 2;",
                    dialect,
                )
                .as_deref(),
                Ok(
                    "CREATE FUNCTION `PUBLIC`.`DOUBLE_IT`(value INT) RETURNS INT\nBEGIN\nRETURN value * 2;\nEND;"
                ),
                "{dialect:?}"
            );
            assert_eq!(
                create_routine_statement(
                    RoutineKind::Procedure,
                    "PUBLIC",
                    "CLEAR_OWNERS",
                    "",
                    "",
                    "SQL",
                    "DELETE FROM OWNERS;",
                    dialect,
                )
                .as_deref(),
                Ok("CREATE PROCEDURE `PUBLIC`.`CLEAR_OWNERS`()\nBEGIN\nDELETE FROM OWNERS;\nEND;"),
                "{dialect:?}"
            );
        }
    }

    #[test]
    fn invalid_requests_are_refused() {
        let error = create_routine_statement(
            RoutineKind::Function,
            "PUBLIC",
            "",
            "",
            "integer",
            "plpgsql",
            "BEGIN END;",
            Dialect::PostgreSql,
        )
        .unwrap_err();
        assert!(error.contains("empty"), "{error}");

        let error = create_routine_statement(
            RoutineKind::Function,
            "PUBLIC",
            "MY FUNC",
            "",
            "integer",
            "plpgsql",
            "BEGIN END;",
            Dialect::PostgreSql,
        )
        .unwrap_err();
        assert!(error.contains("identifier"), "{error}");

        let error = create_routine_statement(
            RoutineKind::Function,
            "PUBLIC",
            "DOUBLE_IT",
            "value INT",
            "",
            "SQL",
            "RETURN value * 2;",
            Dialect::MySql,
        )
        .unwrap_err();
        assert!(error.contains("return type"), "{error}");

        let error = create_routine_statement(
            RoutineKind::Procedure,
            "PUBLIC",
            "CLEAR_OWNERS",
            "",
            "",
            "SQL",
            "   ",
            Dialect::MySql,
        )
        .unwrap_err();
        assert!(error.contains("body"), "{error}");

        let error = create_routine_statement(
            RoutineKind::Function,
            "PUBLIC",
            "DOUBLE_IT",
            "",
            "INT",
            "SQL",
            "RETURN 1;",
            Dialect::Sqlite,
        )
        .unwrap_err();
        assert!(error.contains("SQLite"), "{error}");

        let error = create_routine_statement(
            RoutineKind::Procedure,
            "PUBLIC",
            "CLEAR_OWNERS",
            "",
            "",
            "plpgsql",
            "BEGIN END;",
            Dialect::SqlServer,
        )
        .unwrap_err();
        assert!(error.contains("SQL Server"), "{error}");
    }
}
