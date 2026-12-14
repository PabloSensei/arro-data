//! T-2028: the Database tree menu opens the Import Data dialog, the ER diagram and the
//! Schema Compare dialog, and the data grid clones a row with Ctrl+D and filters the page
//! by the value of a cell.
//!
//! No database is reached: the table of the tree comes from the scripted connection, and
//! the Import Data dialog is opened without a file.
//!
//! `cargo test -p panels window_tests_data_batch9`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{ResultSet, RowKind, SourceId, Value};
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_compare::SchemaCompareDialog;
use crate::database_diagram::DatabaseDiagramView;
use crate::database_import::ImportDataDialog;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    bounds_of, click, draw, open_window, press, sample_project, wait_for_signal,
};
use crate::window_tests_database_data::{
    count, data_tab, owners, page, source, table, wait_for_rows,
};
use crate::window_tests_menus::{click_menu_path, click_menu_row};

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool with one scripted source and opens the source in the tree.
fn tree(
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
            vec![table()],
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    wait_for_signal(cx, "the table of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            !panel.tables(&SourceId::new("owners")).is_empty()
        })
    });
    draw(cx, window);
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    (window, panel)
}

/// The right button, as the menu of a row of the tree opens on it.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

fn overlay_is<T: 'static>(cx: &TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .is_some_and(|view| view.downcast::<T>().is_ok())
}

#[ui_kit::gpui::test]
fn the_table_menu_opens_import_a_diagram_and_the_compare(cx: &mut TestAppContext) {
    let (window, _panel) = tree(cx, "database-data-batch9-menu");

    right_click(cx, window, "database-table-OWNERS");
    click_menu_row(cx, window, "Import Data from File…");
    draw(cx, window);
    assert!(
        overlay_is::<ImportDataDialog>(cx, window),
        "Import Data from File… opens the import dialog"
    );
    press(cx, window, "escape");
    draw(cx, window);

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(cx, window, &["Diagrams", "Show Table Diagram (Related)"]);
    draw(cx, window);
    let diagram = window
        .read_with(cx, |workspace, _| workspace.active_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DatabaseDiagramView>().ok())
        .expect("the diagram opens in a tab");
    assert!(
        diagram
            .read_with(cx, |diagram, _| diagram.node_names())
            .iter()
            .any(|name| name == "OWNERS"),
        "the diagram has the card of the table"
    );

    right_click(cx, window, "database-table-OWNERS");
    click_menu_row(cx, window, "Compare Structure…");
    draw(cx, window);
    assert!(
        overlay_is::<SchemaCompareDialog>(cx, window),
        "Compare Structure… opens the compare dialog"
    );
    let compare = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<SchemaCompareDialog>().ok())
        .expect("the overlay is the compare dialog");
    assert!(
        compare
            .read_with(cx, |dialog, _| dialog.entries_for_test())
            .iter()
            .any(|(title, _)| title.ends_with("OWNERS")),
        "the compare has the loaded table"
    );
    assert!(
        compare
            .read_with(cx, |dialog, _| dialog.script_for_test())
            .is_empty(),
        "one side compared with itself needs no migration"
    );
}

#[ui_kit::gpui::test]
fn ctrl_d_clones_the_row_and_filter_by_value_reads_the_page(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-batch9-clone",
        table(),
        vec![page(owners()), count(2), page(owners()), count(2)],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    click(cx, window, "database-data-cell-0-1");
    draw(cx, window);
    press(cx, window, "ctrl-d");
    draw(cx, window);

    assert_eq!(
        view.read_with(cx, |view, _| view.model_for_test().row_count()),
        3,
        "Ctrl+D adds a copy of the row"
    );
    let (kind, key, name, age) = view.read_with(cx, |view, _| {
        let row = view
            .model_for_test()
            .row(1)
            .expect("the copy is below the row");
        (
            row.kind(),
            row.cell(0).cloned(),
            row.cell(1).cloned(),
            row.cell(2).cloned(),
        )
    });
    assert_eq!(kind, RowKind::New, "the copy is a new row");
    assert_eq!(key, None, "the primary key stays for the database");
    assert_eq!(name, Some(Value::Text("Ann".into())));
    assert_eq!(age, Some(Value::Integer(30)));

    // Revert the copy, then filter the page by the value of a cell.
    click(cx, window, "database-data-revert");
    draw(cx, window);
    right_click(cx, window, "database-data-cell-0-1");
    click_menu_row(cx, window, "Filter by Value");
    draw(cx, window);

    assert_eq!(
        view.read_with(cx, |view, _| view.filter_for_test()),
        "\"NAME\" = 'Ann'",
        "Filter by Value fills the WHERE field with the cell"
    );
    wait_for_signal(cx, "the filtered page of the table", |cx| {
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .iter()
            .any(|(sql, _)| {
                sql == "SELECT * FROM \"PUBLIC\".\"OWNERS\" WHERE (\"NAME\" = 'Ann') LIMIT 500 OFFSET 0"
            })
    });
}
