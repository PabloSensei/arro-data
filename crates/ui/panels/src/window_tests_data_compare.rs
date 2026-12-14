//! T-2027: the Schema & Table Compare dialog. Two sides of loaded tables are compared, the
//! list shows the added, modified, removed and identical tables, the pane beside it shows
//! the differences of the chosen table and its migration SQL, Show Identical adds the
//! unchanged tables to the list, Swap turns the compare around, and Copy Script and Open
//! Migration in Console hand the statements out.
//!
//! No test reaches a database: the sides are built from the tables the driver would describe.
//!
//! `cargo test -p panels window_tests_data_compare`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::{Arc, Mutex};

use database::{Column, ColumnKind, CompareKind, Dialect, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_compare::{CompareSide, ConsoleOpen, SchemaCompareDialog};
use crate::window_tests::{click, draw, open_window, sample_project};
use crate::window_tests_database_sources::on_screen;

fn column(name: &str, type_name: &str, nullable: bool, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable,
        primary_key,
    }
}

fn table(schema: &str, name: &str, columns: Vec<Column>) -> Table {
    Table {
        schema: schema.into(),
        name: name.into(),
        kind: TableKind::Table,
        columns,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// `PUBLIC.ORDERS`, the table both sides have with the same structure.
fn orders() -> Table {
    table(
        "PUBLIC",
        "ORDERS",
        vec![column("ID", "INTEGER", false, true)],
    )
}

/// The source: a changed table with an extra column, the shared table and one of its own.
fn source_tables() -> Vec<Table> {
    vec![
        table(
            "PUBLIC",
            "CUSTOMERS",
            vec![
                column("ID", "INTEGER", false, true),
                column("NAME", "VARCHAR(40)", false, false),
                column("EMAIL", "VARCHAR(160)", false, false),
            ],
        ),
        orders(),
        table(
            "PUBLIC",
            "LEGACY",
            vec![column("ID", "INTEGER", false, true)],
        ),
    ]
}

/// The target: the changed table without the extra column, the shared table and one of its
/// own.
fn target_tables() -> Vec<Table> {
    vec![
        table(
            "PUBLIC",
            "CUSTOMERS",
            vec![
                column("ID", "INTEGER", false, true),
                column("NAME", "VARCHAR(40)", false, false),
            ],
        ),
        orders(),
        table(
            "PUBLIC",
            "ARCHIVE",
            vec![column("ID", "INTEGER", false, true)],
        ),
    ]
}

fn sides() -> Vec<CompareSide> {
    vec![
        CompareSide {
            id: "dev".into(),
            label: "dev.public".into(),
            dialect: Dialect::PostgreSql,
            tables: source_tables(),
        },
        CompareSide {
            id: "prod".into(),
            label: "prod.public".into(),
            dialect: Dialect::PostgreSql,
            tables: target_tables(),
        },
    ]
}

/// Opens the dialog over a fresh workspace; `console` takes the script the console button
/// hands out.
fn open(
    cx: &mut TestAppContext,
    name: &str,
    console: Arc<Mutex<Option<String>>>,
) -> WindowHandle<Workspace> {
    let root = sample_project(name);
    let window = open_window(cx, root);
    let on_open_console: ConsoleOpen = Arc::new(move |sql, _, _| {
        *console.lock().unwrap() = Some(sql);
    });
    window
        .update(cx, |workspace, window, cx| {
            SchemaCompareDialog::show(sides(), 0, 1, on_open_console, workspace, window, cx)
        })
        .unwrap();
    draw(cx, window);
    window
}

/// The label a test probe drew in the last frame.
fn probe(name: &str) -> Option<String> {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(drawn, _)| drawn == name)
        .and_then(|(_, control)| control.label)
        .map(|label| label.to_string())
}

/// The SQL the Migration SQL block draws in the last frame.
fn drawn_sql(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> String {
    draw(cx, window);
    probe("database-compare-sql-text").expect("the Migration SQL block is drawn")
}

fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn overlay_is_closed(cx: &TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .is_none()
}

/// The entries the dialog compared, as the tests read them.
fn entries(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<(String, CompareKind)> {
    let dialog = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .expect("the compare dialog is open");
    dialog
        .downcast::<SchemaCompareDialog>()
        .expect("the overlay is the compare dialog")
        .read_with(cx, |dialog, _| dialog.entries_for_test())
}

#[ui_kit::gpui::test]
fn the_dialog_lists_the_differences_and_the_sql_of_the_chosen_table(cx: &mut TestAppContext) {
    let window = open(cx, "database-compare-list", Arc::new(Mutex::new(None)));
    assert!(
        on_screen(cx, window, "database-compare-title"),
        "the dialog is on screen"
    );
    assert!(on_screen(cx, window, "database-compare-left"));
    assert!(on_screen(cx, window, "database-compare-right"));
    assert!(on_screen(cx, window, "database-compare-swap"));
    assert!(on_screen(cx, window, "database-compare-identical"));
    assert!(on_screen(cx, window, "database-compare-sql"));

    // The identical table stays out of the list until Show Identical is on.
    assert!(on_screen(cx, window, "database-compare-row-0"));
    assert!(on_screen(cx, window, "database-compare-row-1"));
    assert!(on_screen(cx, window, "database-compare-row-2"));
    assert!(!on_screen(cx, window, "database-compare-row-3"));

    assert_eq!(
        entries(cx, window),
        vec![
            ("PUBLIC.ARCHIVE".to_owned(), CompareKind::Removed),
            ("PUBLIC.CUSTOMERS".to_owned(), CompareKind::Modified),
            ("PUBLIC.LEGACY".to_owned(), CompareKind::Added),
            ("PUBLIC.ORDERS".to_owned(), CompareKind::Identical),
        ]
    );
    assert!(
        probe("database-compare-row-0").is_some_and(|label| label.starts_with("- PUBLIC.ARCHIVE")),
        "the removed table carries its sign"
    );
    assert!(
        probe("database-compare-row-1")
            .is_some_and(|label| label.starts_with("~ PUBLIC.CUSTOMERS")),
        "the changed table carries its sign"
    );

    click(cx, window, "database-compare-row-1");
    draw(cx, window);
    let sql = drawn_sql(cx, window);
    assert!(
        sql.contains("ALTER TABLE \"PUBLIC\".\"CUSTOMERS\""),
        "{sql}"
    );
    assert!(
        sql.contains("ADD COLUMN \"EMAIL\" VARCHAR(160) NOT NULL"),
        "{sql}"
    );
    assert!(
        probe("database-compare-sql-text").is_some_and(|text| text.contains("ADD COLUMN")),
        "the chosen table's statements are in the block"
    );
    assert!(
        probe("database-compare-details-text")
            .is_some_and(|text| text.contains("+ column EMAIL VARCHAR(160) NOT NULL")),
        "the pane lists the column the target lacks"
    );
}

#[ui_kit::gpui::test]
fn show_identical_adds_the_unchanged_tables(cx: &mut TestAppContext) {
    let window = open(cx, "database-compare-identical", Arc::new(Mutex::new(None)));
    assert!(!on_screen(cx, window, "database-compare-row-3"));

    click(cx, window, "database-compare-identical");
    draw(cx, window);

    assert!(
        on_screen(cx, window, "database-compare-row-3"),
        "the unchanged table is listed once Show Identical is on"
    );
    assert!(
        probe("database-compare-row-3").is_some_and(|label| label.starts_with("= PUBLIC.ORDERS")),
        "the unchanged table carries its sign"
    );
}

#[ui_kit::gpui::test]
fn swap_turns_the_compare_around(cx: &mut TestAppContext) {
    let window = open(cx, "database-compare-swap", Arc::new(Mutex::new(None)));
    click(cx, window, "database-compare-row-1");
    draw(cx, window);
    let before = drawn_sql(cx, window);
    assert!(before.contains("ADD COLUMN \"EMAIL\""), "{before}");

    click(cx, window, "database-compare-swap");
    draw(cx, window);

    assert_eq!(
        probe("database-compare-left-label").as_deref(),
        Some("prod.public")
    );
    assert_eq!(
        probe("database-compare-right-label").as_deref(),
        Some("dev.public")
    );
    assert_eq!(
        entries(cx, window),
        vec![
            ("PUBLIC.ARCHIVE".to_owned(), CompareKind::Added),
            ("PUBLIC.CUSTOMERS".to_owned(), CompareKind::Modified),
            ("PUBLIC.LEGACY".to_owned(), CompareKind::Removed),
            ("PUBLIC.ORDERS".to_owned(), CompareKind::Identical),
        ]
    );

    click(cx, window, "database-compare-row-1");
    draw(cx, window);
    let after = drawn_sql(cx, window);
    assert!(after.contains("DROP COLUMN \"EMAIL\""), "{after}");
    assert!(!after.contains("ADD COLUMN"), "{after}");
}

#[ui_kit::gpui::test]
fn the_selector_compares_another_schema(cx: &mut TestAppContext) {
    let window = open(cx, "database-compare-selector", Arc::new(Mutex::new(None)));
    click(cx, window, "database-compare-left");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-compare-left-1"),
        "the selector lists the loaded schemas"
    );

    click(cx, window, "database-compare-left-1");
    draw(cx, window);

    assert_eq!(
        probe("database-compare-left-label").as_deref(),
        Some("prod.public")
    );
    // The same schema twice has no difference at all.
    assert!(
        entries(cx, window)
            .iter()
            .all(|(_, kind)| *kind == CompareKind::Identical),
        "{:?}",
        entries(cx, window)
    );
    assert!(
        !on_screen(cx, window, "database-compare-row-0"),
        "the list keeps no difference row"
    );
}

#[ui_kit::gpui::test]
fn copy_puts_the_script_and_the_whole_script_on_the_clipboard(cx: &mut TestAppContext) {
    let window = open(cx, "database-compare-copy", Arc::new(Mutex::new(None)));
    click(cx, window, "database-compare-row-1");
    draw(cx, window);

    click(cx, window, "database-compare-copy");
    draw(cx, window);
    let copied = clipboard(cx).expect("the script is on the clipboard");
    assert!(
        copied.contains("ALTER TABLE \"PUBLIC\".\"CUSTOMERS\""),
        "{copied}"
    );
    assert!(copied.contains("ADD COLUMN \"EMAIL\""), "{copied}");
    assert!(!copied.contains("CREATE TABLE"), "{copied}");

    click(cx, window, "database-compare-whole-script");
    draw(cx, window);
    click(cx, window, "database-compare-copy");
    draw(cx, window);
    let whole = clipboard(cx).expect("the whole script is on the clipboard");
    assert!(
        whole.contains("ALTER TABLE \"PUBLIC\".\"CUSTOMERS\""),
        "{whole}"
    );
    assert!(
        whole.contains("CREATE TABLE \"PUBLIC\".\"LEGACY\""),
        "{whole}"
    );
    assert!(
        whole.contains("DROP TABLE \"PUBLIC\".\"ARCHIVE\";"),
        "{whole}"
    );
}

#[ui_kit::gpui::test]
fn open_in_console_hands_the_script_and_closes_the_dialog(cx: &mut TestAppContext) {
    let console = Arc::new(Mutex::new(None));
    let window = open(cx, "database-compare-console", console.clone());
    click(cx, window, "database-compare-row-1");
    draw(cx, window);

    click(cx, window, "database-compare-console");
    draw(cx, window);

    assert!(
        overlay_is_closed(cx, window),
        "the dialog is gone once the console has the script"
    );
    let sql = console
        .lock()
        .unwrap()
        .clone()
        .expect("the console takes the script");
    assert!(
        sql.contains("ALTER TABLE \"PUBLIC\".\"CUSTOMERS\""),
        "{sql}"
    );
    assert!(sql.contains("ADD COLUMN \"EMAIL\""), "{sql}");
}

#[ui_kit::gpui::test]
fn close_takes_the_dialog_away(cx: &mut TestAppContext) {
    let window = open(cx, "database-compare-close", Arc::new(Mutex::new(None)));
    click(cx, window, "database-compare-close");
    draw(cx, window);
    assert!(overlay_is_closed(cx, window));
}
