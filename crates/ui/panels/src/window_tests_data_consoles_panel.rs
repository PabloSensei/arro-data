//! T-2079: the SQL Consoles tool window lists the open console tabs, marks the active one
//! and switches the window to a console on a click. The left stripe opens it beside the
//! Database tree, and its list follows new, switched and closed tabs.
//!
//! `cargo test -p panels window_tests_data_consoles_panel`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_CONSOLES_TOOL, DATABASE_TOOL, Workspace};

use crate::database_consoles::{ActiveDatabaseConsoles, DatabaseConsolesPanel};
use crate::window_tests::{click, draw, open_path, sample_project};
use crate::window_tests_data::{open_data_window, panel};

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

fn column(name: &str, type_name: &str) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable: true,
        primary_key: false,
    }
}

fn tables() -> Vec<Table> {
    vec![Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![column("ID", "INTEGER"), column("NAME", "VARCHAR")],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }]
}

fn rows() -> ResultSet {
    ResultSet {
        columns: vec![column("ID", "INTEGER")],
        rows: vec![vec![Value::Integer(1)]],
        update_count: None,
        truncated: false,
    }
}

fn consoles(cx: &TestAppContext) -> gpui::Entity<DatabaseConsolesPanel> {
    cx.update(|cx| cx.global::<ActiveDatabaseConsoles>().0.clone())
}

fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// Lets the slide of a closing dock finish, as the frames of the window do.
fn settle(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    for _ in 0..4 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
        draw(cx, window);
    }
}

#[gpui::test]
fn the_consoles_panel_lists_open_consoles_marks_the_active_one_and_switches_tabs(
    cx: &mut TestAppContext,
) {
    let state = sample_project("data-window-consoles");
    let root = state.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state.clone(), root);
    draw(cx, window);

    assert!(
        shown(cx, window, "stripe-s-database-consoles"),
        "the left stripe has the SQL Consoles button"
    );
    assert!(
        !shown(cx, window, "database-consoles-panel"),
        "the consoles panel starts hidden behind the Database tree"
    );

    let database = panel(cx);
    database.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            tables(),
            rows(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    let first = database
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has its first console");
    let second = database::new_console(&state, &SourceId::new(SOURCE)).unwrap();
    open_path(cx, window, &first);
    open_path(cx, window, &second);
    draw(cx, window);

    let panel_view = consoles(cx);
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), false),
            ("PetClinic (console 2)".to_owned(), true),
        ],
        "the panel lists the open consoles and marks the active tab"
    );

    click(cx, window, "stripe-s-database-consoles");
    draw(cx, window);
    window
        .update(cx, |workspace, _, _| {
            assert!(
                workspace.tool_open(DATABASE_CONSOLES_TOOL),
                "the stripe button opens the consoles panel"
            );
            assert!(
                !workspace.tool_open(DATABASE_TOOL),
                "the left dock now shows the consoles instead of the tree"
            );
        })
        .unwrap();
    assert!(
        shown(cx, window, "database-consoles-panel"),
        "the consoles panel is drawn in the left dock"
    );
    assert!(shown(cx, window, "database-consoles-row-0"));
    assert!(shown(cx, window, "database-consoles-row-1"));

    click(cx, window, "database-consoles-row-0");
    draw(cx, window);
    window
        .update(cx, |workspace, _, _| {
            assert_eq!(
                workspace.active_path().as_deref(),
                Some(first.as_path()),
                "a click on a row switches the window to that console"
            );
        })
        .unwrap();
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.active_for_test(cx)),
        Some("PetClinic".to_owned()),
        "the highlight moves to the clicked console"
    );
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), true),
            ("PetClinic (console 2)".to_owned(), false),
        ]
    );

    let third = database::new_console(&state, &SourceId::new(SOURCE)).unwrap();
    open_path(cx, window, &third);
    draw(cx, window);
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), false),
            ("PetClinic (console 2)".to_owned(), false),
            ("PetClinic (console 3)".to_owned(), true),
        ],
        "a newly opened console joins the list and becomes active"
    );
    assert!(shown(cx, window, "database-consoles-row-2"));

    click(cx, window, "database-consoles-row-1");
    draw(cx, window);
    window
        .update(cx, |workspace, window, cx| {
            assert_eq!(workspace.active_path().as_deref(), Some(second.as_path()));
            workspace.close_active_tab(window, cx);
        })
        .unwrap();
    draw(cx, window);
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), false),
            ("PetClinic (console 3)".to_owned(), true),
        ],
        "a closed console leaves the list"
    );

    click(cx, window, "stripe-s-database-consoles");
    settle(cx, window);
    window
        .update(cx, |workspace, _, _| {
            assert!(
                !workspace.tool_open(DATABASE_CONSOLES_TOOL),
                "a second click on the stripe button hides the dock"
            );
        })
        .unwrap();

    click(cx, window, "stripe-s-database");
    settle(cx, window);
    window
        .update(cx, |workspace, _, _| {
            assert!(
                workspace.tool_open(DATABASE_TOOL),
                "the Database button still opens the tree"
            );
        })
        .unwrap();
    assert!(shown(cx, window, "database-panel"));

    click(cx, window, "stripe-s-database-consoles");
    settle(cx, window);
    window
        .update(cx, |workspace, window, cx| {
            assert!(workspace.tool_open(DATABASE_CONSOLES_TOOL));
            for path in [first, second, third] {
                workspace.close_tab_of(&path, window, cx);
            }
        })
        .unwrap();
    draw(cx, window);
    assert!(
        panel_view
            .read_with(cx, |view, cx| view.rows_for_test(cx))
            .is_empty(),
        "closing every console leaves an empty list"
    );
    assert!(
        shown(cx, window, "database-consoles-empty"),
        "the empty state is drawn when no console is open"
    );
}
