//! T-2012: the Manage forms of the Database tree. The menu of a source creates databases and
//! schemas, a schema renames and drops with `Cascade`, and a table renames from its menu or
//! with Shift+F6. Every form shows its statement before anything runs, and nothing goes to
//! the database before the user confirms it.
//!
//! `cargo test -p panels window_tests_data_manage`

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, px};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    bounds_of, click, draw, open_window, press, sample_project, type_text, wait_for_signal,
    with_window,
};
use crate::window_tests_menus::click_menu_path;

const SOURCE: &str = "owners";

fn source(kind: DriverKind, url: &str) -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind,
        url: url.into(),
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

/// `PUBLIC.OWNERS` with a key and a name.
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

/// The table after the rename the tests ask for.
fn neighbours() -> Table {
    Table {
        name: "NEIGHBOURS".into(),
        ..owners()
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool with one scripted source, opens it in the tree and gives the tree
/// the keyboard.
fn tree(
    cx: &mut TestAppContext,
    name: &str,
    source: Source,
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
            source,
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

fn preview(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Option<String> {
    panel.read_with(cx, |panel, _| panel.manage_preview_for_test())
}

fn pending(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> bool {
    panel.read_with(cx, |panel, _| panel.manage_pending_for_test())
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

#[gpui::test]
fn new_schema_shows_its_statement_and_sends_it_only_after_the_answer(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-manage-create-schema",
        source(DriverKind::H2, "jdbc:h2:mem:petclinic"),
    );

    right_click(cx, window, "database-source-owners");
    click_menu_path(cx, window, &["New", "Schema…"]);
    draw(cx, window);
    assert!(pending(cx, &panel), "the form of the schema is open");
    assert!(
        bounds_of(cx, window, "database-manage").size.width > px(0.),
        "the form is on screen"
    );
    assert_eq!(preview(cx, &panel), None, "an empty name has no statement");
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent when the form opens"
    );

    click(cx, window, "database-manage-name");
    type_text(cx, window, "APP");
    draw(cx, window);
    assert_eq!(
        preview(cx, &panel),
        Some("CREATE SCHEMA \"APP\";".to_owned()),
        "the preview is the statement of the form"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent before Execute"
    );

    press(cx, window, "enter");
    wait_for_signal(cx, "the CREATE SCHEMA statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "CREATE SCHEMA \"APP\"")
    });
    assert!(
        !pending(cx, &panel),
        "the form closes once its statement is sent"
    );
}

#[gpui::test]
fn rename_table_from_the_menu_and_shift_f6_previews_and_sends(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-manage-rename-table",
        source(DriverKind::H2, "jdbc:h2:mem:petclinic"),
    );
    panel.update(cx, |panel, cx| {
        panel.scripted_schema_for_test(vec![neighbours()]);
        panel.tables_for_test(SourceId::new(SOURCE), vec![owners()], cx);
    });

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(cx, window, &["Rename Table…"]);
    draw(cx, window);
    assert!(pending(cx, &panel), "the form of the table is open");
    assert_eq!(
        preview(cx, &panel),
        Some("ALTER TABLE \"PUBLIC\".\"OWNERS\" RENAME TO \"OWNERS\";".to_owned()),
        "the form begins with the old name"
    );
    assert!(
        queries(cx, &panel).is_empty(),
        "nothing is sent when the form opens"
    );

    // The old name is in the field; Ctrl+A selects it, so typing replaces it.
    click(cx, window, "database-manage-name");
    press(cx, window, "ctrl-a");
    type_text(cx, window, "NEIGHBOURS");
    draw(cx, window);
    assert_eq!(
        preview(cx, &panel),
        Some("ALTER TABLE \"PUBLIC\".\"OWNERS\" RENAME TO \"NEIGHBOURS\";".to_owned())
    );

    click(cx, window, "database-manage-execute");
    wait_for_signal(cx, "the ALTER TABLE statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "ALTER TABLE \"PUBLIC\".\"OWNERS\" RENAME TO \"NEIGHBOURS\"")
    });
    wait_for_signal(cx, "the renamed table in the tree", |cx| {
        panel
            .read_with(cx, |panel, _| panel.tree_entries_for_test())
            .iter()
            .any(|entry| entry.id == "database-table-NEIGHBOURS")
    });

    // Shift+F6 on the renamed row opens the same form, and Escape closes it without a
    // statement.
    click(cx, window, "database-table-NEIGHBOURS");
    draw(cx, window);
    press(cx, window, "shift-f6");
    draw(cx, window);
    assert!(pending(cx, &panel), "Shift+F6 opens the form");
    assert_eq!(
        preview(cx, &panel),
        Some("ALTER TABLE \"PUBLIC\".\"NEIGHBOURS\" RENAME TO \"NEIGHBOURS\";".to_owned())
    );
    let sent = queries(cx, &panel).len();
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!pending(cx, &panel), "Escape closes the form");
    assert_eq!(queries(cx, &panel).len(), sent, "Escape sends nothing new");
}

#[gpui::test]
fn drop_schema_cascade_shows_its_statement_and_cancel_sends_nothing(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-manage-drop-schema",
        source(DriverKind::H2, "jdbc:h2:mem:petclinic"),
    );

    right_click(cx, window, "database-schema-PUBLIC");
    click_menu_path(cx, window, &["Drop Schema…"]);
    draw(cx, window);
    assert!(pending(cx, &panel), "the form of the drop is open");
    assert_eq!(
        preview(cx, &panel),
        Some("DROP SCHEMA \"PUBLIC\";".to_owned())
    );

    click(cx, window, "database-manage-option");
    draw(cx, window);
    assert_eq!(
        preview(cx, &panel),
        Some("DROP SCHEMA \"PUBLIC\" CASCADE;".to_owned()),
        "Cascade goes into the statement"
    );

    click(cx, window, "database-manage-cancel");
    draw(cx, window);
    assert!(!pending(cx, &panel), "Cancel closes the form");
    assert!(
        queries(cx, &panel).is_empty(),
        "Cancel sends nothing to the database"
    );
}

#[gpui::test]
fn drop_database_begins_with_the_name_of_the_address_and_force_runs(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-manage-drop-database",
        source(
            DriverKind::PostgreSql,
            "jdbc:postgresql://db.local:5432/owners",
        ),
    );

    right_click(cx, window, "database-source-owners");
    click_menu_path(cx, window, &["Manage Database", "Drop Database…"]);
    draw(cx, window);
    assert!(pending(cx, &panel), "the form of the database is open");
    assert_eq!(
        preview(cx, &panel),
        Some("DROP DATABASE \"owners\";".to_owned()),
        "the name of the database comes from the address"
    );

    click(cx, window, "database-manage-option");
    draw(cx, window);
    assert_eq!(
        preview(cx, &panel),
        Some("DROP DATABASE \"owners\" WITH (FORCE);".to_owned()),
        "Force closes the active connections"
    );

    click(cx, window, "database-manage-execute");
    wait_for_signal(cx, "the DROP DATABASE statement", |cx| {
        queries(cx, &panel)
            .iter()
            .any(|sql| sql == "DROP DATABASE \"owners\" WITH (FORCE)")
    });
}
