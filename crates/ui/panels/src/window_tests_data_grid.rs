//! T-2010: the DataGrip features of the data grid without a window. Transpose turns the
//! columns of the table into rows, the value editor shows the whole value of the selected
//! cell, and Copy As writes the selection as Markdown or JSON.
//!
//! `cargo test -p panels window_tests_data_grid`

use database::Value;
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;
use workspace::Workspace;

use crate::database_data::DatabaseDataView;
use crate::window_tests::{bounds_of, click, draw};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};

/// A debug selector that lives as long as the test.
fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// The text on the clipboard now.
fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn view(
    cx: &mut TestAppContext,
    panel: &ui_kit::gpui::Entity<crate::database_panel::DatabasePanel>,
) -> ui_kit::gpui::Entity<DatabaseDataView> {
    wait_for_rows(cx, panel, &table(), 2)
}

#[ui_kit::gpui::test]
fn transpose_turns_the_columns_into_rows_and_back(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-grid-transpose",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = view(cx, &panel);
    draw(cx, window);
    assert!(!view.read_with(cx, |view, _| view.transposed_for_test()));

    click(cx, window, "data-transpose");
    draw(cx, window);
    assert!(
        view.read_with(cx, |view, _| view.transposed_for_test()),
        "the button turns the grid"
    );
    // The first column names the columns of the table, and the header names its rows.
    bounds_of(
        cx,
        window,
        selector("database-data-transposed-name-0".to_owned()),
    );
    bounds_of(
        cx,
        window,
        selector("database-data-transposed-head-1".to_owned()),
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_for_test()),
        None,
        "turning the grid keeps the selection as it was"
    );

    click(cx, window, "data-transpose");
    draw(cx, window);
    assert!(
        !view.read_with(cx, |view, _| view.transposed_for_test()),
        "the second click turns it back"
    );
}

#[ui_kit::gpui::test]
fn the_line_under_the_grid_sums_and_averages_the_selected_numbers(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-grid-stats",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = view(cx, &panel);
    draw(cx, window);
    click(cx, window, "database-data-cell-0-2");
    crate::window_tests::press(cx, window, "shift-down");
    draw(cx, window);

    let stats = view.read_with(cx, |view, _| view.selection_stats_for_test());
    assert_eq!(stats.count, 2, "the rectangle takes two cells");
    assert_eq!(stats.numeric_count, 2);
    assert!((stats.sum - 70.).abs() < f64::EPSILON);
    assert!((stats.avg - 35.).abs() < f64::EPSILON);
}

#[ui_kit::gpui::test]
fn the_value_editor_shows_the_whole_value_of_the_cell(cx: &mut TestAppContext) {
    let long = "a value that is longer than the cell can show, with its ending kept".to_owned();
    let rows = vec![vec![
        Value::Integer(1),
        Value::Text(long.clone()),
        Value::Integer(30),
    ]];
    let (window, panel) = data_tab(
        cx,
        "database-data-grid-value-editor",
        table(),
        vec![page(rows), count(1)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 1);
    draw(cx, window);
    click(cx, window, "database-data-cell-0-1");
    draw(cx, window);
    click(cx, window, "data-value-editor");
    draw(cx, window);

    assert!(
        view.read_with(cx, |view, _| view.value_editor_open_for_test()),
        "the button opens the value editor"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.value_editor_text_for_test()),
        long,
        "the field holds the whole value, not the shortened cell"
    );
    bounds_of(cx, window, selector("database-data-value-text".to_owned()));
}

/// The window of a Copy As test with one selected cell of a loaded table.
fn copy_window(
    cx: &mut TestAppContext,
) -> (
    ui_kit::gpui::WindowHandle<Workspace>,
    ui_kit::gpui::Entity<DatabaseDataView>,
) {
    let (window, panel) = data_tab(
        cx,
        "database-data-grid-copy",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    click(cx, window, "database-data-cell-0-1");
    draw(cx, window);
    (window, view)
}

#[ui_kit::gpui::test]
fn copy_as_markdown_writes_the_selected_cell_as_a_table(cx: &mut TestAppContext) {
    let (window, _view) = copy_window(cx);
    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string("before".to_owned())));

    click(cx, window, "data-copy-as");
    draw(cx, window);
    // CSV, TSV, JSON, SQL Inserts, Markdown.
    click(cx, window, "menu-4");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("| NAME |\n| --- |\n| Ann |\n")
    );
}

#[ui_kit::gpui::test]
fn copy_as_json_writes_the_selected_cell_as_an_object(cx: &mut TestAppContext) {
    let (window, _view) = copy_window(cx);
    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string("before".to_owned())));

    click(cx, window, "data-copy-as");
    draw(cx, window);
    click(cx, window, "menu-2");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("[\n{\"NAME\": \"Ann\"}\n]\n")
    );
}
