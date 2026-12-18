//! T-2097: Clear Results of the SQL console toolbar removes the finished result tabs of
//! the selected source and database, leaves the other source or database alone and keeps
//! the console ready for the next run.
//!
//! No database is reached: the source answers through the scripted connection of the window
//! tests.
//!
//! `cargo test -p panels window_tests_data_clear_results`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{click, draw, open_path, open_window, sample_project, wait_for_signal};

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

/// The console of the source with `text` in it, open in a tab and ready to run.
fn console_open(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
    text: &str,
) {
    let console = console_of(cx, panel);
    fs::write(&console, text).unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
}

#[ui_kit::gpui::test]
fn clear_results_removes_the_result_tabs_and_the_console_runs_again(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "clear-results");
    console_open(cx, window, &panel, "SELECT 1;\nSELECT 2;\nSELECT 3;\n");

    click(cx, window, "database-console-run-script");
    draw(cx, window);
    wait_for_signal(cx, "the three results of the console", |cx| {
        panel.read_with(cx, |panel, _| panel.results_for_test().len() == 3)
    });
    draw(cx, window);
    assert!(
        shown(cx, window, "database-result-tab-0"),
        "the result tabs are drawn before the clear"
    );
    assert!(
        shown(cx, window, "database-result-clear"),
        "the console toolbar draws Clear Results"
    );

    click(cx, window, "database-result-clear");
    draw(cx, window);
    let state = panel.read_with(cx, |panel, _| {
        (
            panel.results_for_test().len(),
            panel.result().is_some(),
            panel.active_result_database_for_test(),
            panel.result_target_for_test(),
        )
    });
    assert_eq!(state.0, 0, "no result tab is left");
    assert!(!state.1, "the grid has no active result");
    assert_eq!(state.2, None, "no result tab stays active");
    assert_eq!(state.3, None, "no result target stays active");
    assert!(
        !shown(cx, window, "database-result-tab-0"),
        "the strip of result tabs is gone"
    );
    assert!(
        shown(cx, window, "database-result-clear"),
        "Clear Results stays in the toolbar without results"
    );

    click(cx, window, "database-result-clear");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.results_for_test().is_empty()),
        "clearing empty results changes nothing"
    );

    click(cx, window, "database-console-run-script");
    draw(cx, window);
    wait_for_signal(cx, "the results of the next run", |cx| {
        panel.read_with(cx, |panel, _| panel.results_for_test().len() == 3)
    });
    draw(cx, window);
    assert!(
        shown(cx, window, "database-result-tab-0"),
        "the next run shows its result tabs again"
    );
}

#[ui_kit::gpui::test]
fn clear_results_leaves_other_sources_and_databases_alone(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "clear-results-scope");
    console_open(cx, window, &panel, "SELECT 1;\nSELECT 2;\n");

    click(cx, window, "database-console-run-script");
    draw(cx, window);
    wait_for_signal(cx, "the two results of the console", |cx| {
        panel.read_with(cx, |panel, _| panel.results_for_test().len() == 2)
    });

    panel.update(cx, |panel, cx| {
        panel.clear_results(SourceId::new("another-source"), None, cx);
        panel.clear_results(SourceId::new(SOURCE), Some("other-database"), cx);
    });
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.results_for_test().len()),
        2,
        "results of another source or database stay"
    );

    panel.update(cx, |panel, cx| {
        panel.clear_results(SourceId::new("another-source"), None, cx);
        panel.clear_results(SourceId::new(SOURCE), None, cx);
    });
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.results_for_test().is_empty()),
        "the results of the console are cleared"
    );
}
