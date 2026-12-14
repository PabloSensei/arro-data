//! T-2055: `Generate JOIN Query` of a table in the Database tree. The right click builds
//! the SELECT of a table and the tables its foreign keys link to and puts it in the console
//! of its source, and a table without links reports an error instead of failing.
//!
//! `cargo test -p panels window_tests_data_join`

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, Dialect, DriverKind, ForeignKey, ResultSet, Source, SourceId, Table,
    TableKind,
};
use editor_view::EditorView;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, NotificationLevel};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{bounds_of, click, draw, open_window, sample_project, wait_for_signal};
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

fn column(name: &str, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: "INTEGER".into(),
        kind: ColumnKind::Other,
        nullable: !primary_key,
        primary_key,
    }
}

fn cities() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "CITIES".into(),
        kind: TableKind::Table,
        columns: vec![column("ID", true), column("NAME", false)],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn owners_with_city() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![column("ID", true), column("CITY_ID", false)],
        indexes: Vec::new(),
        foreign_keys: vec![ForeignKey {
            name: "FK_OWNERS_CITY".into(),
            columns: vec!["CITY_ID".into()],
            referenced_table: "CITIES".into(),
            referenced_columns: vec!["ID".into()],
        }],
        partial: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool with one scripted source and opens the source in the tree.
fn tree(
    cx: &mut TestAppContext,
    name: &str,
    tables: Vec<Table>,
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
            tables,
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

/// The text of a console the window has open.
fn console_text(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
    path: &Path,
) -> Option<String> {
    let view = window
        .read_with(cx, |workspace, _| workspace.view_of(path))
        .ok()
        .flatten()?;
    let view = view.downcast::<EditorView>().ok()?;
    view.read_with(cx, |view, _| view.text())
}

#[gpui::test]
fn the_menu_generates_a_join_in_the_console(cx: &mut TestAppContext) {
    let owners = owners_with_city();
    let cities = cities();
    let (window, panel) = tree(
        cx,
        "database-data-join",
        vec![owners.clone(), cities.clone()],
    );
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    let expected =
        database::join_statement(&owners, &[owners.clone(), cities.clone()], Dialect::H2)
            .expect("the tables are linked");

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(cx, window, &["SQL Scripts", "Generate JOIN Query"]);
    wait_for_signal(cx, "the JOIN in the console", |cx| {
        console_text(cx, window, &console).is_some_and(|text| text.contains("JOIN"))
    });
    let text = console_text(cx, window, &console).expect("the console is read");
    assert!(text.contains(&expected), "the console has the JOIN: {text}");
    assert_eq!(
        crate::window_tests::active_path(cx, window),
        Some(console),
        "the console is the active tab"
    );
}

#[gpui::test]
fn a_table_without_links_reports_an_error(cx: &mut TestAppContext) {
    let owners = owners_with_city();
    let (window, panel) = tree(cx, "database-data-join-none", vec![owners.clone()]);
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(cx, window, &["SQL Scripts", "Generate JOIN Query"]);
    draw(cx, window);

    let level = window
        .read_with(cx, |workspace, _| workspace.last_notification_level())
        .unwrap();
    assert_eq!(
        level,
        Some(NotificationLevel::Error),
        "the missing links are reported as an error"
    );
    let (_, text) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .expect("the notification is shown");
    assert!(
        text.contains("no foreign key"),
        "the notification says why: {text}"
    );
    assert!(
        console_text(cx, window, &console).is_none_or(|text| !text.contains("JOIN")),
        "nothing is added to the console"
    );
}
