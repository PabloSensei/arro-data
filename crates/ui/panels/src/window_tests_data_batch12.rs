//! T-2040: the Database window uses the pieces of the batch 12. Ctrl+Enter asks which part
//! of a console with more than one part to run, the limit dropdown of the toolbar changes
//! how many rows a statement reads, Saved Queries saves the query of the console and puts
//! it back, and the switcher of the consoles renames, duplicates and deletes their files.
//!
//! No database is reached: the source answers through the scripted connection of the window
//! tests.
//!
//! `cargo test -p panels window_tests_data_batch12`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_bookmarks::SavedQueriesModal;
use crate::database_chooser::StatementChooserModal;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    active_path, buffer_of, click, draw, editor_of, open_path, open_window, press, sample_project,
    type_text, wait_for_signal,
};
use crate::window_tests_menus::click_menu_row;

const SOURCE: &str = "owners";

/// A console with two statements, the first one holding a subquery.
const TWO_STATEMENTS: &str =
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

/// The label of a control in the last frame.
fn label_of(name: &str) -> String {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(control, _)| control == name)
        .and_then(|(_, probe)| probe.label)
        .map(|label| label.to_string())
        .unwrap_or_default()
}

/// The statements the scripted connection was sent, with their row limits, in order.
fn queries(
    cx: &TestAppContext,
    panel: &gpui::Entity<DatabasePanel>,
) -> Vec<(String, Option<usize>)> {
    panel.read_with(cx, |panel, _| panel.queries_for_test())
}

/// The Choose Statement to Execute window, when it is open.
fn chooser_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<StatementChooserModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .expect("the window reads its overlay")
        .and_then(|view| view.downcast::<StatementChooserModal>().ok())
        .expect("the Choose Statement window is open")
}

/// The consoles of the source as the state folder holds them.
fn consoles(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<(String, bool)> {
    panel.read_with(cx, |panel, _| {
        let state_dir = panel.state_dir_for_test();
        database::list_consoles(&state_dir, &SourceId::new(SOURCE))
            .into_iter()
            .map(|file| (file.name, file.path.is_file()))
            .collect()
    })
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

/// Moves the caret to the byte `offset` of the first line of the console.
fn caret_to(cx: &mut TestAppContext, window: WindowHandle<Workspace>, offset: usize) {
    press(cx, window, "ctrl-home");
    let keys = std::iter::repeat_n("right", offset)
        .collect::<Vec<_>>()
        .join(" ");
    press(cx, window, &keys);
}

#[ui_kit::gpui::test]
fn ctrl_enter_asks_which_part_of_the_console_runs(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "batch12-chooser");
    console_open(cx, window, &panel, TWO_STATEMENTS);
    // The caret stands inside the subquery: the statement, the subquery and the whole
    // console are the three parts the window offers.
    let caret = TWO_STATEMENTS.find("owner_id").expect("the subquery");
    caret_to(cx, window, caret);
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert_eq!(
        chooser_of(cx, window).read_with(cx, |dialog, _| dialog.candidates_count_for_test()),
        3,
        "the console offers the statement, its subquery and the whole script"
    );

    // The second row is the subquery: it runs alone.
    press(cx, window, "down");
    draw(cx, window);
    press(cx, window, "enter");
    draw(cx, window);
    wait_for_signal(cx, "the subquery of the console", |cx| {
        !queries(cx, &panel).is_empty()
    });
    assert_eq!(
        queries(cx, &panel),
        vec![("SELECT owner_id FROM pets".to_owned(), Some(500))],
        "the subquery under the caret ran, with the rows of the default limit"
    );

    // The third row is the whole console: Ctrl+Enter, two rows down, Enter.
    caret_to(cx, window, caret);
    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert_eq!(
        chooser_of(cx, window).read_with(cx, |dialog, _| dialog.candidates_count_for_test()),
        3
    );
    press(cx, window, "down down");
    draw(cx, window);
    press(cx, window, "enter");
    draw(cx, window);
    wait_for_signal(cx, "the statements of the whole console", |cx| {
        queries(cx, &panel).len() >= 3
    });
    let sent = queries(cx, &panel);
    assert_eq!(
        sent.iter().map(|(sql, _)| sql.as_str()).collect::<Vec<_>>(),
        vec![
            "SELECT owner_id FROM pets",
            "SELECT id FROM owners WHERE id IN (SELECT owner_id FROM pets)",
            "SELECT 2"
        ],
        "the whole console ran both of its statements"
    );
}

#[ui_kit::gpui::test]
fn ctrl_enter_runs_a_single_statement_without_a_window(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "batch12-single");
    console_open(cx, window, &panel, "SELECT id FROM owners;\n");

    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        window
            .read_with(cx, |workspace, _| workspace.overlay_view())
            .expect("the window reads its overlay")
            .is_none(),
        "one statement runs at once, without the Choose Statement window"
    );
    wait_for_signal(cx, "the statement of the console", |cx| {
        !queries(cx, &panel).is_empty()
    });
    assert_eq!(
        queries(cx, &panel),
        vec![("SELECT id FROM owners".to_owned(), Some(500))]
    );
}

#[ui_kit::gpui::test]
fn the_limit_dropdown_changes_the_rows_of_a_statement(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "batch12-limit");
    console_open(cx, window, &panel, "SELECT id FROM owners;\n");
    assert_eq!(
        label_of("database-result-limit"),
        "Limit: 500",
        "the dropdown follows the setting of the window first"
    );

    click(cx, window, "database-result-limit");
    draw(cx, window);
    click_menu_row(cx, window, "100 rows");
    draw(cx, window);
    assert_eq!(label_of("database-result-limit"), "Limit: 100");

    click(cx, window, "database-sql-execute");
    wait_for_signal(cx, "the statement with the smaller limit", |cx| {
        !queries(cx, &panel).is_empty()
    });
    assert_eq!(
        queries(cx, &panel)[0],
        ("SELECT id FROM owners".to_owned(), Some(100)),
        "the statement reads the rows the dropdown names"
    );

    click(cx, window, "database-result-limit");
    draw(cx, window);
    click_menu_row(cx, window, "All rows (no limit)");
    draw(cx, window);
    assert_eq!(label_of("database-result-limit"), "Limit: All");

    click(cx, window, "database-sql-execute");
    wait_for_signal(cx, "the statement without a limit", |cx| {
        queries(cx, &panel).len() >= 2
    });
    assert_eq!(
        queries(cx, &panel)[1],
        ("SELECT id FROM owners".to_owned(), None),
        "All rows asks the driver for every row of the answer"
    );
}

#[ui_kit::gpui::test]
fn a_saved_query_of_the_console_inserts_and_runs(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "batch12-saved");
    let console = console_open(cx, window, &panel, "SELECT id FROM owners;\n");

    // The query of the console waits for a name in the save form of the window.
    click(cx, window, "database-sql-bookmarks");
    draw(cx, window);
    click(cx, window, "database-bookmarks-name");
    press(cx, window, "ctrl-a");
    type_text(cx, window, "Owners");
    click(cx, window, "database-bookmarks-save");
    draw(cx, window);
    let saved = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .expect("the window reads its overlay")
        .and_then(|view| view.downcast::<SavedQueriesModal>().ok())
        .expect("the Saved Queries window stays open");
    assert_eq!(
        saved.read_with(cx, |dialog, _| dialog.names_for_test()),
        vec!["Owners".to_owned()],
        "the query of the console joined the library"
    );
    assert_eq!(
        saved.read_with(cx, |dialog, _| dialog.folder_for_test()),
        None,
        "the list keeps the whole library after the save"
    );
    assert_eq!(
        saved.read_with(cx, |dialog, _| dialog.status_for_test()),
        None,
        "the save left no failure on screen"
    );

    // Insert into Console puts the saved SQL at the caret.
    press(cx, window, "ctrl-end");
    click(cx, window, "database-bookmarks-insert");
    draw(cx, window);
    let view = editor_of(cx, window, &console);
    let text = buffer_of(cx, &view);
    assert_eq!(
        text.matches("SELECT id FROM owners").count(),
        2,
        "the saved query landed in the console: {text:?}"
    );

    // Run Query runs the saved SQL against the source, not the text of the console.
    click(cx, window, "database-sql-bookmarks");
    draw(cx, window);
    click(cx, window, "database-bookmarks-save-toggle");
    draw(cx, window);
    click(cx, window, "database-bookmarks-row-0");
    draw(cx, window);
    click(cx, window, "database-bookmarks-run");
    draw(cx, window);
    wait_for_signal(cx, "the saved query", |cx| !queries(cx, &panel).is_empty());
    assert!(
        queries(cx, &panel)
            .iter()
            .any(|(sql, _)| sql == "SELECT id FROM owners"),
        "Run Query sends the saved SQL: {:?}",
        queries(cx, &panel)
    );
}

#[ui_kit::gpui::test]
fn the_switcher_of_the_consoles_duplicates_renames_and_deletes(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "batch12-consoles");
    console_open(cx, window, &panel, "SELECT id FROM owners;\n");
    assert_eq!(label_of("database-sql-console"), "console");

    // The copy lands under the next free name and opens in a tab of its own.
    click(cx, window, "database-sql-console");
    draw(cx, window);
    click_menu_row(cx, window, "Duplicate Console");
    draw(cx, window);
    assert_eq!(
        consoles(cx, &panel),
        vec![("console".to_owned(), true), ("console 2".to_owned(), true)],
        "the duplicate is a file of the console folder"
    );
    assert_eq!(
        label_of("database-sql-console"),
        "console 2",
        "the tab of the copy names its file"
    );

    // Rename gives the console a name of the user's.
    click(cx, window, "database-sql-console");
    draw(cx, window);
    click_menu_row(cx, window, "Rename Console…");
    draw(cx, window);
    press(cx, window, "ctrl-a");
    type_text(cx, window, "daily-metrics");
    press(cx, window, "enter");
    draw(cx, window);
    assert_eq!(
        consoles(cx, &panel),
        vec![
            ("console".to_owned(), true),
            ("daily-metrics".to_owned(), true)
        ],
        "the file of the console carries the new name, and the old name is gone"
    );
    assert_eq!(
        label_of("database-sql-console"),
        "daily-metrics",
        "the switcher names the renamed console"
    );

    // Delete drops the renamed console and falls back to the one that is left.
    click(cx, window, "database-sql-console");
    draw(cx, window);
    click_menu_row(cx, window, "Delete Console");
    draw(cx, window);
    assert_eq!(
        consoles(cx, &panel),
        vec![("console".to_owned(), true)],
        "the deleted console leaves the folder"
    );
    assert_eq!(
        label_of("database-sql-console"),
        "console",
        "the switcher names the console that is left"
    );
    let remaining = console_of(cx, &panel);
    assert_eq!(
        active_path(cx, window).as_deref(),
        Some(remaining.as_path()),
        "the tab of the console that is left is open"
    );
}
