//! T-2105: pasting text of the clipboard into the data grid as a block of cells. TSV rows
//! and columns go into the grid from the selected cell, a table without a key or a read-only
//! table keeps its rows, a bad value rolls the whole block back, and the cell menu pastes.
//!
//! `cargo test -p panels window_tests_data_paste`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Column, ColumnKind, ResultSet, RowKind, Table, TableKind, Value};
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::database_data::DatabaseDataView;
use crate::database_panel::{ScriptedCommand, ScriptedReply};
use crate::window_tests::{bounds_of, click, draw, press, wait_for_signal};
use crate::window_tests_database_data::{
    count, data_tab, owners, page, table, update, wait_for_rows,
};
use crate::window_tests_menus::click_menu_row;

fn clipboard(cx: &mut TestAppContext, text: &str) {
    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(text.to_owned())));
}

fn cell(
    cx: &TestAppContext,
    view: &gpui::Entity<DatabaseDataView>,
    row: usize,
    column: usize,
) -> Option<Value> {
    view.read_with(cx, |view, _| {
        view.model_for_test()
            .row(row)
            .and_then(|found| found.cell(column).cloned())
    })
}

fn cell_text(
    cx: &TestAppContext,
    view: &gpui::Entity<DatabaseDataView>,
    row: usize,
    column: usize,
) -> Option<String> {
    cell(cx, view, row, column).map(|value| value.text())
}

fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

fn menu_paste_enabled(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Option<bool> {
    window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().and_then(|entries| {
                entries
                    .iter()
                    .find(|entry| entry.label == "Paste")
                    .map(|entry| entry.is_enabled())
            })
        })
        .ok()
        .flatten()
}

fn keyless_table() -> Table {
    let mut table = table();
    table.columns[0].primary_key = false;
    table
}

fn text_table() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "TEXTS".into(),
        kind: TableKind::Table,
        columns: vec![
            Column {
                name: "A".into(),
                type_name: "VARCHAR".into(),
                kind: ColumnKind::Text,
                nullable: false,
                primary_key: true,
            },
            Column {
                name: "B".into(),
                type_name: "VARCHAR".into(),
                kind: ColumnKind::Text,
                nullable: true,
                primary_key: false,
            },
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn page_of(table: &Table, rows: Vec<Vec<Value>>) -> ScriptedReply {
    ScriptedReply {
        result: ResultSet {
            columns: table.columns.clone(),
            rows,
            update_count: None,
            truncated: false,
        },
        error: None,
    }
}

#[gpui::test]
fn ctrl_v_pastes_a_block_and_submit_writes_the_updates(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-block",
        table(),
        vec![
            page(owners()),
            count(2),
            update(),
            update(),
            page(owners()),
            count(2),
        ],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    click(cx, window, "database-data-cell-0-0");
    clipboard(cx, "10\tAnna\n20\tBob\n");
    press(cx, window, "ctrl-v");

    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(10)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Anna"));
    assert_eq!(cell(cx, &view, 1, 0), Some(Value::Integer(20)));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("Bob"));
    assert!(view.read_with(cx, |view, _| view.model_for_test().is_dirty()));
    assert_eq!(
        view.read_with(cx, |view, _| view.status_for_test()),
        Some("Pasted 2 row(s) × 2 column(s); Submit saves them.".to_owned())
    );
    assert_eq!(view.read_with(cx, |view, _| view.error_for_test()), None);
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_for_test()),
        Some((1, 1)),
        "the selection covers the pasted block"
    );

    press(cx, window, "ctrl-enter");
    wait_for_signal(cx, "the commit of the pasted rows", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .scripted_commands_for_test()
                .iter()
                .any(|command| matches!(command, ScriptedCommand::Commit))
        })
    });
    let commands = panel.read_with(cx, |panel, _| panel.scripted_commands_for_test());
    let updates: Vec<String> = commands
        .iter()
        .filter_map(|command| match command {
            ScriptedCommand::Query { sql, .. } if sql.starts_with("UPDATE") => Some(sql.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(updates.len(), 2, "{updates:?}");
    assert_eq!(
        updates[0],
        "UPDATE \"PUBLIC\".\"OWNERS\" SET \"ID\" = 10, \"NAME\" = 'Anna' WHERE \"ID\" = 1"
    );
    assert_eq!(
        updates[1],
        "UPDATE \"PUBLIC\".\"OWNERS\" SET \"ID\" = 20 WHERE \"ID\" = 2"
    );
}

#[gpui::test]
fn ctrl_v_below_the_page_adds_a_new_row(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-new-row",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    click(cx, window, "database-data-cell-0-0");
    clipboard(cx, "10\tAnn\t31\n20\tBob\t41\n30\tCara\t51\n");
    press(cx, window, "ctrl-v");

    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        3
    );
    assert_eq!(
        view.read_with(cx, |view, _| view
            .model_for_test()
            .row(2)
            .map(|row| row.kind())),
        Some(RowKind::New)
    );
    assert_eq!(cell(cx, &view, 2, 0), Some(Value::Integer(30)));
    assert_eq!(cell_text(cx, &view, 2, 1).as_deref(), Some("Cara"));
    assert_eq!(cell(cx, &view, 2, 2), Some(Value::Integer(51)));
}

#[gpui::test]
fn ctrl_v_on_an_added_row_fills_the_cells_it_covers(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-added",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    press(cx, window, "alt-insert");
    clipboard(cx, "30\tCara");
    press(cx, window, "ctrl-v");

    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        3
    );
    assert_eq!(cell(cx, &view, 2, 0), Some(Value::Integer(30)));
    assert_eq!(cell_text(cx, &view, 2, 1).as_deref(), Some("Cara"));
    assert_eq!(
        cell(cx, &view, 2, 2),
        None,
        "a cell outside the block stays unset"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.status_for_test()),
        Some("Pasted 1 row(s) × 2 column(s); Submit saves them.".to_owned())
    );
}

#[gpui::test]
fn paste_is_refused_on_a_read_only_view(cx: &mut TestAppContext) {
    let view_table = Table {
        kind: TableKind::View,
        ..table()
    };
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-view",
        view_table.clone(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &view_table, 2);
    draw(cx, window);

    click(cx, window, "database-data-cell-0-0");
    clipboard(cx, "10\tAnna\n20\tBob\n");
    press(cx, window, "ctrl-v");

    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(1)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert_eq!(cell(cx, &view, 1, 0), Some(Value::Integer(2)));
    assert!(!view.read_with(cx, |view, _| view.model_for_test().is_dirty()));
    assert_eq!(
        view.read_with(cx, |view, _| view.status_for_test()),
        view.read_with(cx, |view, _| view.read_only_reason())
    );
}

#[gpui::test]
fn paste_refuses_existing_rows_without_a_key_but_fills_a_new_row(cx: &mut TestAppContext) {
    let keyless = keyless_table();
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-nokey",
        keyless.clone(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &keyless, 2);
    draw(cx, window);

    click(cx, window, "database-data-cell-0-0");
    clipboard(cx, "10\tAnna\n20\tBob\n");
    press(cx, window, "ctrl-v");

    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(1)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
    assert_eq!(cell(cx, &view, 1, 0), Some(Value::Integer(2)));
    assert!(!view.read_with(cx, |view, _| view.model_for_test().is_dirty()));
    assert_eq!(
        view.read_with(cx, |view, _| view.status_for_test()),
        Some("The table has no key, so a row cannot be told apart".to_owned())
    );

    press(cx, window, "alt-insert");
    clipboard(cx, "30\tCara");
    press(cx, window, "ctrl-v");
    assert_eq!(cell(cx, &view, 2, 0), Some(Value::Integer(30)));
    assert_eq!(cell_text(cx, &view, 2, 1).as_deref(), Some("Cara"));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Ann"));
}

#[gpui::test]
fn a_bad_value_rolls_the_whole_paste_back(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-bad-value",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    click(cx, window, "database-data-cell-0-0");
    clipboard(cx, "10\tAnna\nabc\tBob\n");
    press(cx, window, "ctrl-v");

    for (row, column, expected) in [
        (0, 0, Some(Value::Integer(1))),
        (0, 1, Some(Value::Text("Ann".into()))),
        (1, 0, Some(Value::Integer(2))),
        (1, 1, Some(Value::Text("Bob".into()))),
    ] {
        assert_eq!(cell(cx, &view, row, column), expected, "{row}:{column}");
    }
    assert!(!view.read_with(cx, |view, _| view.model_for_test().is_dirty()));
    let error = view
        .read_with(cx, |view, _| view.error_for_test())
        .expect("the bad value is named");
    assert!(error.contains("abc is not a whole number"), "{error}");

    click(cx, window, "database-data-cell-0-2");
    clipboard(cx, "1\t2");
    press(cx, window, "ctrl-v");
    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        2
    );
    let error = view
        .read_with(cx, |view, _| view.error_for_test())
        .expect("the block that does not fit is refused");
    assert!(error.contains("2 column(s)"), "{error}");
    assert!(!view.read_with(cx, |view, _| view.model_for_test().is_dirty()));

    click(cx, window, "database-data-cell-0-0");
    clipboard(cx, "\"open\tcell");
    press(cx, window, "ctrl-v");
    let error = view
        .read_with(cx, |view, _| view.error_for_test())
        .expect("the unclosed quote is refused");
    assert!(error.contains("quote"), "{error}");
    assert!(!view.read_with(cx, |view, _| view.model_for_test().is_dirty()));
}

#[gpui::test]
fn quoted_cells_paste_tabs_quotes_and_line_breaks(cx: &mut TestAppContext) {
    let texts = text_table();
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-quoted",
        texts.clone(),
        vec![
            page_of(
                &texts,
                vec![vec![Value::Text("a".into()), Value::Text("b".into())]],
            ),
            count(1),
        ],
    );
    let view = wait_for_rows(cx, &panel, &texts, 1);
    draw(cx, window);

    click(cx, window, "database-data-cell-0-0");
    clipboard(cx, "\"a\tb\"\t\"x\"\"y\"\n\"line1\nline2\"\t\"r1\r\nr2\"\n");
    press(cx, window, "ctrl-v");

    assert_eq!(cell_text(cx, &view, 0, 0).as_deref(), Some("a\tb"));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("x\"y"));
    assert_eq!(cell_text(cx, &view, 1, 0).as_deref(), Some("line1\nline2"));
    assert_eq!(cell_text(cx, &view, 1, 1).as_deref(), Some("r1\nr2"));
    assert_eq!(
        view.read_with(cx, |view, _| view
            .model_for_test()
            .row(1)
            .map(|row| row.kind())),
        Some(RowKind::New)
    );
}

#[gpui::test]
fn the_grid_menu_pastes_the_clipboard_text(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-menu",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    clipboard(cx, "10\tAnna");
    right_click(cx, window, "database-data-cell-0-0");
    assert_eq!(
        menu_paste_enabled(cx, window),
        Some(true),
        "the cell menu offers Paste with text on the clipboard"
    );
    click_menu_row(cx, window, "Paste");

    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(10)));
    assert_eq!(cell_text(cx, &view, 0, 1).as_deref(), Some("Anna"));
    assert!(view.read_with(cx, |view, _| view.model_for_test().is_dirty()));
}

#[gpui::test]
fn the_grid_menu_disables_paste_without_clipboard_text(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-paste-menu-empty",
        table(),
        vec![page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    clipboard(cx, "");
    right_click(cx, window, "database-data-cell-0-0");
    assert_eq!(
        menu_paste_enabled(cx, window),
        Some(false),
        "Paste is greyed out when the clipboard has no text"
    );
    assert_eq!(cell(cx, &view, 0, 0), Some(Value::Integer(1)));
    assert!(!view.read_with(cx, |view, _| view.model_for_test().is_dirty()));
}
