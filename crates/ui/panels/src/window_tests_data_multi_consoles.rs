//! T-2020: a source has several query consoles. The console button opens the first one and
//! then numbers the next ones; the toolbar and the row above a console switch between them.
//!
//! `cargo test -p panels window_tests_data_multi_consoles`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, Event, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    click, draw, open_path, open_window, press, sample_project, type_text, wait_for_signal,
};
use crate::window_tests_menus::click_menu_row;

const SOURCE: &str = "owners";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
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

/// The console file of the source with the given name.
fn console_named(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>, name: &str) -> PathBuf {
    panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console")
        .with_file_name(name)
}

/// The title of the tab of `path`.
fn tab_title(cx: &TestAppContext, window: WindowHandle<Workspace>, path: &Path) -> Option<String> {
    window
        .read_with(cx, |workspace, _| {
            workspace
                .open_tabs()
                .into_iter()
                .zip(workspace.tab_titles())
                .flat_map(|(paths, titles)| paths.into_iter().zip(titles))
                .find(|(known, _)| known == path)
                .map(|(_, title)| title)
        })
        .ok()
        .flatten()
}

/// Waits until the tab of `path` is open and drawn.
fn wait_for_tab(cx: &mut TestAppContext, window: WindowHandle<Workspace>, path: &Path) {
    let wanted = path.to_path_buf();
    wait_for_signal(cx, "the tab of the console", move |cx| {
        draw(cx, window);
        window
            .read_with(cx, |workspace, _| workspace.view_of(&wanted).is_some())
            .unwrap_or(false)
    });
    draw(cx, window);
}

/// Whether an element is drawn.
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

/// The labels of the menu that is open.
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
        .unwrap_or_default()
}

#[ui_kit::gpui::test]
fn each_press_on_the_console_button_opens_the_next_console(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "data-multi-consoles-next");
    let first = console_named(cx, &panel, "console.sql");
    fs::write(&first, "SELECT 1;\n").unwrap();

    click(cx, window, "database-console");
    wait_for_tab(cx, window, &first);
    assert_eq!(
        tab_title(cx, window, &first).as_deref(),
        Some("PetClinic"),
        "the first console keeps the name of its source"
    );
    assert!(
        shown(cx, window, "database-sql-file-bar"),
        "the row above the console is drawn"
    );
    assert_eq!(label_of("database-sql-console"), "console");

    // A schema reading now would answer nothing: a new console must not ask for one.
    panel.update(cx, |panel, _| panel.scripted_schema_for_test(Vec::new()));
    click(cx, window, "database-console");
    let second = console_named(cx, &panel, "console-2.sql");
    wait_for_tab(cx, window, &second);
    assert_eq!(
        tab_title(cx, window, &second).as_deref(),
        Some("PetClinic (console 2)"),
        "the second console is named with its number"
    );
    assert_eq!(label_of("database-sql-console"), "console 2");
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
        "opening another console read the schema again"
    );

    click(cx, window, "database-console");
    let third = console_named(cx, &panel, "console-3.sql");
    wait_for_tab(cx, window, &third);
    assert_eq!(
        tab_title(cx, window, &third).as_deref(),
        Some("PetClinic (console 3)")
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .is_empty(),
        "opening a console sends no statement"
    );
}

#[ui_kit::gpui::test]
fn the_all_consoles_menu_switches_between_the_consoles_of_a_source(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "data-multi-consoles-menu");
    let first = console_named(cx, &panel, "console.sql");
    fs::write(&first, "SELECT 1;\n").unwrap();
    click(cx, window, "database-console");
    wait_for_tab(cx, window, &first);
    click(cx, window, "database-console");
    let second = console_named(cx, &panel, "console-2.sql");
    wait_for_tab(cx, window, &second);

    click(cx, window, "database-consoles");
    draw(cx, window);
    let labels = menu_labels(cx, window);
    assert!(
        labels.iter().any(|label| label == "PetClinic · console"),
        "the menu lists the first console: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "PetClinic · console 2"),
        "the menu lists the second console: {labels:?}"
    );

    click_menu_row(cx, window, "PetClinic · console");
    draw(cx, window);
    let active = window
        .read_with(cx, |workspace, _| workspace.active_path())
        .unwrap();
    assert_eq!(
        active,
        Some(first.clone()),
        "the menu switches to the console it names"
    );

    // The row above the console offers the consoles of its own source and a new one.
    click(cx, window, "database-consoles");
    draw(cx, window);
    click_menu_row(cx, window, "PetClinic · console 2");
    wait_for_tab(cx, window, &second);
    click(cx, window, "database-sql-console");
    draw(cx, window);
    let labels = menu_labels(cx, window);
    assert!(
        labels.iter().any(|label| label == "console"),
        "the row lists the consoles of the source: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "console 2"),
        "the row lists the console it belongs to: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "+ New Console"),
        "the row creates another console: {labels:?}"
    );

    click_menu_row(cx, window, "+ New Console");
    let third = console_named(cx, &panel, "console-3.sql");
    wait_for_tab(cx, window, &third);
    assert_eq!(
        tab_title(cx, window, &third).as_deref(),
        Some("PetClinic (console 3)")
    );
}

#[ui_kit::gpui::test]
fn a_second_console_runs_statements_against_the_database_it_picks(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "data-multi-consoles-run");
    schema_done(cx, &panel);
    draw(cx, window);
    let first = console_named(cx, &panel, "console.sql");
    fs::write(&first, "SELECT 1;\n").unwrap();
    click(cx, window, "database-console");
    wait_for_tab(cx, window, &first);
    click(cx, window, "database-console");
    let second = console_named(cx, &panel, "console-2.sql");
    wait_for_tab(cx, window, &second);

    assert_eq!(
        panel.read_with(cx, |panel, _| panel.source_of_script(&second)),
        Some(SourceId::new(SOURCE)),
        "the second console belongs to the source"
    );
    assert!(
        shown(cx, window, "database-sql-file-bar"),
        "the row above the second console runs it"
    );
    assert_eq!(label_of("database-sql-console"), "console 2");

    click(cx, window, "database-sql-database");
    draw(cx, window);
    click_menu_row(cx, window, "rcc");
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.console_database_for_test(&second)),
        Some("rcc".to_owned()),
        "the second console remembers the database it picked"
    );

    panel.update(cx, |panel, _| {
        panel.scripted_console_replies_for_test(vec![rows()]);
    });
    open_path(cx, window, &second);
    type_text(cx, window, "SELECT 1;");
    press(cx, window, "ctrl-enter");
    wait_for_signal(cx, "the result of the second console", |cx| {
        panel.read_with(cx, |panel, _| !panel.results_for_test().is_empty())
    });
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.active_result_database_for_test()),
        Some("rcc".to_owned()),
        "the statement of the second console ran against its database"
    );
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert!(
        queries
            .first()
            .is_some_and(|(sql, _)| sql.contains("SELECT 1")),
        "the second console sent its statement: {queries:?}"
    );
}
