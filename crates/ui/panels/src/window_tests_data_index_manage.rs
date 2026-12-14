//! T-2067: the Rename Index and Drop Index windows of the Database tool and the menu of an
//! index row. The preview builds the statement of the product, SQLite refuses the rename,
//! Escape closes the window, and the Database window runs the statement against the
//! database of the table.
//!
//! `cargo test -p panels window_tests_data_index_manage`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, Dialect, DriverKind, Index, ResultSet, Source, SourceId, Table, TableKind,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_index_manage::{DropIndexModal, RenameIndexModal};
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_quick_doc::QuickDocModal;
use crate::window_tests::{
    click, draw, open_window, press, sample_project, scratch, wait_for_signal,
};
use crate::window_tests_database_sources::retype;
use crate::window_tests_menus::click_menu_row;

const SOURCE: &str = "owners";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind: DriverKind::PostgreSql,
        url: "jdbc:postgresql://db.local:5432/owners".into(),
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

fn index() -> Index {
    Index {
        name: "IX_OWNERS_NAME".into(),
        unique: false,
        columns: vec!["NAME".into()],
    }
}

/// `PUBLIC.OWNERS` with a key, a name and one index.
fn owners() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", false, true),
            column("NAME", "VARCHAR(40)", false, false),
        ],
        indexes: vec![index()],
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

fn rename_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<RenameIndexModal>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<RenameIndexModal>().ok())
}

fn drop_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<DropIndexModal>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DropIndexModal>().ok())
}

fn show_rename(cx: &mut TestAppContext, window: WindowHandle<Workspace>, dialect: Dialect) {
    window
        .update(cx, |workspace, window, cx| {
            RenameIndexModal::show(
                SourceId::new(SOURCE),
                None,
                owners(),
                index(),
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

fn show_drop(cx: &mut TestAppContext, window: WindowHandle<Workspace>, dialect: Dialect) {
    window
        .update(cx, |workspace, window, cx| {
            DropIndexModal::show(
                SourceId::new(SOURCE),
                None,
                owners(),
                index(),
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

/// Opens the Database tool with one scripted source and the table with its index.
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
            vec![owners()],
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

#[gpui::test]
fn the_rename_preview_follows_the_product_and_escape_closes(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2067-rename-index"));
    show_rename(cx, window, Dialect::PostgreSql);
    let dialog = rename_of(cx, window).expect("the Rename Index window is open");
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("ALTER INDEX \"PUBLIC\".\"IX_OWNERS_NAME\" RENAME TO \"IX_OWNERS_NAME\";")
    );

    retype(cx, window, "rename-index-name", "IX_OWNERS_FULL_NAME");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "ALTER INDEX \"PUBLIC\".\"IX_OWNERS_NAME\" RENAME TO \
             \"IX_OWNERS_FULL_NAME\";"
        )
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        rename_of(cx, window).is_none(),
        "Escape closes the Rename Index window"
    );

    show_rename(cx, window, Dialect::MySql);
    let dialog = rename_of(cx, window).expect("the Rename Index window is open");
    retype(cx, window, "rename-index-name", "IX_OWNERS_FULL_NAME");
    draw(cx, window);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some(
            "ALTER TABLE `PUBLIC`.`OWNERS` RENAME INDEX `IX_OWNERS_NAME` TO \
             `IX_OWNERS_FULL_NAME`;"
        )
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(rename_of(cx, window).is_none());
}

#[gpui::test]
fn sqlite_refuses_the_rename_and_the_drop_preview_names_the_product(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2067-index-preview"));
    show_rename(cx, window, Dialect::Sqlite);
    let dialog = rename_of(cx, window).expect("the Rename Index window is open");
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .is_none(),
        "SQLite refuses the rename of an index"
    );
    press(cx, window, "escape");
    draw(cx, window);

    show_drop(cx, window, Dialect::PostgreSql);
    let dialog = drop_of(cx, window).expect("the Drop Index window is open");
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("DROP INDEX \"PUBLIC\".\"IX_OWNERS_NAME\";")
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        drop_of(cx, window).is_none(),
        "Escape closes the Drop Index window"
    );

    show_drop(cx, window, Dialect::MySql);
    let dialog = drop_of(cx, window).expect("the Drop Index window is open");
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("DROP INDEX `IX_OWNERS_NAME` ON `PUBLIC`.`OWNERS`;")
    );
    press(cx, window, "escape");
    draw(cx, window);

    show_drop(cx, window, Dialect::Sqlite);
    let dialog = drop_of(cx, window).expect("the Drop Index window is open");
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("DROP INDEX \"PUBLIC\".\"IX_OWNERS_NAME\";")
    );
}

#[gpui::test]
fn the_panel_runs_the_index_statements_against_the_table_database(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "t2067-run-index-statement");
    panel.update(cx, |panel, cx| {
        panel.run_index_statement(
            SourceId::new(SOURCE),
            Some("rcc".into()),
            "ALTER INDEX \"PUBLIC\".\"IX_OWNERS_NAME\" RENAME TO \"IX_OWNERS_FULL_NAME\";".into(),
            cx,
        );
    });
    wait_for_signal(cx, "the ALTER INDEX statement", |cx| {
        panel.read_with(cx, |panel, _| {
            panel.queries_for_test().iter().any(|(sql, _)| {
                sql == "ALTER INDEX \"PUBLIC\".\"IX_OWNERS_NAME\" RENAME TO \"IX_OWNERS_FULL_NAME\""
            })
        })
    });
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.active_result_database_for_test()),
        Some("rcc".to_owned()),
        "the statement runs against the database of the table"
    );

    panel.update(cx, |panel, cx| {
        panel.run_index_statement(
            SourceId::new(SOURCE),
            Some("rcc".into()),
            "DROP INDEX \"PUBLIC\".\"IX_OWNERS_NAME\";".into(),
            cx,
        );
    });
    wait_for_signal(cx, "the DROP INDEX statement", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .queries_for_test()
                .iter()
                .any(|(sql, _)| sql == "DROP INDEX \"PUBLIC\".\"IX_OWNERS_NAME\"")
        })
    });
    draw(cx, window);
}

#[gpui::test]
fn the_menu_of_an_index_row_documents_renames_and_drops_it(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "t2067-index-menu");
    let opened = panel.update(cx, |panel, cx| {
        panel.open_index_menu_for_test(
            SourceId::new(SOURCE),
            "PUBLIC",
            "OWNERS",
            "IX_OWNERS_NAME",
            cx,
        )
    });
    draw(cx, window);
    assert!(opened, "the index row of the tree is found");
    let labels: Vec<String> = window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| entry.label.to_string())
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap_or_default();
    assert_eq!(
        labels,
        ["Quick Documentation", "Rename Index…", "Drop Index…"],
        "the menu of an index row lists its actions"
    );

    click_menu_row(cx, window, "Quick Documentation");
    draw(cx, window);
    let quick = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<QuickDocModal>().ok());
    assert!(
        quick.is_some(),
        "Quick Documentation still opens the documentation of the index"
    );
    press(cx, window, "escape");
    draw(cx, window);

    let opened = panel.update(cx, |panel, cx| {
        panel.open_index_menu_for_test(
            SourceId::new(SOURCE),
            "PUBLIC",
            "OWNERS",
            "IX_OWNERS_NAME",
            cx,
        )
    });
    draw(cx, window);
    assert!(opened, "the index row of the tree is found again");
    click_menu_row(cx, window, "Rename Index…");
    draw(cx, window);
    let dialog = rename_of(cx, window).expect("Rename Index… opens the Rename Index window");
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("ALTER INDEX \"PUBLIC\".\"IX_OWNERS_NAME\" RENAME TO \"IX_OWNERS_NAME\";")
    );
    press(cx, window, "escape");
    draw(cx, window);

    let opened = panel.update(cx, |panel, cx| {
        panel.open_index_menu_for_test(
            SourceId::new(SOURCE),
            "PUBLIC",
            "OWNERS",
            "IX_OWNERS_NAME",
            cx,
        )
    });
    draw(cx, window);
    assert!(opened, "the index row of the tree is found again");
    click_menu_row(cx, window, "Drop Index…");
    draw(cx, window);
    let dialog = drop_of(cx, window).expect("Drop Index… opens the Drop Index window");
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("DROP INDEX \"PUBLIC\".\"IX_OWNERS_NAME\";")
    );
}
