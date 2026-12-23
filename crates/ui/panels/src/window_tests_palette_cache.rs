//! T-2124: Search Everywhere builds the database objects and SQL consoles snapshot once per
//! open popup and reuses it for every later query, and a new popup builds a fresh snapshot.
//!
//! `cargo test -p panels window_tests_palette_cache`
//!
//! No database is connected: the panel gets a scripted source with its tables.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind};
use keymap::workspace as keys;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::palette::Palette;
use crate::window_tests::{
    bounds_of, draw, open_palette, open_window, press, sample_project, type_text, wait_for_signal,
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

fn table(name: &str, columns: Vec<Column>) -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: name.into(),
        kind: TableKind::Table,
        columns,
        ..Table::default()
    }
}

fn test_table() -> Table {
    table(
        "TEST_DATA_BASE_TABLE",
        vec![
            column("ID", "INTEGER", true),
            column("TITLE", "VARCHAR(80)", false),
        ],
    )
}

fn orders() -> Table {
    table(
        "ORDERS",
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

fn open_everywhere_empty(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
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
}

fn clear_query(cx: &mut TestAppContext, window: WindowHandle<Workspace>, length: usize) {
    let keys = vec!["backspace"; length].join(" ");
    press(cx, window, &keys);
    draw(cx, window);
}

fn close_palette(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!palette_open(cx, window), "Escape closes the palette");
}

#[gpui::test]
fn search_everywhere_reuses_database_and_console_cache_between_queries(cx: &mut TestAppContext) {
    let (window, panel) = source_window(cx, "palette-cache-reuse");
    let state = panel.read_with(cx, |panel, _| panel.state_dir_for_test());
    let console = database::new_console(&state, &SourceId::new(SOURCE)).unwrap();
    assert_eq!(console.file_name().unwrap(), "console-2.sql");

    open_everywhere_empty(cx, window);
    let builds = palette(cx, window).read_with(cx, |palette, _| {
        (
            palette.database_cache_builds_for_test(),
            palette.console_cache_builds_for_test(),
        )
    });
    assert_eq!(builds, (0, 0), "an empty query builds neither snapshot");

    type_text(cx, window, "test_table");
    draw(cx, window);
    let found = rows(cx, window);
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "TEST_DATA_BASE_TABLE" && detail.starts_with("Table")),
        "the Database group lists the table: {found:?}"
    );
    let builds = palette(cx, window).read_with(cx, |palette, _| {
        (
            palette.database_cache_builds_for_test(),
            palette.console_cache_builds_for_test(),
        )
    });
    assert_eq!(builds, (1, 1), "the first query builds each snapshot once");

    clear_query(cx, window, "test_table".len());
    type_text(cx, window, "orders");
    draw(cx, window);
    let found = rows(cx, window);
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "ORDERS" && detail.starts_with("Table")),
        "the changed query finds the other table: {found:?}"
    );
    let builds = palette(cx, window).read_with(cx, |palette, _| {
        (
            palette.database_cache_builds_for_test(),
            palette.console_cache_builds_for_test(),
        )
    });
    assert_eq!(builds, (1, 1), "a changed query reuses the snapshots");

    clear_query(cx, window, "orders".len());
    type_text(cx, window, "console 2");
    draw(cx, window);
    let found = rows(cx, window);
    assert!(
        found.iter().any(|(title, _)| title == "SQL Consoles"),
        "the rows are grouped under SQL Consoles: {found:?}"
    );
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "console 2" && detail.starts_with("PetClinic")),
        "the changed query finds the console: {found:?}"
    );
    let builds = palette(cx, window).read_with(cx, |palette, _| {
        (
            palette.database_cache_builds_for_test(),
            palette.console_cache_builds_for_test(),
        )
    });
    assert_eq!(
        builds,
        (1, 1),
        "a console query reuses the snapshots as well"
    );
}

#[gpui::test]
fn reopening_search_everywhere_builds_a_fresh_cache(cx: &mut TestAppContext) {
    let (window, panel) = source_window(cx, "palette-cache-reopen");
    let state = panel.read_with(cx, |panel, _| panel.state_dir_for_test());

    open_everywhere_empty(cx, window);
    let first = palette(cx, window);
    type_text(cx, window, "test_table");
    draw(cx, window);
    assert!(
        rows(cx, window)
            .iter()
            .any(|(title, _)| title == "TEST_DATA_BASE_TABLE"),
        "the first popup finds the table"
    );
    assert_eq!(
        first.read_with(cx, |palette, _| palette.database_cache_builds_for_test()),
        1
    );
    close_palette(cx, window);

    let console = database::new_console(&state, &SourceId::new(SOURCE)).unwrap();
    assert_eq!(console.file_name().unwrap(), "console-2.sql");

    open_everywhere_empty(cx, window);
    let second = palette(cx, window);
    assert_ne!(
        first.entity_id(),
        second.entity_id(),
        "Double Shift creates a new palette"
    );
    let builds = second.read_with(cx, |palette, _| {
        (
            palette.database_cache_builds_for_test(),
            palette.console_cache_builds_for_test(),
        )
    });
    assert_eq!(builds, (0, 0), "the new popup starts without snapshots");

    type_text(cx, window, "console 2");
    draw(cx, window);
    let found = rows(cx, window);
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "console 2" && detail.starts_with("PetClinic")),
        "the new popup sees the console created after the first one closed: {found:?}"
    );
    let builds = second.read_with(cx, |palette, _| {
        (
            palette.database_cache_builds_for_test(),
            palette.console_cache_builds_for_test(),
        )
    });
    assert_eq!(
        builds,
        (1, 1),
        "the new popup builds its own snapshots once"
    );
}

#[gpui::test]
fn search_everywhere_does_not_build_database_cache_for_files(cx: &mut TestAppContext) {
    let (window, _panel) = source_window(cx, "palette-cache-files");
    open_palette(cx, window, keys::GOTO_FILE);
    type_text(cx, window, "notes");
    draw(cx, window);
    let found = rows(cx, window);
    assert!(
        found.iter().any(|(title, _)| title == "notes.txt"),
        "Go to File still finds the file: {found:?}"
    );
    let builds = palette(cx, window).read_with(cx, |palette, _| {
        (
            palette.database_cache_builds_for_test(),
            palette.console_cache_builds_for_test(),
        )
    });
    assert_eq!(
        builds,
        (0, 0),
        "Go to File neither builds nor uses the database snapshots"
    );
}
