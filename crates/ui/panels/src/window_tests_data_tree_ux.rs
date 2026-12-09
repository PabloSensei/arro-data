//! T-2015: the Database Explorer of Arro Data lists every database of the server, filters by
//! table name and opens the rows of a table on a double click without opening the table node
//! in the tree. The chevron of a table and the Right key keep the fold of the node, as in the
//! IDE.
//!
//! `cargo test -p panels window_tests_data_tree_ux`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, Event, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui::{
    self, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext,
    WindowHandle,
};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_tree::Entry;
use crate::window_tests::{
    bounds_of, click, draw, open_window, press, sample_project, type_text, wait_for_signal,
};

const SOURCE: &str = "owners";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind: DriverKind::PostgreSql,
        url: "jdbc:postgresql://localhost:5432/".into(),
        user: "sa".into(),
        module: None,
        driver_jar: None,
    }
}

fn column(name: &str, type_name: &str, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Integer,
        nullable: !primary_key,
        primary_key,
    }
}

/// `PUBLIC.OWNERS` with an id and a name.
fn owners() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", true),
            column("NAME", "VARCHAR(40)", false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn vets() -> Table {
    Table {
        name: "VETS".into(),
        ..owners()
    }
}

/// One row of `OWNERS`, as the scripted connection answers a page.
fn page() -> ResultSet {
    ResultSet {
        columns: vec![column("ID", "INTEGER", true)],
        rows: vec![vec![Value::Integer(1)]],
        update_count: None,
        truncated: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool and gives the panel a scripted source with the tables.
fn open_source(
    cx: &mut TestAppContext,
    name: &str,
    tables: Vec<Table>,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            tables,
            page(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    wait_for_signal(cx, "the tables of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            !panel.tables(&SourceId::new(SOURCE)).is_empty()
        })
    });
    draw(cx, window);
    (window, panel)
}

fn entries(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<Entry> {
    panel.read_with(cx, |panel, _| panel.tree_entries_for_test())
}

fn find<'a>(entries: &'a [Entry], id: &str) -> &'a Entry {
    entries
        .iter()
        .find(|entry| entry.id == id)
        .unwrap_or_else(|| panic!("no row {id} in {entries:#?}"))
}

/// A press and a release of the left button on the element, with the click count given.
fn left_click(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    name: &'static str,
    clicks: usize,
) {
    let position = bounds_of(cx, window, name).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: clicks,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: clicks,
    });
    cx.run_until_parked();
    draw(cx, window);
}

#[ui_kit::gpui::test]
fn a_double_click_opens_the_rows_of_a_table_without_opening_its_node(cx: &mut TestAppContext) {
    let (window, panel) = open_source(cx, "data-tree-ux-double", vec![owners()]);
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);

    let rows = entries(cx, &panel);
    assert!(
        !find(&rows, "database-table-OWNERS").open,
        "a table starts closed: {rows:#?}"
    );

    left_click(cx, window, "database-table-OWNERS", 2);
    wait_for_signal(cx, "the rows of the table", |cx| {
        panel.read_with(cx, |panel, cx| {
            panel
                .data_view_for_test(&SourceId::new(SOURCE), &owners(), cx)
                .is_some()
        })
    });
    draw(cx, window);

    let rows = entries(cx, &panel);
    assert!(
        !find(&rows, "database-table-OWNERS").open,
        "a double click opens the rows of the table, not its node: {rows:#?}"
    );
    assert!(
        !rows
            .iter()
            .any(|row| row.id == "database-part-OWNERS-columns"),
        "the parts of the table are listed though its node is closed: {rows:#?}"
    );

    // A single click only selects the row.
    click(cx, window, "database-table-OWNERS");
    draw(cx, window);
    assert!(
        !find(&entries(cx, &panel), "database-table-OWNERS").open,
        "a single click opens the node of the table"
    );

    // The chevron opens the columns of the table.
    click(cx, window, "database-table-OWNERS-chevron");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        find(&rows, "database-table-OWNERS").open,
        "the chevron does not open the table: {rows:#?}"
    );
    let id = find(&rows, "database-column-OWNERS-ID");
    assert_eq!(id.hint.as_deref(), Some("INTEGER"));
}

#[ui_kit::gpui::test]
fn the_filter_opens_the_branches_of_a_matching_table(cx: &mut TestAppContext) {
    let (window, panel) = open_source(cx, "data-tree-ux-filter", vec![owners(), vets()]);
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    assert!(
        entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-table-VETS"),
        "the tree does not list the table before the filter"
    );

    // Collapse All folds the source; the filter has to open it again for its match.
    click(cx, window, "database-collapse-all");
    draw(cx, window);
    assert!(
        !entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-table-VETS"),
        "Collapse All left the table on screen"
    );

    // Ctrl+F over the tree opens its filter field.
    press(cx, window, "ctrl-f");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.tree_filter_open_for_test()),
        "Ctrl+F does not open the filter of the tree"
    );
    type_text(cx, window, "vet");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        find(&rows, "database-source-owners").open,
        "the filter does not open the source: {rows:#?}"
    );
    assert!(
        rows.iter().any(|row| row.id == "database-schema-PUBLIC"),
        "the filter does not list the schema of the match: {rows:#?}"
    );
    assert!(
        rows.iter().any(|row| row.id == "database-table-VETS"),
        "the filter does not list the matching table: {rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.id == "database-table-OWNERS"),
        "the filter lists a table that does not match: {rows:#?}"
    );

    // Enter opens the data of the first match.
    press(cx, window, "enter");
    wait_for_signal(cx, "the rows of the matching table", |cx| {
        panel.read_with(cx, |panel, cx| {
            panel
                .data_view_for_test(&SourceId::new(SOURCE), &vets(), cx)
                .is_some()
        })
    });
}

#[ui_kit::gpui::test]
fn the_source_lists_every_database_and_refresh_reads_the_list_again(cx: &mut TestAppContext) {
    let (window, panel) = open_source(cx, "data-tree-ux-databases", vec![owners()]);
    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::SchemaDone {
                id: 1,
                truncated: false,
                partial: false,
                current_schema: Some("PUBLIC".into()),
                databases: vec!["app_db".into(), "analytics".into()],
            },
            cx,
        );
    });
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);

    let rows = entries(cx, &panel);
    let app = find(&rows, "database-database-app_db");
    assert_eq!(app.depth, 1);
    assert_eq!(app.label, "app_db");
    let analytics = find(&rows, "database-database-analytics");
    assert_eq!(analytics.depth, 1);
    assert_eq!(analytics.label, "analytics");
    assert_eq!(
        find(&rows, "database-source-owners").hint.as_deref(),
        Some("2"),
        "the source does not count its databases: {rows:#?}"
    );

    // Refresh reads the schema and the databases of the server again.
    panel.update(cx, |panel, _| {
        panel.scripted_schema_databases_for_test(vec![vec![
            "app_db".into(),
            "analytics".into(),
            "new_db".into(),
        ]]);
    });
    click(cx, window, "database-refresh");
    draw(cx, window);
    wait_for_signal(cx, "the database the refresh read", |cx| {
        entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-database-new_db")
    });

    let rows = entries(cx, &panel);
    for name in ["app_db", "analytics", "new_db"] {
        assert!(
            rows.iter()
                .any(|row| row.id == format!("database-database-{name}")),
            "the tree does not list {name}: {rows:#?}"
        );
    }
}
