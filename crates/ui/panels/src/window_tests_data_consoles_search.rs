//! T-2117: Search Everywhere (Double Shift) finds the SQL consoles of the Database tool under
//! the SQL Consoles group, open or closed, and Enter opens or switches to the console tab.
//!
//! `cargo test -p panels window_tests_data_consoles_search`
//!
//! No database is connected: the panel gets a scripted source with its tables.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::palette::Palette;
use crate::window_tests::{
    active_path, bounds_of, draw, open_window, press, sample_project, type_text, wait_for_signal,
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

fn test_table() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "TEST_DATA_BASE_TABLE".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", true),
            column("TITLE", "VARCHAR(80)", false),
        ],
        ..Table::default()
    }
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
            vec![test_table()],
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

/// Creates `console-2.sql` beside the first console and a named `datagrip-console.sql`.
fn consoles(
    panel: &gpui::Entity<DatabasePanel>,
    cx: &mut TestAppContext,
) -> (PathBuf, PathBuf, PathBuf) {
    let state = panel.read_with(cx, |panel, _| panel.state_dir_for_test());
    let first = panel
        .read_with(cx, |panel, _| panel.console_files())
        .into_iter()
        .next()
        .expect("the source has its first console")
        .path;
    let second = database::new_console(&state, &SourceId::new(SOURCE)).unwrap();
    let datagrip =
        database::next_named_console_path(&state, &SourceId::new(SOURCE), "datagrip-console");
    fs::create_dir_all(datagrip.parent().unwrap()).unwrap();
    fs::write(&datagrip, "select 1;\n").unwrap();
    (first, second, datagrip)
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

fn close_palette(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!palette_open(cx, window), "Escape closes the palette");
}

fn wait_active(cx: &mut TestAppContext, window: WindowHandle<Workspace>, path: &Path) {
    wait_for_signal(cx, "the active console tab", |cx| {
        draw(cx, window);
        active_path(cx, window).as_deref() == Some(path)
    });
    draw(cx, window);
}

#[gpui::test]
fn search_everywhere_lists_sql_consoles_by_name_and_source(cx: &mut TestAppContext) {
    let (window, panel) = source_window(cx, "data-consoles-search-names");
    let (first, second, datagrip) = consoles(&panel, cx);
    assert_eq!(first.file_name().unwrap(), "console.sql");
    assert_eq!(second.file_name().unwrap(), "console-2.sql");
    assert_eq!(datagrip.file_name().unwrap(), "datagrip-console.sql");

    let found = open_everywhere(cx, window, "console");
    assert!(
        found.iter().any(|(title, _)| title == "SQL Consoles"),
        "the rows are grouped under SQL Consoles: {found:?}"
    );
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "console" && detail.starts_with("PetClinic")),
        "the first console is found with its source: {found:?}"
    );
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "console 2" && detail.starts_with("PetClinic")),
        "the second console has a readable name and its source: {found:?}"
    );
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "datagrip-console" && detail.starts_with("PetClinic")),
        "the named console is found by its name: {found:?}"
    );
    let matched = palette(cx, window).read_with(cx, |palette, _| palette.rows_matched());
    for title in ["console", "console 2", "datagrip-console"] {
        let positions = matched
            .iter()
            .find(|(row, _)| row == title)
            .map(|(_, positions)| positions.clone())
            .unwrap_or_default();
        assert!(
            !positions.is_empty(),
            "the matched letters of {title} are highlighted"
        );
    }
    close_palette(cx, window);

    // The name of a named console finds it.
    let found = open_everywhere(cx, window, "datagrip");
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "datagrip-console" && detail.starts_with("PetClinic")),
        "the query finds the named console: {found:?}"
    );
    close_palette(cx, window);

    // The name of the source finds every console of that source.
    let found = open_everywhere(cx, window, "PetClinic");
    assert!(
        found.iter().any(|(title, _)| title == "SQL Consoles"),
        "the console group is shown for a source name: {found:?}"
    );
    for title in ["console", "console 2", "datagrip-console"] {
        assert!(
            found
                .iter()
                .any(|(row, detail)| row == title && detail.starts_with("PetClinic")),
            "the source name finds {title}: {found:?}"
        );
    }
    close_palette(cx, window);

    // A query that matches no console shows neither the group nor its rows.
    let found = open_everywhere(cx, window, "zzzznothingmatches");
    assert!(
        !found.iter().any(|(title, _)| title == "SQL Consoles"),
        "no console group without a match: {found:?}"
    );
    assert!(
        !found.iter().any(|(title, _)| matches!(
            title.as_str(),
            "console" | "console 2" | "datagrip-console"
        )),
        "no console rows without a match: {found:?}"
    );
    close_palette(cx, window);

    // Database objects are still found beside the consoles.
    let found = open_everywhere(cx, window, "test_table");
    assert!(
        found
            .iter()
            .any(|(title, detail)| title == "TEST_DATA_BASE_TABLE" && detail.starts_with("Table")),
        "the Database group still lists the table: {found:?}"
    );
    assert!(
        found.iter().any(|(title, _)| title == "Database"),
        "the table rows stay grouped under Database: {found:?}"
    );
    assert!(
        !found.iter().any(|(title, _)| title == "SQL Consoles"),
        "a query that matches no console has no SQL Consoles group: {found:?}"
    );
}

#[gpui::test]
fn enter_on_a_console_row_opens_and_switches_its_tab(cx: &mut TestAppContext) {
    let (window, panel) = source_window(cx, "data-consoles-search-open");
    let (_first, second, datagrip) = consoles(&panel, cx);
    assert!(datagrip.exists(), "the named console file exists");

    // Enter on a closed console opens it in a tab.
    let found = open_everywhere(cx, window, "datagrip");
    assert!(
        found.iter().any(|(title, _)| title == "datagrip-console"),
        "the closed console is found: {found:?}"
    );
    press(cx, window, "enter");
    draw(cx, window);
    assert!(!palette_open(cx, window), "Enter closes Search Everywhere");
    wait_active(cx, window, &datagrip);
    assert!(datagrip.exists(), "the console file exists");
    window
        .read_with(cx, |workspace, _| {
            workspace
                .open_tabs()
                .into_iter()
                .flatten()
                .any(|path| path == datagrip)
        })
        .unwrap();
    assert!(
        window
            .read_with(cx, |workspace, _| {
                workspace
                    .open_tabs()
                    .into_iter()
                    .flatten()
                    .any(|path| path == datagrip)
            })
            .unwrap(),
        "the console is open in a tab"
    );

    // Enter on another console switches the active tab to it.
    let found = open_everywhere(cx, window, "console 2");
    assert!(
        found.iter().any(|(title, _)| title == "console 2"),
        "the second console is found: {found:?}"
    );
    press(cx, window, "enter");
    draw(cx, window);
    assert!(!palette_open(cx, window), "Enter closes Search Everywhere");
    wait_active(cx, window, &second);

    // The open console is marked in the detail and Enter switches back to it.
    let found = open_everywhere(cx, window, "datagrip");
    let detail = found
        .iter()
        .find(|(title, _)| title == "datagrip-console")
        .map(|(_, detail)| detail.clone())
        .expect("the open console is found");
    assert!(
        detail.contains("PetClinic") && detail.contains("open"),
        "the open console shows its source and the open mark: {detail:?}"
    );
    press(cx, window, "enter");
    draw(cx, window);
    assert!(!palette_open(cx, window), "Enter closes Search Everywhere");
    wait_active(cx, window, &datagrip);
}
