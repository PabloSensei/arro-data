//! T-2065: resizing the columns of the data grid without a window. A drag of the right edge
//! of a header changes the width of the column in the header and the cells, a double click
//! fits it to the header and the loaded values within the limits, a hidden column keeps its
//! width, and the turned grid keeps the standard width.
//!
//! `cargo test -p panels window_tests_data_resize`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Column, ColumnKind, ResultSet, Table, Value};
use ui_kit::Modifiers;
use ui_kit::gpui::{
    self, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};
use workspace::Workspace;

use crate::database_data::DatabaseDataView;
use crate::database_panel::{DatabasePanel, ScriptedReply};
use crate::window_tests::{bounds_of, click, draw};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};
use crate::window_tests_menus::click_menu_path;

/// A debug selector that lives as long as the test.
fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// The bounds of the resize handle at the right edge of the header of `column`.
fn handle_bounds(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    column: usize,
) -> gpui::Bounds<Pixels> {
    bounds_of(
        cx,
        window,
        selector(format!("database-data-column-resize-{column}")),
    )
}

/// The width of the element with a debug selector, in pixels.
fn width_of(cx: &mut TestAppContext, window: WindowHandle<Workspace>, name: &'static str) -> f32 {
    f32::from(bounds_of(cx, window, name).size.width)
}

/// The left edge of the element with a debug selector, in pixels.
fn left_of(cx: &mut TestAppContext, window: WindowHandle<Workspace>, name: &'static str) -> f32 {
    f32::from(bounds_of(cx, window, name).left())
}

/// The right edge of the element with a debug selector, in pixels.
fn right_of(cx: &mut TestAppContext, window: WindowHandle<Workspace>, name: &'static str) -> f32 {
    f32::from(bounds_of(cx, window, name).right())
}

/// Drags the right edge of the header of `column` by `delta` pixels and releases it.
fn drag_edge(cx: &mut TestAppContext, window: WindowHandle<Workspace>, column: usize, delta: f32) {
    let from = handle_bounds(cx, window, column).center();
    let to = point(from.x + px(delta), from.y);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// Two clicks of the left button at the centre of the handle of `column`.
fn double_click_handle(cx: &mut TestAppContext, window: WindowHandle<Workspace>, column: usize) {
    let at = handle_bounds(cx, window, column).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for clicks in 1..=2 {
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: clicks,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: clicks,
        });
    }
    cx.run_until_parked();
    draw(cx, window);
}

/// The right button over a part of the grid, as its menu opens.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// Moves the pointer to `at` with no button held.
fn hover(cx: &mut TestAppContext, window: WindowHandle<Workspace>, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_move(at, None::<MouseButton>, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

fn view(
    cx: &mut TestAppContext,
    panel: &gpui::Entity<DatabasePanel>,
) -> gpui::Entity<DatabaseDataView> {
    wait_for_rows(cx, panel, &table(), 2)
}

/// A table of one text column, with the rows of the reply.
fn one_column(name: &str, column: &str, values: Vec<Value>) -> (Table, ScriptedReply) {
    let columns = vec![Column {
        name: column.into(),
        type_name: "VARCHAR".into(),
        kind: ColumnKind::Text,
        nullable: true,
        primary_key: false,
    }];
    let table = Table {
        name: name.into(),
        columns: columns.clone(),
        ..table()
    };
    let reply = ScriptedReply {
        result: ResultSet {
            columns,
            rows: values.into_iter().map(|value| vec![value]).collect(),
            update_count: None,
            truncated: false,
        },
        error: None,
    };
    (table, reply)
}

#[ui_kit::gpui::test]
fn a_drag_of_the_header_edge_resizes_the_header_and_the_cells(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-resize-drag",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = view(cx, &panel);
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.column_width_for_test(0)),
        160.
    );

    // The width follows the pointer while the button is held, before the release.
    let from = handle_bounds(cx, window, 0).center();
    let to = point(from.x + px(60.), from.y);
    {
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    }
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |view, _| view.column_width_for_test(0)),
        220.,
        "the width changes during the drag"
    );
    {
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    }
    cx.run_until_parked();
    draw(cx, window);

    assert_eq!(
        view.read_with(cx, |view, _| (
            view.column_width_for_test(0),
            view.column_width_for_test(1),
            view.column_width_for_test(2),
        )),
        (220., 160., 160.),
        "only the dragged column changed"
    );
    assert_eq!(width_of(cx, window, "database-data-head-0"), 220.);
    assert_eq!(width_of(cx, window, "database-data-cell-0-0"), 220.);
    assert_eq!(width_of(cx, window, "database-data-cell-1-0"), 220.);
    assert_eq!(width_of(cx, window, "database-data-head-1"), 160.);
    assert!(
        (left_of(cx, window, "database-data-head-1")
            - right_of(cx, window, "database-data-head-0"))
        .abs()
            < 0.5,
        "the next header follows the resized one"
    );
    assert!(
        (left_of(cx, window, "database-data-cell-0-1")
            - right_of(cx, window, "database-data-cell-0-0"))
        .abs()
            < 0.5,
        "the next cell follows the resized one"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_for_test()),
        None,
        "a drag of the handle does not select the column"
    );
    assert!(view.read_with(cx, |view, _| view.sort_for_test().is_none()));

    // Dragging the same edge left works the same way and leaves the neighbour alone.
    drag_edge(cx, window, 0, -60.);
    assert_eq!(
        view.read_with(cx, |view, _| (
            view.column_width_for_test(0),
            view.column_width_for_test(1),
        )),
        (160., 160.)
    );
}

#[ui_kit::gpui::test]
fn a_drag_clamps_the_column_and_a_release_ends_it(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-resize-clamp",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = view(cx, &panel);
    draw(cx, window);

    drag_edge(cx, window, 0, -1000.);
    assert_eq!(
        view.read_with(cx, |view, _| (
            view.column_width_for_test(0),
            view.column_width_for_test(1),
        )),
        (60., 160.),
        "the narrowest column is 60 px and the neighbour stays"
    );

    drag_edge(cx, window, 0, 2000.);
    assert_eq!(
        view.read_with(cx, |view, _| (
            view.column_width_for_test(0),
            view.column_width_for_test(1),
        )),
        (600., 160.),
        "the widest column is 600 px and the neighbour stays"
    );

    // A move without the button held after the release does not change the width.
    hover(cx, window, point(px(400.), px(400.)));
    assert_eq!(
        view.read_with(cx, |view, _| view.column_width_for_test(0)),
        600.
    );
}

#[ui_kit::gpui::test]
fn a_double_click_on_the_edge_fits_the_column_to_its_content(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-resize-fit",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = view(cx, &panel);
    draw(cx, window);

    double_click_handle(cx, window, 1);
    let fitted = view.read_with(cx, |view, _| view.column_width_for_test(1));
    assert!(
        (60f32..160.).contains(&fitted),
        "the short values of NAME fit in a narrower column: {fitted}"
    );
    assert!(
        (width_of(cx, window, "database-data-head-1") - fitted).abs() < 1.,
        "the header takes the fitted width"
    );
    assert!(
        (width_of(cx, window, "database-data-cell-0-1") - fitted).abs() < 1.,
        "the cells take the fitted width"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.column_width_for_test(0)),
        160.,
        "the other columns stay"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_for_test()),
        None,
        "a double click on the handle does not select the column"
    );

    // A long value widens the column up to the maximum.
    let long = "x".repeat(120);
    let (long_table, long_page) = one_column("LONG", "LONG", vec![Value::Text(long)]);
    let (long_window, long_panel) = data_tab(
        cx,
        "database-data-resize-fit-long",
        long_table.clone(),
        vec![long_page, count(1)],
    );
    let long_view = wait_for_rows(cx, &long_panel, &long_table, 1);
    draw(cx, long_window);
    double_click_handle(cx, long_window, 0);
    assert_eq!(
        long_view.read_with(cx, |view, _| view.column_width_for_test(0)),
        600.,
        "a long value fits the column to the maximum"
    );

    // A short header and value fit the column to the minimum.
    let (short_table, short_page) = one_column("SHORT", "A", vec![Value::Text(String::new())]);
    let (short_window, short_panel) = data_tab(
        cx,
        "database-data-resize-fit-short",
        short_table.clone(),
        vec![short_page, count(1)],
    );
    let short_view = wait_for_rows(cx, &short_panel, &short_table, 1);
    draw(cx, short_window);
    double_click_handle(cx, short_window, 0);
    assert_eq!(
        short_view.read_with(cx, |view, _| view.column_width_for_test(0)),
        60.,
        "a short header and value fit the column to the minimum"
    );
}

#[ui_kit::gpui::test]
fn a_hidden_column_keeps_its_width_and_clicks_and_sort_still_work(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-resize-hidden",
        table(),
        vec![page(owners()), count(2), page(owners()), count(2)],
    );
    let view = view(cx, &panel);
    draw(cx, window);

    drag_edge(cx, window, 1, 80.);
    assert_eq!(
        view.read_with(cx, |view, _| view.column_width_for_test(1)),
        240.
    );

    right_click(cx, window, "database-data-head-1");
    click_menu_path(cx, window, &["Hide Column"]);
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.visible_columns_for_test()),
        vec![0, 2],
        "the column is hidden as before"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.column_width_for_test(1)),
        240.,
        "the hidden column keeps its width"
    );
    assert_eq!(width_of(cx, window, "database-data-head-2"), 160.);

    right_click(cx, window, "database-data-head-2");
    click_menu_path(cx, window, &["Show All Columns"]);
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.visible_columns_for_test()),
        vec![0, 1, 2]
    );
    assert_eq!(width_of(cx, window, "database-data-head-1"), 240.);

    // A click on the name of a header still selects the column, and the sort icon sorts.
    let head = bounds_of(cx, window, "database-data-head-1").center();
    hover(cx, window, head);
    click(cx, window, "database-data-head-1");
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_for_test()),
        Some((0, 1)),
        "the header selects its column"
    );
    assert!(view.read_with(cx, |view, _| view.sort_for_test().is_none()));

    click(cx, window, "database-data-sort-1");
    crate::window_tests::wait_for_signal(cx, "the ascending sort", |cx| {
        view.read_with(cx, |view, _| {
            view.sort_for_test() == Some(("NAME".to_owned(), true))
        })
    });
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert!(
        queries
            .iter()
            .any(|(sql, _)| sql.contains("ORDER BY \"NAME\" ASC")),
        "{queries:?}"
    );
}

#[ui_kit::gpui::test]
fn the_turned_grid_keeps_the_standard_width_and_the_normal_width_returns(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-resize-transpose",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = view(cx, &panel);
    draw(cx, window);

    drag_edge(cx, window, 0, 60.);
    assert_eq!(
        view.read_with(cx, |view, _| view.column_width_for_test(0)),
        220.
    );

    click(cx, window, "data-transpose");
    draw(cx, window);
    assert!(view.read_with(cx, |view, _| view.transposed_for_test()));
    assert_eq!(
        width_of(cx, window, "database-data-transposed-cell-0-0"),
        160.,
        "the turned grid keeps the standard cell width"
    );
    assert_eq!(
        width_of(cx, window, "database-data-transposed-name-0"),
        160.
    );
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        visual
            .debug_bounds("database-data-column-resize-0")
            .is_none(),
        "the turned grid has no resize handles"
    );
    drop(visual);

    click(cx, window, "data-transpose");
    draw(cx, window);
    assert!(!view.read_with(cx, |view, _| view.transposed_for_test()));
    assert_eq!(
        view.read_with(cx, |view, _| view.column_width_for_test(0)),
        220.,
        "the width set before the turn is back"
    );
    assert_eq!(width_of(cx, window, "database-data-head-0"), 220.);
}
