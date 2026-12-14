//! T-2066: hiding and showing the columns of a console result. A column hidden from its
//! header menu is not drawn, the selected cell moves off a hidden column, Copy Column Name
//! puts the name on the clipboard, and Show All Columns brings every column back.
//!
//! No database is reached: the source answers through the scripted connection of the window
//! tests.
//!
//! `cargo test -p panels window_tests_data_result_columns`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    bounds_of, click, draw, open_path, open_window, sample_project, wait_for_signal,
};
use crate::window_tests_database_sources::on_screen;
use crate::window_tests_menus::click_menu_path;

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

fn column(name: &str, type_name: &str, kind: ColumnKind, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind,
        nullable: !primary_key,
        primary_key,
    }
}

fn tables() -> Vec<Table> {
    vec![Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", ColumnKind::Integer, true),
            column("NAME", "VARCHAR", ColumnKind::Text, false),
            column("AGE", "INTEGER", ColumnKind::Integer, false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }]
}

fn result() -> ResultSet {
    ResultSet {
        columns: vec![
            column("ID", "INTEGER", ColumnKind::Integer, true),
            column("NAME", "VARCHAR", ColumnKind::Text, false),
            column("AGE", "INTEGER", ColumnKind::Integer, false),
        ],
        rows: vec![
            vec![
                Value::Integer(1),
                Value::Text("Ann".into()),
                Value::Integer(30),
            ],
            vec![
                Value::Integer(2),
                Value::Text("Bob".into()),
                Value::Integer(40),
            ],
        ],
        update_count: None,
        truncated: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the window, shows Database, gives its source a scripted connection and runs a
/// console statement whose answer is the result of three columns and two rows.
fn result_grid(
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
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    wait_for_signal(cx, "the table of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            !panel.tables(&SourceId::new(SOURCE)).is_empty()
        })
    });
    draw(cx, window);
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    fs::write(&console, "SELECT id, name, age FROM owners;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
    panel.update(cx, |panel, _| {
        panel.scripted_console_replies_for_test(vec![result()]);
    });
    draw(cx, window);
    click(cx, window, "database-sql-execute");
    wait_for_signal(cx, "the result of the console", |cx| {
        panel.read_with(cx, |panel, _| !panel.results_for_test().is_empty())
    });
    draw(cx, window);
    (window, panel)
}

/// The right button, as the menu of a header opens on it.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[ui_kit::gpui::test]
fn a_result_column_hidden_from_its_header_is_not_drawn_until_show_all(cx: &mut TestAppContext) {
    let (window, panel) = result_grid(cx, "database-result-columns-hide");
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.visible_result_columns_for_test()),
        vec![0, 1, 2],
        "the result draws every column"
    );
    assert!(on_screen(cx, window, "database-cell-0-1"));

    panel.update(cx, |panel, _| panel.select_cell_for_test(0, 1));
    right_click(cx, window, "database-result-head-1");
    click_menu_path(cx, window, &["Hide Column"]);
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.visible_result_columns_for_test()),
        vec![0, 2],
        "the middle column is hidden"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.selected_cell_for_test()),
        Some((0, 2)),
        "the selected cell moves off the hidden column"
    );
    assert!(
        !on_screen(cx, window, "database-cell-0-1"),
        "the hidden column has no cell on screen"
    );
    assert!(
        !on_screen(cx, window, "database-result-head-1"),
        "the hidden column has no header on screen"
    );
    assert!(on_screen(cx, window, "database-cell-0-0"));
    assert!(on_screen(cx, window, "database-cell-0-2"));
    assert!(on_screen(cx, window, "database-result-head-0"));
    assert!(on_screen(cx, window, "database-result-head-2"));

    // Hiding one more column leaves one on the grid; the last visible column cannot be
    // hidden, so its menu offers Show All Columns alone.
    right_click(cx, window, "database-result-head-2");
    click_menu_path(cx, window, &["Hide Column"]);
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.visible_result_columns_for_test()),
        vec![0],
        "one column stays on the grid"
    );
    right_click(cx, window, "database-result-head-0");
    click_menu_path(cx, window, &["Show All Columns"]);
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.visible_result_columns_for_test()),
        vec![0, 1, 2],
        "Show All Columns brings every column back"
    );
    assert!(on_screen(cx, window, "database-cell-0-1"));
}

#[ui_kit::gpui::test]
fn copying_a_result_column_name_puts_its_name_on_the_clipboard(cx: &mut TestAppContext) {
    let (window, _panel) = result_grid(cx, "database-result-columns-copy");
    cx.update(|cx| {
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(String::new()));
    });
    right_click(cx, window, "database-result-head-1");
    click_menu_path(cx, window, &["Copy Column Name"]);
    draw(cx, window);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("NAME"),
        "Copy Column Name puts the name of the column on the clipboard"
    );
}
