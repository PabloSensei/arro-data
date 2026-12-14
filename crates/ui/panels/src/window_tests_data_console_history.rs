//! Batch 13: the Console Local History window of the Database tool. The list offers the
//! texts a console held on its runs, the arrow keys move the choice, and Enter hands the
//! chosen text back to the console. Escape closes the window and restores nothing.
//!
//! `cargo test -p panels window_tests_data_console_history`
//!
//! No database is connected: the revisions are plain values and the callback only records
//! what the window gave it.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::{Arc, Mutex};

use database::ConsoleRevision;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_console_history::{ConsoleHistoryModal, OnConsoleRestore};
use crate::window_tests::{draw, open_window, press, scratch};

/// The revisions of a console, newest first.
fn revisions() -> Vec<ConsoleRevision> {
    vec![
        ConsoleRevision {
            path: "consoles/console.sql".into(),
            at: 1_700_000_060_000,
            text: "SELECT 2;".into(),
        },
        ConsoleRevision {
            path: "consoles/console.sql".into(),
            at: 1_700_000_000_000,
            text: "SELECT 1;".into(),
        },
    ]
}

/// What the window restored, in order.
type Restored = Arc<Mutex<Vec<String>>>;

/// The dialog over the window, when it is open.
#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<ConsoleHistoryModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ConsoleHistoryModal>().ok())
        .expect("the Console Local History window is open")
}

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ConsoleHistoryModal>().ok())
        .is_some()
}

/// Opens the window over a fresh workspace with the revisions of [`revisions`].
fn show(cx: &mut TestAppContext, window: WindowHandle<Workspace>, restored: &Restored) {
    let restored = restored.clone();
    let on_restore: OnConsoleRestore = Arc::new(move |text, _, _| {
        restored.lock().unwrap().push(text);
    });
    window
        .update(cx, |workspace, window, cx| {
            ConsoleHistoryModal::show(revisions(), on_restore, workspace, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

#[gpui::test]
fn enter_restores_the_chosen_revision_and_closes_the_window(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2043-console-history-enter"));
    let restored = Restored::default();
    show(cx, window, &restored);
    assert_eq!(
        dialog_of(cx, window).read_with(cx, |dialog, _| dialog.revisions_count_for_test()),
        2,
        "the console kept two revisions"
    );

    press(cx, window, "down");
    draw(cx, window);
    assert_eq!(
        dialog_of(cx, window).read_with(cx, |dialog, _| dialog.selected_index_for_test()),
        1,
        "Down moves the choice to the older revision"
    );

    press(cx, window, "enter");
    draw(cx, window);
    {
        let restored = restored.lock().unwrap();
        assert_eq!(restored.as_slice(), ["SELECT 1;".to_owned()]);
    }
    assert!(!is_open(cx, window), "the window closes after Restore");
}

#[gpui::test]
fn escape_closes_the_window_and_restores_nothing(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2043-console-history-escape"));
    let restored = Restored::default();
    show(cx, window, &restored);
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
    assert!(restored.lock().unwrap().is_empty());
}
