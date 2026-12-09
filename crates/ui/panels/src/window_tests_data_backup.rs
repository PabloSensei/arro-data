//! T-2013: the dump and restore dialogs of the Database tool. The command opens the
//! dialog on the mode it names, the Command Preview draws the command of a PostgreSQL
//! source without the password, and the suffix of a restore file chooses between `psql`
//! and `pg_restore`.
//!
//! No test starts a dump or a restore: the preview is built from the source and the
//! options alone, and the password lives in a stand-in store.
//!
//! `cargo test -p panels window_tests_data_backup`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;

use database::{PasswordStore, Secret, Source, SourceId, service_of};
use ui_kit::gpui;
use ui_kit::gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext,
    WindowHandle,
};
use workspace::Workspace;

use crate::database_backup::{BackupMode, DatabaseBackupDialog};
use crate::database_panel::ActivePasswords;
use crate::window_tests::{bounds_of, draw};
use crate::window_tests_database_sources::{StandIn, on_screen, open, retype};
use crate::window_tests_menus::click_menu_path;

/// The password of the source of these tests: it must never reach the preview.
const SECRET: &str = "hunter2";

fn source() -> Source {
    Source {
        id: SourceId::new("owners"),
        name: "Owners".into(),
        kind: database::DriverKind::PostgreSql,
        url: "jdbc:postgresql://db.local:5432/owners".into(),
        user: "app".into(),
        module: None,
        driver_jar: None,
    }
}

/// The second source of the tree: the menu must open the dialog on it, not on the first.
fn second_source() -> Source {
    Source {
        id: SourceId::new("reporting"),
        name: "Reporting".into(),
        kind: database::DriverKind::PostgreSql,
        url: "jdbc:postgresql://db.local:5432/reporting".into(),
        user: "app".into(),
        module: None,
        driver_jar: None,
    }
}

/// The store of passwords of the test: the source has one, and no test writes the store
/// of a user.
struct StoredPassword;

impl PasswordStore for StoredPassword {
    fn available(&self) -> Result<(), String> {
        Ok(())
    }

    fn store(&self, _service: &str, _account: &str, _password: &Secret) -> Result<(), String> {
        Ok(())
    }

    fn load(&self, service: &str, account: &str) -> Option<Secret> {
        (service == service_of(&SourceId::new("owners")) && account == "app")
            .then(|| Secret::new(SECRET))
    }

    fn delete(&self, _service: &str, _account: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The dialog over the window, when it is open.
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<DatabaseBackupDialog>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DatabaseBackupDialog>().ok())
}

fn run_command(cx: &mut TestAppContext, window: WindowHandle<Workspace>, id: &'static str) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.run_command(id, window, cx)
        })
        .unwrap();
    draw(cx, window);
}

/// The right button, as the menu of a row opens on it.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Right,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Right,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
    });
    cx.run_until_parked();
    draw(cx, window);
}

/// The text the Command Preview draws in the last frame.
fn drawn_preview(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> String {
    draw(cx, window);
    ui_kit::test_bounds()
        .into_iter()
        .find(|(name, _)| name == "database-backup-preview-text")
        .and_then(|(_, control)| control.label)
        .map(|label| label.to_string())
        .expect("the Command Preview is drawn")
}

#[ui_kit::gpui::test]
fn database_dump_opens_the_dialog_and_previews_the_command_without_the_password(
    cx: &mut TestAppContext,
) {
    let (window, panel) = open(
        cx,
        "database-backup-dump",
        StandIn::support("database-backup-dump"),
        Vec::new(),
    );
    cx.update(|cx| cx.set_global(ActivePasswords(Arc::new(StoredPassword))));
    panel.update(cx, |panel, cx| panel.sources_for_test(vec![source()], cx));
    draw(cx, window);

    run_command(cx, window, "database.dump");

    assert!(
        on_screen(cx, window, "database-backup-title"),
        "the command opens the dialog"
    );
    assert!(
        on_screen(cx, window, "database-backup-preview"),
        "the dialog shows the Command Preview"
    );
    let dialog = dialog_of(cx, window).expect("the dump dialog is open");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.mode_for_test()),
        BackupMode::Dump
    );
    let preview = drawn_preview(cx, window);
    assert!(preview.contains("pg_dump"), "{preview}");
    assert!(preview.contains("--dbname=owners"), "{preview}");
    assert!(preview.contains("--format=plain"), "{preview}");
    assert!(
        !preview.contains(SECRET),
        "the password never reaches the preview: {preview}"
    );
    assert!(
        !preview.contains("PGPASSWORD"),
        "the environment of the tool is not a part of the preview: {preview}"
    );
}

#[ui_kit::gpui::test]
fn database_restore_switches_between_psql_and_pg_restore_by_the_file(cx: &mut TestAppContext) {
    let (window, panel) = open(
        cx,
        "database-backup-restore",
        StandIn::support("database-backup-restore"),
        Vec::new(),
    );
    cx.update(|cx| cx.set_global(ActivePasswords(Arc::new(StoredPassword))));
    panel.update(cx, |panel, cx| panel.sources_for_test(vec![source()], cx));
    draw(cx, window);

    run_command(cx, window, "database.restore");

    let dialog = dialog_of(cx, window).expect("the restore dialog is open");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.mode_for_test()),
        BackupMode::Restore
    );

    retype(cx, window, "database-backup-file", "C:/backups/owners.sql");
    let tool = dialog.read_with(cx, |dialog, _| dialog.tool_for_test());
    assert!(
        tool.to_ascii_lowercase().contains("psql"),
        "a plain .sql file goes to psql, not {tool}"
    );
    let preview = dialog.read_with(cx, |dialog, _| dialog.preview_for_test());
    assert!(
        preview.contains("--file=C:/backups/owners.sql"),
        "{preview}"
    );
    assert!(!preview.contains(SECRET), "{preview}");

    retype(cx, window, "database-backup-file", "C:/backups/owners.dump");
    let tool = dialog.read_with(cx, |dialog, _| dialog.tool_for_test());
    assert!(
        tool.to_ascii_lowercase().contains("pg_restore"),
        "an archive goes to pg_restore, not {tool}"
    );
    let preview = dialog.read_with(cx, |dialog, _| dialog.preview_for_test());
    assert!(preview.contains("C:/backups/owners.dump"), "{preview}");
    assert!(!preview.contains("--file="), "{preview}");
}

#[ui_kit::gpui::test]
fn the_menu_of_a_source_opens_the_dump_on_that_source(cx: &mut TestAppContext) {
    let (window, panel) = open(
        cx,
        "database-backup-source-menu",
        StandIn::support("database-backup-source-menu"),
        Vec::new(),
    );
    cx.update(|cx| cx.set_global(ActivePasswords(Arc::new(StoredPassword))));
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(vec![source(), second_source()], cx);
    });
    draw(cx, window);

    right_click(cx, window, "database-source-reporting");
    click_menu_path(cx, window, &["Import/Export", "Dump / Backup Database…"]);
    draw(cx, window);

    let dialog = dialog_of(cx, window).expect("the menu opens the dump dialog");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.mode_for_test()),
        BackupMode::Dump
    );
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.selected_source_for_test()),
        Some(SourceId::new("reporting")),
        "the dialog opens on the source of the menu, not on the first of the list"
    );
}
