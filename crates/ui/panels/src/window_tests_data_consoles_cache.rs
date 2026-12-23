//! T-2125: the SQL Consoles panel caches its list of consoles and the open/active marks
//! until the database panel or the workspace notifies, so typing in the filter redraws
//! without rescanning the console folders.
//!
//! `cargo test -p panels window_tests_data_consoles_cache`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::database_consoles::{ActiveDatabaseConsoles, DatabaseConsolesPanel};
use crate::window_tests::{click, draw, press, sample_project, type_text};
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

fn rows_of(
    cx: &mut TestAppContext,
    view: &gpui::Entity<DatabaseConsolesPanel>,
) -> Vec<(String, bool, bool)> {
    view.read_with(cx, |view, cx| view.rows_for_test(cx))
}

fn builds_of(cx: &mut TestAppContext, view: &gpui::Entity<DatabaseConsolesPanel>) -> usize {
    view.read_with(cx, |view, _| view.cache_builds_for_test())
}

#[gpui::test]
fn the_consoles_panel_reuses_its_snapshot_until_panels_change(cx: &mut TestAppContext) {
    let state = sample_project("data-window-consoles-cache");
    let root = state.join("workspace");
    fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state.clone(), root);
    draw(cx, window);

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

    click(cx, window, "stripe-s-database-consoles");
    draw(cx, window);
    let view = consoles(cx);
    assert!(shown(cx, window, "database-consoles-panel"));
    assert_eq!(
        rows_of(cx, &view),
        vec![("PetClinic".to_owned(), false, false)]
    );
    let initial_builds = builds_of(cx, &view);
    assert!(initial_builds >= 1, "the first frame builds the snapshot");

    // Typing in the filter redraws the panel on every character without a rescan.
    click(cx, window, "database-consoles-filter");
    draw(cx, window);
    for character in ["z", "z", "z"] {
        type_text(cx, window, character);
        draw(cx, window);
    }
    assert_eq!(
        view.read_with(cx, |view, _| view.filter_for_test().to_owned()),
        "zzz"
    );
    assert!(rows_of(cx, &view).is_empty());
    assert!(shown(cx, window, "database-consoles-empty"));
    assert_eq!(
        builds_of(cx, &view),
        initial_builds,
        "filtering the cached snapshot does not scan the console folders again"
    );

    for _ in 0..3 {
        press(cx, window, "backspace");
        draw(cx, window);
    }
    assert_eq!(
        view.read_with(cx, |view, _| view.filter_for_test().to_owned()),
        ""
    );
    assert_eq!(
        rows_of(cx, &view),
        vec![("PetClinic".to_owned(), false, false)]
    );
    assert_eq!(builds_of(cx, &view), initial_builds);

    type_text(cx, window, "pet");
    draw(cx, window);
    assert_eq!(
        rows_of(cx, &view),
        vec![("PetClinic".to_owned(), false, false)]
    );
    assert_eq!(builds_of(cx, &view), initial_builds);

    press(cx, window, "escape");
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.filter_for_test().to_owned()),
        ""
    );
    assert_eq!(
        rows_of(cx, &view),
        vec![("PetClinic".to_owned(), false, false)]
    );
    assert_eq!(builds_of(cx, &view), initial_builds);

    // A new console notifies the database panel, which drops the snapshot.
    let before_new = builds_of(cx, &view);
    click(cx, window, "database-consoles-new");
    let second = state
        .join("database")
        .join("console")
        .join(SOURCE)
        .join("console-2.sql");
    wait_for(cx, "the new console row", |cx| {
        draw(cx, window);
        rows_of(cx, &view)
            == vec![
                ("PetClinic".to_owned(), false, false),
                ("PetClinic (console 2)".to_owned(), true, true),
            ]
    });
    assert!(second.is_file());
    let after_new = builds_of(cx, &view);
    assert!(
        after_new > before_new,
        "creating a console rebuilds the snapshot: {before_new} -> {after_new}"
    );

    // Opening the first console changes the workspace and marks it active.
    let before_open = builds_of(cx, &view);
    click(cx, window, "database-consoles-row-0");
    wait_for(cx, "the first console active", |cx| {
        draw(cx, window);
        rows_of(cx, &view)
            == vec![
                ("PetClinic".to_owned(), true, true),
                ("PetClinic (console 2)".to_owned(), true, false),
            ]
    });
    let after_open = builds_of(cx, &view);
    assert!(
        after_open > before_open,
        "switching the active tab rebuilds the snapshot: {before_open} -> {after_open}"
    );

    // Closing the active tab returns the active mark to the other open console.
    let before_close = builds_of(cx, &view);
    window
        .update(cx, |workspace, window, cx| {
            assert_eq!(workspace.active_path().as_deref(), Some(first.as_path()));
            workspace.close_active_tab(window, cx);
        })
        .unwrap();
    wait_for(cx, "the closed console mark", |cx| {
        draw(cx, window);
        rows_of(cx, &view)
            == vec![
                ("PetClinic".to_owned(), false, false),
                ("PetClinic (console 2)".to_owned(), true, true),
            ]
    });
    let after_close = builds_of(cx, &view);
    assert!(
        after_close > before_close,
        "closing a tab rebuilds the snapshot: {before_close} -> {after_close}"
    );

    // A database notification alone also drops the cached snapshot.
    let before_notify = builds_of(cx, &view);
    database.update(cx, |_, cx| cx.notify());
    draw(cx, window);
    assert!(
        builds_of(cx, &view) > before_notify,
        "a database panel notification rebuilds the snapshot"
    );
}
