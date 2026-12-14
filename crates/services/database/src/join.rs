//! The SELECT that joins a table with the tables its foreign keys link to.
//!
//! The schema the tree already loaded answers; nothing here reaches a database. The target
//! table is `t0`, its linked tables follow as `t1`, `t2`, ...: the outgoing keys first, then
//! the tables that point at the target. A table appears once, even when several keys link
//! it, and the conditions of those keys are combined in its ON clause.

use crate::data::{Dialect, TableRef};
use crate::schema::Table;

/// The schema and the name of the table as the statement writes them.
fn qualified(table: &Table, dialect: Dialect) -> String {
    TableRef::new(table.schema.clone(), table.name.clone()).qualified(dialect)
}

/// One linked table and the conditions that join it to the target.
struct Relation {
    table: Table,
    conditions: Vec<String>,
}

/// The other table the name refers to; the target itself is never its own neighbour.
fn related_table<'a>(tables: &'a [Table], name: &str, target: &str) -> Option<&'a Table> {
    tables.iter().find(|table| {
        table.name.eq_ignore_ascii_case(name) && !table.name.eq_ignore_ascii_case(target)
    })
}

/// The alias of the table, or the next free one when it has no join yet.
fn alias_of(relations: &[Relation], name: &str) -> usize {
    relations
        .iter()
        .position(|relation| relation.table.name.eq_ignore_ascii_case(name))
        .map_or(relations.len() + 1, |index| index + 1)
}

/// Adds a condition to the join of the table, or opens its join with the condition.
fn add_condition(relations: &mut Vec<Relation>, table: &Table, condition: String) {
    if let Some(relation) = relations
        .iter_mut()
        .find(|relation| relation.table.name.eq_ignore_ascii_case(&table.name))
    {
        relation.conditions.push(condition);
    } else {
        relations.push(Relation {
            table: table.clone(),
            conditions: vec![condition],
        });
    }
}

/// A `SELECT` of the target and every table linked to it by a foreign key in either
/// direction. The statement fails when no loaded table is linked to the target.
pub fn join_statement(
    target: &Table,
    tables: &[Table],
    dialect: Dialect,
) -> Result<String, String> {
    let mut relations: Vec<Relation> = Vec::new();
    for key in &target.foreign_keys {
        if key.columns.is_empty() || key.referenced_columns.is_empty() {
            continue;
        }
        let Some(related) = related_table(tables, &key.referenced_table, &target.name) else {
            continue;
        };
        let alias = alias_of(&relations, &related.name);
        let mut pairs: Vec<String> = Vec::new();
        for (column, referenced) in key.columns.iter().zip(&key.referenced_columns) {
            pairs.push(format!(
                "t{alias}.{} = t0.{}",
                dialect.quote_name(referenced),
                dialect.quote_name(column)
            ));
        }
        if !pairs.is_empty() {
            add_condition(&mut relations, related, pairs.join(" AND "));
        }
    }
    for candidate in tables {
        if candidate.name.eq_ignore_ascii_case(&target.name) {
            continue;
        }
        for key in &candidate.foreign_keys {
            if !key.referenced_table.eq_ignore_ascii_case(&target.name)
                || key.columns.is_empty()
                || key.referenced_columns.is_empty()
            {
                continue;
            }
            let alias = alias_of(&relations, &candidate.name);
            let mut pairs: Vec<String> = Vec::new();
            for (column, referenced) in key.columns.iter().zip(&key.referenced_columns) {
                pairs.push(format!(
                    "t{alias}.{} = t0.{}",
                    dialect.quote_name(column),
                    dialect.quote_name(referenced)
                ));
            }
            if !pairs.is_empty() {
                add_condition(&mut relations, candidate, pairs.join(" AND "));
            }
        }
    }
    if relations.is_empty() {
        return Err(format!(
            "The table {} has no foreign key relations to other loaded tables.",
            target.name
        ));
    }
    let mut columns: Vec<String> = vec!["t0.*".to_owned()];
    for index in 1..=relations.len() {
        columns.push(format!("t{index}.*"));
    }
    let mut sql = format!(
        "SELECT {}\nFROM {} t0",
        columns.join(", "),
        qualified(target, dialect)
    );
    for (index, relation) in relations.iter().enumerate() {
        sql.push_str(&format!(
            "\nJOIN {} t{} ON {}",
            qualified(&relation.table, dialect),
            index + 1,
            relation.conditions.join(" AND ")
        ));
    }
    sql.push(';');
    Ok(sql)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Column, ColumnKind, ForeignKey, TableKind};

    fn column(name: &str, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: "INTEGER".into(),
            kind: ColumnKind::Integer,
            nullable: !primary_key,
            primary_key,
        }
    }

    fn table(schema: &str, name: &str, keys: Vec<ForeignKey>) -> Table {
        Table {
            schema: schema.into(),
            name: name.into(),
            kind: TableKind::Table,
            columns: vec![column("ID", true)],
            indexes: Vec::new(),
            foreign_keys: keys,
            partial: false,
        }
    }

    fn key(name: &str, columns: &[&str], table: &str, referenced: &[&str]) -> ForeignKey {
        ForeignKey {
            name: name.into(),
            columns: columns.iter().map(|name| (*name).into()).collect(),
            referenced_table: table.into(),
            referenced_columns: referenced.iter().map(|name| (*name).into()).collect(),
        }
    }

    #[test]
    fn an_outgoing_key_joins_the_referenced_table() {
        let target = table(
            "PUBLIC",
            "OWNERS",
            vec![key("FK_OWNERS_CITY", &["CITY_ID"], "CITIES", &["ID"])],
        );
        let tables = vec![table("PUBLIC", "CITIES", vec![]), target.clone()];
        assert_eq!(
            join_statement(&target, &tables, Dialect::H2).as_deref(),
            Ok("SELECT t0.*, t1.*\nFROM \"PUBLIC\".\"OWNERS\" t0\n\
                JOIN \"PUBLIC\".\"CITIES\" t1 ON t1.\"ID\" = t0.\"CITY_ID\";")
        );
    }

    #[test]
    fn a_composite_key_joins_every_pair_in_order() {
        let target = table(
            "PUBLIC",
            "PETS",
            vec![key(
                "FK_PETS_OWNER",
                &["OWNER_ID", "TENANT"],
                "OWNERS",
                &["ID", "TENANT"],
            )],
        );
        let tables = vec![table("PUBLIC", "OWNERS", vec![]), target.clone()];
        assert_eq!(
            join_statement(&target, &tables, Dialect::H2).as_deref(),
            Ok("SELECT t0.*, t1.*\nFROM \"PUBLIC\".\"PETS\" t0\n\
                JOIN \"PUBLIC\".\"OWNERS\" t1 ON t1.\"ID\" = t0.\"OWNER_ID\" AND \
                t1.\"TENANT\" = t0.\"TENANT\";")
        );
    }

    #[test]
    fn an_incoming_key_joins_the_referencing_table() {
        let target = table("PUBLIC", "CITIES", vec![]);
        let owners = table(
            "PUBLIC",
            "OWNERS",
            vec![key("FK_OWNERS_CITY", &["CITY_ID"], "CITIES", &["ID"])],
        );
        let tables = vec![target.clone(), owners];
        assert_eq!(
            join_statement(&target, &tables, Dialect::H2).as_deref(),
            Ok("SELECT t0.*, t1.*\nFROM \"PUBLIC\".\"CITIES\" t0\n\
                JOIN \"PUBLIC\".\"OWNERS\" t1 ON t1.\"CITY_ID\" = t0.\"ID\";")
        );
    }

    #[test]
    fn outgoing_joins_come_before_incoming_ones() {
        let target = table(
            "PUBLIC",
            "OWNERS",
            vec![key("FK_OWNERS_CITY", &["CITY_ID"], "CITIES", &["ID"])],
        );
        let cities = table("PUBLIC", "CITIES", vec![]);
        let vets = table(
            "PUBLIC",
            "VETS",
            vec![key("FK_VETS_OWNER", &["OWNER_ID"], "OWNERS", &["ID"])],
        );
        let pets = table(
            "PUBLIC",
            "PETS",
            vec![key("FK_PETS_OWNER", &["OWNER_ID"], "OWNERS", &["ID"])],
        );
        let tables = vec![target.clone(), cities, vets, pets];
        assert_eq!(
            join_statement(&target, &tables, Dialect::H2).as_deref(),
            Ok("SELECT t0.*, t1.*, t2.*, t3.*\n\
                FROM \"PUBLIC\".\"OWNERS\" t0\n\
                JOIN \"PUBLIC\".\"CITIES\" t1 ON t1.\"ID\" = t0.\"CITY_ID\"\n\
                JOIN \"PUBLIC\".\"VETS\" t2 ON t2.\"OWNER_ID\" = t0.\"ID\"\n\
                JOIN \"PUBLIC\".\"PETS\" t3 ON t3.\"OWNER_ID\" = t0.\"ID\";")
        );
    }

    #[test]
    fn a_table_linked_by_several_keys_is_joined_once_with_every_condition() {
        let target = table(
            "PUBLIC",
            "ORDERS",
            vec![
                key("FK_ORDERS_BOUGHT", &["BUYER_ID"], "USERS", &["ID"]),
                key("FK_ORDERS_SOLD", &["SELLER_ID"], "USERS", &["ID"]),
            ],
        );
        let users = table("PUBLIC", "USERS", vec![]);
        let addresses = table(
            "PUBLIC",
            "ADDRESSES",
            vec![
                key("FK_ADDR_SHIPPING", &["SHIPPING_ORDER"], "ORDERS", &["ID"]),
                key("FK_ADDR_BILLING", &["BILLING_ORDER"], "ORDERS", &["ID"]),
            ],
        );
        let tables = vec![target.clone(), users, addresses];
        assert_eq!(
            join_statement(&target, &tables, Dialect::H2).as_deref(),
            Ok("SELECT t0.*, t1.*, t2.*\n\
                FROM \"PUBLIC\".\"ORDERS\" t0\n\
                JOIN \"PUBLIC\".\"USERS\" t1 ON t1.\"ID\" = t0.\"BUYER_ID\" AND \
                t1.\"ID\" = t0.\"SELLER_ID\"\n\
                JOIN \"PUBLIC\".\"ADDRESSES\" t2 ON t2.\"SHIPPING_ORDER\" = t0.\"ID\" AND \
                t2.\"BILLING_ORDER\" = t0.\"ID\";")
        );
    }

    #[test]
    fn a_table_without_relations_has_no_join() {
        let target = table("PUBLIC", "OWNERS", vec![]);
        let tables = vec![
            table("PUBLIC", "OWNERS", vec![]),
            table("PUBLIC", "CITIES", vec![]),
        ];
        let error = join_statement(&target, &tables, Dialect::H2).unwrap_err();
        assert!(error.contains("OWNERS"), "{error}");
        assert!(error.contains("no foreign key"), "{error}");
        // A key to itself does not join the table to itself.
        let self_referencing = table(
            "PUBLIC",
            "CATEGORIES",
            vec![key(
                "FK_CATEGORIES_PARENT",
                &["PARENT_ID"],
                "CATEGORIES",
                &["ID"],
            )],
        );
        let error = join_statement(
            &self_referencing,
            std::slice::from_ref(&self_referencing),
            Dialect::H2,
        )
        .unwrap_err();
        assert!(error.contains("no foreign key"), "{error}");
    }

    #[test]
    fn each_product_quotes_the_names_its_own_way() {
        let target = table(
            "PUBLIC",
            "OWNERS",
            vec![key("FK_OWNERS_CITY", &["CITY_ID"], "CITIES", &["ID"])],
        );
        let tables = vec![table("PUBLIC", "CITIES", vec![]), target.clone()];
        assert_eq!(
            join_statement(&target, &tables, Dialect::PostgreSql).as_deref(),
            Ok("SELECT t0.*, t1.*\nFROM \"PUBLIC\".\"OWNERS\" t0\n\
                JOIN \"PUBLIC\".\"CITIES\" t1 ON t1.\"ID\" = t0.\"CITY_ID\";")
        );
        assert_eq!(
            join_statement(&target, &tables, Dialect::MySql).as_deref(),
            Ok("SELECT t0.*, t1.*\nFROM `PUBLIC`.`OWNERS` t0\n\
                JOIN `PUBLIC`.`CITIES` t1 ON t1.`ID` = t0.`CITY_ID`;")
        );
    }

    #[test]
    fn a_table_without_a_schema_names_the_table_alone() {
        let target = table(
            "",
            "OWNERS",
            vec![key("FK_OWNERS_CITY", &["CITY_ID"], "CITIES", &["ID"])],
        );
        let tables = vec![table("", "CITIES", vec![]), target.clone()];
        assert_eq!(
            join_statement(&target, &tables, Dialect::Sqlite).as_deref(),
            Ok("SELECT t0.*, t1.*\nFROM \"OWNERS\" t0\n\
                JOIN \"CITIES\" t1 ON t1.\"ID\" = t0.\"CITY_ID\";")
        );
    }
}
