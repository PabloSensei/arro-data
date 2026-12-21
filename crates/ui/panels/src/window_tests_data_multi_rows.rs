//! T-2118: deleting and cloning several selected rows of the data grid. A selection of
//! rows drawn with the row numbers, a drag or Ctrl+A deletes or clones every row in it
//! as one step of Undo and Submit writes a statement for each of them; a table without a
//! key keeps its existing rows, a read-only view changes nothing, and a cell or column
//! selection still acts on the active row alone.
//!
//! `cargo test -p panels window_tests_data_multi_rows`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{RowKind, Table, TableKind, Value};
use ui_kit::gpui;
use ui_kit::gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::database_data::DatabaseDataView;
use crate::database_panel::{DatabasePanel, ScriptedCommand};
use crate::window_tests::{bounds_of, click, draw, press};
use crate::window_tests_database_data::{
    count, data_tab, owners, page, table, update, wait_for_rows,
};
use crate::window_tests_menus::click_menu_row;

const NO_KEY_HINT: &str = "The table has no key, so a row cannot be told apart";

fn three_owners() -> Vec<Vec<Value>> {
    vec![
        vec![
            Value::Integer(1),
            Value::Text("Ann".into()),
            Value::Integer(30),
        ],
        vec![
            Value::Integer(2),
            Value::Text("Bob".into()),
            Value::Integer(40),
        ],
        vec![
            Value::Integer(3),
            Value::Text("Cid".into()),
            Value::Integer(50),
        ],
    ]
}

fn keyless_table() -> Table {
    let mut table = table();
    table.columns[0].primary_key = false;
    table
}

fn view_table() -> Table {
    Table {
        kind: TableKind::View,
        ..table()
    }
}

fn kinds(cx: &TestAppContext, view: &gpui::Entity<DatabaseDataView>) -> Vec<RowKind> {
    view.read_with(cx, |view, _| {
        view.model_for_test()
            .rows()
            .iter()
            .map(|row| row.kind())
            .collect()
    })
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

fn row_count(cx: &TestAppContext, view: &gpui::Entity<DatabaseDataView>) -> usize {
    view.read_with(cx, |view, _| view.model_for_test().row_count())
}

fn dirty(cx: &TestAppContext, view: &gpui::Entity<DatabaseDataView>) -> bool {
    view.read_with(cx, |view, _| view.model_for_test().is_dirty())
}

fn status(cx: &TestAppContext, view: &gpui::Entity<DatabaseDataView>) -> Option<String> {
    view.read_with(cx, |view, _| view.status_for_test())
}

fn can_undo(cx: &TestAppContext, view: &gpui::Entity<DatabaseDataView>) -> bool {
    view.read_with(cx, |view, _| view.can_undo_for_test())
}

fn statements(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<String> {
    panel.read_with(cx, |panel, _| {
        panel
            .scripted_commands_for_test()
            .into_iter()
            .filter_map(|command| match command {
                ScriptedCommand::Query { sql, .. } => Some(sql),
                _ => None,
            })
            .collect()
    })
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

fn click_at(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    at: ui_kit::gpui::Point<ui_kit::gpui::Pixels>,
    modifiers: Modifiers,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_click(at, modifiers);
    cx.run_until_parked();
}

fn shift_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let at = bounds_of(cx, window, selector).center();
    click_at(cx, window, at, shift());
}

fn drag(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    from: &'static str,
    to: &'static str,
) {
    let from = bounds_of(cx, window, from).center();
    let to = bounds_of(cx, window, to).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let at = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

#[gpui::test]
fn deleting_selected_rows_is_one_undo_step_and_submits_each_delete(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-multi-delete",
        table(),
        vec![
            page(three_owners()),
            count(3),
            update(),
            update(),
            page(three_owners()),
            count(3),
        ],
    );
    let view = wait_for_rows(cx, &panel, &table(), 3);
    draw(cx, window);

    click(cx, window, "database-data-number-0");
    shift_click(cx, window, "database-data-number-1");
    draw(cx, window);
    click(cx, window, "database-data-delete");

    assert_eq!(
        kinds(cx, &view),
        vec![RowKind::Deleted, RowKind::Deleted, RowKind::Existing]
    );
    assert_eq!(row_count(cx, &view), 3);
    assert_eq!(
        status(cx, &view),
        Some("Deleted 2 row(s); Submit saves them.".into())
    );
    assert_eq!(view.read_with(cx, |view, _| view.error_for_test()), None);

    press(cx, window, "ctrl-z");
    assert_eq!(kinds(cx, &view), vec![RowKind::Existing; 3]);
    assert_eq!(row_count(cx, &view), 3);
    assert!(!dirty(cx, &view));
    assert!(!can_undo(cx, &view), "both rows went back in one step");

    press(cx, window, "ctrl-y");
    assert_eq!(
        kinds(cx, &view),
        vec![RowKind::Deleted, RowKind::Deleted, RowKind::Existing]
    );

    press(cx, window, "ctrl-enter");
    crate::window_tests::wait_for_signal(cx, "the commit of the deletes", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .scripted_commands_for_test()
                .iter()
                .any(|command| matches!(command, ScriptedCommand::Commit))
        })
    });
    let deletes: Vec<String> = statements(cx, &panel)
        .into_iter()
        .filter(|sql| sql.starts_with("DELETE FROM"))
        .collect();
    assert_eq!(
        deletes,
        vec![
            "DELETE FROM \"PUBLIC\".\"OWNERS\" WHERE \"ID\" = 1".to_owned(),
            "DELETE FROM \"PUBLIC\".\"OWNERS\" WHERE \"ID\" = 2".to_owned(),
        ]
    );
}

#[gpui::test]
fn cloning_selected_rows_copies_each_below_its_own_row(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-multi-clone",
        table(),
        vec![page(three_owners()), count(3)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 3);
    draw(cx, window);

    drag(
        cx,
        window,
        "database-data-number-0",
        "database-data-number-1",
    );
    draw(cx, window);
    click(cx, window, "database-data-clone-row");

    assert_eq!(
        kinds(cx, &view),
        vec![
            RowKind::Existing,
            RowKind::New,
            RowKind::Existing,
            RowKind::New,
            RowKind::Existing,
        ]
    );
    assert_eq!(row_count(cx, &view), 5);
    assert_eq!(cell(cx, &view, 1, 0), None, "the copy leaves the key unset");
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Ann"));
    assert_eq!(cell(cx, &view, 1, 2), Some(Value::Integer(30)));
    assert_eq!(cell(cx, &view, 3, 0), None, "the copy leaves the key unset");
    assert_eq!(cell_text(cx, &view, 3, 1).as_deref(), Some("Bob"));
    assert_eq!(cell(cx, &view, 3, 2), Some(Value::Integer(40)));
    assert_eq!(cell_text(cx, &view, 4, 1).as_deref(), Some("Cid"));
    assert_eq!(
        status(cx, &view),
        Some("Copied 2 row(s); Submit saves them.".into())
    );

    press(cx, window, "ctrl-z");
    assert_eq!(row_count(cx, &view), 3);
    assert_eq!(kinds(cx, &view), vec![RowKind::Existing; 3]);
    assert!(!dirty(cx, &view));
    assert!(!can_undo(cx, &view), "both copies went back in one step");

    press(cx, window, "ctrl-y");
    assert_eq!(row_count(cx, &view), 5);
}

#[gpui::test]
fn keyless_table_refuses_existing_deletes_but_clones_and_drops_new_rows(cx: &mut TestAppContext) {
    let keyless = keyless_table();
    let (window, panel) = data_tab(
        cx,
        "database-data-multi-no-key",
        keyless.clone(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &keyless, 2);
    draw(cx, window);

    click(cx, window, "database-data-number-0");
    shift_click(cx, window, "database-data-number-1");
    draw(cx, window);
    click(cx, window, "database-data-delete");

    assert_eq!(row_count(cx, &view), 2);
    assert_eq!(kinds(cx, &view), vec![RowKind::Existing; 2]);
    assert!(!dirty(cx, &view));
    assert!(!can_undo(cx, &view));
    assert_eq!(status(cx, &view), Some(NO_KEY_HINT.to_owned()));
    assert_eq!(view.read_with(cx, |view, _| view.error_for_test()), None);

    click(cx, window, "database-data-clone-row");
    assert_eq!(row_count(cx, &view), 4);
    assert_eq!(
        kinds(cx, &view),
        vec![
            RowKind::Existing,
            RowKind::New,
            RowKind::Existing,
            RowKind::New,
        ]
    );
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Ann"));
    assert_eq!(cell_text(cx, &view, 3, 1).as_deref(), Some("Bob"));
    press(cx, window, "ctrl-z");
    assert_eq!(row_count(cx, &view), 2);

    press(cx, window, "alt-insert");
    assert_eq!(row_count(cx, &view), 3);
    press(cx, window, "ctrl-delete");
    assert_eq!(row_count(cx, &view), 2);
    assert_eq!(kinds(cx, &view), vec![RowKind::Existing; 2]);
    assert!(!dirty(cx, &view));
    assert_eq!(view.read_with(cx, |view, _| view.error_for_test()), None);
}

#[gpui::test]
fn a_read_only_view_refuses_multi_row_delete_and_clone(cx: &mut TestAppContext) {
    let view_table = view_table();
    let (window, panel) = data_tab(
        cx,
        "database-data-multi-view",
        view_table.clone(),
        vec![page(three_owners()), count(3)],
    );
    let view = wait_for_rows(cx, &panel, &view_table, 3);
    draw(cx, window);

    click(cx, window, "database-data-number-0");
    shift_click(cx, window, "database-data-number-1");
    draw(cx, window);
    let reason = view.read_with(cx, |view, _| view.read_only_reason());

    click(cx, window, "database-data-delete");
    assert_eq!(row_count(cx, &view), 3);
    assert_eq!(kinds(cx, &view), vec![RowKind::Existing; 3]);
    assert!(!dirty(cx, &view));
    assert!(!can_undo(cx, &view));
    assert_eq!(status(cx, &view), reason);

    click(cx, window, "database-data-clone-row");
    assert_eq!(row_count(cx, &view), 3);
    assert_eq!(kinds(cx, &view), vec![RowKind::Existing; 3]);
    assert!(!dirty(cx, &view));
    assert!(!can_undo(cx, &view));
    assert_eq!(status(cx, &view), reason);
}

#[gpui::test]
fn a_cell_or_column_selection_edits_only_the_active_row(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-multi-single",
        table(),
        vec![page(three_owners()), count(3)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 3);
    draw(cx, window);

    click(cx, window, "database-data-cell-1-1");
    draw(cx, window);
    press(cx, window, "ctrl-d");
    assert_eq!(row_count(cx, &view), 4);
    assert_eq!(
        kinds(cx, &view),
        vec![
            RowKind::Existing,
            RowKind::Existing,
            RowKind::New,
            RowKind::Existing,
        ]
    );
    assert_eq!(cell(cx, &view, 2, 0), None);
    assert_eq!(cell_text(cx, &view, 2, 1).as_deref(), Some("Bob"));
    assert_eq!(cell(cx, &view, 2, 2), Some(Value::Integer(40)));
    press(cx, window, "ctrl-z");
    assert_eq!(row_count(cx, &view), 3);

    click(cx, window, "database-data-cell-1-1");
    draw(cx, window);
    press(cx, window, "ctrl-delete");
    assert_eq!(
        kinds(cx, &view),
        vec![RowKind::Existing, RowKind::Deleted, RowKind::Existing]
    );
    assert_eq!(row_count(cx, &view), 3);
    press(cx, window, "ctrl-z");
    assert_eq!(kinds(cx, &view), vec![RowKind::Existing; 3]);

    click(cx, window, "database-data-cell-0-0");
    draw(cx, window);
    click(cx, window, "database-data-head-0");
    draw(cx, window);
    press(cx, window, "ctrl-delete");
    assert_eq!(
        kinds(cx, &view),
        vec![RowKind::Deleted, RowKind::Existing, RowKind::Existing]
    );
    assert_eq!(row_count(cx, &view), 3);
}

#[gpui::test]
fn the_grid_menu_deletes_the_selected_rows(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-multi-menu",
        table(),
        vec![page(three_owners()), count(3)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 3);
    draw(cx, window);

    click(cx, window, "database-data-number-0");
    shift_click(cx, window, "database-data-number-1");
    draw(cx, window);
    right_click(cx, window, "database-data-number-0");
    let has_label = window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .is_some_and(|entries| entries.iter().any(|entry| entry.label == "Delete Rows"))
        })
        .unwrap_or(false);
    assert!(has_label, "the menu names the several selected rows");
    click_menu_row(cx, window, "Delete Rows");

    assert_eq!(
        kinds(cx, &view),
        vec![RowKind::Deleted, RowKind::Deleted, RowKind::Existing]
    );
    assert_eq!(row_count(cx, &view), 3);
}
