//! Batch 14: the Chart window of a result grid. The first column that holds numbers is the
//! value and a column without numbers is the category; Escape closes the window.
//!
//! `cargo test -p panels window_tests_data_chart`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Column, ColumnKind, Value};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_chart::ChartModal;
use crate::window_tests::{draw, open_window, press, scratch};

fn column(name: &str, kind: ColumnKind) -> Column {
    Column {
        name: name.into(),
        type_name: if kind == ColumnKind::Integer {
            "INTEGER".into()
        } else {
            "VARCHAR".into()
        },
        kind,
        nullable: true,
        primary_key: false,
    }
}

fn columns() -> Vec<Column> {
    vec![
        column("NAME", ColumnKind::Text),
        column("AGE", ColumnKind::Integer),
    ]
}

fn rows() -> Vec<Vec<Value>> {
    vec![
        vec![Value::Text("Ann".into()), Value::Integer(30)],
        vec![Value::Text("Bob".into()), Value::Integer(40)],
    ]
}

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ChartModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> gpui::Entity<ChartModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ChartModal>().ok())
        .expect("the Chart window is open")
}

#[gpui::test]
fn a_chart_picks_the_number_column_and_a_label_column(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2046-chart-open"));
    window
        .update(cx, |workspace, window, cx| {
            ChartModal::show(columns(), rows(), workspace, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    assert!(is_open(cx, window));
    let dialog = dialog_of(cx, window);
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.value_for_test()), 1);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.category_for_test()),
        Some(0)
    );
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.bars_for_test()), 2);

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window), "Escape closes the chart");
}

#[gpui::test]
fn a_result_without_a_number_opens_no_chart(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2046-chart-empty"));
    window
        .update(cx, |workspace, window, cx| {
            ChartModal::show(
                vec![column("NAME", ColumnKind::Text)],
                vec![vec![Value::Text("Ann".into())]],
                workspace,
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    assert!(!is_open(cx, window), "a text-only result has no chart");
}
