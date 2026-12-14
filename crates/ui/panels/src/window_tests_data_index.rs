//! Batch 15: the New Index window of the Database tool. The name and the columns build the
//! `CREATE [UNIQUE] INDEX` statement of the SQL Preview; a column the table does not have is
//! refused, and Escape closes the window.
//!
//! `cargo test -p panels window_tests_data_index`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Dialect, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_index::CreateIndexModal;
use crate::window_tests::{click, draw, open_window, press, scratch};
use crate::window_tests_database_data::table;
use crate::window_tests_database_sources::retype;

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateIndexModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<CreateIndexModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateIndexModal>().ok())
        .expect("the New Index window is open")
}

fn show(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            CreateIndexModal::show(
                SourceId::new("owners"),
                table(),
                Dialect::PostgreSql,
                workspace,
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

#[gpui::test]
fn the_name_and_columns_build_the_create_index_preview(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2049-create-index"));
    show(cx, window);
    let dialog = dialog_of(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "an empty form has no statement"
    );

    retype(cx, window, "create-index-name", "IX_OWNERS_NAME");
    retype(cx, window, "create-index-columns", "name");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("CREATE INDEX \"IX_OWNERS_NAME\" ON \"PUBLIC\".\"OWNERS\" (\"NAME\");")
    );

    click(cx, window, "create-index-unique");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("CREATE UNIQUE INDEX \"IX_OWNERS_NAME\" ON \"PUBLIC\".\"OWNERS\" (\"NAME\");")
    );

    retype(cx, window, "create-index-columns", "MISSING");
    draw(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "a column the table does not have is refused"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
}
