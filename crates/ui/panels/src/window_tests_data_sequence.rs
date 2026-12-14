//! Batch 15: the New Sequence window of the Database tool. The name, the start and the
//! increment build the `CREATE SEQUENCE` statement of the SQL Preview; a product without
//! sequences is refused, and Escape closes the window.
//!
//! `cargo test -p panels window_tests_data_sequence`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Dialect, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_sequence::CreateSequenceModal;
use crate::window_tests::{draw, open_window, press, scratch};
use crate::window_tests_database_sources::retype;

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateSequenceModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<CreateSequenceModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateSequenceModal>().ok())
        .expect("the New Sequence window is open")
}

fn show(cx: &mut TestAppContext, window: WindowHandle<Workspace>, dialect: Dialect) {
    window
        .update(cx, |workspace, window, cx| {
            CreateSequenceModal::show(
                SourceId::new("owners"),
                "PUBLIC".into(),
                dialect,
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
fn the_name_start_and_increment_build_the_create_sequence_preview(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2052-create-sequence"));
    show(cx, window, Dialect::PostgreSql);
    let dialog = dialog_of(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "an empty form has no statement"
    );

    retype(cx, window, "create-sequence-name", "SEQ_OWNERS");
    retype(cx, window, "create-sequence-start", "100");
    retype(cx, window, "create-sequence-increment", "10");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("CREATE SEQUENCE \"PUBLIC\".\"SEQ_OWNERS\" START WITH 100 INCREMENT BY 10;")
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
}

#[gpui::test]
fn a_product_without_sequences_refuses_the_statement(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2052-create-sequence-mysql"));
    show(cx, window, Dialect::MySql);
    let dialog = dialog_of(cx, window);
    retype(cx, window, "create-sequence-name", "SEQ_OWNERS");
    draw(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "MySQL has no sequences"
    );
}
