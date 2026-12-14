//! Batch 15: Select in Database Tree from the data tab. The tree opens the branches that hold
//! the table and puts the cursor on its row, as DataGrip does.
//!
//! `cargo test -p panels window_tests_data_reveal`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests::{click, draw};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};

#[ui_kit::gpui::test]
fn select_in_database_tree_puts_the_cursor_on_the_table(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-reveal",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);

    click(cx, window, "database-data-reveal");
    draw(cx, window);
    let cursor = panel
        .read_with(cx, |panel, _| panel.tree_cursor_for_test())
        .expect("the tree cursor moved to the table");
    assert_eq!(
        cursor.last().map(String::as_str),
        Some("database-table-OWNERS"),
        "the row of the table is under the cursor: {cursor:?}"
    );
}
