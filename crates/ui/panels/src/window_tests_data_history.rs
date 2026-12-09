//! T-2023: the Query History window of the Database tool. The window reads the history of
//! the project, the search and the switches keep their queries, a marker reaches the file,
//! and the chosen SQL goes back to the console through the callback of the caller.
//!
//! `cargo test -p panels window_tests_data_history`
//!
//! No database is connected: the history is a file of the test, and the callback only
//! records what the window gave it.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::path::Path;
use std::sync::{Arc, Mutex};

use database::{HistoryEntry, HistoryStore, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_history::{HistoryAction, HistoryPick, QueryHistoryDialog};
use crate::window_tests::{click, draw, open_window, press, scratch, type_text, wait_for_signal};

fn sources() -> Vec<(SourceId, String)> {
    vec![
        (SourceId::new("owners"), "Owners".into()),
        (SourceId::new("reporting"), "Reporting".into()),
    ]
}

fn entry(id: u64, sql: &str, source: &str, database: Option<&str>) -> HistoryEntry {
    HistoryEntry {
        id,
        timestamp_ms: 1_704_164_640_000 + id * 1000,
        source_id: SourceId::new(source),
        source_name: if source == "owners" {
            "Owners".into()
        } else {
            "Reporting".into()
        },
        database: database.map(str::to_owned),
        sql: sql.into(),
        elapsed_ms: Some(12),
        rows: Some(5),
        update_count: None,
        error: None,
        starred: false,
    }
}

fn failed(id: u64, sql: &str, source: &str, database: Option<&str>, error: &str) -> HistoryEntry {
    HistoryEntry {
        error: Some(error.into()),
        ..entry(id, sql, source, database)
    }
}

/// The history file of a test, as the window reads it.
fn save(state_dir: &Path, entries: Vec<HistoryEntry>) {
    let mut store = HistoryStore::default();
    for entry in entries {
        store.record(entry);
    }
    store.save(state_dir).unwrap();
}

/// The dialog over the window, when it is open.
#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<QueryHistoryDialog> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<QueryHistoryDialog>().ok())
        .expect("the Query History window is open")
}

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<QueryHistoryDialog>().ok())
        .is_some()
}

/// Opens the window over a fresh workspace.
fn show(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    state_dir: &Path,
    active_source: Option<SourceId>,
    actions: &Arc<Mutex<Vec<HistoryAction>>>,
) {
    let state_dir = state_dir.to_path_buf();
    let actions = actions.clone();
    let pick: HistoryPick = Arc::new(move |action, _, _| {
        actions.lock().unwrap().push(action);
    });
    window
        .update(cx, |workspace, window, cx| {
            QueryHistoryDialog::show(
                state_dir,
                active_source,
                sources(),
                pick,
                workspace,
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

#[track_caller]
fn visible_ids(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<u64> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.visible_ids_for_test())
}

#[track_caller]
fn selected_id(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<u64> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.selected_id_for_test())
}

fn opened(
    cx: &mut TestAppContext,
    name: &str,
    entries: Vec<HistoryEntry>,
) -> WindowHandle<Workspace> {
    let state_dir = scratch(name);
    save(&state_dir, entries);
    let window = open_window(cx, scratch(&format!("{name}-project")));
    let actions = Arc::new(Mutex::new(Vec::new()));
    show(
        cx,
        window,
        &state_dir,
        Some(SourceId::new("owners")),
        &actions,
    );
    window
}

#[gpui::test]
fn the_window_loads_the_history_and_the_search_keeps_matching_queries(cx: &mut TestAppContext) {
    let window = opened(
        cx,
        "t2023-history-load",
        vec![
            entry(1, "SELECT * FROM users", "owners", Some("public")),
            failed(
                2,
                "SELECT * FROM orders",
                "reporting",
                Some("sales"),
                "relation orders does not exist",
            ),
        ],
    );

    assert_eq!(
        visible_ids(cx, window),
        vec![2, 1],
        "the newest query stands first"
    );
    assert_eq!(
        selected_id(cx, window),
        Some(2),
        "the newest query is shown"
    );
    draw(cx, window);
    let preview = ui_kit::test_bounds()
        .into_iter()
        .find(|(name, _)| name == "database-history-preview-text")
        .and_then(|(_, control)| control.label)
        .map(|label| label.to_string())
        .expect("the SQL of the chosen query is drawn");
    assert_eq!(preview, "SELECT * FROM orders");

    click(cx, window, "database-history-search");
    type_text(cx, window, "users");
    draw(cx, window);
    assert_eq!(visible_ids(cx, window), vec![1], "the search keeps the SQL");

    // Escape clears the search and leaves the window open.
    press(cx, window, "escape");
    draw(cx, window);
    assert_eq!(visible_ids(cx, window), vec![2, 1], "the search is cleared");

    click(cx, window, "database-history-search");
    type_text(cx, window, "REPORTING");
    draw(cx, window);
    assert_eq!(
        visible_ids(cx, window),
        vec![2],
        "the search keeps the name of the source in any case"
    );

    press(cx, window, "escape");
    draw(cx, window);
    click(cx, window, "database-history-search");
    type_text(cx, window, "does not exist");
    draw(cx, window);
    assert_eq!(
        visible_ids(cx, window),
        vec![2],
        "the search keeps the text of the error"
    );
}

#[gpui::test]
fn the_switches_keep_the_failed_and_the_marked_queries(cx: &mut TestAppContext) {
    let state_dir = scratch("t2023-history-switches");
    save(
        &state_dir,
        vec![
            entry(1, "SELECT 1", "owners", Some("public")),
            failed(2, "SELECT 2", "owners", Some("public"), "boom"),
        ],
    );
    let window = open_window(cx, scratch("t2023-history-switches-project"));
    let actions = Arc::new(Mutex::new(Vec::new()));
    show(
        cx,
        window,
        &state_dir,
        Some(SourceId::new("owners")),
        &actions,
    );

    click(cx, window, "database-history-errors-filter");
    draw(cx, window);
    assert_eq!(
        visible_ids(cx, window),
        vec![2],
        "Errors keeps the failed query"
    );
    click(cx, window, "database-history-errors-filter");
    draw(cx, window);
    assert_eq!(visible_ids(cx, window), vec![2, 1]);

    // The source of the console that opened the window alone.
    click(cx, window, "database-history-source-filter");
    draw(cx, window);
    assert_eq!(
        visible_ids(cx, window),
        vec![2, 1],
        "both queries belong to the source of the console"
    );
    click(cx, window, "database-history-source-filter");
    draw(cx, window);

    // The marker of the first row, which is the newest query.
    click(cx, window, "database-history-star-0");
    draw(cx, window);
    let dialog = dialog_of(cx, window);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog
            .entry_for_test(2)
            .map(|entry| entry.starred)),
        Some(true)
    );
    wait_for_signal(cx, "the marked query in the file", |_| {
        HistoryStore::load(&state_dir)
            .get(2)
            .is_some_and(|entry| entry.starred)
    });

    click(cx, window, "database-history-starred-filter");
    draw(cx, window);
    assert_eq!(
        visible_ids(cx, window),
        vec![2],
        "Starred keeps the marked query"
    );

    // The first press drops the queries without a marker, the second the marked ones.
    click(cx, window, "database-history-clear");
    draw(cx, window);
    let dialog = dialog_of(cx, window);
    assert_eq!(visible_ids(cx, window), vec![2]);
    assert!(
        dialog.read_with(cx, |dialog, _| dialog.entry_for_test(1).is_none()),
        "the query without a marker is cleared"
    );
    assert!(
        dialog.read_with(cx, |dialog, _| dialog.clear_armed_for_test()),
        "the window asks about the marked query"
    );

    click(cx, window, "database-history-clear");
    draw(cx, window);
    assert!(
        visible_ids(cx, window).is_empty(),
        "the second press clears the marked ones too"
    );
    assert!(!dialog_of(cx, window).read_with(cx, |dialog, _| dialog.clear_armed_for_test()));
    wait_for_signal(cx, "the empty history in the file", |_| {
        HistoryStore::load(&state_dir).is_empty()
    });
}

#[gpui::test]
fn the_chosen_query_goes_back_to_the_console(cx: &mut TestAppContext) {
    let state_dir = scratch("t2023-history-actions");
    save(
        &state_dir,
        vec![
            entry(1, "SELECT 1", "owners", Some("public")),
            entry(2, "SELECT 2", "owners", Some("public")),
        ],
    );
    let window = open_window(cx, scratch("t2023-history-actions-project"));
    let actions = Arc::new(Mutex::new(Vec::new()));
    show(
        cx,
        window,
        &state_dir,
        Some(SourceId::new("owners")),
        &actions,
    );

    // Paste to Console gives the SQL of the chosen query and closes the window.
    click(cx, window, "database-history-paste");
    draw(cx, window);
    assert_eq!(
        *actions.lock().unwrap(),
        vec![HistoryAction::Insert("SELECT 2".into())]
    );
    assert!(!is_open(cx, window), "the window closes after the choice");

    // Enter on the row the keyboard moved to.
    show(
        cx,
        window,
        &state_dir,
        Some(SourceId::new("owners")),
        &actions,
    );
    click(cx, window, "database-history-row-1");
    press(cx, window, "enter");
    draw(cx, window);
    assert_eq!(
        *actions.lock().unwrap(),
        vec![
            HistoryAction::Insert("SELECT 2".into()),
            HistoryAction::Insert("SELECT 1".into()),
        ]
    );

    // A new console of the source and the database of the query.
    show(
        cx,
        window,
        &state_dir,
        Some(SourceId::new("owners")),
        &actions,
    );
    click(cx, window, "database-history-row-0");
    click(cx, window, "database-history-new-console");
    draw(cx, window);
    assert_eq!(
        actions.lock().unwrap().last(),
        Some(&HistoryAction::NewConsole {
            source: SourceId::new("owners"),
            database: Some("public".into()),
            sql: "SELECT 2".into(),
        })
    );

    // Copy SQL keeps the window open.
    show(
        cx,
        window,
        &state_dir,
        Some(SourceId::new("owners")),
        &actions,
    );
    click(cx, window, "database-history-copy");
    draw(cx, window);
    assert_eq!(
        cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("SELECT 2".to_owned())
    );
    assert!(is_open(cx, window), "Copy leaves the window open");

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window), "Escape closes the window");
}

#[gpui::test]
fn the_keyboard_walks_the_list_and_the_source_filter_keeps_the_current_source(
    cx: &mut TestAppContext,
) {
    let window = opened(
        cx,
        "t2023-history-keys",
        vec![
            entry(1, "SELECT 1", "owners", Some("public")),
            entry(2, "SELECT 2", "reporting", Some("sales")),
        ],
    );

    assert_eq!(selected_id(cx, window), Some(2));
    press(cx, window, "down");
    draw(cx, window);
    assert_eq!(
        selected_id(cx, window),
        Some(1),
        "Down moves to the next query"
    );
    press(cx, window, "up");
    draw(cx, window);
    assert_eq!(selected_id(cx, window), Some(2), "Up moves back");

    click(cx, window, "database-history-source-filter");
    draw(cx, window);
    assert_eq!(
        visible_ids(cx, window),
        vec![1],
        "the filter keeps the source of the console alone"
    );
    click(cx, window, "database-history-source-filter");
    draw(cx, window);
    assert_eq!(visible_ids(cx, window), vec![2, 1]);
    assert_eq!(
        selected_id(cx, window),
        Some(1),
        "the query that the filter kept is still chosen"
    );
}
