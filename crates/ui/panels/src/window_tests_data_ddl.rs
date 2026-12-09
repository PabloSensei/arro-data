//! T-2009: the SQL Scripts group of the Database tree and the copy of a data source. A
//! right click on a table generates its DDL or a statement template into the console of its
//! source, copies the DDL to the clipboard, and the menu of a source makes a copy of it.
//!
//! `cargo test -p panels window_tests_data_ddl`

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, Dialect, DriverKind, ResultSet, Source, SourceId, SourceStore, Table,
    TableKind,
};
use editor_view::EditorView;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, px};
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

fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[gpui::test]
fn the_menu_generates_the_ddl_in_the_console_and_copies_it(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-data-ddl");
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    let expected = database::table_ddl(&owners(), Dialect::H2);

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(
        cx,
        window,
        &["SQL Scripts", "Generate DDL to Query Console"],
    );
    wait_for_signal(cx, "the DDL in the console", |cx| {
        console_text(cx, window, &console).is_some_and(|text| text.contains("CREATE TABLE"))
    });
    let text = console_text(cx, window, &console).expect("the console is read");
    assert!(text.contains(&expected), "the console has the DDL: {text}");
    assert!(
        text.contains("PRIMARY KEY (\"ID\")"),
        "the DDL has the key: {text}"
    );
    assert_eq!(
        crate::window_tests::active_path(cx, window),
        Some(console.clone()),
        "the console is the active tab"
    );

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(cx, window, &["SQL Scripts", "Copy DDL"]);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some(expected.as_str()),
        "Copy DDL puts the DDL on the clipboard"
    );
}

#[gpui::test]
fn the_select_template_lands_in_the_console(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-data-ddl-select");
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(cx, window, &["SQL Scripts", "SELECT Template"]);
    wait_for_signal(cx, "the SELECT template in the console", |cx| {
        console_text(cx, window, &console).is_some_and(|text| text.contains("LIMIT 100;"))
    });
    let text = console_text(cx, window, &console).expect("the console is read");
    assert_eq!(
        text.trim_end(),
        "SELECT \"ID\", \"NAME\"\nFROM \"PUBLIC\".\"OWNERS\"\nLIMIT 100;"
    );
    assert_eq!(
        crate::window_tests::active_path(cx, window),
        Some(console),
        "the console is the active tab"
    );
}

#[gpui::test]
fn the_menu_of_a_source_makes_a_copy_and_saves_it(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-data-ddl-copy");
    let state = panel.read_with(cx, |panel, _| panel.state_dir_for_test());

    right_click(cx, window, "database-source-owners");
    click_menu_path(cx, window, &["Duplicate Data Source"]);
    draw(cx, window);

    wait_for_signal(cx, "the copy of the source in the tree", |cx| {
        panel
            .read_with(cx, |panel, _| panel.tree_entries_for_test())
            .iter()
            .any(|entry| entry.label == "PetClinic (copy)")
    });
    let entries = panel.read_with(cx, |panel, _| panel.tree_entries_for_test());
    assert!(
        entries
            .iter()
            .any(|entry| entry.id == "database-source-owners"),
        "the original source stays: {entries:#?}"
    );
    let copy = entries
        .iter()
        .find(|entry| entry.label == "PetClinic (copy)")
        .expect("the copy is listed");
    assert_eq!(copy.id, "database-source-owners-copy");
    assert_eq!(copy.icon, "databases/h2");

    // The copy goes to the state folder with the sources of the project.
    wait_for_signal(cx, "the saved copy of the source", |_| {
        SourceStore::load(&state)
            .sources
            .iter()
            .any(|source| source.name == "PetClinic (copy)")
    });
}

#[gpui::test]
fn a_drop_asks_first_and_runs_only_after_the_answer(cx: &mut TestAppContext) {
    let (window, panel) = tree(cx, "database-data-ddl-drop");

    right_click(cx, window, "database-table-OWNERS");
    click_menu_path(cx, window, &["Drop Table…"]);
    draw(cx, window);
    assert!(
        bounds_of(cx, window, "database-table-action").size.width > px(0.),
        "the question of the drop is on screen"
    );
    assert!(
        panel.read_with(cx, |panel, _| panel.table_action_pending_for_test()),
        "the drop waits for the answer"
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .is_empty(),
        "nothing is sent before the user answers"
    );

    click(cx, window, "database-table-action-confirm");
    wait_for_signal(cx, "the DROP statement", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .queries_for_test()
                .iter()
                .any(|(sql, _)| sql == "DROP TABLE \"PUBLIC\".\"OWNERS\"")
        })
    });
}
