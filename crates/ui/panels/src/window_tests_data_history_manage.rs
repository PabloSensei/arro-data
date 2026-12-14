//! T-2063: managing single entries of the Query History window. The delete button drops
//! one query and writes the history back, and the copy button puts the full SQL of a row
//! on the clipboard without changing the choice.
//!
//! `cargo test -p panels window_tests_data_history_manage`
//!
//! No database is connected: the history is a file of the test.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use database::{HistoryEntry, HistoryStore, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_history::{HistoryAction, HistoryPick, QueryHistoryDialog};
use crate::window_tests::{click, draw, open_window, press, scratch, wait_for_signal};

fn entry(id: u64, sql: &str) -> HistoryEntry {
    HistoryEntry {
        id,
        timestamp_ms: 1_704_164_640_000 + id * 1000,
        source_id: SourceId::new("owners"),
        source_name: "Owners".into(),
        database: Some("public".into()),
        sql: sql.into(),
        elapsed_ms: Some(12),
        rows: Some(5),
        update_count: None,
        error: None,
        starred: false,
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

/// Opens the window over a workspace that has the history of `state_dir`.
fn opened(
    cx: &mut TestAppContext,
    name: &str,
    entries: Vec<HistoryEntry>,
) -> (WindowHandle<Workspace>, PathBuf) {
    let state_dir = scratch(name);
    save(&state_dir, entries);
    let window = open_window(cx, scratch(&format!("{name}-project")));
    let actions = Arc::new(Mutex::new(Vec::new()));
    let pick: HistoryPick = Arc::new(move |action: HistoryAction, _, _| {
        actions.lock().unwrap().push(action);
    });
    let dir = state_dir.clone();
    window
        .update(cx, |workspace, window, cx| {
            QueryHistoryDialog::show(
                dir,
                Some(SourceId::new("owners")),
                vec![(SourceId::new("owners"), "Owners".into())],
                pick,
                workspace,
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    (window, state_dir)
}

#[track_caller]
fn visible_ids(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<u64> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.visible_ids_for_test())
}

#[track_caller]
fn selected_id(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<u64> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.selected_id_for_test())
}

fn has_entry(cx: &mut TestAppContext, window: WindowHandle<Workspace>, id: u64) -> bool {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.entry_for_test(id).is_some())
}

#[gpui::test]
fn a_delete_button_drops_one_entry_and_saves_the_history(cx: &mut TestAppContext) {
    let (window, state_dir) = opened(
        cx,
        "t2063-history-delete",
        vec![
            entry(1, "SELECT 1"),
            entry(2, "SELECT 2"),
            entry(3, "SELECT 3"),
        ],
    );

    assert_eq!(visible_ids(cx, window), vec![3, 2, 1]);
    assert_eq!(selected_id(cx, window), Some(3));

    // The middle row is not chosen: the choice stays on the newest query.
    click(cx, window, "database-history-delete-1");
    draw(cx, window);
    assert_eq!(visible_ids(cx, window), vec![3, 1]);
    assert_eq!(selected_id(cx, window), Some(3));
    assert!(!has_entry(cx, window, 2), "the deleted query is gone");
    assert!(has_entry(cx, window, 3), "the other queries stay");
    assert!(has_entry(cx, window, 1), "the other queries stay");
    wait_for_signal(cx, "the deleted query out of the file", |_| {
        let saved = HistoryStore::load(&state_dir);
        saved.len() == 2
            && saved.get(2).is_none()
            && saved.get(3).is_some()
            && saved.get(1).is_some()
    });

    // The chosen row goes: the next row of the visible list takes its place.
    click(cx, window, "database-history-delete-0");
    draw(cx, window);
    assert_eq!(visible_ids(cx, window), vec![1]);
    assert_eq!(selected_id(cx, window), Some(1));
    assert!(!has_entry(cx, window, 3));
    wait_for_signal(cx, "the second deleted query out of the file", |_| {
        let saved = HistoryStore::load(&state_dir);
        saved.len() == 1 && saved.get(3).is_none() && saved.get(1).is_some()
    });

    // The last entry goes with the Delete key.
    press(cx, window, "delete");
    draw(cx, window);
    assert!(visible_ids(cx, window).is_empty());
    assert_eq!(selected_id(cx, window), None);
    wait_for_signal(cx, "the empty history in the file", |_| {
        HistoryStore::load(&state_dir).is_empty()
    });
}

#[gpui::test]
fn a_copy_button_copies_the_full_sql_of_its_row_and_leaves_the_choice(cx: &mut TestAppContext) {
    let (window, _) = opened(
        cx,
        "t2063-history-copy",
        vec![
            entry(1, "SELECT 1"),
            entry(2, "SELECT 2\nFROM dual"),
            entry(3, "SELECT 3"),
        ],
    );

    assert_eq!(visible_ids(cx, window), vec![3, 2, 1]);
    assert_eq!(selected_id(cx, window), Some(3));

    click(cx, window, "database-history-copy-1");
    draw(cx, window);
    assert_eq!(
        cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("SELECT 2\nFROM dual".to_owned()),
        "the copy button puts the full SQL of its row on the clipboard"
    );
    assert_eq!(
        selected_id(cx, window),
        Some(3),
        "the copy button keeps the chosen query"
    );
    assert!(is_open(cx, window), "Copy SQL leaves the window open");

    click(cx, window, "database-history-row-0");
    click(cx, window, "database-history-copy-0");
    draw(cx, window);
    assert_eq!(
        cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("SELECT 3".to_owned())
    );
}
