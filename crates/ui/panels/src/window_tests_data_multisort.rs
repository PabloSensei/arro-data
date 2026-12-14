//! T-2061: several sort keys of the data grid without a window. Shift+click on a header
//! adds it to the sort, a plain click on the sort icon drops the secondary keys, and
//! Clear Sort of the header menu reads the first page in the order of the table.
//!
//! `cargo test -p panels window_tests_data_multisort`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use ui_kit::gpui;
use ui_kit::gpui::{
    Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle,
};
use workspace::Workspace;

use crate::database_panel::DatabasePanel;
use crate::window_tests::{bounds_of, click, draw, wait_for_signal};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};
use crate::window_tests_menus::click_menu_path;

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

fn shift_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_click(at, shift());
    cx.run_until_parked();
}

fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

fn queries(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<String> {
    panel.read_with(cx, |panel, _| {
        panel
            .queries_for_test()
            .into_iter()
            .map(|(sql, _)| sql)
            .collect()
    })
}

fn last_page_query(queries: &[String]) -> String {
    queries
        .iter()
        .rev()
        .find(|sql| sql.starts_with("SELECT * FROM"))
        .cloned()
        .expect("a page query")
}

#[ui_kit::gpui::test]
fn shift_click_adds_sort_keys_and_a_plain_click_or_clear_sort_drops_them(cx: &mut TestAppContext) {
    // The first page and a page and count pair for each of the five changes of the sort.
    let mut replies = vec![page(owners()), count(2)];
    for _ in 0..5 {
        replies.push(page(owners()));
        replies.push(count(2));
    }
    let (window, panel) = data_tab(cx, "database-data-multisort", table(), replies);
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    let name = bounds_of(cx, window, "database-data-head-1").center();
    shift_click(cx, window, name);
    wait_for_signal(cx, "the first sort key", |cx| {
        view.read_with(cx, |view, _| {
            view.sorts_for_test() == vec![("NAME".to_owned(), true)]
        })
    });
    draw(cx, window);
    assert!(
        last_page_query(&queries(cx, &panel)).contains("ORDER BY \"NAME\" ASC "),
        "{:?}",
        queries(cx, &panel)
    );

    let age = bounds_of(cx, window, "database-data-head-2").center();
    shift_click(cx, window, age);
    wait_for_signal(cx, "the second sort key", |cx| {
        view.read_with(cx, |view, _| {
            view.sorts_for_test() == vec![("NAME".to_owned(), true), ("AGE".to_owned(), true)]
        })
    });
    draw(cx, window);
    assert!(
        last_page_query(&queries(cx, &panel)).contains("ORDER BY \"NAME\" ASC, \"AGE\" ASC "),
        "{:?}",
        queries(cx, &panel)
    );

    // A repeated Shift+click on a sorted column turns its direction over and keeps its place.
    shift_click(cx, window, name);
    wait_for_signal(cx, "the turned first key", |cx| {
        view.read_with(cx, |view, _| {
            view.sorts_for_test() == vec![("NAME".to_owned(), false), ("AGE".to_owned(), true)]
        })
    });
    draw(cx, window);
    assert!(
        last_page_query(&queries(cx, &panel)).contains("ORDER BY \"NAME\" DESC, \"AGE\" ASC "),
        "{:?}",
        queries(cx, &panel)
    );

    shift_click(cx, window, age);
    wait_for_signal(cx, "the turned second key", |cx| {
        view.read_with(cx, |view, _| {
            view.sorts_for_test() == vec![("NAME".to_owned(), false), ("AGE".to_owned(), false)]
        })
    });
    draw(cx, window);
    assert!(
        last_page_query(&queries(cx, &panel)).contains("ORDER BY \"NAME\" DESC, \"AGE\" DESC "),
        "{:?}",
        queries(cx, &panel)
    );

    // A plain click on the sort icon sorts by that column alone and drops the secondary key.
    click(cx, window, "database-data-sort-1");
    wait_for_signal(cx, "the single sort", |cx| {
        view.read_with(cx, |view, _| {
            view.sorts_for_test() == vec![("NAME".to_owned(), true)]
        })
    });
    draw(cx, window);
    let ordered = last_page_query(&queries(cx, &panel));
    assert!(ordered.contains("ORDER BY \"NAME\" ASC "), "{ordered}");
    assert!(!ordered.contains("\"AGE\""), "{ordered}");

    // Clear Sort drops every key and reads the first page in the order of the table.
    let before = panel.read_with(cx, |panel, _| panel.queries_for_test().len());
    let head = bounds_of(cx, window, "database-data-head-2").center();
    right_click(cx, window, head);
    click_menu_path(cx, window, &["Clear Sort"]);
    wait_for_signal(cx, "the cleared sort", |cx| {
        let reads = panel.read_with(cx, |panel, _| panel.queries_for_test().len());
        reads >= before + 2 && view.read_with(cx, |view, _| view.sorts_for_test().is_empty())
    });
    draw(cx, window);
    let cleared = last_page_query(&queries(cx, &panel));
    assert_eq!(
        cleared,
        "SELECT * FROM \"PUBLIC\".\"OWNERS\" LIMIT 500 OFFSET 0"
    );
}
