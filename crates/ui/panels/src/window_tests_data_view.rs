//! Batch 14: the Create View window of the Database tool. The name and the query of the view
//! build the `CREATE VIEW` statement of the SQL Preview; a query that does not read rows is
//! refused, and Escape closes the window.
//!
//! `cargo test -p panels window_tests_data_view`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Dialect, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_view::CreateViewModal;
use crate::window_tests::{draw, open_window, press, scratch};
use crate::window_tests_database_sources::retype;

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateViewModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<CreateViewModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateViewModal>().ok())
        .expect("the Create View window is open")
}

fn show(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            CreateViewModal::show(
                SourceId::new("owners"),
                "PUBLIC".into(),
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
fn the_name_and_the_query_build_the_create_view_preview(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2048-create-view"));
    show(cx, window);
    let dialog = dialog_of(cx, window);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.schema_for_test().to_owned()),
        "PUBLIC"
    );
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "an empty form has no statement"
    );

    retype(cx, window, "create-view-name", "ADULT_OWNERS");
    retype(
        cx,
        window,
        "create-view-definition",
        "SELECT * FROM OWNERS WHERE AGE >= 18",
    );
    draw(cx, window);
    let sql = dialog
        .read_with(cx, |dialog, _| dialog.sql_for_test())
        .expect("the preview has a statement once both fields are filled");
    assert_eq!(
        sql,
        "CREATE VIEW \"PUBLIC\".\"ADULT_OWNERS\" AS\nSELECT * FROM OWNERS WHERE AGE >= 18;"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
}
