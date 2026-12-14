//! T-2036: the Database window uses the pieces of the batch. The tree, the badge of the
//! console and the row above a SQL file mark the color of the tag of a source and its
//! read-only flag; a statement that would change a read-only source waits for the answer of
//! the user; Go to Object opens the data of a table of the loaded tree; and the console
//! compares two results and copies one as CSV, Markdown or INSERT statements.
//!
//! No database is reached: the source answers through the scripted connection of the window
//! tests.
//!
//! `cargo test -p panels window_tests_data_batch11`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultDiff, ResultSet, Source, SourceColor, SourceId,
    SourceSafety, Table, TableKind, Value,
};
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_result_diff::ResultDiffModal;
use crate::window_tests::{
    bounds_of, click, draw, open_path, open_window, press, sample_project, type_text,
    wait_for_signal,
};
use crate::window_tests_database_sources::on_screen;
use crate::window_tests_menus::click_menu_path;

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
        kind: if primary_key {
            ColumnKind::Integer
        } else {
            ColumnKind::Text
        },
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
            column("ID", "INTEGER", true),
            column("NAME", "VARCHAR", false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }]
}

fn rows() -> ResultSet {
    ResultSet {
        columns: vec![
            column("ID", "INTEGER", true),
            column("NAME", "VARCHAR", false),
        ],
        rows: vec![vec![Value::Integer(1), Value::Text("Ann".into())]],
        update_count: None,
        truncated: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the window, shows Database and gives its source a scripted connection with the
/// table and the rows the tests work on.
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
            rows(),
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
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    (window, panel)
}

/// The statements the scripted connection was sent, in order.
fn queries(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<String> {
    panel.read_with(cx, |panel, _| {
        panel
            .queries_for_test()
            .into_iter()
            .map(|(sql, _)| sql)
            .collect()
    })
}

/// The label a test probe drew in the last frame.
fn probe(name: &str) -> Option<String> {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(drawn, _)| drawn == name)
        .and_then(|(_, control)| control.label)
        .map(|label| label.to_string())
}

fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

/// Right-clicks the middle of the element with a debug selector.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// Runs a statement of the console of the source through the scripted connection.
fn run(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
    sql: &str,
) {
    panel.update(cx, |panel, cx| {
        panel.run_statement_for_test(SourceId::new(SOURCE), sql.to_owned(), cx);
    });
    cx.run_until_parked();
    draw(cx, window);
}

#[ui_kit::gpui::test]
fn the_marks_of_a_read_only_source_and_the_guard_before_a_change(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "data-batch11-read-only");
    let id = SourceId::new(SOURCE);
    panel.update(cx, |panel, cx| {
        panel.set_safety(
            id.clone(),
            SourceSafety {
                read_only: true,
                color: SourceColor::Red,
            },
            cx,
        );
    });
    draw(cx, window);

    // The tree marks the source with the strip of its tag and the RO badge.
    assert!(
        on_screen(cx, window, "database-source-owners-tag"),
        "the tag color of the source is on screen"
    );
    assert!(
        on_screen(cx, window, "database-source-owners-ro"),
        "the read-only badge of the source is on screen"
    );
    // The badge of the console names the same source.
    assert!(
        on_screen(cx, window, "database-console-ro"),
        "the badge of the console shows the read-only source"
    );

    // The row above the console carries the same marks.
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&id))
        .expect("the source has a console");
    open_path(cx, window, &console);
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-sql-ro"),
        "the row above the console shows the read-only source"
    );
    assert!(
        on_screen(cx, window, "database-sql-tag"),
        "the row above the console shows the tag color"
    );

    // A statement that only reads goes out without a question.
    run(cx, window, &panel, "SELECT 1");
    assert!(
        !on_screen(cx, window, "database-read-only"),
        "a read of a read-only source asks nothing"
    );
    assert_eq!(queries(cx, &panel), vec!["SELECT 1".to_owned()]);

    // A statement that changes the data waits for the answer.
    run(
        cx,
        window,
        &panel,
        "INSERT INTO PUBLIC.OWNERS (ID) VALUES (2)",
    );
    assert!(
        on_screen(cx, window, "database-read-only"),
        "the read-only question is on screen"
    );
    assert_eq!(
        probe("database-read-only-text").as_deref(),
        Some("The connection 'PetClinic' is read-only. Statement 'INSERT' may modify data.")
    );
    assert_eq!(
        queries(cx, &panel),
        vec!["SELECT 1".to_owned()],
        "nothing goes to the source before the answer"
    );

    // Cancel drops the run.
    click(cx, window, "database-read-only-cancel");
    draw(cx, window);
    assert!(
        !on_screen(cx, window, "database-read-only"),
        "Cancel takes the question away"
    );
    assert_eq!(
        queries(cx, &panel),
        vec!["SELECT 1".to_owned()],
        "Cancel sends nothing"
    );

    // Execute Anyway sends the statement the user asked for.
    run(
        cx,
        window,
        &panel,
        "INSERT INTO PUBLIC.OWNERS (ID) VALUES (2)",
    );
    assert!(on_screen(cx, window, "database-read-only"));
    click(cx, window, "database-read-only-confirm");
    wait_for_signal(cx, "the allowed INSERT", |cx| {
        queries(cx, &panel).len() == 2
    });
    draw(cx, window);
    assert_eq!(
        queries(cx, &panel),
        vec![
            "SELECT 1".to_owned(),
            "INSERT INTO PUBLIC.OWNERS (ID) VALUES (2)".to_owned()
        ],
        "Execute Anyway runs the statement of the read-only source"
    );
    assert!(
        !on_screen(cx, window, "database-read-only"),
        "the answer closes the question"
    );
}

#[ui_kit::gpui::test]
fn go_to_object_opens_the_data_of_the_chosen_table(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "data-batch11-go-to");

    click(cx, window, "database-go-to-object");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-go-to"),
        "the Go to Database Object window is open"
    );

    click(cx, window, "database-go-to-query");
    type_text(cx, window, "OWNERS");
    draw(cx, window);
    press(cx, window, "enter");
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        !on_screen(cx, window, "database-go-to"),
        "Enter closes the window"
    );

    let mut loaded = tables();
    let table = loaded.remove(0);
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
        "Enter opens the rows of the table in its own tab"
    );
}

/// The one result the console answers with: a key and a name.
fn result(result_rows: Vec<Vec<Value>>) -> ResultSet {
    ResultSet {
        columns: vec![
            column("ID", "INTEGER", true),
            column("NAME", "VARCHAR", false),
        ],
        rows: result_rows,
        update_count: None,
        truncated: false,
    }
}

/// The compare the open window shows.
fn diff(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> ResultDiff {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ResultDiffModal>().ok())
        .map(|view| view.read_with(cx, |view, _| view.diff_for_test().clone()))
        .expect("the compare window is open")
}

#[ui_kit::gpui::test]
fn two_results_compare_and_copy_as_text(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "data-batch11-compare");
    panel.update(cx, |panel, _| {
        panel.scripted_console_replies_for_test(vec![
            result(vec![
                vec![Value::Integer(1), Value::Text("Ann".into())],
                vec![Value::Integer(2), Value::Text("Bob".into())],
            ]),
            result(vec![
                vec![Value::Integer(1), Value::Text("Ann".into())],
                vec![Value::Integer(2), Value::Text("Bobby".into())],
            ]),
        ]);
    });

    // Two tabs compare only when the first one stays: Pin Result keeps it.
    run(cx, window, &panel, "SELECT ID, NAME FROM OWNERS");
    click(cx, window, "database-result-pin-0");
    draw(cx, window);
    run(cx, window, &panel, "SELECT ID, NAME FROM OWNERS");
    assert!(
        on_screen(cx, window, "database-result-compare"),
        "the compare button is on screen with two results"
    );

    click(cx, window, "database-result-compare");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-result-diff-title"),
        "Compare Results… opens the compare of the results"
    );
    let compared = diff(cx, window);
    assert_eq!(compared.summary.modified, 1, "the changed row is counted");
    assert_eq!(compared.summary.same, 1, "the matching row is counted");
    press(cx, window, "escape");
    draw(cx, window);

    // Copy As writes the whole result of the active tab in the format the menu names.
    right_click(cx, window, "database-cell-0-0");
    click_menu_path(cx, window, &["Copy As", "Copy as CSV"]);
    let csv = clipboard(cx).expect("the CSV is on the clipboard");
    assert_eq!(csv, "ID,NAME\n1,Ann\n2,Bobby\n");

    right_click(cx, window, "database-cell-0-0");
    click_menu_path(cx, window, &["Copy As", "Copy as Markdown"]);
    let markdown = clipboard(cx).expect("the Markdown is on the clipboard");
    assert_eq!(
        markdown,
        "| ID | NAME |\n| --- | --- |\n| 1 | Ann |\n| 2 | Bobby |\n"
    );

    right_click(cx, window, "database-cell-0-0");
    click_menu_path(cx, window, &["Copy As", "Copy as SQL INSERT"]);
    let insert = clipboard(cx).expect("the statements are on the clipboard");
    assert!(
        insert.contains("INSERT INTO"),
        "the copy names the table of the statement: {insert}"
    );
    assert!(insert.contains("OWNERS"), "{insert}");
    assert!(insert.contains("'Bobby'"), "{insert}");
}
