//! T-2059: the Keyboard Shortcuts window of the Database tool. The button of the tree
//! toolbar opens the window over the workspace, the list shows the keys of the Database
//! tool with the labels of the platform, and Escape and the close cross close the window.
//!
//! `cargo test -p panels window_tests_data_shortcuts`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_shortcuts::ShortcutsModal;
use crate::window_tests::{bounds_of, click, draw, open_window, press, sample_project};

/// Opens the Database tool of a fresh window, with its tree toolbar on screen.
fn open_database(cx: &mut TestAppContext, name: &str) -> WindowHandle<Workspace> {
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    window
}

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ShortcutsModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<ShortcutsModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ShortcutsModal>().ok())
        .expect("the Keyboard Shortcuts window is open")
}

/// Opens the Keyboard Shortcuts window with the button of the tree toolbar.
fn open_shortcuts(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    click(cx, window, "database-shortcuts");
    cx.run_until_parked();
    draw(cx, window);
}

#[gpui::test]
fn the_toolbar_button_opens_the_window_with_the_keys_of_the_platform(cx: &mut TestAppContext) {
    let window = open_database(cx, "t2059-shortcuts-open");
    assert!(!is_open(cx, window), "the window starts closed");

    open_shortcuts(cx, window);
    assert!(is_open(cx, window), "the toolbar button opens the window");

    let dialog = dialog_of(cx, window);
    let rows = dialog.read_with(cx, |dialog, _| dialog.rows_for_test());
    let platform = keymap::platform();
    let expected = [
        ("Execute", keymap::shortcut_label("ctrl-enter", platform)),
        ("Stop", keymap::shortcut_label("ctrl-f2", platform)),
        ("Format SQL", keymap::shortcut_label("ctrl-alt-l", platform)),
        (
            "Explain Plan",
            keymap::shortcut_label("alt-shift-e", platform),
        ),
        (
            "Quick Documentation",
            keymap::shortcut_label("ctrl-q", platform),
        ),
        (
            "Query History",
            keymap::shortcut_label("ctrl-alt-h", platform),
        ),
        (
            "Open Console",
            keymap::shortcut_label("ctrl-shift-f10", platform),
        ),
        ("Rename", keymap::shortcut_label("shift-f6", platform)),
        ("Refresh Schema", keymap::shortcut_label("f5", platform)),
        ("Close Dialog", keymap::shortcut_label("escape", platform)),
    ];
    for (action, keys) in expected {
        assert!(
            rows.contains(&(action.to_owned(), keys.clone())),
            "{action} shows {keys}: {rows:?}"
        );
    }
    assert!(
        rows.iter()
            .any(|(action, keys)| action == "Go to Object" && keys == "—"),
        "Go to Object is listed without a key: {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(action, keys)| action == "Clone Row" && keys == "Ctrl+D"),
        "Clone Row shows Ctrl+D on Windows: {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(action, keys)| action == "Open Selection" && keys.starts_with("Enter")),
        "Open Selection names Enter: {rows:?}"
    );

    bounds_of(cx, window, "database-shortcuts");
    bounds_of(cx, window, "database-shortcuts-title");
    bounds_of(cx, window, "database-shortcuts-row-execute");
}

#[gpui::test]
fn escape_closes_the_shortcuts_window(cx: &mut TestAppContext) {
    let window = open_database(cx, "t2059-shortcuts-escape");
    open_shortcuts(cx, window);
    assert!(is_open(cx, window));

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window), "Escape closes the window");
}

#[gpui::test]
fn the_close_cross_closes_the_shortcuts_window(cx: &mut TestAppContext) {
    let window = open_database(cx, "t2059-shortcuts-close");
    open_shortcuts(cx, window);
    assert!(is_open(cx, window));

    click(cx, window, "database-shortcuts-close");
    cx.run_until_parked();
    draw(cx, window);
    assert!(!is_open(cx, window), "the close cross closes the window");
}
