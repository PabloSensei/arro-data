//! T-2021: the forms of the Database tool open as modal windows centered over the window
//! instead of taking rows of the narrow tree and the band of the results. The Manage form
//! asks the name and the settings a new database takes, and previews its statement; the
//! questions of Drop and Clean and the export of a result open the same way and close with
//! Escape, with Cancel or with a click outside.
//!
//! `cargo test -p panels window_tests_data_modals`

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, px};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    bounds_of, click, draw, open_path, open_window, press, sample_project, type_text,
    wait_for_signal, with_window,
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

/// The rows of a `SELECT NAME FROM OWNERS`.
fn names(names: &[&str]) -> ResultSet {
    ResultSet {
        columns: vec![column("NAME", "VARCHAR", true, false)],
        rows: names
            .iter()
            .map(|name| vec![Value::Text((*name).to_owned())])
            .collect(),
        update_count: None,
        truncated: false,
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
            names(&["Ann"]),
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

/// Whether an element is drawn, for a test that does not need its place.
fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

fn preview(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Option<String> {
    panel.read_with(cx, |panel, _| panel.manage_preview_for_test())
}

fn pending(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> bool {
    panel.read_with(cx, |panel, _| panel.manage_pending_for_test())
}

#[gpui::test]
fn create_database_opens_as_a_modal_over_the_tree(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-modals-create",
        source(
            DriverKind::PostgreSql,
            "jdbc:postgresql://db.local:5432/owners",
        ),
    );

    right_click(cx, window, "database-source-owners");
    click_menu_path(cx, window, &["New", "Database…"]);
    draw(cx, window);

    assert!(pending(cx, &panel), "the form of the database is open");
    assert_eq!(preview(cx, &panel), None, "an empty name has no statement");
    let dialog = bounds_of(cx, window, "database-manage");
    let tree = bounds_of(cx, window, "database-tree-pane");
    assert!(
        dialog.size.width > px(0.),
        "the modal is on screen: {dialog:?}"
    );
    assert!(
        dialog.size.width > tree.size.width,
        "the modal is wider than the tree: {dialog:?} against {tree:?}"
    );
    assert!(
        dialog.center().x > tree.center().x,
        "the modal stands over the window, not inside the tree: {dialog:?} against {tree:?}"
    );
}

#[gpui::test]
fn create_database_previews_its_owner_and_encoding(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-modals-preview",
        source(
            DriverKind::PostgreSql,
            "jdbc:postgresql://db.local:5432/owners",
        ),
    );

    right_click(cx, window, "database-source-owners");
    click_menu_path(cx, window, &["New", "Database…"]);
    draw(cx, window);

    click(cx, window, "database-manage-name");
    type_text(cx, window, "neighbours");
    click(cx, window, "database-manage-owner");
    type_text(cx, window, "admin");
    click(cx, window, "database-manage-encoding");
    type_text(cx, window, "UTF8");
    draw(cx, window);

    assert_eq!(
        preview(cx, &panel),
        Some(r#"CREATE DATABASE "neighbours" WITH OWNER = "admin" ENCODING = 'UTF8';"#.to_owned()),
        "the preview carries the settings of the form"
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .is_empty(),
        "nothing is sent before Execute"
    );
}

#[gpui::test]
fn escape_and_cancel_close_the_manage_modal_and_reset_the_form(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-modals-close",
        source(DriverKind::H2, "jdbc:h2:mem:petclinic"),
    );

    right_click(cx, window, "database-source-owners");
    click_menu_path(cx, window, &["New", "Schema…"]);
    draw(cx, window);
    assert!(pending(cx, &panel));
    assert!(shown(cx, window, "database-manage"));

    press(cx, window, "escape");
    draw(cx, window);
    assert!(!pending(cx, &panel), "Escape resets the form");
    assert!(
        !shown(cx, window, "database-manage"),
        "Escape takes the modal away"
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .is_empty(),
        "Escape sends nothing"
    );

    right_click(cx, window, "database-source-owners");
    click_menu_path(cx, window, &["New", "Schema…"]);
    draw(cx, window);
    assert!(pending(cx, &panel));
    click(cx, window, "database-manage-name");
    type_text(cx, window, "APP");
    click(cx, window, "database-manage-cancel");
    draw(cx, window);
    assert!(!pending(cx, &panel), "Cancel resets the form");
    assert!(
        !shown(cx, window, "database-manage"),
        "Cancel takes the modal away"
    );
}

#[gpui::test]
fn drop_opens_as_a_modal_and_escape_cancels_it(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-modals-drop",
        source(DriverKind::H2, "jdbc:h2:mem:petclinic"),
    );

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(cx, window, &["Drop Table…"]);
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.table_action_pending_for_test()),
        "the drop waits for the answer"
    );
    let question = bounds_of(cx, window, "database-table-action");
    let tree = bounds_of(cx, window, "database-tree-pane");
    assert!(
        question.size.width > tree.size.width,
        "the question is a modal over the window: {question:?} against {tree:?}"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !panel.read_with(cx, |panel, _| panel.table_action_pending_for_test()),
        "Escape cancels the drop"
    );
    assert!(
        !shown(cx, window, "database-table-action"),
        "Escape takes the question away"
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .is_empty(),
        "the cancelled drop sends nothing"
    );
}

#[gpui::test]
fn export_opens_as_a_modal_and_cancel_closes_it(cx: &mut TestAppContext) {
    let (window, panel) = tree(
        cx,
        "database-data-modals-export",
        source(DriverKind::H2, "jdbc:h2:mem:petclinic"),
    );
    panel.update(cx, |panel, _| {
        panel.scripted_console_replies_for_test(vec![names(&["Ann", "Bob"])]);
    });
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    std::fs::write(&console, "SELECT NAME FROM OWNERS;\n").unwrap();
    open_path(cx, window, &console);

    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        shown(cx, window, "database-result-export"),
        "a statement that only reads may be exported"
    );

    click(cx, window, "database-result-export");
    draw(cx, window);
    assert!(shown(cx, window, "database-export"));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.export_dialog_for_test()),
        Some(database::ExportFormat::Csv),
        "the form offers CSV first"
    );
    let dialog = bounds_of(cx, window, "database-export");
    let tree = bounds_of(cx, window, "database-tree-pane");
    assert!(
        dialog.size.width > tree.size.width,
        "the export is a modal over the window: {dialog:?} against {tree:?}"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.export_dialog_for_test()),
        None,
        "Escape resets the export form"
    );
    assert!(
        !shown(cx, window, "database-export"),
        "Escape takes the export away"
    );
}
