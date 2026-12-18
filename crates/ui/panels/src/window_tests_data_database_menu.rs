//! T-2083: the menu of a database node of the Database tree and the database a Manage form
//! runs against. A database node creates a schema in itself, renames and drops itself, and
//! keeps the diagram and the compare. The forms of a schema or a table opened on a database
//! other than the one of the source address run against that database.
//!
//! `cargo test -p panels window_tests_data_database_menu`

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, Event, Index, ResultSet, Source, SourceId, Table, TableKind,
};
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_index_manage::DropIndexModal;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    bounds_of, click, draw, open_window, press, sample_project, type_text, wait_for_signal,
    with_window,
};
use crate::window_tests_menus::click_menu_path;

const SOURCE: &str = "owners";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind: DriverKind::PostgreSql,
        url: "jdbc:postgresql://db.local:5432/".into(),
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

/// `PUBLIC.OWNERS` of the database the source names.
fn owners() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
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

/// `REPORTS.EVENTS` of the `analytics` database with an index on its kind.
fn indexed_reports() -> Table {
    Table {
        indexes: vec![Index {
            name: "IX_EVENTS_KIND".into(),
            unique: false,
            columns: vec!["KIND".into()],
        }],
        ..reports()
    }
}

/// `REPORTS.EVENT_TOTALS`, a view of the `analytics` database.
fn totals() -> Table {
    Table {
        schema: "REPORTS".into(),
        name: "EVENT_TOTALS".into(),
        kind: TableKind::View,
        columns: vec![column("KIND", "VARCHAR(40)", true, false)],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// `REPORTS.EVENTS` of the `analytics` database.
fn reports() -> Table {
    Table {
        schema: "REPORTS".into(),
        name: "EVENTS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", false, true),
            column("KIND", "VARCHAR(40)", false, false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool with one scripted PostgreSQL source that names `postgres` and
/// `analytics`, and opens the source in the tree.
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
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    with_window(cx, window, |window, cx| window.focus(&focus, cx));
    draw(cx, window);
    wait_for_signal(cx, "the table of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            !panel.tables(&SourceId::new(SOURCE)).is_empty()
        })
    });
    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::SchemaDone {
                id: 1,
                truncated: false,
                partial: false,
                current_schema: Some("PUBLIC".into()),
                databases: vec!["postgres".into(), "analytics".into()],
            },
            cx,
        );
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

/// The labels of the open menu, in order.
fn menu_labels(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .unwrap_or_default()
                .iter()
                .map(|entry| entry.label.to_string())
                .collect()
        })
        .expect("the menu of the database node is open")
}

fn preview(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Option<String> {
    panel.read_with(cx, |panel, _| panel.manage_preview_for_test())
}

fn pending(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> bool {
    panel.read_with(cx, |panel, _| panel.manage_pending_for_test())
}

fn target_database(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Option<String> {
    panel.read_with(cx, |panel, _| panel.manage_database_for_test())
}

/// The statements the scripted connection got, without their row limit.
fn queries(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<String> {
    panel.read_with(cx, |panel, _| {
        panel
            .queries_for_test()
            .into_iter()
            .map(|(sql, _)| sql)
            .collect()
    })
}

/// The database the active result tab ran against.
fn result_database(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Option<String> {
    panel.read_with(cx, |panel, _| panel.active_result_database_for_test())
}

/// The Drop Index window, when it is the overlay of the window.
fn drop_index_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<DropIndexModal>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DropIndexModal>().ok())
}

/// Gives the keyboard to the tree, so its keys go to the panel.
fn focus_tree(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
) {
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    with_window(cx, window, |window, cx| window.focus(&focus, cx));
    draw(cx, window);
}

#[gpui::test]
fn database_node_menu_lists_the_management_and_diagram_entries(cx: &mut TestAppContext) {
    let (window, _panel) = tree(cx, "database-menu-database-node-entries");

    right_click(cx, window, "database-database-analytics");
    let labels = menu_labels(cx, window);
    let expected = [
        "New Schema…",
        "Rename Database…",
        "Drop Database…",
        "Show Diagram…",
        "Compare Schema With…",
    ];
    for label in expected {
        assert!(
            labels.iter().any(|known| known == label),
            "the menu of the database node has no {label}: {labels:?}"
        );
    }
    let position = |label: &str| {
        labels
            .iter()
            .position(|known| known == label)
            .unwrap_or_default()
    };
    assert!(
        position("New Schema…") < position("Rename Database…")
            && position("Rename Database…") < position("Drop Database…")
            && position("Drop Database…") < position("Show Diagram…")
            && position("Show Diagram…") < position("Compare Schema With…"),
        "the menu entries are out of order: {labels:?}"
    );
}

#[gpui::test]
fn rename_database_from_the_node_menu_renames_the_database_of_the_node(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-menu-database-rename");

    right_click(cx, window, "database-database-analytics");
    click_menu_path(cx, window, &["Rename Database…"]);
    draw(cx, window);
    assert!(pending(cx, &panel), "the form of the database is open");
    assert_eq!(
        preview(cx, &panel),
        Some("ALTER DATABASE \"analytics\" RENAME TO \"analytics\";".to_owned()),
        "the form begins with the name of the node"
    );
    assert_eq!(
        target_database(cx, &panel),
        None,
        "a statement about a database runs on the connection of the source"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent when the form opens"
    );

    click(cx, window, "database-manage-name");
    press(cx, window, "ctrl-a");
    type_text(cx, window, "reporting");
    draw(cx, window);
    assert_eq!(
        preview(cx, &panel),
        Some("ALTER DATABASE \"analytics\" RENAME TO \"reporting\";".to_owned())
    );

    click(cx, window, "database-manage-execute");
    wait_for_signal(cx, "the ALTER DATABASE statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "ALTER DATABASE \"analytics\" RENAME TO \"reporting\"")
    });
    assert_eq!(
        result_database(cx, &panel),
        None,
        "the rename ran on the connection of the source"
    );
}

#[gpui::test]
fn drop_database_from_the_node_menu_shows_and_sends_the_statement(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-menu-database-drop");

    right_click(cx, window, "database-database-analytics");
    click_menu_path(cx, window, &["Drop Database…"]);
    draw(cx, window);
    assert!(pending(cx, &panel), "the form of the database is open");
    assert_eq!(
        preview(cx, &panel),
        Some("DROP DATABASE \"analytics\";".to_owned()),
        "the name of the database comes from the node"
    );
    assert_eq!(target_database(cx, &panel), None);

    click(cx, window, "database-manage-execute");
    wait_for_signal(cx, "the DROP DATABASE statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "DROP DATABASE \"analytics\"")
    });
    assert_eq!(result_database(cx, &panel), None);
}

#[gpui::test]
fn new_schema_on_a_database_node_runs_in_that_database(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-menu-database-new-schema");

    right_click(cx, window, "database-database-analytics");
    click_menu_path(cx, window, &["New Schema…"]);
    draw(cx, window);
    assert!(pending(cx, &panel), "the form of the schema is open");
    assert_eq!(preview(cx, &panel), None, "an empty name has no statement");
    assert_eq!(
        target_database(cx, &panel),
        Some("analytics".to_owned()),
        "the form targets the database of the node"
    );

    click(cx, window, "database-manage-name");
    type_text(cx, window, "REPORTING");
    draw(cx, window);
    assert_eq!(
        preview(cx, &panel),
        Some("CREATE SCHEMA \"REPORTING\";".to_owned())
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent before Execute"
    );

    click(cx, window, "database-manage-execute");
    wait_for_signal(cx, "the CREATE SCHEMA statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "CREATE SCHEMA \"REPORTING\"")
    });
    assert_eq!(
        result_database(cx, &panel),
        Some("analytics".to_owned()),
        "the statement ran in the database of the node"
    );
}

#[gpui::test]
fn schema_and_table_forms_of_another_database_target_it(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-menu-database-schema-table");
    panel.update(cx, |panel, cx| {
        panel.database_tables_for_test(SourceId::new(SOURCE), "analytics", vec![reports()], cx);
    });
    draw(cx, window);
    click(cx, window, "database-database-analytics");
    draw(cx, window);

    click(cx, window, "database-table-EVENTS");
    draw(cx, window);
    press(cx, window, "shift-f6");
    draw(cx, window);
    assert!(pending(cx, &panel), "Shift+F6 opens the form of the table");
    assert_eq!(
        target_database(cx, &panel),
        Some("analytics".to_owned()),
        "the rename of a table runs in its database"
    );
    assert_eq!(
        preview(cx, &panel),
        Some("ALTER TABLE \"REPORTS\".\"EVENTS\" RENAME TO \"EVENTS\";".to_owned())
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!pending(cx, &panel), "Escape closes the form");
    assert!(
        queries(cx, &panel).is_empty(),
        "Escape sends nothing to the database"
    );

    right_click(cx, window, "database-schema-REPORTS");
    click_menu_path(cx, window, &["Drop Schema…"]);
    draw(cx, window);
    assert!(pending(cx, &panel), "the form of the schema is open");
    assert_eq!(
        preview(cx, &panel),
        Some("DROP SCHEMA \"REPORTS\";".to_owned())
    );
    assert_eq!(
        target_database(cx, &panel),
        Some("analytics".to_owned()),
        "the drop of a schema runs in its database"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!pending(cx, &panel));
}

#[gpui::test]
fn shift_f6_on_a_database_node_opens_the_rename_form_and_sends_alter(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-keys-rename-database");

    click(cx, window, "database-database-analytics");
    draw(cx, window);
    focus_tree(cx, window, &panel);
    press(cx, window, "shift-f6");
    draw(cx, window);
    assert!(
        pending(cx, &panel),
        "Shift+F6 opens the form of the database"
    );
    assert_eq!(
        preview(cx, &panel),
        Some("ALTER DATABASE \"analytics\" RENAME TO \"analytics\";".to_owned()),
        "the form begins with the name of the node"
    );
    assert_eq!(
        target_database(cx, &panel),
        None,
        "the statement names the database and runs on the connection of the source"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent when the form opens"
    );

    click(cx, window, "database-manage-name");
    press(cx, window, "ctrl-a");
    type_text(cx, window, "reporting");
    draw(cx, window);
    assert_eq!(
        preview(cx, &panel),
        Some("ALTER DATABASE \"analytics\" RENAME TO \"reporting\";".to_owned())
    );

    click(cx, window, "database-manage-execute");
    wait_for_signal(cx, "the ALTER DATABASE statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "ALTER DATABASE \"analytics\" RENAME TO \"reporting\"")
    });
    assert_eq!(
        result_database(cx, &panel),
        None,
        "the rename ran on the connection of the source"
    );
}

#[gpui::test]
fn delete_on_a_database_node_opens_drop_database_without_sending(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-keys-delete-database");

    click(cx, window, "database-database-analytics");
    draw(cx, window);
    focus_tree(cx, window, &panel);
    press(cx, window, "delete");
    draw(cx, window);
    assert!(
        pending(cx, &panel),
        "Delete opens the drop form of the database"
    );
    assert_eq!(
        preview(cx, &panel),
        Some("DROP DATABASE \"analytics\";".to_owned()),
        "the name of the database comes from the node"
    );
    assert_eq!(target_database(cx, &panel), None);
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent before Execute"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!pending(cx, &panel), "Escape closes the form");
    assert!(
        queries(cx, &panel).is_empty(),
        "Escape sends nothing to the database"
    );
}

#[gpui::test]
fn delete_on_a_schema_node_opens_drop_schema_of_its_database(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-keys-delete-schema");
    panel.update(cx, |panel, cx| {
        panel.database_tables_for_test(SourceId::new(SOURCE), "analytics", vec![reports()], cx);
    });
    draw(cx, window);
    click(cx, window, "database-database-analytics");
    draw(cx, window);
    click(cx, window, "database-schema-REPORTS");
    draw(cx, window);
    focus_tree(cx, window, &panel);
    press(cx, window, "delete");
    draw(cx, window);
    assert!(
        pending(cx, &panel),
        "Delete opens the drop form of the schema"
    );
    assert_eq!(
        preview(cx, &panel),
        Some("DROP SCHEMA \"REPORTS\";".to_owned())
    );
    assert_eq!(
        target_database(cx, &panel),
        Some("analytics".to_owned()),
        "the drop of a schema runs in its database"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent before Execute"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!pending(cx, &panel));
}

#[gpui::test]
fn delete_on_a_table_opens_the_drop_confirmation_and_sends_drop_table(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-keys-delete-table");
    panel.update(cx, |panel, cx| {
        panel.database_tables_for_test(SourceId::new(SOURCE), "analytics", vec![reports()], cx);
    });
    draw(cx, window);
    click(cx, window, "database-database-analytics");
    draw(cx, window);
    click(cx, window, "database-table-EVENTS");
    draw(cx, window);
    focus_tree(cx, window, &panel);
    press(cx, window, "delete");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.table_action_pending_for_test()),
        "Delete on a table opens the confirmation of the drop"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent before the user confirms"
    );

    click(cx, window, "database-table-action-confirm");
    wait_for_signal(cx, "the DROP TABLE statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "DROP TABLE \"REPORTS\".\"EVENTS\"")
    });
    assert_eq!(
        result_database(cx, &panel),
        Some("analytics".to_owned()),
        "the statement ran in the database of the table"
    );
}

#[gpui::test]
fn delete_on_a_view_opens_the_drop_confirmation_and_sends_drop_view(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-keys-delete-view");
    panel.update(cx, |panel, cx| {
        panel.database_tables_for_test(SourceId::new(SOURCE), "analytics", vec![totals()], cx);
    });
    draw(cx, window);
    click(cx, window, "database-database-analytics");
    draw(cx, window);
    click(cx, window, "database-table-EVENT_TOTALS");
    draw(cx, window);
    focus_tree(cx, window, &panel);
    press(cx, window, "delete");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.table_action_pending_for_test()),
        "Delete on a view opens the confirmation of the drop"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent before the user confirms"
    );

    click(cx, window, "database-table-action-confirm");
    wait_for_signal(cx, "the DROP VIEW statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "DROP VIEW \"REPORTS\".\"EVENT_TOTALS\"")
    });
    assert_eq!(
        result_database(cx, &panel),
        Some("analytics".to_owned()),
        "the statement ran in the database of the view"
    );
}

#[gpui::test]
fn delete_on_an_index_opens_the_drop_index_window(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-keys-delete-index");
    panel.update(cx, |panel, cx| {
        panel.database_tables_for_test(
            SourceId::new(SOURCE),
            "analytics",
            vec![indexed_reports()],
            cx,
        );
    });
    draw(cx, window);
    click(cx, window, "database-database-analytics");
    draw(cx, window);
    click(cx, window, "database-table-EVENTS");
    draw(cx, window);
    focus_tree(cx, window, &panel);
    // Right opens the table, Down goes over its columns to the indexes, Right opens them and
    // Down lands on the index row, which scrolls into view.
    press(cx, window, "right");
    draw(cx, window);
    for _ in 0..5 {
        press(cx, window, "down");
    }
    draw(cx, window);
    press(cx, window, "right");
    draw(cx, window);
    press(cx, window, "down");
    draw(cx, window);
    press(cx, window, "delete");
    draw(cx, window);
    let dialog = drop_index_of(cx, window).expect("Delete opens the Drop Index window");
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.sql_for_test())
            .as_deref(),
        Some("DROP INDEX \"REPORTS\".\"IX_EVENTS_KIND\";")
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent before the user confirms"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        drop_index_of(cx, window).is_none(),
        "Escape closes the Drop Index window"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "Escape sends nothing to the database"
    );
}

/// Waits until the console at `path` runs on `database` and its tab is open.
fn wait_for_console(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
    path: &std::path::Path,
    database: &str,
) {
    wait_for_signal(cx, "the database of the console", |cx| {
        draw(cx, window);
        panel
            .read_with(cx, |panel, _| panel.console_database_for_test(path))
            .as_deref()
            == Some(database)
    });
    let wanted = path.to_path_buf();
    wait_for_signal(cx, "the console tab", move |cx| {
        draw(cx, window);
        window
            .read_with(cx, |workspace, _| workspace.view_of(&wanted).is_some())
            .unwrap_or(false)
    });
}

/// The path of the second console of the source, the one a new console tab takes when
/// the source already has the file of its console.
fn second_console(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> std::path::PathBuf {
    panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console")
        .with_file_name("console-2.sql")
}

#[gpui::test]
fn database_node_menu_offers_the_console_entries(cx: &mut TestAppContext) {
    let (window, _panel) = tree(cx, "database-menu-console-entries");

    right_click(cx, window, "database-database-analytics");
    let labels = menu_labels(cx, window);
    for label in ["New Query Console", "Open Console"] {
        assert!(
            labels.iter().any(|known| known == label),
            "the menu of the database node has no {label}: {labels:?}"
        );
    }
    let position = |label: &str| {
        labels
            .iter()
            .position(|known| known == label)
            .unwrap_or_default()
    };
    assert!(
        position("New Query Console") < position("Open Console")
            && position("Open Console") < position("New Schema…"),
        "the console entries are out of order: {labels:?}"
    );
}

#[gpui::test]
fn new_query_console_from_database_node_menu_targets_the_database(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-menu-console-new");

    right_click(cx, window, "database-database-analytics");
    click_menu_path(cx, window, &["New Query Console"]);
    draw(cx, window);
    let console = second_console(cx, &panel);
    wait_for_console(cx, window, &panel, &console, "analytics");
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.console_database_for_test(&console)),
        Some("analytics".to_owned()),
        "New Query Console runs on the database of the node"
    );
}

#[gpui::test]
fn open_console_from_database_node_menu_targets_the_database(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-menu-console-open");

    right_click(cx, window, "database-database-analytics");
    click_menu_path(cx, window, &["Open Console"]);
    draw(cx, window);
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    wait_for_console(cx, window, &panel, &console, "analytics");
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.console_database_for_test(&console)),
        Some("analytics".to_owned()),
        "Open Console runs on the database of the node"
    );
}

#[gpui::test]
fn schema_node_menu_offers_the_console_entries_and_targets_the_database(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-menu-schema-console");
    panel.update(cx, |panel, cx| {
        panel.database_tables_for_test(SourceId::new(SOURCE), "analytics", vec![reports()], cx);
    });
    draw(cx, window);
    click(cx, window, "database-database-analytics");
    draw(cx, window);

    right_click(cx, window, "database-schema-REPORTS");
    let labels = menu_labels(cx, window);
    for label in ["New Query Console", "Open Console"] {
        assert!(
            labels.iter().any(|known| known == label),
            "the menu of the schema node has no {label}: {labels:?}"
        );
    }
    let position = |label: &str| {
        labels
            .iter()
            .position(|known| known == label)
            .unwrap_or_default()
    };
    assert!(
        position("New Query Console") < position("Open Console")
            && position("Open Console") < position("New Table…"),
        "the console entries are out of order: {labels:?}"
    );

    click_menu_path(cx, window, &["New Query Console"]);
    draw(cx, window);
    let console = second_console(cx, &panel);
    wait_for_console(cx, window, &panel, &console, "analytics");
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.console_database_for_test(&console)),
        Some("analytics".to_owned()),
        "a console from a schema node runs on the database of the schema"
    );
}
