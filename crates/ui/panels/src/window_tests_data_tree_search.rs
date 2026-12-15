//! T-2074: type-to-search in the Database tree. Typing over the focused tree opens its
//! filter with the typed letters, the smart filter ranks the tables and opens the best
//! match on Enter; Escape closes the filter and lists the whole tree again.
//!
//! `cargo test -p panels window_tests_data_tree_search`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_tree::Entry;
use crate::window_tests::{
    click, draw, open_window, press, sample_project, type_text, wait_for_signal,
};

const SOURCE: &str = "owners";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind: DriverKind::H2,
        url: "mem:petclinic".into(),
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

fn orders() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "ORDERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", true),
            column("TOTAL", "DECIMAL(10,2)", false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn test_table() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "TEST_DATA_BASE_TABLE".into(),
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

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool with a scripted source that holds the tables, the tree expanded.
fn source_with(
    cx: &mut TestAppContext,
    name: &str,
    tables: Vec<Table>,
) -> (gpui::WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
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
            ResultSet::default(),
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
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    (window, panel)
}

fn entries(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<Entry> {
    panel.read_with(cx, |panel, _| panel.tree_entries_for_test())
}

#[ui_kit::gpui::test]
fn typing_over_the_tree_filters_it_and_enter_opens_the_best_match(cx: &mut TestAppContext) {
    let (window, panel) = source_with(cx, "data-tree-search", vec![orders(), test_table()]);
    assert!(
        entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-table-ORDERS"),
        "the tree lists the tables before the filter"
    );
    // A click on the tree leaves the cursor on the source, so the filter has to move it to
    // the match.
    click(cx, window, "database-source-owners");
    draw(cx, window);
    assert!(
        !panel.read_with(cx, |panel, _| panel.tree_filter_open_for_test()),
        "the filter starts closed"
    );

    type_text(cx, window, "test_table");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.tree_filter_open_for_test()),
        "typing over the tree opens the filter"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.tree_filter_text_for_test()),
        "test_table",
        "the typed letters go into the filter"
    );
    let rows = entries(cx, &panel);
    assert!(
        rows.iter()
            .any(|row| row.id == "database-table-TEST_DATA_BASE_TABLE"),
        "the smart filter finds TEST_DATA_BASE_TABLE: {rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.id == "database-table-ORDERS"),
        "the filter hides tables that do not match: {rows:#?}"
    );
    let cursor = panel.read_with(cx, |panel, _| panel.tree_cursor_for_test());
    assert_eq!(
        cursor
            .as_ref()
            .and_then(|path| path.last())
            .map(String::as_str),
        Some("database-table-TEST_DATA_BASE_TABLE"),
        "the cursor stands on the best match: {cursor:?}"
    );

    // Backspace edits the filter, and the next letter keeps typing into it.
    press(cx, window, "backspace");
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.tree_filter_text_for_test()),
        "test_tabl",
        "Backspace takes back the last character"
    );
    type_text(cx, window, "e");
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.tree_filter_text_for_test()),
        "test_table",
        "typing continues in the open filter"
    );

    press(cx, window, "enter");
    wait_for_signal(cx, "the data of the best match", |cx| {
        panel.read_with(cx, |panel, cx| {
            panel
                .data_view_for_test(&SourceId::new(SOURCE), &test_table(), cx)
                .is_some()
        })
    });
}

#[ui_kit::gpui::test]
fn escape_closes_the_filter_and_returns_the_whole_tree(cx: &mut TestAppContext) {
    let (window, panel) = source_with(cx, "data-tree-search-escape", vec![orders(), test_table()]);

    type_text(cx, window, "test_table");
    draw(cx, window);
    assert!(
        !entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-table-ORDERS"),
        "the filter hides ORDERS before Escape"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !panel.read_with(cx, |panel, _| panel.tree_filter_open_for_test()),
        "Escape closes the filter"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.tree_filter_text_for_test()),
        "",
        "Escape drops the text of the filter"
    );
    let rows = entries(cx, &panel);
    assert!(
        rows.iter().any(|row| row.id == "database-table-ORDERS"),
        "Escape lists ORDERS again: {rows:#?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.id == "database-table-TEST_DATA_BASE_TABLE"),
        "Escape lists TEST_DATA_BASE_TABLE again: {rows:#?}"
    );
}

#[ui_kit::gpui::test]
fn ctrl_f_still_opens_the_tree_filter(cx: &mut TestAppContext) {
    let (window, panel) = source_with(cx, "data-tree-search-ctrl-f", vec![orders(), test_table()]);

    press(cx, window, "ctrl-f");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.tree_filter_open_for_test()),
        "Ctrl+F opens the filter of the tree"
    );
    type_text(cx, window, "ord");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(rows.iter().any(|row| row.id == "database-table-ORDERS"));
    assert!(
        !rows
            .iter()
            .any(|row| row.id == "database-table-TEST_DATA_BASE_TABLE"),
        "the filter hides tables that do not match: {rows:#?}"
    );
}
