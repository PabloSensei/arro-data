//! Batch 13: `Go to Referenced Row` of the data grid. A cell of a foreign key column opens
//! the row of the table the key names, with the condition of the key in the filter field, as
//! DataGrip does.
//!
//! `cargo test -p panels window_tests_data_fk`
//!
//! The connection is scripted: the row of the referenced table is never read, only the tab
//! and its filter are checked.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, ForeignKey, ResultSet, SourceId, Table, TableKind, Value};
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel, ScriptedReply};
use crate::database_referencing::ReferencingRowsModal;
use crate::window_tests::{bounds_of, draw, open_window, press, sample_project, wait_for_signal};
use crate::window_tests_database_data::{count, owners, page, source, table, wait_for_rows};
use crate::window_tests_menus::click_menu_path;

/// The table the foreign key of `OWNERS.AGE` names.
fn target() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "AGES".into(),
        kind: TableKind::Table,
        columns: vec![Column {
            name: "ID".into(),
            type_name: "INTEGER".into(),
            kind: ColumnKind::Integer,
            nullable: false,
            primary_key: true,
        }],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// `OWNERS` with a foreign key from its `AGE` column to `AGES.ID`.
fn owners_with_key() -> Table {
    Table {
        foreign_keys: vec![ForeignKey {
            name: "FK_OWNERS_AGE".into(),
            columns: vec!["AGE".into()],
            referenced_table: "AGES".into(),
            referenced_columns: vec!["ID".into()],
        }],
        ..table()
    }
}

/// The right button over a cell of the grid, as the menu of the cell opens.
fn right_click_cell(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// Opens the rows of `OWNERS` with the scripted connection of the data tab, with both tables
/// in the schema of the source.
fn open_owners(
    cx: &mut TestAppContext,
    name: &str,
    source_table: Table,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = cx.update(|cx| cx.global::<ActiveDatabase>().0.clone());
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            vec![source_table.clone(), target()],
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
        panel.scripted_replies_for_test(vec![page(owners()), count(2)]);
    });
    let opened = source_table.clone();
    let source = SourceId::new("owners");
    crate::window_tests::with_window(cx, window, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_data(source.clone(), opened.clone(), window, cx)
        });
    });
    draw(cx, window);
    (window, panel)
}

#[ui_kit::gpui::test]
fn go_to_referenced_row_opens_the_table_of_the_key_with_its_condition(cx: &mut TestAppContext) {
    let owners = owners_with_key();
    let (window, panel) = open_owners(cx, "database-fk-navigation", owners.clone());
    let _view = wait_for_rows(cx, &panel, &owners, 2);

    // The third column of the first row holds 30, the value of `OWNERS.AGE`.
    right_click_cell(cx, window, "database-data-cell-0-2");
    click_menu_path(cx, window, &["Go to Referenced Row"]);
    draw(cx, window);

    let referenced = target();
    wait_for_signal(cx, "the tab of the referenced table", |cx| {
        cx.read(|app| {
            panel
                .read(app)
                .data_view_for_test(&SourceId::new("owners"), &referenced, app)
                .is_some_and(|view| view.read(app).filter_for_test() == "\"ID\" = 30")
        })
    });
}

/// A table a foreign key of `CITIES.ID` points from.
fn city_referrer(name: &str) -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: name.into(),
        kind: TableKind::Table,
        columns: vec![Column {
            name: "CITY_ID".into(),
            type_name: "INTEGER".into(),
            kind: ColumnKind::Integer,
            nullable: true,
            primary_key: false,
        }],
        indexes: Vec::new(),
        foreign_keys: vec![ForeignKey {
            name: format!("FK_{name}_CITY"),
            columns: vec!["CITY_ID".into()],
            referenced_table: "CITIES".into(),
            referenced_columns: vec!["ID".into()],
        }],
        partial: false,
    }
}

fn cities_page() -> ScriptedReply {
    ScriptedReply {
        result: ResultSet {
            columns: target().columns,
            rows: vec![vec![Value::Integer(7)]],
            update_count: None,
            truncated: false,
        },
        error: None,
    }
}

#[ui_kit::gpui::test]
fn find_referencing_rows_lists_the_tables_that_point_at_the_cell(cx: &mut TestAppContext) {
    let root = sample_project("database-referencing-rows");
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = cx.update(|cx| cx.global::<ActiveDatabase>().0.clone());
    let mut cities = target();
    cities.name = "CITIES".into();
    let tables = vec![
        cities.clone(),
        city_referrer("OWNERS"),
        city_referrer("VETS"),
    ];
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            tables,
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
        panel.scripted_replies_for_test(vec![cities_page(), count(1)]);
    });
    crate::window_tests::with_window(cx, window, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_data(SourceId::new("owners"), cities.clone(), window, cx)
        });
    });
    draw(cx, window);
    let _view = wait_for_rows(cx, &panel, &cities, 1);

    right_click_cell(cx, window, "database-data-cell-0-0");
    click_menu_path(cx, window, &["Find Referencing Rows"]);
    draw(cx, window);
    let dialog = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ReferencingRowsModal>().ok())
        .expect("the Referencing Rows window is open");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.candidates_count_for_test()),
        2,
        "OWNERS and VETS both reference CITIES.ID"
    );
    press(cx, window, "escape");
    draw(cx, window);
}
