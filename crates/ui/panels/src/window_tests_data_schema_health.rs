//! T-2122: a schema reading that fails takes its "Reading the schema…" line away and tells
//! why the schema is not read; the old or cached tables stay on screen and another reading
//! can still replace them. An answer of an older reading does not break the current one.
//!
//! `cargo test -p panels window_tests_data_schema_health`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, Event, ResultSet, Schema, Source, SourceId, Table, TableKind,
};
use ui_kit::gpui::{self, TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_tree::Entry;
use crate::window_tests::{click, draw, open_window, sample_project};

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

fn column(name: &str, type_name: &str, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Integer,
        nullable: !primary_key,
        primary_key,
    }
}

fn table(name: &str) -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: name.into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", true),
            column("NAME", "VARCHAR(40)", false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

fn owners() -> Table {
    table("OWNERS")
}

fn vets() -> Table {
    table("VETS")
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

fn entries(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<Entry> {
    panel.read_with(cx, |panel, _| panel.tree_entries_for_test())
}

fn has_table(rows: &[Entry], name: &str) -> bool {
    rows.iter()
        .any(|row| row.id == format!("database-table-{name}"))
}

fn reading(rows: &[Entry]) -> bool {
    rows.iter()
        .any(|row| row.id == format!("database-reading-{SOURCE}"))
}

fn schema_error(id: u64, message: &str) -> Event {
    Event::Error {
        id,
        sql_state: None,
        code: None,
        message: message.into(),
        cancelled: false,
    }
}

fn schema_done(id: u64, current_schema: Option<&str>, databases: Vec<String>) -> Event {
    Event::SchemaDone {
        id,
        truncated: false,
        partial: false,
        current_schema: current_schema.map(str::to_owned),
        databases,
    }
}

/// Opens the Database tool with a scripted source and opens it in the tree.
fn open_source(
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
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    (window, panel)
}

#[ui_kit::gpui::test]
fn a_failed_schema_reading_takes_the_notice_away_and_reports_the_error(cx: &mut TestAppContext) {
    let (window, panel) = open_source(cx, "data-schema-health-failed", Vec::new());
    let id = panel.update(cx, |panel, cx| {
        panel.begin_schema_request_for_test(&SourceId::new(SOURCE), cx)
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        reading(&rows),
        "the source does not show its reading: {rows:#?}"
    );

    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            schema_error(id, "permission denied"),
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        !reading(&rows),
        "a failed reading stays on screen: {rows:#?}"
    );
    assert!(
        !panel.read_with(cx, |panel, _| panel
            .schema_loading_for_test(&SourceId::new(SOURCE))),
        "a failed reading stays marked as loading"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.last_error()),
        Some("The schema is not read: permission denied".to_owned())
    );

    // Another reading after the error works and brings its tables.
    panel.update(cx, |panel, cx| {
        let id = panel.begin_schema_request_for_test(&SourceId::new(SOURCE), cx);
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::Schema {
                id,
                schema: Schema {
                    catalog: None,
                    schema: "PUBLIC".into(),
                    tables: vec![vets()],
                },
            },
            cx,
        );
        panel.answer_for_test(
            SourceId::new(SOURCE),
            schema_done(id, Some("PUBLIC"), Vec::new()),
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "VETS"),
        "a reading after the error does not bring its tables: {rows:#?}"
    );
    assert!(!reading(&rows), "the finished reading stays on screen");
}

#[ui_kit::gpui::test]
fn a_failed_schema_reading_keeps_the_tables_on_screen(cx: &mut TestAppContext) {
    let (window, panel) = open_source(cx, "data-schema-health-tables", vec![owners()]);
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "OWNERS"),
        "the source does not show its table: {rows:#?}"
    );

    let id = panel.update(cx, |panel, cx| {
        panel.begin_schema_request_for_test(&SourceId::new(SOURCE), cx)
    });
    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            schema_error(id, "permission denied"),
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "OWNERS"),
        "a failed reading dropped the shown table: {rows:#?}"
    );
    assert!(
        !reading(&rows),
        "a failed reading shows a reading notice: {rows:#?}"
    );
    assert!(
        !panel.read_with(cx, |panel, _| panel
            .schema_loading_for_test(&SourceId::new(SOURCE))),
        "a failed reading stays marked as loading"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.last_error()),
        Some("The schema is not read: permission denied".to_owned())
    );

    // A successful reading replaces the kept tables.
    panel.update(cx, |panel, cx| {
        let id = panel.begin_schema_request_for_test(&SourceId::new(SOURCE), cx);
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::Schema {
                id,
                schema: Schema {
                    catalog: None,
                    schema: "PUBLIC".into(),
                    tables: vec![vets()],
                },
            },
            cx,
        );
        panel.answer_for_test(
            SourceId::new(SOURCE),
            schema_done(id, Some("PUBLIC"), Vec::new()),
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "VETS"),
        "the next reading does not replace the kept table: {rows:#?}"
    );
    assert!(
        !has_table(&rows, "OWNERS"),
        "the old table stays after the next reading: {rows:#?}"
    );
}

#[ui_kit::gpui::test]
fn a_stale_schema_error_does_not_stop_the_current_reading(cx: &mut TestAppContext) {
    let (window, panel) = open_source(cx, "data-schema-health-stale", Vec::new());
    let (stale, current) = panel.update(cx, |panel, cx| {
        let stale = panel.begin_schema_request_for_test(&SourceId::new(SOURCE), cx);
        let current = panel.begin_schema_request_for_test(&SourceId::new(SOURCE), cx);
        (stale, current)
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        reading(&rows),
        "the source does not show its reading: {rows:#?}"
    );

    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            schema_error(stale, "permission denied"),
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        reading(&rows),
        "a stale error took the current reading away: {rows:#?}"
    );
    assert!(
        panel.read_with(cx, |panel, _| panel
            .schema_loading_for_test(&SourceId::new(SOURCE))),
        "a stale error cleared the current loading"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.last_error()),
        None,
        "a stale error was recorded as the current one"
    );

    // The answer of the older reading does not replace the current one either.
    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            schema_done(stale, Some("OLD"), vec!["old_db".into()]),
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        reading(&rows),
        "a stale schema-done ended the current reading: {rows:#?}"
    );

    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::Schema {
                id: current,
                schema: Schema {
                    catalog: None,
                    schema: "PUBLIC".into(),
                    tables: vec![vets()],
                },
            },
            cx,
        );
        panel.answer_for_test(
            SourceId::new(SOURCE),
            schema_done(current, Some("PUBLIC"), Vec::new()),
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "VETS"),
        "the current reading did not finish: {rows:#?}"
    );
    assert!(!reading(&rows), "the finished reading stays on screen");
}
