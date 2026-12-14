//! T-2031: the Column Statistics window of the Database tool. The window shows the metrics
//! of a column and its top values with the share of the rows each one takes. Copy Summary
//! puts the text report on the clipboard, a click on a top value (or on its Filter button)
//! hands the value to the callback, and the window closes on Escape, on Close and on a
//! click on the backdrop.
//!
//! `cargo test -p panels window_tests_data_stats`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::{Arc, Mutex};

use database::{Column, ColumnKind, ColumnProfile, Value, compute_column_stats};
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, point, px};
use workspace::Workspace;

use crate::database_stats::{ColumnStatsModal, StatsFilter};
use crate::window_tests::{draw, open_window, press, sample_project};
use crate::window_tests_database_sources::on_screen;

fn column() -> Column {
    Column {
        name: "ID".into(),
        type_name: "INTEGER".into(),
        kind: ColumnKind::Integer,
        nullable: true,
        primary_key: false,
    }
}

/// Six rows: ten twice, twenty once, thirty once and two missing values.
fn values() -> Vec<Value> {
    vec![
        Value::Integer(10),
        Value::Integer(10),
        Value::Integer(20),
        Value::Integer(30),
        Value::Null,
        Value::Null,
    ]
}

fn profile() -> ColumnProfile {
    let values = values();
    let refs: Vec<&Value> = values.iter().collect();
    compute_column_stats(&column(), &refs)
}

/// The values the callback of a test received.
type Seen = Arc<Mutex<Vec<(String, bool)>>>;

/// A callback that records every value it is given.
fn recorder() -> (StatsFilter, Seen) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let callback: StatsFilter = Arc::new(move |text, is_null, _, _| {
        sink.lock()
            .expect("the test holds no poison")
            .push((text, is_null));
    });
    (callback, seen)
}

/// Opens the window over a fresh workspace.
fn open(
    cx: &mut TestAppContext,
    name: &str,
    on_filter: Option<StatsFilter>,
) -> WindowHandle<Workspace> {
    let root = sample_project(name);
    let window = open_window(cx, root);
    let profile = profile();
    window
        .update(cx, |workspace, window, cx| {
            ColumnStatsModal::show(profile, on_filter, workspace, window, cx)
        })
        .unwrap();
    draw(cx, window);
    window
}

/// The label a test probe drew in the last frame.
fn probe(name: &str) -> Option<String> {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(drawn, _)| drawn == name)
        .and_then(|(_, control)| control.label)
        .map(|label| label.to_string())
}

/// The profile the open window shows.
fn shown_profile(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> ColumnProfile {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ColumnStatsModal>().ok())
        .map(|view| view.read_with(cx, |view, _| view.profile_for_test().clone()))
        .expect("the window is over the window")
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    crate::window_tests::click(cx, window, selector);
    draw(cx, window);
}

fn overlay_is_closed(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .is_none()
}

#[ui_kit::gpui::test]
fn the_window_shows_the_metrics_and_the_top_values(cx: &mut TestAppContext) {
    let (filter, _seen) = recorder();
    let window = open(cx, "database-col-stats-show", Some(filter));

    assert!(
        on_screen(cx, window, "database-col-stats"),
        "the window is on screen"
    );
    assert!(on_screen(cx, window, "database-col-stats-title"));
    let title = probe("database-col-stats-title-text").expect("the title is drawn");
    assert_eq!(title, "ID INTEGER");
    assert!(on_screen(cx, window, "database-col-stats-metrics"));
    assert!(on_screen(cx, window, "database-col-stats-total"));
    assert!(on_screen(cx, window, "database-col-stats-null"));
    assert!(on_screen(cx, window, "database-col-stats-sum"));
    assert!(on_screen(cx, window, "database-col-stats-top-values"));
    assert!(on_screen(cx, window, "database-col-stats-top-0"));
    assert!(on_screen(cx, window, "database-col-stats-top-1"));
    assert!(on_screen(cx, window, "database-col-stats-top-3"));
    assert!(
        on_screen(cx, window, "database-col-stats-filter-0"),
        "a top value offers Filter when the caller gave a callback"
    );
    assert!(on_screen(cx, window, "database-col-stats-copy"));
    assert!(on_screen(cx, window, "database-col-stats-close"));

    let metrics = probe("database-col-stats-metrics-text").expect("the metrics are drawn");
    for expected in [
        "Total: 6",
        "Non-null: 4",
        "Null: 2",
        "Distinct: 3",
        "Min: 10",
        "Max: 30",
        "Sum: 70",
        "Avg: 17.5",
    ] {
        assert!(metrics.contains(expected), "{expected} in {metrics}");
    }

    let top = probe("database-col-stats-top-text").expect("the top values are drawn");
    for expected in ["10 2 33.3%", "NULL 2 33.3%", "20 1 16.7%", "30 1 16.7%"] {
        assert!(top.contains(expected), "{expected} in {top}");
    }
}

#[ui_kit::gpui::test]
fn copy_summary_puts_the_report_on_the_clipboard(cx: &mut TestAppContext) {
    let window = open(cx, "database-col-stats-copy", None);
    let expected = database::format_stats_summary(&shown_profile(cx, window));

    click(cx, window, "database-col-stats-copy");
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(expected.as_str()));
}

#[ui_kit::gpui::test]
fn a_click_on_a_top_value_filters_by_it(cx: &mut TestAppContext) {
    let (filter, seen) = recorder();
    let window = open(cx, "database-col-stats-filter-row", Some(filter));

    click(cx, window, "database-col-stats-top-1");
    let seen = seen.lock().expect("the test holds no poison").clone();
    assert_eq!(
        seen,
        vec![("NULL".to_owned(), true)],
        "the second value of the profile is NULL"
    );
    assert!(
        overlay_is_closed(cx, window),
        "the window lets the grid be seen after the filter"
    );
}

#[ui_kit::gpui::test]
fn the_filter_button_filters_by_its_value(cx: &mut TestAppContext) {
    let (filter, seen) = recorder();
    let window = open(cx, "database-col-stats-filter-button", Some(filter));

    click(cx, window, "database-col-stats-filter-2");
    let seen = seen.lock().expect("the test holds no poison").clone();
    assert_eq!(seen, vec![("20".to_owned(), false)]);
    assert!(overlay_is_closed(cx, window));
}

#[ui_kit::gpui::test]
fn escape_closes_the_window(cx: &mut TestAppContext) {
    let window = open(cx, "database-col-stats-escape", None);
    assert!(!overlay_is_closed(cx, window));
    press(cx, window, "escape");
    draw(cx, window);
    assert!(overlay_is_closed(cx, window), "Escape closes the window");
}

#[ui_kit::gpui::test]
fn the_close_button_closes_the_window(cx: &mut TestAppContext) {
    let window = open(cx, "database-col-stats-close", None);
    click(cx, window, "database-col-stats-close");
    assert!(overlay_is_closed(cx, window), "Close closes the window");
}

#[ui_kit::gpui::test]
fn a_click_on_the_backdrop_closes_the_window(cx: &mut TestAppContext) {
    let window = open(cx, "database-col-stats-backdrop", None);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(
        point(px(2.), px(2.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    visual.simulate_mouse_up(
        point(px(2.), px(2.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        overlay_is_closed(cx, window),
        "a click beside the window closes it"
    );
}

#[ui_kit::gpui::test]
fn a_window_without_a_callback_offers_no_filter(cx: &mut TestAppContext) {
    let window = open(cx, "database-col-stats-no-filter", None);
    assert!(
        !on_screen(cx, window, "database-col-stats-filter-0"),
        "no callback, no Filter button"
    );
}
