//! T-2034: the Go to Database Object window of the Database tool. The query filters the
//! databases, schemas, tables, views and columns of the sources, the filter row keeps one
//! kind, and the keyboard and the buttons hand the chosen entry back to the caller.
//!
//! `cargo test -p panels window_tests_data_go_to`
//!
//! No database is connected: the entries come from a model of the test, and the callback
//! only records what the window gave it.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::{Arc, Mutex};

use database::{
    Column, ColumnKind, ObjectEntry, SourceId, Table, TableKind, collect_object_entries,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_go_to::{GoToObjectModal, OpenObject};
use crate::window_tests::{click, draw, open_window, press, scratch, type_text};

fn column(name: &str, type_name: &str, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable: true,
        primary_key,
    }
}

fn table(name: &str, schema: &str, kind: TableKind, columns: Vec<Column>) -> Table {
    Table {
        schema: schema.into(),
        name: name.into(),
        kind,
        columns,
        ..Table::default()
    }
}

/// The objects of the source the window lists: two tables, a view and their columns.
fn entries() -> Vec<ObjectEntry> {
    let users = table(
        "users",
        "public",
        TableKind::Table,
        vec![
            column("id", "INTEGER", true),
            column("email", "VARCHAR(80)", false),
        ],
    );
    let sessions = table(
        "user_sessions",
        "public",
        TableKind::Table,
        vec![column("user_id", "INTEGER", true)],
    );
    let report = table(
        "user_report",
        "reporting",
        TableKind::View,
        vec![column("total", "NUMERIC(12,2)", false)],
    );
    collect_object_entries(
        &SourceId::new("petclinic"),
        "PetClinic",
        Some("petclinic"),
        &[users, sessions, report],
    )
}

/// What the window gave the caller, in order.
type Opened = Arc<Mutex<Vec<(ObjectEntry, bool)>>>;

/// The dialog over the window, when it is open.
#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<GoToObjectModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<GoToObjectModal>().ok())
        .expect("the Go to Database Object window is open")
}

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<GoToObjectModal>().ok())
        .is_some()
}

/// Opens the window over a fresh workspace.
fn show(cx: &mut TestAppContext, window: WindowHandle<Workspace>, opened: &Opened) {
    let opened = opened.clone();
    let on_open: OpenObject = Arc::new(move |entry, reveal, _, _| {
        opened.lock().unwrap().push((entry, reveal));
    });
    window
        .update(cx, |workspace, window, cx| {
            GoToObjectModal::show(entries(), on_open, workspace, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

#[track_caller]
fn names(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.names_for_test())
}

#[track_caller]
fn count(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> usize {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.entries_count_for_test())
}

#[track_caller]
fn selected_name(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<String> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.selected_name_for_test())
}

#[gpui::test]
fn the_query_filters_the_objects_of_the_source(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2034-go-to-query"));
    let opened = Opened::default();
    show(cx, window, &opened);

    assert_eq!(count(cx, window), 10, "the whole tree is listed");
    assert_eq!(
        selected_name(cx, window).as_deref(),
        Some("user_sessions"),
        "the first table in the alphabetical order is chosen"
    );
    draw(cx, window);

    click(cx, window, "database-go-to-query");
    type_text(cx, window, "usr");
    draw(cx, window);
    let filtered = names(cx, window);
    assert!(filtered.contains(&"users".to_owned()), "{filtered:?}");
    assert!(
        filtered.contains(&"user_sessions".to_owned()),
        "the scattered letters keep the table: {filtered:?}"
    );
    assert!(
        !filtered.contains(&"email".to_owned()),
        "the column without the letters is gone: {filtered:?}"
    );
    assert!(filtered.len() < 10, "the query narrows the list");
    assert_eq!(
        selected_name(cx, window).as_deref(),
        Some("users"),
        "the best match is chosen"
    );

    // The rest of the query keeps the column of the table alone.
    press(cx, window, "backspace");
    press(cx, window, "backspace");
    press(cx, window, "backspace");
    type_text(cx, window, "email");
    draw(cx, window);
    assert_eq!(names(cx, window), vec!["email".to_owned()]);
    assert_eq!(selected_name(cx, window).as_deref(), Some("email"));
}

#[gpui::test]
fn the_filter_row_and_the_keys_hand_the_chosen_object_to_the_callback(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2034-go-to-open"));
    let opened = Opened::default();
    show(cx, window, &opened);

    click(cx, window, "database-go-to-filter-tables");
    draw(cx, window);
    assert_eq!(
        names(cx, window),
        vec!["user_sessions".to_owned(), "users".to_owned()],
        "Tables keeps the tables alone"
    );

    click(cx, window, "database-go-to-filter-views");
    draw(cx, window);
    assert_eq!(
        names(cx, window),
        vec!["user_report".to_owned()],
        "Views keeps the view alone"
    );

    click(cx, window, "database-go-to-filter-columns");
    draw(cx, window);
    assert_eq!(
        names(cx, window),
        vec![
            "email".to_owned(),
            "id".to_owned(),
            "total".to_owned(),
            "user_id".to_owned(),
        ],
        "Columns keeps the columns alone"
    );

    // Enter opens the chosen row and closes the window.
    press(cx, window, "down");
    draw(cx, window);
    assert_eq!(selected_name(cx, window).as_deref(), Some("id"));
    press(cx, window, "enter");
    draw(cx, window);
    {
        let opened = opened.lock().unwrap();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0.name, "id");
        assert_eq!(opened[0].0.table, "users");
        assert!(!opened[0].1, "Enter opens the data");
    }
    assert!(!is_open(cx, window), "the window closes after the choice");

    // Reveal in Tree hands the chosen entry with the reveal flag and keeps the entry whole.
    show(cx, window, &opened);
    click(cx, window, "database-go-to-filter-columns");
    draw(cx, window);
    click(cx, window, "database-go-to-reveal");
    draw(cx, window);
    {
        let opened = opened.lock().unwrap();
        assert_eq!(opened.len(), 2);
        assert_eq!(opened[1].0.name, "email");
        assert_eq!(opened[1].0.kind, database::ObjectKind::Column);
        assert_eq!(opened[1].0.detail, "VARCHAR(80) in public.users");
        assert!(opened[1].1, "Reveal in Tree asks for the tree");
    }
    assert!(!is_open(cx, window));
}

#[gpui::test]
fn escape_closes_the_window_without_a_choice(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2034-go-to-escape"));
    let opened = Opened::default();
    show(cx, window, &opened);

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
    assert!(
        opened.lock().unwrap().is_empty(),
        "Escape gives nothing to the caller"
    );
}
