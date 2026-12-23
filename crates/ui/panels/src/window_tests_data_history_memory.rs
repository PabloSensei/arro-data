//! T-2123: the memory limit of the Undo and Redo history of the data grid and the single
//! clone of a pasted block. Big snapshots are evicted by bytes as well as by step count,
//! the newest steps still undo and redo, and a failed paste adds no step.
//!
//! `cargo test -p panels window_tests_data_history_memory`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Column, ColumnKind, ResultSet, Table, TableKind, Value};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_data::DatabaseDataView;
use crate::database_panel::ScriptedReply;
use crate::window_tests::{draw, press};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};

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

fn long_text_table() -> Table {
    let columns: Vec<Column> = (0..4)
        .map(|index| Column {
            name: format!("T{index}"),
            type_name: "VARCHAR".into(),
            kind: ColumnKind::Text,
            nullable: index != 0,
            primary_key: index == 0,
        })
        .collect();
    Table {
        schema: "PUBLIC".into(),
        name: "DOCUMENTS".into(),
        kind: TableKind::Table,
        columns,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn long_text_page(table: &Table, rows: usize, bytes: usize) -> ScriptedReply {
    let filler = "x".repeat(bytes);
    let rows = (0..rows)
        .map(|row| {
            (0..4)
                .map(|column| Value::Text(format!("r{row}c{column}-{filler}")))
                .collect()
        })
        .collect();
    ScriptedReply {
        result: ResultSet {
            columns: table.columns.clone(),
            rows,
            update_count: None,
            truncated: false,
        },
        error: None,
    }
}

#[gpui::test]
fn big_snapshots_are_evicted_by_bytes_and_the_newest_steps_still_work(cx: &mut TestAppContext) {
    let big = long_text_table();
    let reply = long_text_page(&big, 4, 8 * 1024);
    let (window, panel) = data_tab(
        cx,
        "database-data-history-bytes",
        big.clone(),
        vec![reply, count(4)],
    );
    let view = wait_for_rows(cx, &panel, &big, 4);
    draw(cx, window);

    let limit = DatabaseDataView::history_bytes_limit_for_test();
    press(cx, window, "alt-insert");
    let snapshot = view.read_with(cx, |view, _| view.undo_bytes_for_test());
    assert!(snapshot > 2 * 1024 * 1024 / 10, "{snapshot}");
    assert!(view.read_with(cx, |view, _| view.undo_len_for_test()) == 1);

    // Each addition snapshots the whole model with its long texts; the byte limit cuts the
    // oldest steps long before the 100-step limit.
    let edits = 80;
    for _ in 1..edits {
        press(cx, window, "alt-insert");
    }
    let rows_before = 4 + edits;
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        rows_before
    );
    let kept = view.read_with(cx, |view, _| view.undo_len_for_test());
    let bytes = view.read_with(cx, |view, _| view.undo_bytes_for_test());
    assert!(kept > 0);
    assert!(
        kept < edits,
        "the oldest steps are evicted by the byte limit: {kept} of {edits} kept"
    );
    assert!(kept <= 100);
    assert!(
        bytes <= limit,
        "undo holds {bytes} bytes of a limit of {limit}"
    );

    // Undo walks back through the kept steps and stops at the oldest one that fits.
    for _ in 0..kept {
        press(cx, window, "ctrl-z");
    }
    assert!(!view.read_with(cx, |view, _| view.can_undo_for_test()));
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        rows_before - kept,
        "the evicted steps cannot be undone"
    );
    assert!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()) > 4,
        "the original page is out of reach once the oldest steps are evicted"
    );

    // Redo is bounded too and still repeats the newest undone step.
    let redo_len = view.read_with(cx, |view, _| view.redo_len_for_test());
    let redo_bytes = view.read_with(cx, |view, _| view.redo_bytes_for_test());
    assert!(redo_len > 0);
    assert!(redo_len <= 100);
    assert!(
        redo_bytes <= limit,
        "redo holds {redo_bytes} bytes of a limit of {limit}"
    );
    press(cx, window, "ctrl-y");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        rows_before - kept + 1
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.redo_len_for_test()),
        redo_len - 1
    );
}

#[gpui::test]
fn small_edits_keep_at_most_hundred_steps(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-history-steps",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    let edits = 105;
    for _ in 0..edits {
        press(cx, window, "alt-insert");
    }
    assert_eq!(
        view.read_with(cx, |view, _| view.undo_len_for_test()),
        100,
        "the step limit holds even when the snapshots are small"
    );
    assert!(
        view.read_with(cx, |view, _| view.undo_bytes_for_test())
            <= DatabaseDataView::history_bytes_limit_for_test()
    );

    for _ in 0..100 {
        press(cx, window, "ctrl-z");
    }
    assert!(!view.read_with(cx, |view, _| view.can_undo_for_test()));
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        2 + edits - 100,
        "the five oldest additions stay out of reach"
    );
}

#[gpui::test]
fn paste_is_one_history_step_and_a_failed_paste_adds_none(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-history-paste",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    click_cell(cx, window, 0, 0);
    clipboard(cx, "10\tAnna\n20\tBob\n");
    press(cx, window, "ctrl-v");
    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(10)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Anna"));
    assert_eq!(cell(cx, &view, 1, 0), Some(Value::Integer(20)));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert_eq!(
        view.read_with(cx, |view, _| view.undo_len_for_test()),
        1,
        "the whole block is one Undo step"
    );
    let pasted_bytes = view.read_with(cx, |view, _| view.undo_bytes_for_test());
    assert!(pasted_bytes > 0);

    // A bad value leaves the model and the history as they were.
    let pasted = view.read_with(cx, |view, _| view.model_for_test().clone());
    click_cell(cx, window, 0, 0);
    clipboard(cx, "abc\tNobody");
    press(cx, window, "ctrl-v");
    let error = view
        .read_with(cx, |view, _| view.error_for_test())
        .expect("the bad value is named");
    assert!(error.contains("abc is not a whole number"), "{error}");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().clone()),
        pasted
    );
    assert_eq!(view.read_with(cx, |view, _| view.undo_len_for_test()), 1);
    assert_eq!(
        view.read_with(cx, |view, _| view.undo_bytes_for_test()),
        pasted_bytes
    );

    press(cx, window, "ctrl-z");
    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(1)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert_eq!(cell(cx, &view, 1, 0), Some(Value::Integer(2)));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert!(!view.read_with(cx, |view, _| view.can_undo_for_test()));
    assert!(view.read_with(cx, |view, _| view.can_redo_for_test()));

    press(cx, window, "ctrl-y");
    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(10)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Anna"));
    assert_eq!(cell(cx, &view, 1, 0), Some(Value::Integer(20)));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
}

fn click_cell(cx: &mut TestAppContext, window: WindowHandle<Workspace>, row: usize, column: usize) {
    let selector = format!("database-data-cell-{row}-{column}");
    crate::window_tests::click(cx, window, Box::leak(selector.into_boxed_str()));
}
