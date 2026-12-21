//! T-2116: editing a query of the Saved Queries window of the Database tool. Edit fills the
//! save form with the chosen query and Save replaces that entry in place, keeping its id,
//! its SQL and its place in the library. A name and a folder of another query stay in the
//! form with the reason on screen, Save Current SQL opens a new query after an edit, and
//! Delete keeps working as before.
//!
//! `cargo test -p panels window_tests_data_bookmarks_edit`
//!
//! No database is connected: the library lives in a temporary folder of the test.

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

#[track_caller]
fn form_name(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> String {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.name_field_for_test())
}

#[track_caller]
fn form_folder(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> String {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.folder_field_for_test())
}

#[track_caller]
fn status(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<String> {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.status_for_test())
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

/// A library of two queries, as the tests of the edit path start from.
fn two_queries(state_dir: &Path) -> BookmarkStore {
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
            "Orders",
            "Sales",
            "SELECT * FROM orders;",
            Some("PostgreSql".into()),
        )
        .expect("the second query is saved");
    seeded.save(state_dir).expect("the library is written");
    seeded
}

#[gpui::test]
fn editing_a_query_updates_its_name_and_folder_and_keeps_its_id(cx: &mut TestAppContext) {
    let state_dir = test_support::TempDir::new("database-bookmarks-edit");
    let seeded = two_queries(state_dir.path());
    let users_id = seeded.all()[0].id.clone();
    let orders_id = seeded.all()[1].id.clone();
    let window = open_window(cx, sample_project("database-bookmarks-edit"));
    let actions = Actions::default();
    show(cx, window, state_dir.path(), None, &actions);

    assert!(
        on_screen(cx, window, "database-bookmarks-edit"),
        "Edit stands with the buttons of the preview"
    );
    assert!(!form_open(cx, window), "the form waits for Edit");
    click(cx, window, "database-bookmarks-edit");
    draw(cx, window);
    assert!(form_open(cx, window), "Edit opens the save form");
    assert!(on_screen(cx, window, "database-bookmarks-name"));
    assert!(on_screen(cx, window, "database-bookmarks-folder"));
    assert_eq!(form_name(cx, window), "Active users");
    assert_eq!(form_folder(cx, window), "Reports");
    assert_eq!(status(cx, window), None);

    fill(cx, window, "database-bookmarks-name", "Enabled users");
    fill(cx, window, "database-bookmarks-folder", "Analytics");
    click(cx, window, "database-bookmarks-save");
    draw(cx, window);

    assert!(!form_open(cx, window), "the form closes after the save");
    assert_eq!(status(cx, window), None);
    assert_eq!(
        names(cx, window),
        vec!["Enabled users".to_owned(), "Orders".to_owned()],
        "the list shows the new name in the same place"
    );
    assert_eq!(
        selected_name(cx, window).as_deref(),
        Some("Enabled users"),
        "the updated query stays chosen"
    );
    assert_eq!(
        preview(cx, window).as_deref(),
        Some("SELECT * FROM users;"),
        "the SQL of the query stays"
    );
    let read = library(state_dir.path());
    assert_eq!(read.all().len(), 2, "the library does not grow");
    let updated = &read.all()[0];
    assert_eq!(updated.id, users_id, "the id of the entry stays");
    assert_eq!(updated.name, "Enabled users");
    assert_eq!(updated.folder, "Analytics");
    assert_eq!(updated.sql, "SELECT * FROM users;", "the SQL is kept");
    assert_eq!(updated.dialect.as_deref(), Some("PostgreSql"));
    assert_eq!(read.all()[1].id, orders_id);
    assert_eq!(read.all()[1].folder, "Sales");

    // Reopening the window reads the updated query back, and Enter saves the form.
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window), "Escape closes the window");
    show(cx, window, state_dir.path(), None, &actions);
    assert_eq!(
        names(cx, window),
        vec!["Enabled users".to_owned(), "Orders".to_owned()]
    );
    click(cx, window, "database-bookmarks-edit");
    draw(cx, window);
    assert_eq!(form_name(cx, window), "Enabled users");
    assert_eq!(form_folder(cx, window), "Analytics");
    fill(cx, window, "database-bookmarks-name", "Active users again");
    press(cx, window, "enter");
    draw(cx, window);
    assert!(!form_open(cx, window), "Enter saves the edited query");
    assert_eq!(
        names(cx, window),
        vec!["Active users again".to_owned(), "Orders".to_owned()]
    );
    let read = library(state_dir.path());
    assert_eq!(read.all().len(), 2);
    assert_eq!(
        read.all()[0].id,
        users_id,
        "the id stays after a second edit"
    );
    assert_eq!(read.all()[0].name, "Active users again");
    assert_eq!(read.all()[0].folder, "Analytics");
    assert_eq!(read.all()[0].sql, "SELECT * FROM users;");
}

#[gpui::test]
fn an_edit_to_the_name_and_folder_of_another_query_stays_in_the_form(cx: &mut TestAppContext) {
    let state_dir = test_support::TempDir::new("database-bookmarks-edit-collision");
    let seeded = two_queries(state_dir.path());
    let users_id = seeded.all()[0].id.clone();
    let window = open_window(cx, sample_project("database-bookmarks-edit-collision"));
    let actions = Actions::default();
    show(cx, window, state_dir.path(), None, &actions);
    click(cx, window, "database-bookmarks-edit");
    draw(cx, window);

    fill(cx, window, "database-bookmarks-name", "orders");
    fill(cx, window, "database-bookmarks-folder", "SALES");
    click(cx, window, "database-bookmarks-save");
    draw(cx, window);

    assert!(form_open(cx, window), "a refused save keeps the form open");
    assert_eq!(
        status(cx, window).as_deref(),
        Some("The library already has a query with this name and folder."),
        "the reason of the refusal stays on screen"
    );
    assert_eq!(
        names(cx, window),
        vec!["Active users".to_owned(), "Orders".to_owned()],
        "the list keeps the old name"
    );
    assert_eq!(
        library(state_dir.path()).all(),
        seeded.all(),
        "the library is not changed by a refused save"
    );

    fill(cx, window, "database-bookmarks-name", "Recent orders");
    fill(cx, window, "database-bookmarks-folder", "Reports");
    click(cx, window, "database-bookmarks-save");
    draw(cx, window);
    assert!(!form_open(cx, window), "a corrected name is saved");
    assert_eq!(status(cx, window), None);
    assert_eq!(
        names(cx, window),
        vec!["Recent orders".to_owned(), "Orders".to_owned()]
    );
    let read = library(state_dir.path());
    assert_eq!(read.all().len(), 2);
    assert_eq!(read.all()[0].id, users_id);
    assert_eq!(read.all()[0].name, "Recent orders");
    assert_eq!(read.all()[0].folder, "Reports");
}

#[gpui::test]
fn save_current_sql_after_an_edit_saves_a_new_query(cx: &mut TestAppContext) {
    let state_dir = test_support::TempDir::new("database-bookmarks-edit-save-current");
    let seeded = two_queries(state_dir.path());
    let users_id = seeded.all()[0].id.clone();
    let orders_id = seeded.all()[1].id.clone();
    let window = open_window(cx, sample_project("database-bookmarks-edit-save-current"));
    let actions = Actions::default();
    show(cx, window, state_dir.path(), None, &actions);

    click(cx, window, "database-bookmarks-edit");
    draw(cx, window);
    fill(cx, window, "database-bookmarks-name", "All users");
    click(cx, window, "database-bookmarks-save");
    draw(cx, window);
    assert!(!form_open(cx, window));

    // Save Current SQL opens a fresh form, not an edit of the chosen query.
    click(cx, window, "database-bookmarks-save-toggle");
    draw(cx, window);
    assert!(form_open(cx, window), "Save Current SQL opens the form");
    assert_eq!(form_name(cx, window), "", "the name field is empty");
    assert_eq!(form_folder(cx, window), "", "the folder field is empty");
    fill(cx, window, "database-bookmarks-name", "User count");
    fill(cx, window, "database-bookmarks-folder", "Reports");
    click(cx, window, "database-bookmarks-save");
    draw(cx, window);

    assert!(!form_open(cx, window));
    let read = library(state_dir.path());
    assert_eq!(read.all().len(), 3, "the new query joins the library");
    assert_eq!(read.all()[0].id, users_id, "the edited query keeps its id");
    assert_eq!(read.all()[0].name, "All users");
    assert_eq!(read.all()[0].folder, "Reports");
    assert_eq!(read.all()[1].id, orders_id);
    let added = &read.all()[2];
    assert_ne!(added.id, users_id, "the chosen query is not overwritten");
    assert_eq!(added.name, "User count");
    assert_eq!(added.folder, "Reports");
    assert_eq!(added.sql, "SELECT * FROM users;");
    assert_eq!(added.dialect.as_deref(), Some("PostgreSql"));
    assert_eq!(
        names(cx, window),
        vec![
            "All users".to_owned(),
            "Orders".to_owned(),
            "User count".to_owned()
        ]
    );
}

#[gpui::test]
fn delete_drops_the_chosen_query_and_closes_its_edit_form(cx: &mut TestAppContext) {
    let state_dir = test_support::TempDir::new("database-bookmarks-edit-delete");
    let seeded = two_queries(state_dir.path());
    let users_id = seeded.all()[0].id.clone();
    let window = open_window(cx, sample_project("database-bookmarks-edit-delete"));
    let actions = Actions::default();
    show(cx, window, state_dir.path(), None, &actions);

    click(cx, window, "database-bookmarks-row-1");
    draw(cx, window);
    assert_eq!(selected_name(cx, window).as_deref(), Some("Orders"));
    click(cx, window, "database-bookmarks-delete");
    draw(cx, window);
    assert!(is_open(cx, window), "Delete keeps the window open");
    assert_eq!(names(cx, window), vec!["Active users".to_owned()]);
    let read = library(state_dir.path());
    assert_eq!(read.all().len(), 1);
    assert_eq!(read.all()[0].id, users_id);

    click(cx, window, "database-bookmarks-edit");
    draw(cx, window);
    assert!(
        form_open(cx, window),
        "Edit opens the form of the last query"
    );
    click(cx, window, "database-bookmarks-delete");
    draw(cx, window);
    assert!(
        !form_open(cx, window),
        "deleting the edited query closes its form"
    );
    assert!(names(cx, window).is_empty());
    assert!(library(state_dir.path()).all().is_empty());
}
