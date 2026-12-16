//! T-2089: the Run Script button of the SQL console toolbar and of the row above a SQL
//! file runs every statement of the text without the Choose Statement to Execute window,
//! follows the setting about the first failure and leaves Execute as it was.
//!
//! No database is reached: the source answers through the scripted connection of the window
//! tests.
//!
//! `cargo test -p panels window_tests_data_run_script`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceColor, SourceId, SourceSafety, Table,
    TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Settings, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    click, draw, open_path, open_window, press, sample_project, wait_for_signal,
};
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

fn column(name: &str, type_name: &str) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable: true,
        primary_key: false,
    }
}

fn tables() -> Vec<Table> {
    vec![Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![column("ID", "INTEGER"), column("NAME", "VARCHAR")],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }]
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
            tables(),
            rows(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    (window, panel)
}

fn console_of(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> std::path::PathBuf {
    panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console")
}

/// Whether an element is drawn, for a test that does not need its place.
fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// Whether the Choose Statement to Execute window stands over the workspace.
fn chooser_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .and_then(|view| {
            view.downcast::<crate::database_chooser::StatementChooserModal>()
                .ok()
        })
        .is_some()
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

#[ui_kit::gpui::test]
fn the_console_run_script_runs_every_statement_without_the_chooser(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "run-script-console");
    let console = console_of(cx, &panel);
    fs::write(&console, "SELECT 1;\nSELECT 2;\nSELECT 3;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
    assert!(
        shown(cx, window, "database-console-run-script"),
        "the console toolbar draws Run Script"
    );

    click(cx, window, "database-console-run-script");
    draw(cx, window);
    wait_for_signal(cx, "every statement of the console", |cx| {
        panel.read_with(cx, |panel, _| panel.results_for_test().len() == 3)
    });
    assert!(
        !chooser_open(cx, window),
        "Run Script runs the whole console without the Choose Statement window"
    );
    assert_eq!(
        queries(cx, &panel),
        vec!["SELECT 1", "SELECT 2", "SELECT 3"],
        "the statements of the console ran in order"
    );
    let results = panel.read_with(cx, |panel, _| panel.results_for_test());
    assert_eq!(results.len(), 3);
    assert!(
        results
            .iter()
            .all(|(_, _, error)| error.as_deref().is_none()),
        "every statement of the console succeeded: {results:?}"
    );
}

#[ui_kit::gpui::test]
fn the_console_run_script_stops_at_the_first_error(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "run-script-stop");
    panel.update(cx, |panel, _| {
        panel.scripted_console_answers_for_test(vec![Ok(rows()), Err("boom".into()), Ok(rows())]);
    });
    let console = console_of(cx, &panel);
    fs::write(&console, "SELECT 1;\nSELECT broken;\nSELECT 3;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);

    click(cx, window, "database-console-run-script");
    wait_for_signal(cx, "the failing statement of the console", |cx| {
        panel.read_with(cx, |panel, _| panel.results_for_test().len() == 2)
    });
    assert_eq!(
        queries(cx, &panel),
        vec!["SELECT 1", "SELECT broken"],
        "the script stopped before the third statement"
    );
    let results = panel.read_with(cx, |panel, _| panel.results_for_test());
    assert!(
        results[1]
            .2
            .as_deref()
            .is_some_and(|error| error.contains("boom")),
        "the second statement failed: {results:?}"
    );
}

#[ui_kit::gpui::test]
fn the_console_run_script_goes_on_after_an_error_when_the_setting_is_off(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "run-script-continue");
    cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.sql_script_stop_on_error = false;
        cx.set_global(settings);
    });
    panel.update(cx, |panel, _| {
        panel.scripted_console_answers_for_test(vec![Ok(rows()), Err("boom".into()), Ok(rows())]);
    });
    let console = console_of(cx, &panel);
    fs::write(&console, "SELECT 1;\nSELECT broken;\nSELECT 3;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);

    click(cx, window, "database-console-run-script");
    wait_for_signal(cx, "every statement of the console after the error", |cx| {
        panel.read_with(cx, |panel, _| panel.results_for_test().len() == 3)
    });
    assert_eq!(
        queries(cx, &panel),
        vec!["SELECT 1", "SELECT broken", "SELECT 3"],
        "the script went on after the error"
    );
    let results = panel.read_with(cx, |panel, _| panel.results_for_test());
    assert!(
        results[1]
            .2
            .as_deref()
            .is_some_and(|error| error.contains("boom")),
        "the second statement failed: {results:?}"
    );
    assert!(
        results[2].2.is_none(),
        "the third statement ran after the error: {results:?}"
    );
}

#[ui_kit::gpui::test]
fn the_console_run_script_asks_before_a_change_of_a_read_only_source(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "run-script-read-only");
    panel.update(cx, |panel, cx| {
        panel.set_safety(
            SourceId::new(SOURCE),
            SourceSafety {
                read_only: true,
                color: SourceColor::Default,
            },
            cx,
        );
    });
    let console = console_of(cx, &panel);
    fs::write(&console, "DELETE FROM OWNERS;\nSELECT 1;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);

    click(cx, window, "database-console-run-script");
    draw(cx, window);
    assert!(
        shown(cx, window, "database-read-only"),
        "the guard asks before a change of the read-only source"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing ran before the answer of the guard"
    );

    click(cx, window, "database-read-only-confirm");
    wait_for_signal(cx, "the statements of the read-only console", |cx| {
        panel.read_with(cx, |panel, _| panel.queries_for_test().len() == 2)
    });
    assert_eq!(
        queries(cx, &panel),
        vec!["DELETE FROM OWNERS", "SELECT 1"],
        "the allowed run sent every statement of the console"
    );
}

#[ui_kit::gpui::test]
fn the_script_row_run_script_runs_every_statement_and_execute_still_runs_one(
    cx: &mut TestAppContext,
) {
    let (window, panel) = source_shown(cx, "run-script-file");
    let root = window
        .read_with(cx, |workspace, _| workspace.root().to_path_buf())
        .unwrap();
    let script = root.join("scripts").join("report.sql");
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::write(&script, "SELECT 1;\nSELECT 2;\nSELECT 3;\n").unwrap();
    open_path(cx, window, &script);
    draw(cx, window);

    click(cx, window, "database-sql-source");
    draw(cx, window);
    click_menu_row(cx, window, "PetClinic");
    draw(cx, window);
    assert!(
        shown(cx, window, "database-sql-run-script"),
        "the row above the SQL file draws Run Script"
    );

    click(cx, window, "database-sql-run-script");
    draw(cx, window);
    wait_for_signal(cx, "every statement of the script", |cx| {
        panel.read_with(cx, |panel, _| panel.results_for_test().len() == 3)
    });
    assert!(
        !chooser_open(cx, window),
        "Run Script runs the whole file without the Choose Statement window"
    );
    assert_eq!(
        queries(cx, &panel),
        vec!["SELECT 1", "SELECT 2", "SELECT 3"],
        "the statements of the file ran in order"
    );

    // Execute still runs the statement at the caret of a one-statement script, without a
    // window.
    let single = root.join("scripts").join("one.sql");
    fs::write(&single, "SELECT 7;\n").unwrap();
    open_path(cx, window, &single);
    draw(cx, window);
    click(cx, window, "database-sql-source");
    draw(cx, window);
    click_menu_row(cx, window, "PetClinic");
    draw(cx, window);
    press(cx, window, "ctrl-home");
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        !chooser_open(cx, window),
        "one statement runs without the Choose Statement window"
    );
    wait_for_signal(cx, "the statement of the one-statement script", |cx| {
        panel.read_with(cx, |panel, _| panel.queries_for_test().len() == 4)
    });
    assert_eq!(
        queries(cx, &panel).last().map(String::as_str),
        Some("SELECT 7"),
        "Ctrl+Enter ran the statement of the script"
    );
}
