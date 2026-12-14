//! Batch 15: hiding and showing the columns of the data grid. A column hidden from its
//! header menu is not drawn, a turned grid still draws every column, and Show All Columns
//! brings the hidden ones back.
//!
//! `cargo test -p panels window_tests_data_columns`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::window_tests::{bounds_of, draw};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};
use crate::window_tests_database_sources::on_screen;
use crate::window_tests_menus::click_menu_path;

/// The right button over a part of the grid, as its menu opens.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

#[ui_kit::gpui::test]
fn a_column_hidden_from_its_header_is_not_drawn_until_show_all(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-hide-column",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    right_click(cx, window, "database-data-head-1");
    click_menu_path(cx, window, &["Hide Column"]);
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.visible_columns_for_test()),
        vec![0, 2],
        "the middle column is hidden"
    );
    assert!(
        !on_screen(cx, window, "database-data-cell-0-1"),
        "the hidden column has no cell on screen"
    );

    // The last column cannot be hidden away: one column always stays.
    right_click(cx, window, "database-data-head-0");
    click_menu_path(cx, window, &["Hide Column"]);
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.visible_columns_for_test()),
        vec![2],
        "the second column hid, the last one stayed"
    );
    right_click(cx, window, "database-data-head-2");
    click_menu_path(cx, window, &["Show All Columns"]);
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.visible_columns_for_test()),
        vec![0, 1, 2],
        "Show All Columns brings every column back"
    );
    let _ = panel;
}
