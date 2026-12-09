//! T-2011: the toolbar above a SQL console of Arro Data keeps the actions of DataGrip.
//! Format SQL formats the selection, or the whole console when nothing is selected, and
//! one Ctrl+Z takes the formatting back; Explain Plan stands beside Run and Stop.
//!
//! `cargo test -p panels window_tests_data_console`

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    buffer_of, click, draw, editor_of, open_path, open_window, press, sample_project,
};
use crate::window_tests_tooltips::assert_tooltip;

const SOURCE: &str = "owners";
/// The console as the user leaves it: one statement on one line, no selection.
const UNFORMATTED: &str = "select id,name from customers where id=1";
const FORMATTED: &str = "SELECT\n    id,\n    name\nFROM customers\nWHERE id = 1\n";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "Sample Shop".into(),
        kind: DriverKind::H2,
        url: "mem:sample-shop".into(),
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

fn tables() -> Vec<Table> {
    vec![Table {
        schema: "PUBLIC".into(),
        name: "CUSTOMERS".into(),
        kind: TableKind::Table,
        columns: vec![column("ID", "INTEGER"), column("NAME", "VARCHAR")],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }]
}

fn rows() -> ResultSet {
    ResultSet {
        columns: vec![column("ID", "INTEGER")],
        rows: vec![vec![Value::Integer(1)]],
        update_count: None,
        truncated: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the window, shows Database and hands the source a scripted connection.
fn source_shown(
    cx: &mut TestAppContext,
    name: &str,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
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
            tables(),
            rows(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    (window, panel)
}

fn console_of(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> std::path::PathBuf {
    panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console")
}

/// The console of the source, open as an editor tab with `text`.
fn console_open(
    cx: &mut TestAppContext,
    name: &str,
    text: &str,
) -> (
    WindowHandle<Workspace>,
    gpui::Entity<DatabasePanel>,
    gpui::Entity<editor_view::EditorView>,
) {
    let (window, panel) = source_shown(cx, name);
    let console = console_of(cx, &panel);
    fs::write(&console, text).unwrap();
    open_path(cx, window, &console);
    let view = editor_of(cx, window, &console);
    draw(cx, window);
    (window, panel, view)
}

/// Whether an element is drawn, for a test that does not need its place.
fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

#[ui_kit::gpui::test]
fn the_format_button_formats_the_console_and_undo_takes_it_back(cx: &mut TestAppContext) {
    let (window, _panel, view) = console_open(cx, "data-console-format", UNFORMATTED);

    click(cx, window, "console-format-sql");
    draw(cx, window);

    assert_eq!(
        buffer_of(cx, &view),
        FORMATTED,
        "Format SQL spreads the statement over the lines of the formatter"
    );

    press(cx, window, "ctrl-z");
    assert_eq!(
        buffer_of(cx, &view),
        UNFORMATTED,
        "one undo takes the formatting back"
    );
}

#[ui_kit::gpui::test]
fn the_console_toolbar_offers_format_and_explain(cx: &mut TestAppContext) {
    let (window, _panel, _view) =
        console_open(cx, "data-console-toolbar", "SELECT * FROM CUSTOMERS;\n");

    assert!(
        shown(cx, window, "console-format-sql"),
        "Format SQL stands in the toolbar of the console"
    );
    assert!(
        shown(cx, window, "console-explain"),
        "Explain Plan stands in the toolbar of the console beside Run"
    );

    assert_tooltip(
        cx,
        window,
        "console-format-sql",
        "Format SQL",
        Some("Ctrl+Alt+L"),
    );
    assert_tooltip(
        cx,
        window,
        "console-explain",
        "Explain Plan",
        Some("Alt+Shift+E"),
    );
}
