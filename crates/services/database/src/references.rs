//! The tables whose foreign key points at a column, as `Find Referencing Rows` lists them.
//!
//! A foreign key that joins several columns cannot be followed from one cell alone, so only
//! the keys that name one column and one target column are listed. Nothing here reaches a
//! database: the schema the tree already read answers.

use crate::schema::Table;

/// One table whose foreign key points at the table and column of a cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferencingTable {
    /// The schema of the table that references; the schema the tree loaded it in.
    pub schema: String,
    /// The name of the table that references.
    pub table: String,
    /// The column of that table that holds the value.
    pub column: String,
}

/// The tables of a schema that hold a foreign key to `column` of `table`, sorted by name.
pub fn referencing_tables(tables: &[Table], table: &str, column: &str) -> Vec<ReferencingTable> {
    let mut found: Vec<ReferencingTable> = Vec::new();
    for candidate in tables {
        for key in &candidate.foreign_keys {
            let single = key.columns.len() == 1 && key.referenced_columns.len() == 1;
            if !single
                || !key.referenced_table.eq_ignore_ascii_case(table)
                || !key.referenced_columns[0].eq_ignore_ascii_case(column)
            {
                continue;
            }
            if candidate.name.eq_ignore_ascii_case(table)
                && key.columns[0].eq_ignore_ascii_case(column)
            {
                continue;
            }
            let entry = ReferencingTable {
                schema: candidate.schema.clone(),
                table: candidate.name.clone(),
                column: key.columns[0].clone(),
            };
            if !found.contains(&entry) {
                found.push(entry);
            }
        }
    }
    found.sort_by(|left, right| {
        left.table
            .to_lowercase()
            .cmp(&right.table.to_lowercase())
            .then_with(|| left.column.cmp(&right.column))
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ForeignKey, TableKind};

    fn table(schema: &str, name: &str, keys: Vec<ForeignKey>) -> Table {
        Table {
            schema: schema.into(),
            name: name.into(),
            kind: TableKind::Table,
            columns: Vec::new(),
            indexes: Vec::new(),
            foreign_keys: keys,
            partial: false,
        }
    }

    fn key(name: &str, column: &str, table: &str, target: &str) -> ForeignKey {
        ForeignKey {
            name: name.into(),
            columns: vec![column.into()],
            referenced_table: table.into(),
            referenced_columns: vec![target.into()],
        }
    }

    #[test]
    fn the_tables_that_point_at_a_column_are_listed_by_name() {
        let tables = vec![
            table(
                "PUBLIC",
                "OWNERS",
                vec![key("FK_OWNERS_CITY", "CITY_ID", "CITIES", "ID")],
            ),
            table(
                "PUBLIC",
                "VETS",
                vec![key("FK_VETS_CITY", "CITY_ID", "CITIES", "ID")],
            ),
            table("PUBLIC", "CITIES", vec![]),
        ];
        let found = referencing_tables(&tables, "CITIES", "ID");
        assert_eq!(
            found,
            vec![
                ReferencingTable {
                    schema: "PUBLIC".into(),
                    table: "OWNERS".into(),
                    column: "CITY_ID".into(),
                },
                ReferencingTable {
                    schema: "PUBLIC".into(),
                    table: "VETS".into(),
                    column: "CITY_ID".into(),
                },
            ]
        );
    }

    #[test]
    fn a_key_to_another_column_and_a_composite_key_are_not_listed() {
        let composite = ForeignKey {
            name: "FK_PETS_OWNER".into(),
            columns: vec!["OWNER_ID".into(), "TENANT".into()],
            referenced_table: "CITIES".into(),
            referenced_columns: vec!["ID".into(), "TENANT".into()],
        };
        let tables = vec![
            table(
                "PUBLIC",
                "OWNERS",
                vec![key("FK_OWNERS_NAME", "CITY_ID", "CITIES", "NAME")],
            ),
            table(
                "PUBLIC",
                "PETS",
                vec![composite, key("FK_PETS_OTHER", "X", "CITIES", "ID")],
            ),
        ];
        // The second key of PETS still names one column, so PETS is listed for it.
        let found = referencing_tables(&tables, "CITIES", "ID");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].table, "PETS");
        assert_eq!(found[0].column, "X");
        assert!(referencing_tables(&[], "CITIES", "ID").is_empty());
    }
}
