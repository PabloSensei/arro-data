//! T-2016: the Modify Table dialog. The preview of the dialog is the draft the Execute
//! button would run: a new column, an index and a foreign key each reach the SQL Preview
//! as the statements of the product.
//!
//! `cargo test -p panels window_tests_data_modify`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, Dialect, DriverKind, ResultSet, Source, SourceId, Table, TableKind,
};
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_modify::ModifyTableDialog;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{bounds_of, draw, open_window, sample_project, wait_for_signal};
use crate::window_tests_database_sources::{on_screen, retype};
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

fn column(name: &str, type_name: &str, nullable: bool, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable,
        primary_key,
    }
}

/// `PUBLIC.CUSTOMERS` with a key and a name.
fn customers() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "CUSTOMERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", false, true),
            column("NAME", "VARCHAR(40)", false, false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// Opens the Database tool and the Modify Table dialog over it.
fn open(cx: &mut TestAppContext, name: &str) -> WindowHandle<Workspace> {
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
            vec![customers()],
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    window
        .update(cx, |workspace, window, cx| {
            ModifyTableDialog::show(
                SourceId::new(SOURCE),
                customers(),
                Dialect::H2,
                workspace,
                window,
                cx,
            )
        })
        .unwrap();
    draw(cx, window);
    window
}

/// The text the SQL Preview draws in the last frame.
fn preview(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> String {
    draw(cx, window);
    ui_kit::test_bounds()
        .into_iter()
        .find(|(name, _)| name == "modify-table-sql-text")
        .and_then(|(_, control)| control.label)
        .map(|label| label.to_string())
        .expect("the SQL Preview is drawn")
}

#[ui_kit::gpui::test]
fn a_new_column_reaches_the_preview(cx: &mut TestAppContext) {
    let window = open(cx, "database-modify-column");
    assert!(
        on_screen(cx, window, "modify-table"),
        "the dialog is on screen"
    );
    assert!(
        on_screen(cx, window, "modify-table-name"),
        "the header names the table"
    );

    click(cx, window, "modify-table-add-column");
    retype(cx, window, "modify-table-column-name", "phone");
    retype(cx, window, "modify-table-column-type", "VARCHAR(32)");
    click(cx, window, "modify-table-column-not-null");

    let sql = preview(cx, window);
    assert!(
        sql.contains(
            "ALTER TABLE \"PUBLIC\".\"CUSTOMERS\" ADD COLUMN \"phone\" VARCHAR(32) NOT NULL;"
        ),
        "{sql}"
    );

    let panel = cx.update(|cx| cx.global::<ActiveDatabase>().0.clone());
    click(cx, window, "modify-table-execute");
    let sent = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert!(
        sent.iter()
            .any(|(sql, _)| sql.contains("ADD COLUMN \"phone\" VARCHAR(32) NOT NULL")),
        "Execute sends the statements: {sent:?}"
    );
}

#[ui_kit::gpui::test]
fn a_unique_index_reaches_the_preview(cx: &mut TestAppContext) {
    let window = open(cx, "database-modify-index");
    click(cx, window, "modify-table-tab-indexes");
    draw(cx, window);
    click(cx, window, "modify-table-add-index");
    retype(cx, window, "modify-table-index-name", "UQ_CUSTOMERS_PHONE");
    retype(cx, window, "modify-table-index-columns", "PHONE");
    click(cx, window, "modify-table-index-unique");

    let sql = preview(cx, window);
    assert!(
        sql.contains(
            "CREATE UNIQUE INDEX \"UQ_CUSTOMERS_PHONE\" ON \"PUBLIC\".\"CUSTOMERS\" (\"PHONE\");"
        ),
        "{sql}"
    );
}

#[ui_kit::gpui::test]
fn a_foreign_key_with_on_delete_cascade_reaches_the_preview(cx: &mut TestAppContext) {
    let window = open(cx, "database-modify-fk");
    click(cx, window, "modify-table-tab-foreign-keys");
    draw(cx, window);
    click(cx, window, "modify-table-add-fk");
    retype(cx, window, "modify-table-fk-name", "FK_CUSTOMERS_OWNER");
    retype(cx, window, "modify-table-fk-columns", "ID");
    retype(cx, window, "modify-table-fk-target-table", "CUSTOMERS");
    retype(cx, window, "modify-table-fk-target-columns", "ID");
    click(cx, window, "modify-table-fk-on-delete-cascade");

    let sql = preview(cx, window);
    assert!(
        sql.contains(
            "FOREIGN KEY (\"ID\") REFERENCES \"PUBLIC\".\"CUSTOMERS\"(\"ID\") ON DELETE CASCADE"
        ),
        "{sql}"
    );
}

/// Clicks the middle of the element with a debug selector.
fn click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    crate::window_tests::click(cx, window, selector);
    draw(cx, window);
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
    let panel = cx.update(|cx| cx.global::<ActiveDatabase>().0.clone());
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            vec![customers()],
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

#[ui_kit::gpui::test]
fn modify_table_from_the_tree_menu_opens_the_dialog_of_that_table(cx: &mut TestAppContext) {
    let (window, _panel) = tree(cx, "database-modify-menu");

    right_click(cx, window, "database-table-CUSTOMERS");
    click_menu_path(cx, window, &["Modify Table…"]);
    draw(cx, window);

    assert!(
        on_screen(cx, window, "modify-table"),
        "Modify Table… opens the dialog"
    );
    let dialog = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ModifyTableDialog>().ok())
        .expect("the dialog is over the window");
    let table = dialog.read_with(cx, |dialog, _| dialog.table_for_test().clone());
    assert_eq!(table.schema, "PUBLIC");
    assert_eq!(
        table.name, "CUSTOMERS",
        "the dialog is for the table of the row"
    );
}

#[ui_kit::gpui::test]
fn new_table_from_the_schema_menu_opens_an_empty_create_dialog(cx: &mut TestAppContext) {
    let (window, _panel) = tree(cx, "database-new-table-menu");

    right_click(cx, window, "database-schema-PUBLIC");
    click_menu_path(cx, window, &["New Table…"]);
    draw(cx, window);

    assert!(
        on_screen(cx, window, "modify-table"),
        "New Table… opens the dialog of a new table"
    );
    let dialog = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ModifyTableDialog>().ok())
        .expect("the dialog is over the window");
    let table = dialog.read_with(cx, |dialog, _| dialog.table_for_test().clone());
    assert_eq!(table.schema, "PUBLIC");
    assert!(
        table.name.is_empty(),
        "a table that is built from nothing starts without a name"
    );
}
