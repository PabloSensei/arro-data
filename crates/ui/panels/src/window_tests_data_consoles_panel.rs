//! T-2079, T-2090: the SQL Consoles tool window lists every console file of every source,
//! open or closed, marks the open ones and the active tab, switches or opens a console on
//! a click, creates a new console and opens the DataGrip import window. The left stripe
//! opens it beside the Database tree, and its list follows new, switched and closed tabs.
//!
//! `cargo test -p panels window_tests_data_consoles_panel`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::Path;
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
use crate::database_datagrip::DataGripImportModal;
use crate::window_tests::{click, draw, open_path, press, sample_project};
use crate::window_tests_data::{open_data_window, panel};
use crate::window_tests_run::wait_for;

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

fn modal_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<DataGripImportModal>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DataGripImportModal>().ok())
}

fn wait_active(cx: &mut TestAppContext, window: WindowHandle<Workspace>, path: &Path) {
    let wanted = path.to_path_buf();
    wait_for(cx, "the active console tab", |cx| {
        draw(cx, window);
        window
            .read_with(cx, |workspace, _| {
                workspace.active_path().as_deref() == Some(wanted.as_path())
            })
            .unwrap_or(false)
    });
    draw(cx, window);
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
    fs::create_dir_all(&root).unwrap();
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
    let third = database::new_console(&state, &SourceId::new(SOURCE)).unwrap();
    open_path(cx, window, &first);
    open_path(cx, window, &second);
    draw(cx, window);

    let panel_view = consoles(cx);
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), true, false),
            ("PetClinic (console 2)".to_owned(), true, true),
            ("PetClinic (console 3)".to_owned(), false, false),
        ],
        "the panel lists every console and marks the open ones and the active tab"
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
    assert!(shown(cx, window, "database-consoles-row-2"));
    assert!(shown(cx, window, "database-consoles-new"));
    assert!(shown(cx, window, "database-consoles-import"));

    click(cx, window, "database-consoles-row-0");
    draw(cx, window);
    window
        .update(cx, |workspace, _, _| {
            assert_eq!(
                workspace.active_path().as_deref(),
                Some(first.as_path()),
                "a click on an open console switches the window to it"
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
            ("PetClinic".to_owned(), true, true),
            ("PetClinic (console 2)".to_owned(), true, false),
            ("PetClinic (console 3)".to_owned(), false, false),
        ]
    );

    click(cx, window, "database-consoles-row-2");
    wait_active(cx, window, &third);
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), true, false),
            ("PetClinic (console 2)".to_owned(), true, false),
            ("PetClinic (console 3)".to_owned(), true, true),
        ],
        "a click on a closed console opens its tab and makes it active"
    );
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.active_for_test(cx)),
        Some("PetClinic (console 3)".to_owned())
    );

    window
        .update(cx, |workspace, window, cx| {
            assert_eq!(workspace.active_path().as_deref(), Some(third.as_path()));
            workspace.close_active_tab(window, cx);
        })
        .unwrap();
    draw(cx, window);
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), true, false),
            ("PetClinic (console 2)".to_owned(), true, true),
            ("PetClinic (console 3)".to_owned(), false, false),
        ],
        "a closed console stays in the list as closed and is no longer active"
    );

    click(cx, window, "database-consoles-new");
    let fourth = state
        .join("database")
        .join("console")
        .join(SOURCE)
        .join("console-4.sql");
    wait_active(cx, window, &fourth);
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), true, false),
            ("PetClinic (console 2)".to_owned(), true, false),
            ("PetClinic (console 3)".to_owned(), false, false),
            ("PetClinic (console 4)".to_owned(), true, true),
        ],
        "the New Console button creates another console and opens it active"
    );

    click(cx, window, "database-consoles-import");
    draw(cx, window);
    assert!(
        modal_of(cx, window).is_some(),
        "the Import DataGrip button opens the import window"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        modal_of(cx, window).is_none(),
        "Escape closes the Import DataGrip Consoles window"
    );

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
            ("PetClinic".to_owned(), true, false),
            ("PetClinic (console 2)".to_owned(), false, false),
            ("PetClinic (console 3)".to_owned(), false, false),
            ("PetClinic (console 4)".to_owned(), true, true),
        ],
        "closing the tab of the second console keeps its row as closed"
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
            for path in [first, second, third, fourth] {
                workspace.close_tab_of(&path, window, cx);
            }
        })
        .unwrap();
    draw(cx, window);
    assert_eq!(
        panel_view.read_with(cx, |view, cx| view.rows_for_test(cx)),
        vec![
            ("PetClinic".to_owned(), false, false),
            ("PetClinic (console 2)".to_owned(), false, false),
            ("PetClinic (console 3)".to_owned(), false, false),
            ("PetClinic (console 4)".to_owned(), false, false),
        ],
        "closing every tab leaves every console in the list as closed"
    );
    assert!(
        panel_view
            .read_with(cx, |view, cx| view.active_for_test(cx))
            .is_none(),
        "no console is active after every tab closes"
    );

    fs::remove_dir_all(state.join("database").join("console")).unwrap();
    panel_view.update(cx, |_, cx| cx.notify());
    draw(cx, window);
    assert!(
        panel_view
            .read_with(cx, |view, cx| view.rows_for_test(cx))
            .is_empty(),
        "when no console file exists the list is empty"
    );
    assert!(
        shown(cx, window, "database-consoles-empty"),
        "the empty state is drawn when there is no console at all"
    );
}

#[gpui::test]
fn an_empty_consoles_panel_asks_for_a_source_when_creating_a_console(cx: &mut TestAppContext) {
    let state = sample_project("data-window-consoles-empty");
    let root = state.join("workspace");
    fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state.clone(), root);
    draw(cx, window);

    click(cx, window, "stripe-s-database-consoles");
    draw(cx, window);
    assert!(
        shown(cx, window, "database-consoles-empty"),
        "the empty state is drawn without any console file"
    );

    click(cx, window, "database-consoles-new");
    draw(cx, window);
    assert_eq!(
        panel(cx).read_with(cx, |panel, _| panel.status_for_test()),
        Some("Add a data source first.".to_owned()),
        "New Console without a source tells the user to add one"
    );
    assert!(!state.join("database").join("console").exists());
}
