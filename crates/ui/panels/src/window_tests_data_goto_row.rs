//! T-2069: the Go to Row window of a data tab. A row of the loaded page takes the cell in the
//! drawn column it was in, a row of another page reads that page with its offset and then
//! takes the row, and a number that is not a row leaves the grid alone. Escape closes the
//! window.
//!
//! `cargo test -p panels window_tests_data_goto_row`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::Value;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_goto_row::GoToRowModal;
use crate::window_tests::{click, draw, press, type_text, wait_for_signal};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<GoToRowModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<GoToRowModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<GoToRowModal>().ok())
        .expect("the Go to Row window is open")
}

/// Replaces the text of the field of the window.
fn retype(cx: &mut TestAppContext, window: WindowHandle<Workspace>, text: &str) {
    click(cx, window, "goto-row-input");
    press(cx, window, "ctrl-a");
    type_text(cx, window, text);
    draw(cx, window);
}

#[gpui::test]
fn a_row_of_the_loaded_page_is_selected_and_keeps_the_column(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "data-goto-row-current",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    click(cx, window, "database-data-cell-0-2");
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_for_test()),
        Some((0, 2))
    );

    press(cx, window, "ctrl-g");
    draw(cx, window);
    assert!(is_open(cx, window), "Ctrl+G opens Go to Row");
    assert_eq!(
        dialog_of(cx, window).read_with(cx, |dialog, _| dialog.hint_for_test()),
        "1–2"
    );

    retype(cx, window, "2");
    press(cx, window, "enter");
    draw(cx, window);
    assert!(!is_open(cx, window), "Enter closes the window");
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_for_test()),
        Some((1, 2)),
        "the second row is selected in the column the grid was in"
    );
    assert_eq!(view.read_with(cx, |view, _| view.error_for_test()), None);
}

#[gpui::test]
fn a_row_of_another_page_reads_that_page_and_selects_the_row(cx: &mut TestAppContext) {
    let second_page = vec![vec![
        Value::Integer(501),
        Value::Text("Zed".into()),
        Value::Integer(50),
    ]];
    let (window, panel) = data_tab(
        cx,
        "data-goto-row-second-page",
        table(),
        vec![page(owners()), count(501), page(second_page), count(501)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    click(cx, window, "database-data-cell-0-1");
    draw(cx, window);

    click(cx, window, "database-data-goto-row");
    draw(cx, window);
    assert!(is_open(cx, window), "the toolbar button opens Go to Row");
    assert_eq!(
        dialog_of(cx, window).read_with(cx, |dialog, _| dialog.hint_for_test()),
        "1–501"
    );

    retype(cx, window, "501");
    click(cx, window, "goto-row-go");
    wait_for_signal(cx, "the second page from Go to Row", |cx| {
        view.read_with(cx, |view, _| {
            view.page_for_test() == 1
                && view.model_for_test().row_count() == 1
                && view.selected_for_test() == Some((0, 1))
        })
    });
    assert!(!is_open(cx, window));
    assert_eq!(
        view.read_with(cx, |view, _| view
            .model_for_test()
            .row(0)
            .and_then(|row| row.cell(0).cloned())),
        Some(Value::Integer(501)),
        "the selected row is the 501st"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.pending_goto_for_test()),
        None,
        "the pending row is cleared once the page arrives"
    );
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert!(
        queries
            .iter()
            .any(|(sql, _)| sql.contains("LIMIT 500 OFFSET 500")),
        "{queries:?}"
    );
    assert_eq!(view.read_with(cx, |view, _| view.error_for_test()), None);
}

#[gpui::test]
fn a_number_that_is_not_a_row_is_refused_and_escape_closes(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "data-goto-row-invalid",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    click(cx, window, "database-data-goto-row");
    draw(cx, window);
    let dialog = dialog_of(cx, window);

    retype(cx, window, "abc");
    press(cx, window, "enter");
    draw(cx, window);
    assert!(is_open(cx, window), "a word keeps the window open");
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.error_for_test())
            .is_some_and(|error| error.contains("whole number"))
    );

    retype(cx, window, "0");
    press(cx, window, "enter");
    draw(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.error_for_test())
            .is_some_and(|error| error.contains("starts at 1"))
    );

    retype(cx, window, "3");
    press(cx, window, "enter");
    draw(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.error_for_test())
            .is_some_and(|error| error.contains("only 2"))
    );
    assert_eq!(view.read_with(cx, |view, _| view.page_for_test()), 0);
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        2
    );

    // The tab refuses a row past the count on its own too.
    view.update(cx, |view, cx| view.go_to_row(9, cx));
    assert_eq!(
        view.read_with(cx, |view, _| view.error_for_test())
            .as_deref(),
        Some("The table has only 2 row(s).")
    );
    assert_eq!(view.read_with(cx, |view, _| view.page_for_test()), 0);
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        2
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window), "Escape closes the window");
    assert_eq!(view.read_with(cx, |view, _| view.page_for_test()), 0);
}
