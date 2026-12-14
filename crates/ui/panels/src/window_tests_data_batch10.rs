//! T-2032: the Database window uses the pieces of the batch. The menu of a table opens the
//! Generate Data dialog, and its two answers send the rows to the source or to the console.
//! The result grid turns its rows and columns, its cell menu opens the statistics of a
//! column and a top value filters the grid. The bar over a console inserts a snippet, the
//! data grid opens the statistics of a column of its page, and the options menu moves the
//! connections of the project to the clipboard and back.
//!
//! No database is reached: the source answers through the scripted connection of the window
//! tests.
//!
//! `cargo test -p panels window_tests_data_batch10`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, SourceStore, Table, TableKind,
    Value,
};
use editor_view::EditorView;
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_generator::DataGeneratorDialog;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_stats::ColumnStatsModal;
use crate::window_tests::{
    bounds_of, click, click_header_button, draw, open_path, open_window, press, sample_project,
    wait_for_signal,
};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};
use crate::window_tests_menus::click_menu_row;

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

fn column(name: &str, type_name: &str, kind: ColumnKind, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind,
        nullable: !primary_key,
        primary_key,
    }
}

fn tables() -> Vec<Table> {
    vec![Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", ColumnKind::Integer, true),
            column("NAME", "VARCHAR", ColumnKind::Text, false),
            column("AGE", "INTEGER", ColumnKind::Integer, false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }]
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the window, shows Database and gives its source a scripted connection with the
/// table the tests work on.
fn tree(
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
            tables(),
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    wait_for_signal(cx, "the table of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            !panel.tables(&SourceId::new(SOURCE)).is_empty()
        })
    });
    draw(cx, window);
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    (window, panel)
}

/// The source and its console with `text`, open in a tab.
fn console_open(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
    text: &str,
) -> std::path::PathBuf {
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    fs::write(&console, text).unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
    console
}

/// The right button, as the menu of a row or a cell opens on it.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// Whether an element is drawn, for a test that does not need its place.
fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// The text of the probe of a control in the last frame.
fn label_of(name: &str) -> String {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(control, _)| control == name)
        .and_then(|(_, probe)| probe.label)
        .map(|label| label.to_string())
        .unwrap_or_default()
}

fn overlay_is<T: 'static>(cx: &TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .is_some_and(|view| view.downcast::<T>().is_ok())
}

fn dialog_of(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<DataGeneratorDialog>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DataGeneratorDialog>().ok())
}

fn stats_of(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<ColumnStatsModal>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ColumnStatsModal>().ok())
}

/// The text of the file of an editor tab.
fn editor_text(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
    path: &Path,
) -> Option<String> {
    let view = window
        .read_with(cx, |workspace, _| workspace.view_of(path))
        .ok()
        .flatten()?
        .downcast::<EditorView>()
        .ok()?;
    view.read_with(cx, |view, _| view.text())
}

fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[ui_kit::gpui::test]
fn the_table_menu_generates_rows_and_sends_them_to_the_source_or_the_console(
    cx: &mut TestAppContext,
) {
    let (window, panel) = tree(cx, "database-data-batch10-generator");

    right_click(cx, window, "database-table-OWNERS");
    click_menu_row(cx, window, "Generate Test Data…");
    draw(cx, window);
    assert!(
        overlay_is::<DataGeneratorDialog>(cx, window),
        "Generate Test Data… opens the dialog"
    );
    let dialog = dialog_of(cx, window).expect("the dialog is open");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.row_count_for_test()),
        100,
        "the dialog starts with the rows its plan names"
    );

    click(cx, window, "database-generator-run");
    wait_for_signal(cx, "the INSERT of the generator", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .queries_for_test()
                .iter()
                .any(|(sql, _)| sql.starts_with("INSERT INTO"))
        })
    });
    draw(cx, window);
    assert!(
        !overlay_is::<DataGeneratorDialog>(cx, window),
        "the dialog closes once the rows are sent"
    );

    // The second answer puts the same statements into the console of the source.
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    right_click(cx, window, "database-table-OWNERS");
    click_menu_row(cx, window, "Generate Test Data…");
    draw(cx, window);
    click(cx, window, "database-generator-console");
    wait_for_signal(cx, "the INSERT in the console", |cx| {
        editor_text(cx, window, &console)
            .or_else(|| fs::read_to_string(&console).ok())
            .is_some_and(|text| text.contains("INSERT INTO"))
    });
    let text = editor_text(cx, window, &console)
        .or_else(|| fs::read_to_string(&console).ok())
        .expect("the console is read");
    assert!(
        text.contains("INSERT INTO"),
        "the console has the rows: {text}"
    );
    assert!(
        !overlay_is::<DataGeneratorDialog>(cx, window),
        "the dialog closes once the console is asked"
    );
}

#[ui_kit::gpui::test]
fn the_result_turns_and_its_column_opens_the_statistics_that_filter_it(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-data-batch10-result");
    let _console = console_open(cx, window, &panel, "SELECT id, name FROM owners;\n");
    panel.update(cx, |panel, _| {
        panel.scripted_console_replies_for_test(vec![ResultSet {
            columns: vec![
                column("ID", "INTEGER", ColumnKind::Integer, true),
                column("NAME", "VARCHAR", ColumnKind::Text, false),
            ],
            rows: vec![
                vec![Value::Integer(1), Value::Text("Ann".into())],
                vec![Value::Integer(2), Value::Text("Ann".into())],
                vec![Value::Integer(3), Value::Text("Bob".into())],
            ],
            update_count: None,
            truncated: false,
        }]);
    });
    draw(cx, window);
    click(cx, window, "database-sql-execute");
    wait_for_signal(cx, "the result of the console", |cx| {
        panel.read_with(cx, |panel, _| !panel.results_for_test().is_empty())
    });
    draw(cx, window);
    assert!(
        shown(cx, window, "database-cell-0-1"),
        "the result grid shows"
    );

    click(cx, window, "database-result-transpose");
    draw(cx, window);
    assert!(
        shown(cx, window, "database-result-transposed-name-0"),
        "Transpose puts the columns down the grid"
    );
    assert!(
        shown(cx, window, "database-result-transposed-head-1"),
        "the rows of the result are the columns of the turned grid"
    );
    assert!(
        !shown(cx, window, "database-cell-0-1"),
        "the unturned cell is gone"
    );

    click(cx, window, "database-result-transpose");
    draw(cx, window);
    assert!(
        shown(cx, window, "database-cell-0-1"),
        "Transpose turns the grid back"
    );

    // The header of a column opens the same statistics over the whole column.
    right_click(cx, window, "database-result-head-1");
    click_menu_row(cx, window, "Column Statistics…");
    draw(cx, window);
    let stats = stats_of(cx, window).expect("the statistics window is open");
    assert_eq!(
        stats.read_with(cx, |stats, _| stats.profile_for_test().column_name.clone()),
        "NAME",
        "the header names its column to the window"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !overlay_is::<ColumnStatsModal>(cx, window),
        "Escape closes the statistics window"
    );

    right_click(cx, window, "database-cell-0-1");
    click_menu_row(cx, window, "Column Statistics…");
    draw(cx, window);
    assert!(
        overlay_is::<ColumnStatsModal>(cx, window),
        "Column Statistics… opens the window of the column"
    );
    let stats = stats_of(cx, window).expect("the statistics window is open");
    let profile = stats.read_with(cx, |stats, _| stats.profile_for_test().clone());
    assert_eq!(profile.column_name, "NAME");
    assert_eq!(profile.total_rows, 3);
    assert_eq!(
        profile
            .top_values
            .first()
            .map(|value| value.display.as_str()),
        Some("Ann"),
        "the most frequent value leads the list"
    );
    assert!(
        shown(cx, window, "database-col-stats-total"),
        "the summary of the column is drawn"
    );

    click(cx, window, "database-col-stats-top-0");
    draw(cx, window);
    assert!(
        !overlay_is::<ColumnStatsModal>(cx, window),
        "a top value closes the window"
    );
    assert!(
        shown(cx, window, "database-result-find"),
        "a top value opens the filter of the result"
    );
    assert_eq!(
        label_of("database-result-filter-count-text"),
        "2 / 3 rows",
        "the filter keeps the rows that hold the value"
    );
}

#[ui_kit::gpui::test]
fn the_console_takes_a_snippet_and_the_data_grid_opens_the_statistics_of_a_column(
    cx: &mut TestAppContext,
) {
    let (window, panel) = tree(cx, "database-data-batch10-snippets");
    click(cx, window, "database-table-OWNERS");
    draw(cx, window);
    let console = console_open(cx, window, &panel, "SELECT 1;\n");

    assert!(
        shown(cx, window, "database-sql-snippets"),
        "the bar over the console offers the snippets"
    );
    click(cx, window, "database-sql-snippets");
    draw(cx, window);
    click_menu_row(cx, window, "sel — SELECT");
    draw(cx, window);
    let text = editor_text(cx, window, &console).expect("the console is read");
    assert!(
        text.contains("FROM \"OWNERS\""),
        "the snippet names the table the tree selects: {text}"
    );
    assert!(
        text.contains("LIMIT 100"),
        "the snippet has the row limit of the dialect: {text}"
    );

    // The data grid: the statistics of a column of the loaded page, and its filter.
    let (window, panel) = data_tab(
        cx,
        "database-data-batch10-grid-stats",
        table(),
        vec![page(owners()), count(2), page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    right_click(cx, window, "database-data-cell-0-1");
    click_menu_row(cx, window, "Column Statistics…");
    draw(cx, window);
    assert!(
        overlay_is::<ColumnStatsModal>(cx, window),
        "Column Statistics… opens the window of the column"
    );
    let stats = stats_of(cx, window).expect("the statistics window is open");
    let profile = stats.read_with(cx, |stats, _| stats.profile_for_test().clone());
    assert_eq!(profile.column_name, "NAME");
    assert_eq!(profile.total_rows, 2);

    click(cx, window, "database-col-stats-top-0");
    draw(cx, window);
    wait_for_signal(cx, "the page filtered by the top value", |cx| {
        view.read_with(cx, |view, _| view.filter_for_test() == "\"NAME\" = 'Ann'")
    });
    wait_for_signal(cx, "the statement of the filtered page", |cx| {
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .iter()
            .any(|(sql, _)| sql.contains("WHERE (\"NAME\" = 'Ann')"))
    });
}

#[ui_kit::gpui::test]
fn the_options_menu_exports_the_sources_and_an_import_adds_one(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-data-batch10-sources");
    let state = panel.read_with(cx, |panel, _| panel.state_dir_for_test());

    click_header_button(cx, window, "database-header", "database-options");
    click_menu_row(cx, window, "Export Data Sources…");
    let json = clipboard(cx).expect("Export Data Sources copies the bundle");
    let exported = database::parse_sources_json(&json).expect("the bundle is read");
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0].name, "PetClinic");

    let folder = test_support::TempDir::new("database-data-batch10-import");
    let bundle = folder.path().join("sources.json");
    let reporting = Source {
        id: SourceId::new("reporting"),
        name: "Reporting".into(),
        kind: DriverKind::PostgreSql,
        url: "jdbc:postgresql://localhost:5432/reporting".into(),
        user: "report".into(),
        module: None,
        driver_jar: None,
    };
    fs::write(
        &bundle,
        database::export_sources_json(std::slice::from_ref(&reporting)).unwrap(),
    )
    .unwrap();

    panel.update(cx, |panel, cx| {
        panel.import_sources_files(vec![bundle.clone()], cx)
    });
    draw(cx, window);
    wait_for_signal(cx, "the imported source in the tree", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .tree_entries_for_test()
                .iter()
                .any(|entry| entry.label == "Reporting")
        })
    });
    let entries = panel.read_with(cx, |panel, _| panel.tree_entries_for_test());
    assert!(
        entries.iter().any(|entry| entry.label == "PetClinic"),
        "the sources of the project stay: {entries:#?}"
    );
    wait_for_signal(cx, "the saved sources of the project", |_| {
        SourceStore::load(&state)
            .sources
            .iter()
            .any(|source| source.name == "Reporting")
    });

    // The same bundle again adds nothing: the project already has the connection.
    panel.update(cx, |panel, cx| panel.import_sources_files(vec![bundle], cx));
    draw(cx, window);
    let sources = SourceStore::load(&state)
        .sources
        .iter()
        .filter(|source| source.name == "Reporting")
        .count();
    assert_eq!(sources, 1, "a second import keeps one Reporting source");
}
