//! T-2111: Undo and Redo of the edits of the data grid. Cell edits, rows and pasted blocks
//! go back with Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y, the toolbar buttons and the cell menu do
//! the same, Revert is one step of its own, and Submit clears the history.
//!
//! `cargo test -p panels window_tests_data_undo`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{RowKind, Table, TableKind, Value};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_data::DatabaseDataView;
use crate::database_panel::ScriptedCommand;
use crate::window_tests::{click, draw, press, type_text, wait_for_signal};
use crate::window_tests_database_data::{
    count, data_tab, owners, page, table, update, wait_for_rows,
};

fn clipboard(cx: &mut TestAppContext, text: &str) {
    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(text.to_owned())));
}

fn cell(
    cx: &TestAppContext,
    view: &gpui::Entity<DatabaseDataView>,
    row: usize,
    column: usize,
) -> Option<Value> {
    view.read_with(cx, |view, _| {
        view.model_for_test()
            .row(row)
            .and_then(|found| found.cell(column).cloned())
    })
}

fn cell_text(
    cx: &TestAppContext,
    view: &gpui::Entity<DatabaseDataView>,
    row: usize,
    column: usize,
) -> Option<String> {
    cell(cx, view, row, column).map(|value| value.text())
}

fn cell_selector(row: usize, column: usize) -> &'static str {
    Box::leak(format!("database-data-cell-{row}-{column}").into_boxed_str())
}

fn edit_cell(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    row: usize,
    column: usize,
    suffix: &str,
) {
    click(cx, window, cell_selector(row, column));
    press(cx, window, "enter");
    type_text(cx, window, suffix);
    press(cx, window, "enter");
}

fn can_undo(cx: &TestAppContext, view: &gpui::Entity<DatabaseDataView>) -> bool {
    view.read_with(cx, |view, _| view.can_undo_for_test())
}

fn can_redo(cx: &TestAppContext, view: &gpui::Entity<DatabaseDataView>) -> bool {
    view.read_with(cx, |view, _| view.can_redo_for_test())
}

fn dirty(cx: &TestAppContext, view: &gpui::Entity<DatabaseDataView>) -> bool {
    view.read_with(cx, |view, _| view.model_for_test().is_dirty())
}

#[gpui::test]
fn ctrl_z_and_redo_walk_through_cell_edits(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-undo-cells",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    assert!(!can_undo(cx, &view));
    assert!(!can_redo(cx, &view));
    let original = view.read_with(cx, |view, _| view.model_for_test().clone());
    press(cx, window, "ctrl-z");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().clone()),
        original,
        "Ctrl+Z with an empty history leaves the model as it was"
    );

    edit_cell(cx, window, 0, 1, " Lee");
    edit_cell(cx, window, 1, 1, " Jr");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann Lee"));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob Jr"));
    assert!(dirty(cx, &view));
    assert!(can_undo(cx, &view));
    assert!(!can_redo(cx, &view));

    press(cx, window, "ctrl-z");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann Lee"));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert!(dirty(cx, &view));
    assert!(can_undo(cx, &view));
    assert!(can_redo(cx, &view));
    assert_eq!(
        view.read_with(cx, |view, _| view.status_for_test()),
        Some("Undone.".to_owned())
    );
    assert_eq!(view.read_with(cx, |view, _| view.error_for_test()), None);

    press(cx, window, "ctrl-z");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert!(!dirty(cx, &view));
    assert!(!can_undo(cx, &view));
    assert!(can_redo(cx, &view));

    press(cx, window, "ctrl-shift-z");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann Lee"));
    assert!(dirty(cx, &view));
    assert!(can_undo(cx, &view));
    assert!(can_redo(cx, &view));
    assert_eq!(
        view.read_with(cx, |view, _| view.status_for_test()),
        Some("Redone.".to_owned())
    );

    press(cx, window, "ctrl-y");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann Lee"));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob Jr"));
    assert!(!can_redo(cx, &view));
}

#[gpui::test]
fn undo_restores_added_and_cloned_rows_and_redo_brings_them_back(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-undo-add-clone",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    press(cx, window, "alt-insert");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        3
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row(2).map(|r| r.kind())),
        Some(RowKind::New)
    );
    press(cx, window, "ctrl-z");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        2
    );
    assert!(!dirty(cx, &view));
    assert!(can_redo(cx, &view));
    press(cx, window, "ctrl-y");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        3
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row(2).map(|r| r.kind())),
        Some(RowKind::New)
    );
    assert!(dirty(cx, &view));

    // Back to the page as it was read before the clone is tried.
    press(cx, window, "ctrl-z");
    click(cx, window, cell_selector(0, 1));
    press(cx, window, "ctrl-d");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        3
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row(1).map(|r| r.kind())),
        Some(RowKind::New)
    );
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Ann"));
    assert_eq!(cell_text(cx, &view, 2, 1).as_deref(), Some("Bob"));
    assert!(!can_redo(cx, &view), "a new edit clears Redo");

    press(cx, window, "ctrl-z");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        2
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row(1).map(|r| r.kind())),
        Some(RowKind::Existing)
    );
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert!(!dirty(cx, &view));

    press(cx, window, "ctrl-y");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        3
    );
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Ann"));
}

#[gpui::test]
fn undo_restores_deleted_rows_and_pasted_cells(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-undo-delete-paste",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    click(cx, window, cell_selector(0, 0));
    press(cx, window, "ctrl-delete");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row(0).map(|r| r.kind())),
        Some(RowKind::Deleted)
    );
    press(cx, window, "ctrl-z");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row(0).map(|r| r.kind())),
        Some(RowKind::Existing)
    );
    assert!(!dirty(cx, &view));
    press(cx, window, "ctrl-y");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row(0).map(|r| r.kind())),
        Some(RowKind::Deleted)
    );
    press(cx, window, "ctrl-z");

    click(cx, window, cell_selector(0, 0));
    clipboard(cx, "10\tAnna\n20\tBob\n");
    press(cx, window, "ctrl-v");
    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(10)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Anna"));
    assert_eq!(cell(cx, &view, 1, 0), Some(Value::Integer(20)));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert!(dirty(cx, &view));

    press(cx, window, "ctrl-z");
    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(1)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert_eq!(cell(cx, &view, 1, 0), Some(Value::Integer(2)));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert!(!dirty(cx, &view));
    assert_eq!(view.read_with(cx, |view, _| view.error_for_test()), None);

    press(cx, window, "ctrl-shift-z");
    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(10)));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Anna"));
    assert!(dirty(cx, &view));
}

#[gpui::test]
fn revert_is_one_undoable_step(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-undo-revert",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    edit_cell(cx, window, 0, 1, " Lee");
    assert!(dirty(cx, &view));
    click(cx, window, "database-data-revert");
    assert!(!dirty(cx, &view));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert!(can_undo(cx, &view));
    assert!(!can_redo(cx, &view));

    press(cx, window, "ctrl-z");
    assert!(dirty(cx, &view));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann Lee"));
    assert!(can_redo(cx, &view));

    press(cx, window, "ctrl-y");
    assert!(!dirty(cx, &view));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert_eq!(
        view.read_with(cx, |view, _| view.status_for_test()),
        Some("Redone.".to_owned())
    );
}

#[gpui::test]
fn a_successful_submit_clears_the_history(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-undo-submit",
        table(),
        vec![page(owners()), count(2), update(), page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    edit_cell(cx, window, 0, 1, " Lee");
    assert!(can_undo(cx, &view));
    press(cx, window, "ctrl-enter");
    wait_for_signal(cx, "the commit of the transaction", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .scripted_commands_for_test()
                .iter()
                .any(|command| matches!(command, ScriptedCommand::Commit))
        })
    });
    wait_for_signal(cx, "the page after the commit", |cx| {
        view.read_with(cx, |view, _| {
            !view.model_for_test().is_dirty()
                && view.status_for_test().is_none()
                && view.total_for_test().is_some()
        })
    });
    draw(cx, window);

    assert!(!can_undo(cx, &view));
    assert!(!can_redo(cx, &view));
    let committed = view.read_with(cx, |view, _| view.model_for_test().clone());
    press(cx, window, "ctrl-z");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().clone()),
        committed,
        "Ctrl+Z after Submit leaves the reloaded page as it is"
    );
    click(cx, window, "database-data-undo");
    click(cx, window, "database-data-redo");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().clone()),
        committed
    );
}

#[gpui::test]
fn the_toolbar_buttons_undo_and_redo_like_the_keys(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-undo-buttons",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    click(cx, window, "database-data-undo");
    click(cx, window, "database-data-redo");
    assert!(!dirty(cx, &view));

    edit_cell(cx, window, 0, 1, " Lee");
    click(cx, window, "database-data-undo");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert!(!dirty(cx, &view));
    assert!(can_redo(cx, &view));
    click(cx, window, "database-data-undo");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert!(!can_undo(cx, &view));

    click(cx, window, "database-data-redo");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann Lee"));
    assert!(dirty(cx, &view));
    assert!(!can_redo(cx, &view));
    click(cx, window, "database-data-redo");
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann Lee"));
}

#[gpui::test]
fn a_read_only_view_keeps_no_history(cx: &mut TestAppContext) {
    let view_table = Table {
        kind: TableKind::View,
        ..table()
    };
    let (window, panel) = data_tab(
        cx,
        "database-data-undo-view",
        view_table.clone(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &view_table, 2);
    draw(cx, window);

    click(cx, window, cell_selector(0, 1));
    press(cx, window, "enter");
    type_text(cx, window, " Lee");
    press(cx, window, "enter");
    press(cx, window, "alt-insert");
    press(cx, window, "ctrl-delete");
    press(cx, window, "ctrl-z");
    press(cx, window, "ctrl-shift-z");
    press(cx, window, "ctrl-y");
    click(cx, window, "database-data-undo");
    click(cx, window, "database-data-redo");

    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        2
    );
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row(0).map(|r| r.kind())),
        Some(RowKind::Existing)
    );
    assert!(!dirty(cx, &view));
    assert!(!can_undo(cx, &view));
    assert!(!can_redo(cx, &view));
}
