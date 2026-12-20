//! T-2112: the setting about the Choose Statement to Execute window of Ctrl+Enter. With the
//! switch off, Ctrl+Enter runs the statement at the caret without a window, also from
//! inside a subquery, while a selection and Run Script stay independent of the switch.
//!
//! No database is reached: the source answers through the scripted connection of the
//! window tests.
//!
//! `cargo test -p panels window_tests_data_execute_setting`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Settings, Workspace};

use crate::database_chooser::StatementChooserModal;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    click, draw, open_path, open_window, press, sample_project, wait_for_signal,
};

const SOURCE: &str = "owners";

/// A console with two statements.
const TWO_STATEMENTS: &str = "SELECT 1;\nSELECT 2;\n";

/// A console with a subquery in its first statement and a second statement.
const WITH_SUBQUERY: &str =
    "SELECT id FROM owners WHERE id IN (SELECT owner_id FROM pets);\nSELECT 2;\n";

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

/// Opens the console of the source with `text` in it.
fn console_open(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
    text: &str,
) -> std::path::PathBuf {
    let console = console_of(cx, panel);
    fs::write(&console, text).unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
    console
}

/// The statements the scripted connection was sent, with their row limits, in order.
fn queries(
    cx: &TestAppContext,
    panel: &gpui::Entity<DatabasePanel>,
) -> Vec<(String, Option<usize>)> {
    panel.read_with(cx, |panel, _| panel.queries_for_test())
}

/// Whether the Choose Statement to Execute window stands over the workspace.
fn chooser_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .and_then(|view| view.downcast::<StatementChooserModal>().ok())
        .is_some()
}

/// Moves the caret to the byte `offset` of the first line of the console.
fn caret_to(cx: &mut TestAppContext, window: WindowHandle<Workspace>, offset: usize) {
    press(cx, window, "ctrl-home");
    let keys = std::iter::repeat_n("right", offset)
        .collect::<Vec<_>>()
        .join(" ");
    press(cx, window, &keys);
}

fn set_sql_execute_choose(cx: &mut TestAppContext, choose: bool) {
    cx.update(|cx| {
        let mut settings = cx.try_global::<Settings>().cloned().unwrap_or_default();
        settings.sql_execute_choose = choose;
        cx.set_global(settings);
    });
}

#[ui_kit::gpui::test]
fn sql_execute_choose_off_runs_the_statement_at_the_caret_without_a_window(
    cx: &mut TestAppContext,
) {
    let (window, panel) = source_shown(cx, "execute-setting-off");
    set_sql_execute_choose(cx, false);
    console_open(cx, window, &panel, TWO_STATEMENTS);

    press(cx, window, "ctrl-home");
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        !chooser_open(cx, window),
        "with the switch off Ctrl+Enter opens no Choose Statement window"
    );
    wait_for_signal(cx, "the first statement of the console", |cx| {
        !queries(cx, &panel).is_empty()
    });
    assert_eq!(
        queries(cx, &panel),
        vec![("SELECT 1".to_owned(), Some(500))],
        "Ctrl+Enter ran the first statement under the caret"
    );

    press(cx, window, "ctrl-home");
    press(cx, window, "down");
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        !chooser_open(cx, window),
        "the second statement runs without the Choose Statement window too"
    );
    wait_for_signal(cx, "the second statement of the console", |cx| {
        queries(cx, &panel).len() >= 2
    });
    assert_eq!(
        queries(cx, &panel)[1],
        ("SELECT 2".to_owned(), Some(500)),
        "Ctrl+Enter ran the statement under the caret on the second line"
    );
}

#[ui_kit::gpui::test]
fn sql_execute_choose_off_runs_the_outer_statement_from_inside_a_subquery(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "execute-setting-subquery");
    set_sql_execute_choose(cx, false);
    console_open(cx, window, &panel, WITH_SUBQUERY);
    let caret = WITH_SUBQUERY.find("owner_id").expect("the subquery");
    caret_to(cx, window, caret);
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        !chooser_open(cx, window),
        "the switch turns the chooser off inside a subquery as well"
    );
    wait_for_signal(cx, "the outer statement of the console", |cx| {
        !queries(cx, &panel).is_empty()
    });
    assert_eq!(
        queries(cx, &panel),
        vec![(
            "SELECT id FROM owners WHERE id IN (SELECT owner_id FROM pets)".to_owned(),
            Some(500)
        )],
        "the statement at the caret ran, not the subquery"
    );
}

#[ui_kit::gpui::test]
fn sql_execute_choose_on_opens_the_chooser_and_escape_closes_it(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "execute-setting-on-escape");
    set_sql_execute_choose(cx, true);
    console_open(cx, window, &panel, TWO_STATEMENTS);

    press(cx, window, "ctrl-home");
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        chooser_open(cx, window),
        "with the switch on Ctrl+Enter opens the Choose Statement window"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing runs while the chooser asks"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !chooser_open(cx, window),
        "Escape closes the Choose Statement window"
    );
    assert!(queries(cx, &panel).is_empty(), "Escape runs nothing");
}

#[ui_kit::gpui::test]
fn sql_execute_choose_on_enter_runs_the_statement_at_the_caret(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "execute-setting-on-enter");
    set_sql_execute_choose(cx, true);
    console_open(cx, window, &panel, TWO_STATEMENTS);

    press(cx, window, "ctrl-home");
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    let chooser = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .and_then(|view| view.downcast::<StatementChooserModal>().ok())
        .expect("the Choose Statement window is open");
    assert_eq!(
        chooser.read_with(cx, |chooser, _| chooser.candidates_count_for_test()),
        2,
        "the console offers the statement at the caret and the whole script"
    );
    press(cx, window, "enter");
    draw(cx, window);
    assert!(
        !chooser_open(cx, window),
        "Enter closes the Choose Statement window"
    );
    wait_for_signal(cx, "the chosen statement of the console", |cx| {
        !queries(cx, &panel).is_empty()
    });
    assert_eq!(
        queries(cx, &panel),
        vec![("SELECT 1".to_owned(), Some(500))],
        "the first row ran the statement at the caret"
    );
}

#[ui_kit::gpui::test]
fn a_selection_and_run_script_ignore_sql_execute_choose(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "execute-setting-selection");
    set_sql_execute_choose(cx, false);
    console_open(cx, window, &panel, TWO_STATEMENTS);

    press(cx, window, "ctrl-home");
    press(cx, window, "shift-down");
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        !chooser_open(cx, window),
        "a selection runs without the Choose Statement window"
    );
    wait_for_signal(cx, "the selected statement of the console", |cx| {
        !queries(cx, &panel).is_empty()
    });
    assert_eq!(
        queries(cx, &panel),
        vec![("SELECT 1".to_owned(), Some(500))],
        "Ctrl+Enter ran the selected statement"
    );

    click(cx, window, "database-console-run-script");
    draw(cx, window);
    assert!(
        !chooser_open(cx, window),
        "Run Script opens no Choose Statement window with the switch off"
    );
    wait_for_signal(cx, "every statement of the console script", |cx| {
        queries(cx, &panel).len() >= 3
    });
    let sent = queries(cx, &panel);
    assert_eq!(
        sent[1..]
            .iter()
            .map(|(sql, _)| sql.as_str())
            .collect::<Vec<_>>(),
        vec!["SELECT 1", "SELECT 2"],
        "Run Script ran every statement of the console"
    );
}
