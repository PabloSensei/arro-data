//! T-2075: Search Everywhere (Double Shift) finds the objects of the Database tool beside
//! the files, actions and settings, and Enter opens the data of a table, view or column.
//!
//! `cargo test -p panels window_tests_data_search_everywhere`
//!
//! No database is connected: the panel gets a scripted source with its tables.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::palette::Palette;
use crate::window_tests::{
    bounds_of, draw, open_window, press, sample_project, type_text, wait_for_signal,
};
use crate::window_tests_ui::double_shift;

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
        kind: ColumnKind::Other,
        nullable: !primary_key,
        primary_key,
    }
}

fn table(name: &str, kind: TableKind, columns: Vec<Column>) -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: name.into(),
        kind,
        columns,
        ..Table::default()
    }
}

fn test_table() -> Table {
    table(
        "TEST_DATA_BASE_TABLE",
        TableKind::Table,
        vec![
            column("ID", "INTEGER", true),
            column("TITLE", "VARCHAR(80)", false),
        ],
    )
}

fn orders() -> Table {
    table(
        "ORDERS",
        TableKind::Table,
        vec![
            column("ID", "INTEGER", true),
            column("TOTAL", "NUMERIC", false),
        ],
    )
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the window with the Database tool and a scripted source of PetClinic.
fn source_window(
    cx: &mut TestAppContext,
    name: &str,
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
            vec![test_table(), orders()],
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
    (window, panel)
}

fn palette(cx: &TestAppContext, window: WindowHandle<Workspace>) -> gpui::Entity<Palette> {
    let view = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .expect("a popup is open");
    view.downcast::<Palette>()
        .expect("the popup is the palette")
}

fn rows(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<(String, String)> {
    palette(cx, window).read_with(cx, |palette, _| palette.rows_text())
}

fn palette_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds("palette").is_some()
}

fn open_everywhere(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    query: &str,
) -> Vec<(String, String)> {
    wait_for_signal(cx, "Search Everywhere to open", |cx| {
        if !palette_open(cx, window) {
            double_shift(cx, window);
            draw(cx, window);
        }
        palette_open(cx, window)
    });
    assert!(
        bounds_of(cx, window, "palette").size.height > ui_kit::px(0.),
        "Double Shift opens Search Everywhere"
    );
    type_text(cx, window, query);
    draw(cx, window);
    rows(cx, window)
}

#[ui_kit::gpui::test]
fn search_everywhere_finds_a_table_and_enter_opens_its_data(cx: &mut TestAppContext) {
    let (window, panel) = source_window(cx, "data-search-everywhere-table");

    let found = open_everywhere(cx, window, "test_table");
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "TEST_DATA_BASE_TABLE" && detail.starts_with("Table")),
        "the Database group lists the table: {found:?}"
    );
    assert!(
        found.iter().any(|(title, _)| title == "Database"),
        "the rows are grouped under Database: {found:?}"
    );
    let matched = palette(cx, window).read_with(cx, |palette, _| palette.rows_matched());
    let positions = matched
        .into_iter()
        .find(|(title, _)| title == "TEST_DATA_BASE_TABLE")
        .map(|(_, positions)| positions)
        .unwrap_or_default();
    assert!(!positions.is_empty(), "the matched letters are highlighted");

    press(cx, window, "enter");
    cx.run_until_parked();
    draw(cx, window);
    assert!(!palette_open(cx, window), "Enter closes Search Everywhere");
    let table = test_table();
    wait_for_signal(cx, "the data of the table", |cx| {
        panel.read_with(cx, |panel, cx| {
            panel
                .data_view_for_test(&SourceId::new(SOURCE), &table, cx)
                .is_some()
        })
    });
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, cx| {
            panel
                .data_view_for_test(&SourceId::new(SOURCE), &table, cx)
                .is_some()
        }),
        "Enter opens the rows of the table in a data tab"
    );
}

#[ui_kit::gpui::test]
fn search_everywhere_finds_columns_schemas_and_actions(cx: &mut TestAppContext) {
    let (window, panel) = source_window(cx, "data-search-everywhere-kinds");

    // A column of the table, with its kind and its type in the detail.
    let found = open_everywhere(cx, window, "title");
    assert!(
        found.iter().any(|(title, detail)| {
            title == "TITLE" && detail.starts_with("Column") && detail.contains("TITLE")
        }),
        "the column is found: {found:?}"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!palette_open(cx, window), "Escape closes the palette");

    // Enter on the column opens the data of its table.
    let found = open_everywhere(cx, window, "TEST_DATA_BASE_TABLE.TITLE");
    assert!(
        found.iter().any(|(title, detail)| {
            title == "TITLE" && detail.starts_with("Column") && detail.contains("TITLE")
        }),
        "the qualified name finds the column: {found:?}"
    );
    press(cx, window, "enter");
    cx.run_until_parked();
    draw(cx, window);
    assert!(!palette_open(cx, window), "Enter closes the palette");
    let table = test_table();
    wait_for_signal(cx, "the data of the table of the column", |cx| {
        panel.read_with(cx, |panel, cx| {
            panel
                .data_view_for_test(&SourceId::new(SOURCE), &table, cx)
                .is_some()
        })
    });

    // A schema of the source.
    let found = open_everywhere(cx, window, "PUBLIC");
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "PUBLIC" && detail.starts_with("Schema")),
        "the schema is found: {found:?}"
    );
    press(cx, window, "enter");
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        !palette_open(cx, window),
        "Enter on a schema closes Search Everywhere without panic"
    );

    // An action beside the database objects.
    let found = open_everywhere(cx, window, "Data Sources");
    assert!(
        found
            .iter()
            .any(|(title, _)| title.contains("Data Sources")),
        "the action is found beside the database objects: {found:?}"
    );

    // A query without a match leaves the palette open and Escape closes it.
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!palette_open(cx, window), "Escape closes the palette");
    let found = open_everywhere(cx, window, "zzzznothingmatches");
    assert!(
        !found
            .iter()
            .any(|(title, _)| title == "TEST_DATA_BASE_TABLE"),
        "nothing matches: {found:?}"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !palette_open(cx, window),
        "Escape closes the palette after an empty query"
    );
}
