//! T-2039: the Rename Console window of the Database tool. The field offers the old name
//! selected, Enter hands the typed name to the caller and closes the window, and a refused
//! name keeps the window open with its reason under the field.
//!
//! `cargo test -p panels window_tests_data_console_manage`

use std::sync::{Arc, Mutex};

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::database_console_manage::{OnConsoleRename, RenameConsoleModal};
use crate::window_tests::{draw, open_window, press, sample_project, type_text};

fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// Opens the Rename Console window over a fresh project and returns the window.
fn open_rename(
    cx: &mut TestAppContext,
    name: &str,
    title: &str,
    on_rename: OnConsoleRename,
) -> WindowHandle<Workspace> {
    let window = open_window(cx, sample_project(name));
    draw(cx, window);
    window
        .update(cx, |workspace, window, cx| {
            RenameConsoleModal::show(title.to_owned(), on_rename, workspace, window, cx)
        })
        .unwrap();
    draw(cx, window);
    window
}

#[gpui::test]
fn enter_renames_the_console_and_closes_the_window(cx: &mut TestAppContext) {
    let names = Arc::new(Mutex::new(Vec::new()));
    let recorded = names.clone();
    let on_rename: OnConsoleRename = Arc::new(move |name, _, _| {
        recorded.lock().unwrap().push(name);
        Ok(())
    });
    let window = open_rename(cx, "console-manage-enter", "console 2", on_rename);

    assert!(
        shown(cx, window, "database-rename-console"),
        "the window is open"
    );
    type_text(cx, window, "daily-metrics");
    draw(cx, window);
    press(cx, window, "enter");
    draw(cx, window);

    assert_eq!(
        names.lock().unwrap().clone(),
        vec!["daily-metrics".to_owned()],
        "Enter hands the typed name to the caller"
    );
    assert!(
        !shown(cx, window, "database-rename-console"),
        "the window closes once the console takes the name"
    );
}

#[gpui::test]
fn a_refused_name_keeps_the_window_open_until_escape(cx: &mut TestAppContext) {
    let names = Arc::new(Mutex::new(Vec::new()));
    let recorded = names.clone();
    let on_rename: OnConsoleRename = Arc::new(move |name, _, _| {
        recorded.lock().unwrap().push(name);
        Err("File already exists".to_owned())
    });
    let window = open_rename(cx, "console-manage-refused", "console 2", on_rename);

    type_text(cx, window, "daily-metrics");
    draw(cx, window);
    press(cx, window, "enter");
    draw(cx, window);

    assert_eq!(
        names.lock().unwrap().clone(),
        vec!["daily-metrics".to_owned()]
    );
    assert!(
        shown(cx, window, "database-rename-console"),
        "a refused name leaves the window open"
    );
    assert!(
        shown(cx, window, "database-rename-console-error"),
        "the reason stands under the field"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !shown(cx, window, "database-rename-console"),
        "Escape closes the window"
    );
}
