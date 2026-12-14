//! The ER diagram tab without a window: the cards of three tables, the switch to the key
//! columns only, the zoom buttons and the Mermaid export on the clipboard.
//!
//! `cargo test -p panels window_tests_data_diagram`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Column, ColumnKind, ForeignKey, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use ui_kit::px;
use workspace::Workspace;

use crate::database_diagram::DatabaseDiagramView;
use crate::window_tests::{bounds_of, click, draw, open_window, sample_project, with_window};

fn column(name: &str, type_name: &str, primary_key: bool) -> Column {
    Column {
        name: name.to_owned(),
        type_name: type_name.to_owned(),
        kind: if primary_key {
            ColumnKind::Integer
        } else {
            ColumnKind::Text
        },
        nullable: !primary_key,
        primary_key,
    }
}

fn key(name: &str, column: &str, table: &str) -> ForeignKey {
    ForeignKey {
        name: name.to_owned(),
        columns: vec![column.to_owned()],
        referenced_table: table.to_owned(),
        referenced_columns: vec!["ID".to_owned()],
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

fn tables() -> Vec<Table> {
    vec![
        table(
            "CUSTOMERS",
            vec![
                column("ID", "INTEGER", true),
                column("EMAIL", "VARCHAR(255)", false),
            ],
            Vec::new(),
        ),
        table(
            "ORDERS",
            vec![
                column("ID", "INTEGER", true),
                column("CUSTOMER_ID", "INTEGER", false),
                column("TOTAL", "NUMERIC(10,2)", false),
            ],
            vec![key("FK_ORDERS_CUSTOMER", "CUSTOMER_ID", "PUBLIC.CUSTOMERS")],
        ),
        table(
            "ORDER_ITEMS",
            vec![
                column("ID", "INTEGER", true),
                column("ORDER_ID", "INTEGER", false),
                column("QUANTITY", "INTEGER", false),
            ],
            vec![key("FK_ITEMS_ORDER", "ORDER_ID", "PUBLIC.ORDERS")],
        ),
    ]
}

fn diagram(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<DatabaseDiagramView> {
    window
        .read_with(cx, |workspace, _| workspace.active_view())
        .unwrap()
        .and_then(|view| view.downcast::<DatabaseDiagramView>().ok())
        .expect("the active tab shows an ER diagram")
}

#[ui_kit::gpui::test]
fn the_diagram_shows_the_tables_keys_only_zoom_and_mermaid(cx: &mut TestAppContext) {
    let root = sample_project("database-diagram");
    let window = open_window(cx, root);
    draw(cx, window);
    let workspace = window.entity(cx).expect("the window has a workspace");
    with_window(cx, window, |window, cx| {
        DatabaseDiagramView::open_for_workspace(
            &workspace,
            "PUBLIC".to_owned(),
            tables(),
            None,
            false,
            window,
            cx,
        );
    });
    draw(cx, window);
    let view = diagram(cx, window);

    assert_eq!(
        view.read_with(cx, |view, _| view.node_names()),
        ["CUSTOMERS", "ORDERS", "ORDER_ITEMS"]
    );
    for selector in [
        "database-diagram-node-CUSTOMERS",
        "database-diagram-node-ORDERS",
        "database-diagram-node-ORDER_ITEMS",
    ] {
        assert!(
            bounds_of(cx, window, selector).size.width > px(0.),
            "{selector} is on screen"
        );
    }
    assert!(
        bounds_of(cx, window, "database-diagram-column-CUSTOMERS-EMAIL")
            .size
            .width
            > px(0.),
        "the card shows a column that is not a key"
    );

    assert!(!view.read_with(cx, |view, _| view.is_keys_only()));
    click(cx, window, "database-diagram-keys-only");
    draw(cx, window);
    assert!(view.read_with(cx, |view, _| view.is_keys_only()));
    assert!(
        bounds_of(cx, window, "database-diagram-column-CUSTOMERS-ID")
            .size
            .width
            > px(0.),
        "the key column stays on the card"
    );
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert!(
        visual
            .debug_bounds("database-diagram-column-CUSTOMERS-EMAIL")
            .is_none(),
        "Keys Only takes the other columns out"
    );

    let before = view.read_with(cx, |view, _| view.zoom());
    click(cx, window, "database-diagram-zoom-in");
    draw(cx, window);
    let zoomed = view.read_with(cx, |view, _| view.zoom());
    assert!(zoomed > before, "the zoom grows from {before} to {zoomed}");
    click(cx, window, "database-diagram-zoom-out");
    draw(cx, window);
    assert!(
        view.read_with(cx, |view, _| view.zoom()) < zoomed,
        "the zoom shrinks back"
    );

    click(cx, window, "database-diagram-copy-mermaid");
    draw(cx, window);
    let copied = cx
        .read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("Copy Mermaid puts the diagram on the clipboard");
    assert!(copied.starts_with("erDiagram\n"), "{copied}");
    assert!(copied.contains("PUBLIC_CUSTOMERS {"), "{copied}");
    assert!(copied.contains("INTEGER ID PK"), "{copied}");
    assert!(copied.contains("INTEGER CUSTOMER_ID FK"), "{copied}");
    assert!(
        copied.contains("PUBLIC_CUSTOMERS ||--o{ PUBLIC_ORDERS : \"FK_ORDERS_CUSTOMER\""),
        "{copied}"
    );
}
