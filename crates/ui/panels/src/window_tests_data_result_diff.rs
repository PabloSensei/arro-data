//! T-2035: the Compare Query Results window of the Database tool. Two snapshots of a result
//! are compared row by row and cell by cell: the badges count the rows of each kind, Only
//! Differences hides the rows that match, Copy Markdown Diff writes the report of the table
//! as it is shown, and the selectors choose another snapshot on either side.
//!
//! No test reaches a database: the snapshots are the results the console would hold.
//!
//! `cargo test -p panels window_tests_data_result_diff`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Column, ColumnKind, ResultDiff, ResultSet, Value, format_diff_markdown};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_result_diff::ResultDiffModal;
use crate::window_tests::{click, draw, open_window, sample_project};
use crate::window_tests_database_sources::on_screen;

fn column(name: &str, type_name: &str, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: if primary_key {
            ColumnKind::Integer
        } else {
            ColumnKind::Text
        },
        nullable: !primary_key,
        primary_key,
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

fn result(rows: Vec<Vec<Value>>) -> ResultSet {
    ResultSet {
        columns: vec![
            column("ID", "INTEGER", true),
            column("NAME", "VARCHAR(40)", false),
            column("NOTE", "VARCHAR(80)", false),
        ],
        rows,
        update_count: None,
        truncated: false,
    }
}

/// The result before the change: three rows by their key.
fn before() -> ResultSet {
    result(vec![
        vec![Value::Integer(1), text("Ann"), text("first")],
        vec![Value::Integer(2), text("Bob"), Value::Null],
        vec![Value::Integer(3), text("Cid"), text("gone")],
    ])
}

/// The result after it: one row changed, one gone and one new.
fn after() -> ResultSet {
    result(vec![
        vec![Value::Integer(1), text("Ann"), text("first")],
        vec![Value::Integer(2), text("Bobby"), Value::Null],
        vec![Value::Integer(4), text("Dan"), text("new")],
    ])
}

fn snapshots() -> Vec<(String, ResultSet)> {
    vec![
        ("Before".to_owned(), before()),
        ("After".to_owned(), after()),
    ]
}

/// Opens the window over a fresh workspace and the two snapshots.
fn open(cx: &mut TestAppContext, name: &str) -> WindowHandle<Workspace> {
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            ResultDiffModal::show(snapshots(), 0, 1, workspace, window, cx)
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

/// The compare the open window shows.
fn diff(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> ResultDiff {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ResultDiffModal>().ok())
        .map(|view| view.read_with(cx, |view, _| view.diff_for_test().clone()))
        .expect("the compare window is open")
}

fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[ui_kit::gpui::test]
fn the_window_counts_the_rows_of_each_kind(cx: &mut TestAppContext) {
    let window = open(cx, "database-result-diff-show");

    assert!(
        on_screen(cx, window, "database-result-diff-title"),
        "the window is on screen"
    );
    assert!(on_screen(cx, window, "database-result-diff-left"));
    assert!(on_screen(cx, window, "database-result-diff-right"));
    assert!(on_screen(cx, window, "database-result-diff-only"));
    assert!(on_screen(cx, window, "database-result-diff-copy"));
    assert!(on_screen(cx, window, "database-result-diff-table"));
    assert!(on_screen(cx, window, "database-result-diff-row-0"));
    assert!(on_screen(cx, window, "database-result-diff-row-1"));
    assert!(on_screen(cx, window, "database-result-diff-row-2"));
    assert!(on_screen(cx, window, "database-result-diff-row-3"));
    assert_eq!(
        probe("database-result-diff-header-text").as_deref(),
        Some("ID  NAME  NOTE")
    );

    let compared = diff(cx, window);
    assert_eq!(compared.left_label, "Before");
    assert_eq!(compared.right_label, "After");
    assert_eq!(compared.summary.same, 1);
    assert_eq!(compared.summary.modified, 1);
    assert_eq!(compared.summary.left_only, 1);
    assert_eq!(compared.summary.right_only, 1);
    assert_eq!(compared.rows.len(), 4);

    assert_eq!(
        probe("database-result-diff-badge-same-text").as_deref(),
        Some("= Same 1")
    );
    assert_eq!(
        probe("database-result-diff-badge-modified-text").as_deref(),
        Some("~ Modified 1")
    );
    assert_eq!(
        probe("database-result-diff-badge-left-only-text").as_deref(),
        Some("- Left Only 1")
    );
    assert_eq!(
        probe("database-result-diff-badge-right-only-text").as_deref(),
        Some("+ Right Only 1")
    );

    let changed = probe("database-result-diff-row-1-text").expect("the changed row is drawn");
    assert!(changed.starts_with("~ 2 "), "{changed}");
    assert!(changed.contains("Bob → Bobby"), "{changed}");
    let left_only = probe("database-result-diff-row-2-text").expect("the gone row is drawn");
    assert!(left_only.starts_with("- 3 "), "{left_only}");
    let right_only = probe("database-result-diff-row-3-text").expect("the new row is drawn");
    assert!(right_only.starts_with("+ 4 "), "{right_only}");
}

#[ui_kit::gpui::test]
fn only_differences_hides_the_same_rows_and_copy_writes_the_report(cx: &mut TestAppContext) {
    let window = open(cx, "database-result-diff-only-copy");
    assert!(
        on_screen(cx, window, "database-result-diff-row-0"),
        "the matching row is in the table at first"
    );

    click(cx, window, "database-result-diff-only");
    draw(cx, window);

    assert!(
        !on_screen(cx, window, "database-result-diff-row-0"),
        "Only Differences takes the matching row away"
    );
    assert!(on_screen(cx, window, "database-result-diff-row-1"));
    assert!(on_screen(cx, window, "database-result-diff-row-2"));
    assert!(on_screen(cx, window, "database-result-diff-row-3"));

    click(cx, window, "database-result-diff-copy");
    draw(cx, window);

    let copied = clipboard(cx).expect("the report is on the clipboard");
    let expected = format_diff_markdown(&diff(cx, window), true);
    assert_eq!(copied, expected);
    assert!(copied.starts_with("# Before vs After\n\n"), "{copied}");
    assert!(copied.contains("| Status | ID | NAME | NOTE |"), "{copied}");
    assert!(
        copied.contains("| ~ | 2 | Bob -> Bobby | NULL |"),
        "{copied}"
    );
    assert!(copied.contains("| - | 3 | Cid | gone |"), "{copied}");
    assert!(copied.contains("| + | 4 | Dan | new |"), "{copied}");
    assert!(!copied.contains("| = |"), "{copied}");
}

#[ui_kit::gpui::test]
fn the_selectors_choose_another_result(cx: &mut TestAppContext) {
    let window = open(cx, "database-result-diff-selector");

    click(cx, window, "database-result-diff-left");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-result-diff-left-1"),
        "the selector lists the snapshots"
    );

    click(cx, window, "database-result-diff-left-1");
    draw(cx, window);

    assert_eq!(
        probe("database-result-diff-left-label").as_deref(),
        Some("After")
    );
    let compared = diff(cx, window);
    assert_eq!(compared.left_label, "After");
    assert_eq!(
        compared.summary.same, 3,
        "the same result on both sides has no difference"
    );
    assert_eq!(compared.summary.modified, 0);
    assert_eq!(compared.summary.left_only, 0);
    assert_eq!(compared.summary.right_only, 0);
}
