//! T-2019: the console of a source uses the schema it already has, and the statements and
//! the data tabs of a server run against the database the user picks.
//!
//! `cargo test -p panels window_tests_data_console_db`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, Event, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext,
    WindowHandle,
};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel, ScriptedReply};
use crate::window_tests::{
    bounds_of, click, draw, open_path, open_window, press, sample_project, wait_for_signal,
};
use crate::window_tests_menus::click_menu_row;

const SOURCE: &str = "owners";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "Work".into(),
        kind: DriverKind::PostgreSql,
        url: "jdbc:postgresql://localhost:5432/postgres".into(),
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
        schema: "public".into(),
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

/// Opens the window, shows Database and gives the source a scripted connection.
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

/// The answer of a schema reading that names the databases of the server.
fn schema_done(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) {
    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::SchemaDone {
                id: 1,
                truncated: false,
                partial: false,
                current_schema: Some("public".into()),
                databases: vec!["postgres".into(), "rcc".into()],
            },
            cx,
        );
    });
}

fn console_of(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> std::path::PathBuf {
    panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console")
}

/// A press and a release of the left button on an element, with the click count given.
fn left_click(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    name: &'static str,
    clicks: usize,
) {
    let position = bounds_of(cx, window, name).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: clicks,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: clicks,
    });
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

/// The console of the source, written with `text` and open in a tab. A console opened from
/// the tree records the database of the selected node; one opened as a file runs on the
/// database of the address until the user picks another one.
fn console_open(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
    text: &str,
    from_tree: bool,
) -> std::path::PathBuf {
    if from_tree {
        // A double click on the source opens its console and records the database it runs on.
        left_click(cx, window, "database-source-owners", 2);
    }
    let console = console_of(cx, panel);
    fs::write(&console, text).unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
    console
}

#[ui_kit::gpui::test]
fn opening_the_console_keeps_the_schema_that_the_tree_already_has(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "data-console-db-schema");
    // A reading now would answer an empty schema: the console must not ask for one.
    panel.update(cx, |panel, _| panel.scripted_schema_for_test(Vec::new()));

    let console = console_open(cx, window, &panel, "SELECT 1;\n", true);

    let names: Vec<String> = panel.read_with(cx, |panel, _| {
        panel
            .tables(&SourceId::new(SOURCE))
            .into_iter()
            .map(|table| table.name)
            .collect()
    });
    assert_eq!(
        names,
        vec!["OWNERS".to_owned()],
        "opening the console reads the schema again and drops the loaded tables"
    );
    assert!(
        shown(cx, window, "database-sql-file-bar"),
        "the console of {console:?} is open"
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.connect_log_for_test())
            .is_empty(),
        "the scripted connection is used as it is"
    );
}

#[ui_kit::gpui::test]
fn the_console_picks_a_database_and_names_it_over_the_run(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "data-console-db-picker");
    schema_done(cx, &panel);
    draw(cx, window);

    let console = console_open(cx, window, &panel, "SELECT 1;\n", false);
    assert!(
        shown(cx, window, "database-sql-database"),
        "the row over the console offers the database"
    );
    assert_eq!(
        label_of("database-sql-database"),
        "postgres",
        "a console opened as a file runs on the database of the address"
    );

    click(cx, window, "database-sql-database");
    draw(cx, window);
    click_menu_row(cx, window, "rcc");
    draw(cx, window);

    assert_eq!(
        label_of("database-sql-database"),
        "rcc",
        "the row keeps the database picked for the console"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.console_database_for_test(&console)),
        Some("rcc".to_owned()),
        "the console remembers its database by its file"
    );
    let databases = panel.read_with(cx, |panel, _| {
        panel.available_databases_for_test(&SourceId::new(SOURCE))
    });
    assert_eq!(
        databases,
        vec!["postgres".to_owned(), "rcc".to_owned()],
        "the menu offers the database of the address and the ones of the server"
    );

    press(cx, window, "escape");
    draw(cx, window);
    // The file takes the focus again: the menu above it took the keys.
    open_path(cx, window, &console);
    draw(cx, window);
    click(cx, window, "database-sql-execute");
    let debug = panel.read_with(cx, |panel, _| {
        (
            panel.queries_for_test().len(),
            panel.results_for_test().len(),
        )
    });
    assert!(debug.0 > 0, "the run sent no statement: {debug:?}");
    wait_for_signal(cx, "the result of the statement", |cx| {
        panel.read_with(cx, |panel, _| !panel.results_for_test().is_empty())
    });
    draw(cx, window);

    assert_eq!(
        panel.read_with(cx, |panel, _| panel.active_result_database_for_test()),
        Some("rcc".to_owned()),
        "the statement ran against the database chosen for the console"
    );
    assert!(
        shown(cx, window, "database-result-database"),
        "the footer of the result names what the statement ran against"
    );
    let target = panel
        .read_with(cx, |panel, _| panel.result_target_for_test())
        .unwrap_or_default();
    assert!(
        target.contains("rcc"),
        "the footer of the result names the database of the statement: {target}"
    );
}

#[ui_kit::gpui::test]
fn the_rows_of_a_table_of_another_database_read_that_database(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "data-console-db-data");
    schema_done(cx, &panel);
    draw(cx, window);
    let table = tables().remove(0);
    panel.update(cx, |panel, cx| {
        panel.database_tables_for_test(SourceId::new(SOURCE), "rcc", vec![table.clone()], cx);
        panel.scripted_replies_for_test(vec![
            ScriptedReply {
                result: ResultSet {
                    columns: table.columns.clone(),
                    rows: vec![vec![Value::Integer(1), Value::Text("Ann".into())]],
                    update_count: None,
                    truncated: false,
                },
                error: None,
            },
            ScriptedReply {
                result: ResultSet {
                    columns: vec![column("COUNT(*)", "BIGINT")],
                    rows: vec![vec![Value::Integer(1)]],
                    update_count: None,
                    truncated: false,
                },
                error: None,
            },
        ]);
    });
    crate::window_tests::with_window(cx, window, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_data_in(
                SourceId::new(SOURCE),
                Some("rcc".to_owned()),
                table.clone(),
                window,
                cx,
            )
        });
    });
    draw(cx, window);

    wait_for_signal(cx, "the rows of the database table", |cx| {
        panel.read_with(cx, |panel, cx| {
            panel
                .data_view_for_database_for_test(&SourceId::new(SOURCE), Some("rcc"), &table, cx)
                .is_some_and(|view| view.read(cx).total_for_test().is_some())
        })
    });
    let view = panel
        .read_with(cx, |panel, cx| {
            panel.data_view_for_database_for_test(&SourceId::new(SOURCE), Some("rcc"), &table, cx)
        })
        .expect("the data tab of rcc is open");
    assert_eq!(
        view.read_with(cx, |view, _| view.database_for_test()),
        Some("rcc".to_owned()),
        "the data tab reads the database the table belongs to"
    );
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert!(
        queries
            .first()
            .is_some_and(|(sql, _)| sql.contains("OWNERS")),
        "the page of the table went to the connection: {queries:?}"
    );
}
