//! Batch 16: the New Function and New Procedure windows of the Database tool. The kind, the
//! name, the parameters, the return type, the language and the body build the statement of the
//! SQL Preview; a product without routines is refused, and Escape closes the window.
//!
//! `cargo test -p panels window_tests_data_routine`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Dialect, RoutineKind, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_routine::CreateRoutineModal;
use crate::window_tests::{click, draw, open_window, press, scratch};
use crate::window_tests_database_sources::retype;

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateRoutineModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<CreateRoutineModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateRoutineModal>().ok())
        .expect("the New Function or New Procedure window is open")
}

fn show(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    dialect: Dialect,
    kind: RoutineKind,
) {
    window
        .update(cx, |workspace, window, cx| {
            CreateRoutineModal::show(
                SourceId::new("owners"),
                "PUBLIC".into(),
                dialect,
                kind,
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
fn the_fields_build_a_function_and_a_procedure_of_postgresql(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2053-create-routine"));
    show(cx, window, Dialect::PostgreSql, RoutineKind::Function);
    let dialog = dialog_of(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "an empty form has no statement"
    );

    retype(cx, window, "create-routine-name", "ADD_NUMBERS");
    retype(
        cx,
        window,
        "create-routine-parameters",
        "a integer, b integer",
    );
    retype(cx, window, "create-routine-returns", "integer");
    retype(cx, window, "create-routine-body", "RETURN a + b;");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE OR REPLACE FUNCTION \"PUBLIC\".\"ADD_NUMBERS\"(a integer, b integer) RETURNS integer LANGUAGE plpgsql AS $$\nRETURN a + b;\n$$;"
        )
    );

    click(cx, window, "create-routine-procedure");
    draw(cx, window);
    retype(cx, window, "create-routine-name", "RESET_DATA");
    retype(cx, window, "create-routine-body", "DELETE FROM OWNERS;");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE OR REPLACE PROCEDURE \"PUBLIC\".\"RESET_DATA\"(a integer, b integer) LANGUAGE plpgsql AS $$\nDELETE FROM OWNERS;\n$$;"
        )
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
}

#[gpui::test]
fn mysql_wraps_the_body_in_begin_end_with_sql_by_default(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2053-create-routine-mysql"));
    show(cx, window, Dialect::MySql, RoutineKind::Function);
    let dialog = dialog_of(cx, window);
    retype(cx, window, "create-routine-name", "DOUBLE_IT");
    retype(cx, window, "create-routine-parameters", "value INT");
    retype(cx, window, "create-routine-returns", "INT");
    retype(cx, window, "create-routine-body", "RETURN value * 2;");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE FUNCTION `PUBLIC`.`DOUBLE_IT`(value INT) RETURNS INT\nBEGIN\nRETURN value * 2;\nEND;"
        )
    );
}

#[gpui::test]
fn a_product_without_routines_refuses_the_statement(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2053-create-routine-sqlite"));
    show(cx, window, Dialect::Sqlite, RoutineKind::Procedure);
    let dialog = dialog_of(cx, window);
    retype(cx, window, "create-routine-name", "RESET_DATA");
    retype(cx, window, "create-routine-body", "DELETE FROM OWNERS;");
    draw(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "SQLite has no CREATE PROCEDURE statement"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
}
