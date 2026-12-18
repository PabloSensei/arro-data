//! T-2106: the SQL actions of the editor context menu of a SQL console and a `.sql` script.
//! Execute runs the statement at the caret, Run SQL Script the whole file, Explain Plan and
//! Explain Analyze read the plan, Format SQL reformats the text, Go to Object opens the
//! table at the caret, and Saved Queries and Query History open their windows. A file that
//! is not SQL keeps the SQL rows out of its menu.
//!
//! No database is reached: the source answers through the scripted connection of the window
//! tests.
//!
//! `cargo test -p panels window_tests_data_sql_menu`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use editor_view::EditorView;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, point, px};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_bookmarks::SavedQueriesModal;
use crate::database_history::QueryHistoryDialog;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    buffer_of, draw, editor_of, line_height, open_path, open_window, press, sample_project,
    wait_for_signal,
};
use crate::window_tests_menus::click_menu_row;

const SOURCE: &str = "owners";

const SQL_ROWS: [&str; 8] = [
    "Execute",
    "Run SQL Script",
    "Explain Plan",
    "Explain Analyze",
    "Format SQL",
    "Go to Object",
    "Saved Queries…",
    "Query History…",
];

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

fn column(name: &str, type_name: &str) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable: true,
        primary_key: false,
    }
}

fn owners() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![column("ID", "INTEGER"), column("NAME", "VARCHAR")],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn rows() -> ResultSet {
    ResultSet {
        columns: vec![column("ID", "INTEGER")],
        rows: vec![vec![Value::Integer(1)]],
        update_count: None,
        truncated: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the window, shows Database and hands the source a scripted connection.
fn source_shown(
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
            vec![owners()],
            rows(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    (window, panel)
}

fn console_of(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> PathBuf {
    panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console")
}

/// Opens the console of the source with `text` in it.
fn console_open(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
    text: &str,
) -> (PathBuf, gpui::Entity<EditorView>) {
    let console = console_of(cx, panel);
    fs::write(&console, text).unwrap();
    open_path(cx, window, &console);
    let view = editor_of(cx, window, &console);
    draw(cx, window);
    (console, view)
}

/// A right click inside the text of the editor at `line` and `column`.
fn right_click_text(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    line: usize,
    column: usize,
) {
    let height = line_height(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let bounds = visual
        .debug_bounds("editor-body-0")
        .expect("no element editor-body-0 on screen");
    let top = visual
        .debug_bounds("database-sql-file-bar")
        .map_or(bounds.top(), |bar| bar.bottom());
    let position = point(
        bounds.left() + px(67. + column as f32 * 8.),
        top + px(height * line as f32 + height / 2.),
    );
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    drop(visual);
    cx.run_until_parked();
    draw(cx, window);
}

/// The labels of the rows of the open menu, from the top.
fn menu_labels(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| entry.label.to_string())
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

fn is_queries_overlay<T: 'static>(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .is_some_and(|view| view.downcast::<T>().is_ok())
}

#[ui_kit::gpui::test]
fn the_sql_console_menu_lists_the_sql_actions(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-menu-labels");
    console_open(cx, window, &panel, "SELECT * FROM OWNERS;\n");
    right_click_text(cx, window, 0, 2);

    let labels = menu_labels(cx, window);
    for row in SQL_ROWS {
        assert_eq!(
            labels.iter().filter(|label| *label == row).count(),
            1,
            "the SQL menu has one {row} row: {labels:?}"
        );
    }
}

#[ui_kit::gpui::test]
fn a_project_sql_file_shows_the_sql_actions(cx: &mut TestAppContext) {
    let (window, _panel) = source_shown(cx, "sql-menu-script");
    let root = window
        .read_with(cx, |workspace, _| workspace.root().to_path_buf())
        .unwrap();
    let script = root.join("scripts").join("report.sql");
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::write(&script, "SELECT 1;\n").unwrap();
    open_path(cx, window, &script);
    draw(cx, window);
    right_click_text(cx, window, 0, 2);

    let labels = menu_labels(cx, window);
    for row in SQL_ROWS {
        assert!(
            labels.contains(&row.to_owned()),
            "the script menu has the {row} row: {labels:?}"
        );
    }
}

#[ui_kit::gpui::test]
fn a_file_that_is_not_sql_has_no_sql_rows(cx: &mut TestAppContext) {
    let (window, _panel) = source_shown(cx, "sql-menu-plain");
    let root = window
        .read_with(cx, |workspace, _| workspace.root().to_path_buf())
        .unwrap();
    open_path(cx, window, &root.join("src").join("main.txt"));
    draw(cx, window);
    right_click_text(cx, window, 0, 2);

    let labels = menu_labels(cx, window);
    assert!(!labels.is_empty(), "the right click opens the menu");
    for row in SQL_ROWS {
        assert!(
            !labels.contains(&row.to_owned()),
            "a text file hides the {row} row: {labels:?}"
        );
    }
}

#[ui_kit::gpui::test]
fn execute_runs_the_statement_at_the_caret(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-menu-execute");
    console_open(cx, window, &panel, "SELECT id FROM OWNERS;\n");
    right_click_text(cx, window, 0, 3);

    click_menu_row(cx, window, "Execute");
    draw(cx, window);
    wait_for_signal(cx, "the statement of Execute", |cx| {
        panel.read_with(cx, |panel, _| !panel.queries_for_test().is_empty())
    });
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert_eq!(
        queries[0].0, "SELECT id FROM OWNERS",
        "Execute ran the statement at the caret: {queries:?}"
    );
}

#[ui_kit::gpui::test]
fn explain_plan_and_analyze_run_the_statement_of_the_caret(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-menu-explain");
    console_open(cx, window, &panel, "SELECT * FROM OWNERS;\n");
    right_click_text(cx, window, 0, 3);

    click_menu_row(cx, window, "Explain Plan");
    draw(cx, window);
    wait_for_signal(cx, "the plan of the statement", |cx| {
        panel.read_with(cx, |panel, _| !panel.queries_for_test().is_empty())
    });
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert_eq!(
        queries.last().map(|(sql, _)| sql.as_str()),
        Some("EXPLAIN SELECT * FROM OWNERS"),
        "Explain Plan asked the source for the plan: {queries:?}"
    );

    right_click_text(cx, window, 0, 3);
    click_menu_row(cx, window, "Explain Analyze");
    draw(cx, window);
    wait_for_signal(cx, "the analyzed plan of the statement", |cx| {
        panel.read_with(cx, |panel, _| panel.queries_for_test().len() >= 2)
    });
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert_eq!(
        queries.last().map(|(sql, _)| sql.as_str()),
        Some("EXPLAIN ANALYZE SELECT * FROM OWNERS"),
        "Explain Analyze asked the source for the analyzed plan: {queries:?}"
    );
}

#[ui_kit::gpui::test]
fn format_sql_reformats_the_text_of_the_file(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-menu-format");
    let (_console, view) = console_open(cx, window, &panel, "select * from t\n");
    right_click_text(cx, window, 0, 2);

    click_menu_row(cx, window, "Format SQL");
    draw(cx, window);
    let formatted = buffer_of(cx, &view);
    assert_ne!(
        formatted, "select * from t\n",
        "Format SQL changed the text of the file"
    );
    assert!(
        formatted.contains("SELECT") && formatted.contains("FROM"),
        "the formatter wrote the keywords in capitals: {formatted:?}"
    );
}

#[ui_kit::gpui::test]
fn go_to_object_opens_the_table_named_at_the_caret(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-menu-go-to-object");
    console_open(cx, window, &panel, "SELECT * FROM OWNERS;\n");
    let column = "SELECT * FROM OWNERS;".find("OWNERS").unwrap() + 2;
    right_click_text(cx, window, 0, column);

    click_menu_row(cx, window, "Go to Object");
    draw(cx, window);
    cx.run_until_parked();
    let opened = cx.read(|app| {
        panel
            .read(app)
            .data_view_for_test(&SourceId::new(SOURCE), &owners(), app)
    });
    assert!(
        opened.is_some(),
        "the data tab of OWNERS opens from the Go to Object row"
    );
}

#[ui_kit::gpui::test]
fn saved_queries_opens_and_escape_closes_it(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-menu-saved");
    console_open(cx, window, &panel, "SELECT id FROM OWNERS;\n");
    right_click_text(cx, window, 0, 2);

    click_menu_row(cx, window, "Saved Queries…");
    draw(cx, window);
    assert!(
        is_queries_overlay::<SavedQueriesModal>(cx, window),
        "the Saved Queries row opens its window"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !is_queries_overlay::<SavedQueriesModal>(cx, window),
        "Escape closes the Saved Queries window"
    );
}

#[ui_kit::gpui::test]
fn query_history_opens_and_escape_closes_it(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-menu-history");
    console_open(cx, window, &panel, "SELECT id FROM OWNERS;\n");
    right_click_text(cx, window, 0, 2);

    click_menu_row(cx, window, "Query History…");
    draw(cx, window);
    assert!(
        is_queries_overlay::<QueryHistoryDialog>(cx, window),
        "the Query History row opens its window"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !is_queries_overlay::<QueryHistoryDialog>(cx, window),
        "Escape closes the Query History window"
    );
}
