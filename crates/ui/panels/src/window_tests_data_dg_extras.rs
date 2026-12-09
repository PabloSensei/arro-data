//! T-2024: the DataGrip extras of the Database tool. Ctrl+Q and the menu of a table, a
//! column, an index and a foreign key open the Quick Documentation, a run lands in the
//! Query History file and the window pastes it back, and the result shows a filter of the
//! loaded rows, the whole value of a cell and the copies of a cell.
//!
//! `cargo test -p panels window_tests_data_dg_extras`
//!
//! No database is connected: the source is a scripted connection, and the history is a
//! file of the test.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, HistoryStore, QuickDocKind, ResultSet, Source, SourceId, Table,
    TableKind, Value,
};
use editor_view::EditorView;
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_history::QueryHistoryDialog;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_quick_doc::QuickDocModal;
use crate::window_tests::{bounds_of, click, draw, open_path, open_window, press, sample_project};
use crate::window_tests_database_sources::on_screen;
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

fn column(name: &str, type_name: &str, nullable: bool, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable,
        primary_key,
    }
}

/// `PUBLIC.OWNERS` with a key, a name and a note.
fn owners() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", false, true),
            column("NAME", "VARCHAR(40)", false, false),
            column("NOTE", "VARCHAR(200)", true, false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool with one scripted source and its tables.
fn tree(
    cx: &mut TestAppContext,
    name: &str,
    rows: ResultSet,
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
            rows,
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    (window, panel)
}

/// The rows one statement answers with: an id, a name and a note.
fn result_rows() -> ResultSet {
    ResultSet {
        columns: vec![
            column("ID", "INTEGER", false, true),
            column("NAME", "VARCHAR(40)", false, false),
            column("NOTE", "VARCHAR(200)", true, false),
        ],
        rows: vec![
            vec![
                Value::Integer(1),
                Value::Text("Ann".into()),
                Value::Text("{\"a\":1,\"list\":[2,3]}".into()),
            ],
            vec![Value::Integer(2), Value::Text("Bob".into()), Value::Null],
        ],
        update_count: None,
        truncated: false,
    }
}

/// The right button on a control, as the menus of the window open on it. The menu opens on
/// the press, so the release is left out: a menu over the pointer would take it.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// The whole value of a cell, as a double click on it opens.
fn double_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for clicks in 1..=2 {
        visual.simulate_event(ui_kit::gpui::MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: clicks,
            first_mouse: false,
        });
        visual.simulate_event(ui_kit::gpui::MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: clicks,
        });
    }
    cx.run_until_parked();
    draw(cx, window);
}

/// The label of a probe in the last frame.
fn probe(name: &str) -> Option<String> {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(drawn, _)| drawn == name)
        .and_then(|(_, control)| control.label)
        .map(|label| label.to_string())
}

fn quick_doc_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<QuickDocModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<QuickDocModal>().ok())
        .expect("the Quick Documentation window is open")
}

fn history_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<QueryHistoryDialog> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<QueryHistoryDialog>().ok())
        .expect("the Query History window is open")
}

fn overlay_closed(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .is_none()
}

fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn console_path(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> PathBuf {
    panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console")
}

/// The text of an open console.
fn console_text(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
    path: &Path,
) -> Option<String> {
    let view = window
        .read_with(cx, |workspace, _| workspace.view_of(path))
        .ok()
        .flatten()?;
    let view = view.downcast::<EditorView>().ok()?;
    view.read_with(cx, |view, _| view.text())
}

#[gpui::test]
fn ctrl_q_and_the_menu_open_the_documentation_of_the_table_and_of_a_column(
    cx: &mut TestAppContext,
) {
    let (window, _panel) = tree(cx, "database-dg-quick-doc", result_rows());
    draw(cx, window);

    // Ctrl+Q on the table row the tree cursor stands on.
    click(cx, window, "database-table-OWNERS");
    draw(cx, window);
    press(cx, window, "ctrl-q");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-quick-doc"),
        "Ctrl+Q opens the documentation of the table"
    );
    let doc = quick_doc_of(cx, window);
    let (kind, columns, ddl) = doc.read_with(cx, |doc, _| {
        let doc = doc.doc_for_test();
        (doc.kind, doc.columns.len(), doc.ddl.clone())
    });
    assert_eq!(kind, QuickDocKind::Table);
    assert_eq!(columns, 3, "the documentation lists the columns");
    assert!(
        ddl.contains("CREATE TABLE"),
        "the documentation shows the DDL: {ddl}"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(overlay_closed(cx, window), "Escape closes the window");

    // The same entry in the menu of the table.
    right_click(cx, window, "database-table-OWNERS");
    click_menu_row(cx, window, "Quick Documentation");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-quick-doc"),
        "the menu opens the documentation of the table"
    );
    press(cx, window, "escape");
    draw(cx, window);

    // The menu of a column documents the column.
    click(cx, window, "database-table-OWNERS-chevron");
    draw(cx, window);
    right_click(cx, window, "database-column-OWNERS-NAME");
    click_menu_row(cx, window, "Quick Documentation");
    draw(cx, window);
    let doc = quick_doc_of(cx, window);
    let (kind, selected) = doc.read_with(cx, |doc, _| {
        let doc = doc.doc_for_test();
        (doc.kind, doc.selected_column)
    });
    assert_eq!(kind, QuickDocKind::Column);
    assert_eq!(selected, Some(1), "the documentation focuses the column");

    // Ctrl+Q on the column row opens the same window.
    press(cx, window, "escape");
    draw(cx, window);
    click(cx, window, "database-column-OWNERS-NAME");
    press(cx, window, "ctrl-q");
    draw(cx, window);
    let doc = quick_doc_of(cx, window);
    assert_eq!(
        doc.read_with(cx, |doc, _| doc.doc_for_test().kind),
        QuickDocKind::Column
    );
}

#[gpui::test]
fn a_run_is_saved_to_the_history_and_the_window_pastes_it_back(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-dg-history", result_rows());
    let state_dir = panel.read_with(cx, |panel, _| panel.state_dir_for_test());
    let console = console_path(cx, &panel);
    fs::write(&console, "SELECT ID FROM OWNERS;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);

    press(cx, window, "ctrl-enter");
    crate::window_tests::wait_for_signal(cx, "the result of the statement", |cx| {
        panel.read_with(cx, |panel, _| !panel.results_for_test().is_empty())
    });
    crate::window_tests::wait_for_signal(cx, "the statement in the history file", |_| {
        HistoryStore::load(&state_dir)
            .entries()
            .iter()
            .any(|entry| entry.sql == "SELECT ID FROM OWNERS")
    });

    // The button of the console bar opens the window on the history of the file.
    draw(cx, window);
    click(cx, window, "database-sql-history");
    draw(cx, window);
    let dialog = history_of(cx, window);
    assert!(
        !dialog
            .read_with(cx, |dialog, _| dialog.visible_ids_for_test())
            .is_empty(),
        "the window lists the statement that ran"
    );
    click(cx, window, "database-history-row-0");
    draw(cx, window);
    click(cx, window, "database-history-paste");
    draw(cx, window);
    crate::window_tests::wait_for_signal(cx, "the SQL in the console", |cx| {
        console_text(cx, window, &console)
            .is_some_and(|text| text.matches("SELECT ID FROM OWNERS").count() >= 2)
    });
    assert!(
        overlay_closed(cx, window),
        "the window closes after the paste"
    );

    // Ctrl+Alt+H opens the same window when the panel has the keyboard.
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    window
        .update(cx, |_, window, cx| window.focus(&focus, cx))
        .unwrap();
    press(cx, window, "ctrl-alt-h");
    draw(cx, window);
    assert!(
        window
            .read_with(cx, |workspace, _| workspace.overlay_view())
            .ok()
            .flatten()
            .and_then(|view| view.downcast::<QueryHistoryDialog>().ok())
            .is_some(),
        "Ctrl+Alt+H opens the Query History window"
    );
}

#[gpui::test]
fn the_result_filter_hides_rows_and_the_cell_menu_copies_and_shows_the_value(
    cx: &mut TestAppContext,
) {
    let (window, panel) = tree(cx, "database-dg-result", result_rows());
    let console = console_path(cx, &panel);
    fs::write(&console, "SELECT * FROM OWNERS;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
    press(cx, window, "ctrl-enter");
    crate::window_tests::wait_for_signal(cx, "the result of the statement", |cx| {
        panel.read_with(cx, |panel, _| !panel.results_for_test().is_empty())
    });
    draw(cx, window);
    assert!(
        !on_screen(cx, window, "database-result-find"),
        "the filter field starts closed"
    );
    // The filter of the panel takes the key while the panel has the keyboard.
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    window
        .update(cx, |_, window, cx| window.focus(&focus, cx))
        .unwrap();

    // Ctrl+F over the result opens its filter, and the text hides the rows without it.
    press(cx, window, "ctrl-f");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-result-find"),
        "Ctrl+F opens the filter of the result"
    );
    crate::window_tests::type_text(cx, window, "bob");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-cell-1-0"),
        "the row with the text stays"
    );
    assert!(
        !on_screen(cx, window, "database-cell-0-0"),
        "the row without the text is hidden"
    );
    assert_eq!(
        probe("database-result-filter-count-text").as_deref(),
        Some("1 / 2 rows"),
        "the counter names the rows the filter keeps"
    );
    assert_eq!(
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .len(),
        1,
        "the filter sends no second statement"
    );

    // Escape closes the filter and the grid shows both rows again.
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!on_screen(cx, window, "database-result-find"));
    assert!(on_screen(cx, window, "database-cell-0-0"));

    // Copy WHERE Condition of the name of the first row.
    right_click(cx, window, "database-cell-0-1");
    click_menu_row(cx, window, "Copy WHERE Condition");
    assert_eq!(clipboard(cx).as_deref(), Some("\"NAME\" = 'Ann'"));

    // Copy Cell, Copy Row (TSV) and Copy as JSON of the first row.
    right_click(cx, window, "database-cell-0-1");
    click_menu_row(cx, window, "Copy Cell");
    assert_eq!(clipboard(cx).as_deref(), Some("Ann"));
    right_click(cx, window, "database-cell-0-1");
    click_menu_row(cx, window, "Copy Row (TSV)");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("1\tAnn\t{\"a\":1,\"list\":[2,3]}")
    );
    right_click(cx, window, "database-cell-0-1");
    click_menu_row(cx, window, "Copy as JSON");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("{\"ID\":1,\"NAME\":\"Ann\",\"NOTE\":\"{\\\"a\\\":1,\\\"list\\\":[2,3]}\"}")
    );

    // View Value of the JSON note: the window pretty-prints it and copies it.
    right_click(cx, window, "database-cell-0-2");
    click_menu_row(cx, window, "View Value…");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-result-value"),
        "View Value opens the window of the value"
    );
    let text = probe("database-result-value-text").expect("the value is drawn");
    assert!(
        text.contains("\"a\": 1"),
        "the JSON is pretty-printed: {text}"
    );
    click(cx, window, "database-result-value-copy");
    draw(cx, window);
    let copied = clipboard(cx).expect("the value is copied");
    assert!(
        copied.contains("\"a\": 1"),
        "the whole JSON is copied: {copied}"
    );
    assert!(copied.contains('\n'), "the JSON keeps its lines: {copied}");

    // A double click on a cell opens the same window.
    click(cx, window, "database-result-value-close");
    draw(cx, window);
    double_click(cx, window, "database-cell-0-1");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-result-value"),
        "a double click opens the window of the value"
    );
}
