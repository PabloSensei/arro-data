//! The SQL snippets of the console: a short abbreviation and the statement it stands for.
//!
//! A body keeps the placeholders of the editor — `${columns}`, `${condition}` and the like —
//! as text. [`expand_snippet`] fills the two the schema and the dialect answer without the
//! caret: the name of a table and the row limit a product reads.

use crate::data::Dialect;
use crate::schema::Table;

/// One statement a console offers under a short abbreviation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SqlSnippet {
    /// The abbreviation the list matches, such as `sel`.
    pub abbr: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// The text with the placeholders of the editor, including `${table}`.
    pub body: &'static str,
}

/// The snippets the product ships, in the order the list shows them.
pub fn builtin_snippets() -> &'static [SqlSnippet] {
    SNIPPETS
}

/// The snippets whose abbreviation starts with `prefix`, whatever its case. An empty
/// prefix matches nothing: the list has its own order for an empty field.
pub fn matching_snippets(prefix: &str) -> Vec<&'static SqlSnippet> {
    let prefix = prefix.trim().to_ascii_lowercase();
    if prefix.is_empty() {
        return Vec::new();
    }
    SNIPPETS
        .iter()
        .filter(|snippet| snippet.abbr.starts_with(&prefix))
        .collect()
}

/// The body of a snippet with `${table}` replaced by the quoted name of `table` and
/// `${limit}` by the row limit of `dialect`. A table the caller does not name and every
/// other placeholder stay as they are, for the editor to fill.
pub fn expand_snippet(snippet: &SqlSnippet, dialect: Dialect, table: Option<&Table>) -> String {
    let mut text = snippet.body.to_owned();
    if let Some(table) = table {
        text = text.replace("${table}", &dialect.quote_name(&table.name));
    }
    text.replace("${limit}", &row_limit(dialect))
}

/// The clause that keeps a snippet from reading the whole table.
fn row_limit(dialect: Dialect) -> String {
    match dialect {
        Dialect::Oracle | Dialect::SqlServer => {
            "\nOFFSET 0 ROWS FETCH NEXT 100 ROWS ONLY".to_owned()
        }
        Dialect::H2 | Dialect::PostgreSql | Dialect::MySql | Dialect::MariaDb | Dialect::Sqlite => {
            "\nLIMIT 100".to_owned()
        }
    }
}

const SNIPPETS: &[SqlSnippet] = &[
    SqlSnippet {
        abbr: "sel",
        title: "SELECT",
        description: "Rows of a table",
        body: "SELECT ${columns}\nFROM ${table}\nWHERE ${condition}${limit};",
    },
    SqlSnippet {
        abbr: "sc",
        title: "SELECT COUNT",
        description: "How many rows a table has",
        body: "SELECT COUNT(*)\nFROM ${table}\nWHERE ${condition};",
    },
    SqlSnippet {
        abbr: "selw",
        title: "SELECT with join",
        description: "Rows of a table joined to another one",
        body: "SELECT ${columns}\nFROM ${table} t\nJOIN ${other} o ON o.${id} = t.${id}${limit};",
    },
    SqlSnippet {
        abbr: "ins",
        title: "INSERT",
        description: "A new row of a table",
        body: "INSERT INTO ${table} (${columns})\nVALUES (${values});",
    },
    SqlSnippet {
        abbr: "upd",
        title: "UPDATE",
        description: "Changes the rows of a table",
        body: "UPDATE ${table}\nSET ${column} = ${value}\nWHERE ${condition};",
    },
    SqlSnippet {
        abbr: "del",
        title: "DELETE",
        description: "Removes the rows of a table",
        body: "DELETE FROM ${table}\nWHERE ${condition};",
    },
    SqlSnippet {
        abbr: "cte",
        title: "WITH",
        description: "A common table expression",
        body: "WITH ${name} AS (\n    SELECT ${columns}\n    FROM ${table}\n)\nSELECT *\nFROM ${name};",
    },
    SqlSnippet {
        abbr: "idx",
        title: "CREATE INDEX",
        description: "An index over the columns of a table",
        body: "CREATE INDEX ${name}\n    ON ${table} (${column});",
    },
    SqlSnippet {
        abbr: "tbl",
        title: "CREATE TABLE",
        description: "A new table",
        body: "CREATE TABLE ${table} (\n    ${column} ${type} NOT NULL\n);",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &str) -> Table {
        Table {
            schema: "PUBLIC".into(),
            name: name.into(),
            ..Table::default()
        }
    }

    #[test]
    fn the_list_has_every_abbreviation_once() {
        let snippets = builtin_snippets();
        let mut seen = std::collections::HashSet::new();
        for snippet in snippets {
            assert!(!snippet.abbr.is_empty());
            assert!(!snippet.title.is_empty());
            assert!(!snippet.description.is_empty());
            assert!(!snippet.body.is_empty());
            assert!(seen.insert(snippet.abbr), "{} repeats", snippet.abbr);
        }
        assert_eq!(snippets.len(), 9);
    }

    #[test]
    fn a_prefix_matches_every_abbreviation_that_starts_with_it() {
        let found: Vec<&str> = matching_snippets("se")
            .iter()
            .map(|snippet| snippet.abbr)
            .collect();
        assert_eq!(found, ["sel", "selw"]);
        assert_eq!(
            matching_snippets("SEL")
                .iter()
                .map(|snippet| snippet.abbr)
                .collect::<Vec<_>>(),
            ["sel", "selw"]
        );
        assert_eq!(
            matching_snippets("upd")
                .iter()
                .map(|snippet| snippet.abbr)
                .collect::<Vec<_>>(),
            ["upd"]
        );
        assert!(matching_snippets("").is_empty());
        assert!(matching_snippets("nothing").is_empty());
    }

    #[test]
    fn the_table_is_quoted_the_way_the_dialect_quotes_a_name() {
        let orders = table("Orders");
        let found = matching_snippets("sc");
        let expanded = expand_snippet(found[0], Dialect::H2, Some(&orders));
        assert!(expanded.contains("FROM \"Orders\""), "{expanded}");
        let expanded = expand_snippet(found[0], Dialect::MySql, Some(&orders));
        assert!(expanded.contains("FROM `Orders`"), "{expanded}");
    }

    #[test]
    fn a_table_the_caller_does_not_name_stays_a_placeholder() {
        let expanded = expand_snippet(&builtin_snippets()[0], Dialect::PostgreSql, None);
        assert!(expanded.contains("FROM ${table}"), "{expanded}");
        assert!(expanded.contains("${columns}"), "{expanded}");
    }

    #[test]
    fn the_row_limit_is_the_clause_of_the_dialect() {
        let snippet = &builtin_snippets()[0];
        let expanded = expand_snippet(snippet, Dialect::PostgreSql, None);
        assert!(expanded.contains("LIMIT 100"), "{expanded}");
        let expanded = expand_snippet(snippet, Dialect::SqlServer, None);
        assert!(
            expanded.contains("OFFSET 0 ROWS FETCH NEXT 100 ROWS ONLY"),
            "{expanded}"
        );
        assert!(!expanded.contains("${limit}"), "{expanded}");
    }

    #[test]
    fn an_insert_names_the_table_and_keeps_the_rest_for_the_editor() {
        let found = matching_snippets("ins");
        let expanded = expand_snippet(found[0], Dialect::Sqlite, Some(&table("owners")));
        assert!(expanded.starts_with("INSERT INTO \"owners\""), "{expanded}");
        assert!(expanded.contains("${columns}"), "{expanded}");
        assert!(expanded.contains("${values}"), "{expanded}");
    }

    #[test]
    fn a_body_without_the_row_limit_keeps_its_own_shape() {
        let expanded = expand_snippet(&builtin_snippets()[1], Dialect::H2, Some(&table("OWNERS")));
        assert_eq!(
            expanded,
            "SELECT COUNT(*)\nFROM \"OWNERS\"\nWHERE ${condition};"
        );
    }
}
