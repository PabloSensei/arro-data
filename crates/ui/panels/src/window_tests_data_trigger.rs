//! Batch 16: the New Trigger window of the Database tool. The name, the body or function,
//! the timing and the event build the `CREATE TRIGGER` statement of the SQL Preview; a
//! product that cannot create triggers, or a product without INSTEAD OF, is refused, and
//! Escape closes the window.
//!
//! `cargo test -p panels window_tests_data_trigger`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Dialect, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_trigger::CreateTriggerModal;
use crate::window_tests::{click, draw, open_window, press, scratch};
use crate::window_tests_database_data::table;
use crate::window_tests_database_sources::{on_screen, retype};

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateTriggerModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<CreateTriggerModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<CreateTriggerModal>().ok())
        .expect("the New Trigger window is open")
}

fn show(cx: &mut TestAppContext, window: WindowHandle<Workspace>, dialect: Dialect) {
    window
        .update(cx, |workspace, window, cx| {
            CreateTriggerModal::show(
                SourceId::new("owners"),
                table(),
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
fn the_name_body_timing_and_event_build_the_create_trigger_preview(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2054-create-trigger"));
    show(cx, window, Dialect::PostgreSql);
    let dialog = dialog_of(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "an empty form has no statement"
    );

    retype(cx, window, "create-trigger-name", "TRG_OWNERS");
    retype(cx, window, "create-trigger-body", "my_trigger_function()");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE TRIGGER \"TRG_OWNERS\" BEFORE INSERT ON \"PUBLIC\".\"OWNERS\" \
             FOR EACH ROW EXECUTE FUNCTION my_trigger_function();"
        )
    );

    click(cx, window, "create-trigger-timing-after");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE TRIGGER \"TRG_OWNERS\" AFTER INSERT ON \"PUBLIC\".\"OWNERS\" \
             FOR EACH ROW EXECUTE FUNCTION my_trigger_function();"
        )
    );

    click(cx, window, "create-trigger-event-update");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE TRIGGER \"TRG_OWNERS\" AFTER UPDATE ON \"PUBLIC\".\"OWNERS\" \
             FOR EACH ROW EXECUTE FUNCTION my_trigger_function();"
        )
    );

    click(cx, window, "create-trigger-timing-instead-of");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE TRIGGER \"TRG_OWNERS\" INSTEAD OF UPDATE ON \"PUBLIC\".\"OWNERS\" \
             FOR EACH ROW EXECUTE FUNCTION my_trigger_function();"
        )
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
}

#[gpui::test]
fn a_mysql_and_a_sqlite_trigger_wrap_the_body_in_begin_and_end(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2054-create-trigger-mysql"));
    show(cx, window, Dialect::MySql);
    let dialog = dialog_of(cx, window);
    retype(cx, window, "create-trigger-name", "TRG_OWNERS");
    retype(
        cx,
        window,
        "create-trigger-body",
        "SET NEW.NAME = UPPER(NEW.NAME);",
    );
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE TRIGGER `TRG_OWNERS` BEFORE INSERT ON `PUBLIC`.`OWNERS` \
             FOR EACH ROW BEGIN\nSET NEW.NAME = UPPER(NEW.NAME);\nEND;"
        )
    );

    click(cx, window, "create-trigger-timing-instead-of");
    draw(cx, window);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "MySQL has no INSTEAD OF triggers"
    );
    assert!(on_screen(cx, window, "create-trigger-error"));

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));

    show(cx, window, Dialect::Sqlite);
    let dialog = dialog_of(cx, window);
    retype(cx, window, "create-trigger-name", "TRG_OWNERS");
    retype(
        cx,
        window,
        "create-trigger-body",
        "INSERT INTO LOG (ID) VALUES (NEW.ID);",
    );
    click(cx, window, "create-trigger-timing-instead-of");
    click(cx, window, "create-trigger-event-delete");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "CREATE TRIGGER \"TRG_OWNERS\" INSTEAD OF DELETE ON \"PUBLIC\".\"OWNERS\" \
             FOR EACH ROW BEGIN\nINSERT INTO LOG (ID) VALUES (NEW.ID);\nEND;"
        )
    );
}

#[gpui::test]
fn a_product_without_triggers_refuses_the_statement(cx: &mut TestAppContext) {
    for (name, dialect) in [
        ("t2054-create-trigger-h2", Dialect::H2),
        ("t2054-create-trigger-sqlserver", Dialect::SqlServer),
    ] {
        let window = open_window(cx, scratch(name));
        show(cx, window, dialect);
        let dialog = dialog_of(cx, window);
        retype(cx, window, "create-trigger-name", "TRG_OWNERS");
        retype(cx, window, "create-trigger-body", "body");
        draw(cx, window);
        assert!(
            dialog
                .read_with(cx, |dialog, _| dialog.sql_for_test())
                .is_none(),
            "{dialect:?} cannot create triggers with SQL"
        );
        assert!(on_screen(cx, window, "create-trigger-error"));
        press(cx, window, "escape");
        draw(cx, window);
        assert!(!is_open(cx, window));
    }
}
