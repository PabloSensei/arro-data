//! T-2057: `Go to Object` opens the table or view named at the caret of a SQL console or a
//! `.sql` script, documents the column it names, and warns when the loaded tree holds no
//! such object.
//!
//! `cargo test -p panels window_tests_data_caret_object`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind};
use editor_view::EditorView;
use ui_kit::NotificationLevel;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{click, draw, editor_of, open_path, open_window, sample_project};

const SOURCE: &str = "owners";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind: DriverKind::H2,
        url: "mem:petclinic".into(),
        user: "sa".into(),
        module: None,
        driver_jar: None,
    }
}

fn column(name: &str, type_name: &str) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable: true,
        primary_key: false,
    }
}

fn owners() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![column("ID", "INTEGER"), column("NAME", "VARCHAR")],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool with one scripted source and its table, opens the console with
/// `text` and puts the caret on `name`.
fn console_at(
    cx: &mut TestAppContext,
    name: &str,
    text: &str,
    target: &str,
) -> (
    WindowHandle<Workspace>,
    gpui::Entity<DatabasePanel>,
    PathBuf,
    gpui::Entity<EditorView>,
) {
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            vec![owners()],
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    fs::write(&console, text).unwrap();
    open_path(cx, window, &console);
    let view = editor_of(cx, window, &console);
    let column = text.find(target).expect("the target in the text");
    view.update(cx, |view, cx| view.restore_caret(0, column, cx));
    draw(cx, window);
    (window, panel, console, view)
}

#[ui_kit::gpui::test]
fn the_console_button_opens_the_table_named_at_the_caret(cx: &mut TestAppContext) {
    let (window, panel, _console, _view) = console_at(
        cx,
        "data-caret-object-table",
        "SELECT * FROM OWNERS;",
        "OWNERS",
    );
    click(cx, window, "database-console-open-object");
    draw(cx, window);
    cx.run_until_parked();

    let opened = cx.read(|app| {
        panel
            .read(app)
            .data_view_for_test(&SourceId::new(SOURCE), &owners(), app)
    });
    assert!(
        opened.is_some(),
        "the data tab of OWNERS opens from the console row"
    );
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert!(
        queries
            .iter()
            .any(|(sql, _)| sql.contains("\"PUBLIC\".\"OWNERS\"")),
        "the data tab reads OWNERS: {queries:?}"
    );
}

#[ui_kit::gpui::test]
fn an_unknown_name_warns_and_the_panel_keeps_running(cx: &mut TestAppContext) {
    let (window, panel, _console, _view) = console_at(
        cx,
        "data-caret-object-missing",
        "SELECT * FROM MISSING;",
        "MISSING",
    );
    click(cx, window, "database-console-open-object");
    draw(cx, window);
    cx.run_until_parked();

    let level = window
        .read_with(cx, |workspace, _| workspace.last_notification_level())
        .unwrap();
    assert_eq!(
        level,
        Some(NotificationLevel::Warning),
        "the missing object is reported as a warning"
    );
    let (title, text) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .expect("the warning is shown");
    assert_eq!(title.to_string(), "Go to Object");
    assert!(
        text.contains("MISSING"),
        "the warning names the identifier: {text}"
    );
    assert!(
        cx.read(|app| panel
            .read(app)
            .data_view_for_test(&SourceId::new(SOURCE), &owners(), app))
            .is_none(),
        "no data tab opens for a missing object"
    );

    // The window still draws and answers its buttons after the warning.
    draw(cx, window);
    click(cx, window, "database-console-execute");
    draw(cx, window);
}
