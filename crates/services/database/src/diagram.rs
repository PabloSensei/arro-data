//! The ER diagram of a schema or a table: the cards of the tables, the edges of their
//! foreign keys, a layout that keeps the cards apart and a Mermaid export of the same
//! model.
//!
//! The model is built from the tables the driver described, so a diagram needs no
//! connection of its own. The layout starts from the focus table, then from the tables
//! no foreign key points at, and puts every next layer under the previous one. A row of a
//! layer is wrapped after a few cards, which keeps a wide schema from becoming one very
//! wide line.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::schema::{Table, TableKind};

/// The width of a card before the zoom.
pub const NODE_WIDTH: f32 = 240.;
/// The height of the header of a card.
pub const HEADER_HEIGHT: f32 = 30.;
/// The height of one column of a card.
pub const COLUMN_ROW_HEIGHT: f32 = 20.;
/// The space inside a card around its rows.
pub const NODE_PADDING: f32 = 8.;
/// The space between two cards of one row.
pub const HORIZONTAL_GAP: f32 = 48.;
/// The space between two rows of cards.
pub const VERTICAL_GAP: f32 = 64.;
/// The space around the whole drawing.
pub const MARGIN: f32 = 32.;
/// The cards of one layer that share a row before the layout wraps.
pub const CARDS_PER_ROW: usize = 4;

/// What the user asked the diagram for: the tables of a schema, or one table and its
/// neighbours.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ErDiagramInput {
    pub title: String,
    pub tables: Vec<Table>,
    /// The qualified name of the table the diagram is about, if any.
    pub focus_table: Option<String>,
}

impl ErDiagramInput {
    /// Builds the diagram; `neighbors_only` leaves the tables of the focus only.
    pub fn build(&self, neighbors_only: bool) -> ErDiagram {
        let focus = self.focus_table.as_deref().and_then(|name| {
            self.tables.iter().find(|table| {
                qualified_name(table) == name || table.name.eq_ignore_ascii_case(name)
            })
        });
        let mut diagram = build_er_diagram(&self.tables, focus, neighbors_only);
        if !self.title.is_empty() {
            diagram.title = self.title.clone();
        }
        diagram
    }
}

/// One column of a card: the name, the type the driver named and its key roles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ErColumn {
    pub name: String,
    pub type_name: String,
    pub primary_key: bool,
    pub foreign_key: bool,
    pub nullable: bool,
}

/// One table or view of the diagram, with the place the layout gave it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErNode {
    /// The qualified name `schema.table`, or `table` without a schema.
    pub id: String,
    pub schema: String,
    pub name: String,
    pub is_view: bool,
    pub columns: Vec<ErColumn>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One foreign key of the diagram: from the table that holds it to the table it names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ErEdge {
    pub name: String,
    pub from_node: String,
    pub from_columns: Vec<String>,
    pub to_node: String,
    pub to_columns: Vec<String>,
}

/// The tables, their foreign keys and the layout of the drawing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErDiagram {
    pub title: String,
    pub nodes: Vec<ErNode>,
    pub edges: Vec<ErEdge>,
    /// The table the diagram is about, when it was opened for one table.
    pub focus_node: Option<String>,
}

/// Builds the diagram of `tables`. `focus` is the table the user opened; with
/// `neighbors_only` it is kept with the tables it references and the tables that
/// reference it, and the rest is left out. Coordinates never overlap.
pub fn build_er_diagram(
    tables: &[Table],
    focus: Option<&Table>,
    neighbors_only: bool,
) -> ErDiagram {
    let focus_id = focus.map(qualified_name);
    let selected = selected_tables(tables, focus, neighbors_only);

    let mut nodes: Vec<ErNode> = selected
        .iter()
        .map(|table| {
            let foreign_columns: HashSet<&str> = table
                .foreign_keys
                .iter()
                .flat_map(|key| key.columns.iter().map(String::as_str))
                .collect();
            let columns = table
                .columns
                .iter()
                .map(|column| ErColumn {
                    name: column.name.clone(),
                    type_name: column.type_name.clone(),
                    primary_key: column.primary_key,
                    foreign_key: foreign_columns
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&column.name)),
                    nullable: column.nullable,
                })
                .collect();
            ErNode {
                id: qualified_name(table),
                schema: table.schema.clone(),
                name: table.name.clone(),
                is_view: matches!(table.kind, TableKind::View),
                columns,
                x: 0.,
                y: 0.,
                width: NODE_WIDTH,
                height: card_height(table.columns.len()),
            }
        })
        .collect();

    let mut edges = Vec::new();
    for table in &selected {
        let from = qualified_name(table);
        if !nodes.iter().any(|node| node.id == from) {
            continue;
        }
        for key in &table.foreign_keys {
            let Some(to) = resolve_node(&nodes, &key.referenced_table) else {
                continue;
            };
            edges.push(ErEdge {
                name: key.name.clone(),
                from_node: from.clone(),
                from_columns: key.columns.clone(),
                to_node: to.to_owned(),
                to_columns: key.referenced_columns.clone(),
            });
        }
    }

    let title = title_of(&nodes, focus);
    let focus_node = focus_id.filter(|id| nodes.iter().any(|node| &node.id == id));
    layout(&mut nodes, &edges, focus_node.as_deref());
    ErDiagram {
        title,
        nodes,
        edges,
        focus_node,
    }
}

/// Writes the diagram as a Mermaid `erDiagram`: a block per table with its `PK` and `FK`
/// columns, then one relation per foreign key from the referenced table to its holder.
pub fn export_mermaid_er(diagram: &ErDiagram) -> String {
    let mut text = String::from("erDiagram\n");
    for node in &diagram.nodes {
        text.push_str(&format!("    {} {{\n", entity_name(&node.id)));
        for column in &node.columns {
            let mut keys = Vec::new();
            if column.primary_key {
                keys.push("PK");
            }
            if column.foreign_key {
                keys.push("FK");
            }
            let keys = if keys.is_empty() {
                String::new()
            } else {
                format!(" {}", keys.join(", "))
            };
            text.push_str(&format!(
                "        {} {}{}\n",
                attribute_type(&column.type_name),
                attribute_name(&column.name),
                keys
            ));
        }
        text.push_str("    }\n");
    }
    for edge in &diagram.edges {
        let label = edge.name.replace(['"', '\n', '\r'], " ");
        text.push_str(&format!(
            "    {} ||--o{{ {} : \"{}\"\n",
            entity_name(&edge.to_node),
            entity_name(&edge.from_node),
            label
        ));
    }
    text
}

/// Whether no two cards of the drawing overlap. The layout promises this; the tests and
/// callers that place cards themselves can check it.
pub fn verify_no_overlaps(diagram: &ErDiagram) -> bool {
    let nodes = &diagram.nodes;
    for (index, node) in nodes.iter().enumerate() {
        for other in &nodes[index + 1..] {
            let apart = node.x + node.width <= other.x
                || other.x + other.width <= node.x
                || node.y + node.height <= other.y
                || other.y + other.height <= node.y;
            if !apart {
                return false;
            }
        }
    }
    true
}

/// The qualified name of a table: `schema.table`, or `table` without a schema.
fn qualified_name(table: &Table) -> String {
    if table.schema.is_empty() {
        table.name.clone()
    } else {
        format!("{}.{}", table.schema, table.name)
    }
}

/// The height of a card with `columns` rows.
fn card_height(columns: usize) -> f32 {
    HEADER_HEIGHT + NODE_PADDING * 2. + columns as f32 * COLUMN_ROW_HEIGHT
}

/// The tables the diagram shows.
fn selected_tables<'a>(
    tables: &'a [Table],
    focus: Option<&'a Table>,
    neighbors_only: bool,
) -> Vec<&'a Table> {
    let Some(focus) = focus.filter(|_| neighbors_only) else {
        return tables.iter().collect();
    };
    let focus_name = qualified_name(focus);
    let mut selected: Vec<&Table> = Vec::new();
    for table in tables {
        let same = qualified_name(table) == focus_name;
        let references_focus = table
            .foreign_keys
            .iter()
            .any(|key| names_table(&key.referenced_table, focus));
        let focus_references = focus
            .foreign_keys
            .iter()
            .any(|key| names_table(&key.referenced_table, table));
        if same || references_focus || focus_references {
            selected.push(table);
        }
    }
    if !tables
        .iter()
        .any(|table| qualified_name(table) == focus_name)
    {
        selected.push(focus);
    }
    selected
}

/// Whether a foreign key names `table`, with or without its schema.
fn names_table(reference: &str, table: &Table) -> bool {
    let reference = reference.trim();
    if reference.is_empty() {
        return false;
    }
    if reference.eq_ignore_ascii_case(&qualified_name(table)) {
        return true;
    }
    !reference.contains('.') && reference.eq_ignore_ascii_case(&table.name)
}

/// The id of the node a foreign key names, if the diagram holds that node.
fn resolve_node<'a>(nodes: &'a [ErNode], reference: &str) -> Option<&'a str> {
    let reference = reference.trim();
    if reference.is_empty() {
        return None;
    }
    let found = nodes
        .iter()
        .find(|node| node.id.eq_ignore_ascii_case(reference))
        .or_else(|| {
            if reference.contains('.') {
                None
            } else {
                nodes
                    .iter()
                    .find(|node| node.name.eq_ignore_ascii_case(reference))
            }
        })
        .or_else(|| {
            let last = reference.rsplit('.').next()?;
            nodes
                .iter()
                .find(|node| node.name.eq_ignore_ascii_case(last))
        })?;
    Some(found.id.as_str())
}

/// The title of the diagram: the focus table, the one schema of the tables, or a name of
/// the whole drawing.
fn title_of(nodes: &[ErNode], focus: Option<&Table>) -> String {
    if let Some(focus) = focus {
        return qualified_name(focus);
    }
    if let Some(first) = nodes.first() {
        let schema = &first.schema;
        if !schema.is_empty() && nodes.iter().all(|node| &node.schema == schema) {
            return schema.clone();
        }
    }
    "ER Diagram".to_owned()
}

/// Places the cards in layers: the focus first, then the tables no foreign key points at,
/// and the neighbours of a layer under it. A row is wrapped after [`CARDS_PER_ROW`] cards,
/// and a layer starts below the tallest row of the previous one, so no cards overlap.
fn layout(nodes: &mut [ErNode], edges: &[ErEdge], focus: Option<&str>) {
    if nodes.is_empty() {
        return;
    }
    for node in nodes.iter_mut() {
        node.width = NODE_WIDTH;
        node.height = card_height(node.columns.len());
        node.x = MARGIN;
        node.y = MARGIN;
    }

    let (adjacency, incoming, focus_index) = {
        let index: HashMap<&str, usize> = nodes
            .iter()
            .enumerate()
            .map(|(at, node)| (node.id.as_str(), at))
            .collect();
        let mut adjacency = vec![Vec::new(); nodes.len()];
        let mut incoming = vec![0usize; nodes.len()];
        for edge in edges {
            let (Some(&from), Some(&to)) = (
                index.get(edge.from_node.as_str()),
                index.get(edge.to_node.as_str()),
            ) else {
                continue;
            };
            if from == to {
                continue;
            }
            adjacency[from].push(to);
            adjacency[to].push(from);
            incoming[to] += 1;
        }
        let focus_index = focus.and_then(|id| index.get(id).copied());
        (adjacency, incoming, focus_index)
    };

    let mut levels = vec![usize::MAX; nodes.len()];
    let mut queue: VecDeque<usize> = VecDeque::new();
    if let Some(focus) = focus_index {
        levels[focus] = 0;
        queue.push_back(focus);
    }
    for (at, count) in incoming.iter().enumerate() {
        if *count == 0 && Some(at) != focus_index && levels[at] == usize::MAX {
            levels[at] = 0;
            queue.push_back(at);
        }
    }
    while let Some(at) = queue.pop_front() {
        for next in adjacency[at].clone() {
            if levels[next] == usize::MAX {
                levels[next] = levels[at] + 1;
                queue.push_back(next);
            }
        }
    }
    // A component made of a cycle has no table without an incoming key: it starts a layer
    // of its own instead of staying unplaced.
    for start in 0..nodes.len() {
        if levels[start] != usize::MAX {
            continue;
        }
        levels[start] = 0;
        queue.push_back(start);
        while let Some(at) = queue.pop_front() {
            for next in adjacency[at].clone() {
                if levels[next] == usize::MAX {
                    levels[next] = levels[at] + 1;
                    queue.push_back(next);
                }
            }
        }
    }

    let last_level = levels
        .iter()
        .copied()
        .filter(|level| *level != usize::MAX)
        .max();
    let Some(last_level) = last_level else {
        return;
    };
    let mut top = MARGIN;
    for level in 0..=last_level {
        let mut members: Vec<usize> = (0..nodes.len()).filter(|at| levels[*at] == level).collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by(|left, right| {
            let left_focus = Some(*left) == focus_index;
            let right_focus = Some(*right) == focus_index;
            right_focus
                .cmp(&left_focus)
                .then_with(|| nodes[*left].id.cmp(&nodes[*right].id))
        });
        for row in members.chunks(CARDS_PER_ROW) {
            let mut left = MARGIN;
            let mut height = 0f32;
            for at in row {
                nodes[*at].x = left;
                nodes[*at].y = top;
                left += nodes[*at].width + HORIZONTAL_GAP;
                height = height.max(nodes[*at].height);
            }
            top += height + VERTICAL_GAP;
        }
    }
}

/// The name of a table in Mermaid: dots and other characters that Mermaid does not take
/// in a name become underscores.
fn entity_name(id: &str) -> String {
    let name: String = id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        "TABLE".to_owned()
    } else {
        name
    }
}

/// The type of a column in Mermaid: the base name of the driver type, without its size and
/// with underscores for the characters Mermaid does not take.
fn attribute_type(type_name: &str) -> String {
    let base = type_name.split(['(', ' ']).next().unwrap_or("").trim();
    let name: String = base
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        "unknown".to_owned()
    } else {
        name
    }
}

/// The name of a column in Mermaid, with underscores for the characters it does not take.
fn attribute_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        "COLUMN".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Column, ColumnKind, ForeignKey};

    fn column(name: &str, type_name: &str, primary_key: bool) -> Column {
        Column {
            name: name.to_owned(),
            type_name: type_name.to_owned(),
            kind: ColumnKind::Other,
            nullable: !primary_key,
            primary_key,
        }
    }

    fn key(name: &str, columns: &[&str], table: &str, referenced: &[&str]) -> ForeignKey {
        ForeignKey {
            name: name.to_owned(),
            columns: columns.iter().map(|name| (*name).to_owned()).collect(),
            referenced_table: table.to_owned(),
            referenced_columns: referenced.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    fn table(name: &str, columns: Vec<Column>, foreign_keys: Vec<ForeignKey>) -> Table {
        Table {
            schema: "PUBLIC".to_owned(),
            name: name.to_owned(),
            kind: TableKind::Table,
            columns,
            indexes: Vec::new(),
            foreign_keys,
            partial: false,
        }
    }

    fn customers() -> Table {
        table(
            "CUSTOMERS",
            vec![
                column("ID", "INTEGER", true),
                column("EMAIL", "VARCHAR(255)", false),
            ],
            Vec::new(),
        )
    }

    fn orders() -> Table {
        table(
            "ORDERS",
            vec![
                column("ID", "INTEGER", true),
                column("CUSTOMER_ID", "INTEGER", false),
            ],
            vec![key(
                "FK_ORDERS_CUSTOMER",
                &["CUSTOMER_ID"],
                "PUBLIC.CUSTOMERS",
                &["ID"],
            )],
        )
    }

    fn order_items() -> Table {
        table(
            "ORDER_ITEMS",
            vec![
                column("ID", "INTEGER", true),
                column("ORDER_ID", "INTEGER", false),
            ],
            vec![key("FK_ITEMS_ORDER", &["ORDER_ID"], "ORDERS", &["ID"])],
        )
    }

    fn three_tables() -> Vec<Table> {
        vec![customers(), orders(), order_items()]
    }

    #[test]
    fn tables_become_nodes_and_foreign_keys_become_edges() {
        let diagram = build_er_diagram(&three_tables(), None, false);
        let ids: Vec<&str> = diagram.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(
            ids,
            ["PUBLIC.CUSTOMERS", "PUBLIC.ORDERS", "PUBLIC.ORDER_ITEMS"]
        );
        let orders = diagram
            .nodes
            .iter()
            .find(|node| node.name == "ORDERS")
            .expect("the orders node is there");
        let customer_id = orders
            .columns
            .iter()
            .find(|column| column.name == "CUSTOMER_ID")
            .expect("the key column is there");
        assert!(customer_id.foreign_key);
        assert!(!customer_id.primary_key);
        let id = orders
            .columns
            .iter()
            .find(|column| column.name == "ID")
            .expect("the id column is there");
        assert!(id.primary_key);
        assert!(!id.foreign_key);

        assert_eq!(diagram.edges.len(), 2);
        let edge = diagram
            .edges
            .iter()
            .find(|edge| edge.from_node == "PUBLIC.ORDERS")
            .expect("the edge of orders is there");
        assert_eq!(edge.to_node, "PUBLIC.CUSTOMERS");
        assert_eq!(edge.from_columns, ["CUSTOMER_ID"]);
        assert_eq!(edge.to_columns, ["ID"]);
        assert_eq!(edge.name, "FK_ORDERS_CUSTOMER");
        assert!(diagram.focus_node.is_none());
    }

    #[test]
    fn neighbors_only_keeps_the_focus_and_the_tables_on_both_sides_of_its_keys() {
        let mut tables = three_tables();
        tables.push(table(
            "AUDIT_LOG",
            vec![column("ID", "INTEGER", true)],
            Vec::new(),
        ));
        let focus = tables
            .iter()
            .find(|table| table.name == "ORDERS")
            .cloned()
            .expect("the focus is in the list");
        let diagram = build_er_diagram(&tables, Some(&focus), true);
        let names: Vec<&str> = diagram
            .nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        assert!(names.contains(&"ORDERS"));
        assert!(names.contains(&"CUSTOMERS"), "the table it references");
        assert!(
            names.contains(&"ORDER_ITEMS"),
            "the table that references it"
        );
        assert!(
            !names.contains(&"AUDIT_LOG"),
            "an unrelated table stays out"
        );
        assert_eq!(diagram.focus_node.as_deref(), Some("PUBLIC.ORDERS"));
        assert_eq!(diagram.title, "PUBLIC.ORDERS");
    }

    #[test]
    fn every_pair_of_cards_stays_apart_whatever_the_edges_are() {
        let mut tables: Vec<Table> = (0..11)
            .map(|at| {
                table(
                    &format!("TABLE_{at}"),
                    vec![
                        column("ID", "INTEGER", true),
                        column("NAME", "VARCHAR(80)", false),
                    ],
                    Vec::new(),
                )
            })
            .collect();
        // A chain, a cycle and a table that references itself keep the layer walk busy.
        tables[0]
            .foreign_keys
            .push(key("FK_0", &["ID"], "TABLE_1", &["ID"]));
        tables[1]
            .foreign_keys
            .push(key("FK_1", &["ID"], "TABLE_2", &["ID"]));
        tables[2]
            .foreign_keys
            .push(key("FK_2", &["ID"], "TABLE_0", &["ID"]));
        tables[3]
            .foreign_keys
            .push(key("FK_3", &["ID"], "TABLE_3", &["ID"]));
        let diagram = build_er_diagram(&tables, None, false);
        assert_eq!(diagram.nodes.len(), 11);
        assert!(
            diagram
                .nodes
                .iter()
                .all(|node| node.width > 0. && node.height > 0.)
        );
        assert!(verify_no_overlaps(&diagram), "the cards must not overlap");
    }

    #[test]
    fn a_table_on_its_own_gets_a_card_that_another_would_not_cover() {
        let tables = vec![customers(), orders()];
        let focus = tables[0].clone();
        let diagram = build_er_diagram(&tables, Some(&focus), true);
        assert_eq!(diagram.nodes.len(), 2);
        assert!(verify_no_overlaps(&diagram));
    }

    #[test]
    fn mermaid_holds_the_tables_the_keys_and_the_relations() {
        let diagram = build_er_diagram(&three_tables(), None, false);
        let text = export_mermaid_er(&diagram);
        assert!(text.starts_with("erDiagram\n"));
        assert!(text.contains("    PUBLIC_CUSTOMERS {\n"), "{text}");
        assert!(text.contains("        INTEGER ID PK\n"), "{text}");
        assert!(text.contains("        INTEGER CUSTOMER_ID FK\n"), "{text}");
        assert!(
            text.contains("    PUBLIC_CUSTOMERS ||--o{ PUBLIC_ORDERS : \"FK_ORDERS_CUSTOMER\"\n"),
            "{text}"
        );
        assert!(
            text.contains("    PUBLIC_ORDERS ||--o{ PUBLIC_ORDER_ITEMS : \"FK_ITEMS_ORDER\"\n"),
            "{text}"
        );
    }

    #[test]
    fn a_column_that_is_both_keys_is_written_as_both() {
        let mut item = table(
            "LINES",
            vec![
                column("ORDER_ID", "INTEGER", false),
                column("LINE_NO", "INTEGER", false),
            ],
            vec![key(
                "FK_LINES_ORDER",
                &["ORDER_ID"],
                "PUBLIC.ORDERS",
                &["ID"],
            )],
        );
        item.columns[0].primary_key = true;
        let diagram = build_er_diagram(&[orders(), item], None, false);
        let text = export_mermaid_er(&diagram);
        assert!(text.contains("INTEGER ORDER_ID PK, FK"), "{text}");
    }
}
