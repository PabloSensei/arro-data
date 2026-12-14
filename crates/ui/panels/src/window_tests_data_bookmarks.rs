//! T-2038: the Saved Queries window of the Database tool. The window reads the library of
//! the state folder, the search and the folder filter narrow the list, a row shows its SQL
//! in the preview, and Insert, Run and Delete do what their buttons say. The draft SQL of
//! the console opens the save form, and Save writes the library back to the state folder.
//!
//! `cargo test -p panels window_tests_data_bookmarks`
//!
//! No database is connected: the callback of the window only records what it was given, and
//! the library lives in a temporary folder of the test.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::path::Path;
use std::sync::{Arc, Mutex};

use database::BookmarkStore;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::database_bookmarks::{BookmarkAction, OnBookmark, SavedQueriesModal};
use crate::window_tests::{click, draw, open_window, press, sample_project, type_text};

/// What the window gave the caller, in order.
type Actions = Arc<Mutex<Vec<BookmarkAction>>>;

/// The dialog over the window, when it is open.
#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<SavedQueriesModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<SavedQueriesModal>().ok())
        .expect("the Saved Queries window is open")
}

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<SavedQueriesModal>().ok())
        .is_some()
}

/// Whether an element with a debug selector is on screen.
fn on_screen<T: 'static>(
    cx: &mut TestAppContext,
    window: WindowHandle<T>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// Opens the window over a fresh workspace.
fn show(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    state_dir: &Path,
    draft_sql: Option<&str>,
    actions: &Actions,
) {
    let sink = actions.clone();
    let on_action: OnBookmark = Arc::new(move |action, _, _| {
        sink.lock().expect("the actions are kept").push(action);
    });
    let state_dir = state_dir.to_path_buf();
    let draft_sql = draft_sql.map(str::to_owned);
    window
        .update(cx, |workspace, window, cx| {
            SavedQueriesModal::show(
                state_dir,
                draft_sql,
                Some("PostgreSql".into()),
                on_action,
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
fn names(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.names_for_test())
}

#[track_caller]
fn selected_name(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<String> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.selected_name_for_test())
}

#[track_caller]
fn preview(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<String> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.preview_for_test())
}

#[track_caller]
fn form_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.form_open_for_test())
}

/// Clicks a field of the window and types `text` in place of what it holds.
fn fill(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
    text: &str,
) {
    click(cx, window, selector);
    press(cx, window, "ctrl-a");
    type_text(cx, window, text);
    draw(cx, window);
}

/// The library as the next opening of the window reads it.
fn library(state_dir: &Path) -> BookmarkStore {
    BookmarkStore::load(state_dir)
}

#[gpui::test]
fn saving_the_draft_sql_writes_the_library_and_shows_its_row(cx: &mut TestAppContext) {
    let state_dir = test_support::TempDir::new("database-bookmarks-save");
    let window = open_window(cx, sample_project("database-bookmarks-save"));
    let actions = Actions::default();
    show(
        cx,
        window,
        state_dir.path(),
        Some("SELECT * FROM users;"),
        &actions,
    );

    assert!(
        form_open(cx, window),
        "the draft SQL opens the save form at once"
    );
    assert!(
        on_screen(cx, window, "database-bookmarks-name"),
        "the form shows the name of the query"
    );
    assert!(
        names(cx, window).is_empty(),
        "the library is empty before the save"
    );

    fill(cx, window, "database-bookmarks-name", "Active users");
    fill(cx, window, "database-bookmarks-folder", "Reports");
    click(cx, window, "database-bookmarks-save");
    draw(cx, window);

    assert!(!form_open(cx, window), "the form closes after the save");
    assert_eq!(
        names(cx, window),
        vec!["Active users".to_owned()],
        "the saved query stands in the list"
    );
    assert_eq!(
        selected_name(cx, window).as_deref(),
        Some("Active users"),
        "the saved query is chosen"
    );
    assert_eq!(
        preview(cx, window).as_deref(),
        Some("SELECT * FROM users;"),
        "the preview shows the SQL of the draft"
    );
    assert!(
        state_dir
            .path()
            .join("database")
            .join("saved-queries.json")
            .is_file(),
        "the library is written to the state folder"
    );

    let read = library(state_dir.path());
    assert_eq!(read.all().len(), 1);
    let saved = &read.all()[0];
    assert_eq!(saved.name, "Active users");
    assert_eq!(saved.folder, "Reports");
    assert_eq!(saved.sql, "SELECT * FROM users;");
    assert_eq!(saved.dialect.as_deref(), Some("PostgreSql"));
    assert!(
        on_screen(cx, window, "database-bookmarks-folder-0"),
        "the folder of the query joins the filter"
    );
}

#[gpui::test]
fn the_search_the_row_buttons_and_delete_use_the_chosen_query(cx: &mut TestAppContext) {
    let state_dir = test_support::TempDir::new("database-bookmarks-actions");
    let mut seeded = BookmarkStore::default();
    seeded
        .save_query(
            "Active users",
            "Reports",
            "SELECT * FROM users;",
            Some("PostgreSql".into()),
        )
        .expect("the first query is saved");
    seeded
        .save_query(
            "Open orders",
            "Sales",
            "SELECT * FROM orders;",
            Some("PostgreSql".into()),
        )
        .expect("the second query is saved");
    seeded
        .save_query(
            "Recent logins",
            "Reports",
            "SELECT * FROM logins;",
            Some("PostgreSql".into()),
        )
        .expect("the third query is saved");
    seeded
        .save(state_dir.path())
        .expect("the library is written");

    let window = open_window(cx, sample_project("database-bookmarks-actions"));
    let actions = Actions::default();
    show(cx, window, state_dir.path(), None, &actions);

    assert!(!form_open(cx, window), "without a draft the form waits");
    assert_eq!(
        names(cx, window),
        vec![
            "Active users".to_owned(),
            "Open orders".to_owned(),
            "Recent logins".to_owned()
        ],
        "the whole library is listed"
    );
    assert_eq!(selected_name(cx, window).as_deref(), Some("Active users"));

    // The folder filter keeps one folder of the library.
    click(cx, window, "database-bookmarks-folder-0");
    draw(cx, window);
    assert_eq!(
        names(cx, window),
        vec!["Active users".to_owned(), "Recent logins".to_owned()],
        "Reports keeps its two queries"
    );
    click(cx, window, "database-bookmarks-folder-all");
    draw(cx, window);
    assert_eq!(names(cx, window).len(), 3, "All brings the rest back");

    // The search keeps the name and the SQL, in any case.
    fill(cx, window, "database-bookmarks-search", "ORDERS");
    assert_eq!(names(cx, window), vec!["Open orders".to_owned()]);
    assert_eq!(selected_name(cx, window).as_deref(), Some("Open orders"));
    assert_eq!(
        preview(cx, window).as_deref(),
        Some("SELECT * FROM orders;"),
        "the preview shows the SQL of the match"
    );

    // Insert into Console gives the SQL and closes the window.
    click(cx, window, "database-bookmarks-insert");
    draw(cx, window);
    {
        let actions = actions.lock().expect("the actions are kept");
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0],
            BookmarkAction::Insert("SELECT * FROM orders;".to_owned())
        );
    }
    assert!(!is_open(cx, window), "the window closes after Insert");

    // Run Query gives the SQL of the same kind of row.
    show(cx, window, state_dir.path(), None, &actions);
    fill(cx, window, "database-bookmarks-search", "orders");
    click(cx, window, "database-bookmarks-run");
    draw(cx, window);
    {
        let actions = actions.lock().expect("the actions are kept");
        assert_eq!(actions.len(), 2);
        assert_eq!(
            actions[1],
            BookmarkAction::Execute("SELECT * FROM orders;".to_owned())
        );
    }
    assert!(!is_open(cx, window), "the window closes after Run Query");

    // A click on a row chooses it, and Delete drops it from the library.
    show(cx, window, state_dir.path(), None, &actions);
    click(cx, window, "database-bookmarks-row-1");
    draw(cx, window);
    assert_eq!(
        selected_name(cx, window).as_deref(),
        Some("Open orders"),
        "the click chooses the second row"
    );
    click(cx, window, "database-bookmarks-delete");
    draw(cx, window);
    assert!(
        is_open(cx, window),
        "Delete keeps the window open for the next query"
    );
    assert_eq!(
        names(cx, window),
        vec!["Active users".to_owned(), "Recent logins".to_owned()],
        "the deleted query leaves the list"
    );
    let read = library(state_dir.path());
    assert_eq!(read.all().len(), 2, "the library keeps the other queries");
    assert!(
        !read.all().iter().any(|query| query.name == "Open orders"),
        "the deleted query is gone from the file"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window), "Escape closes the window");
}
