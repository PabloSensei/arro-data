//! T-2101: the schema of a source is cached in the state folder, so its tables show at once
//! after a restart and a background reading keeps them on screen until the new schema is
//! whole.
//!
//! `cargo test -p panels window_tests_data_schema_cache`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, Event, ResultSet, Schema, Source, SourceId, SourceSchemaCache,
    SourceStore, Table, TableKind,
};
use ui_kit::gpui::{self, TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_tree::Entry;
use crate::window_tests::{
    click, draw, open_window, open_window_with_state, project_setup, sample_project, scratch,
    wait_for_signal,
};
use crate::window_tests_database_sources::StandIn;

const SOURCE: &str = "owners";

fn source(url: &str) -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind: DriverKind::H2,
        url: url.into(),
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

/// Opens the Database tool with a scripted source that shows the given tables.
fn open_scripted(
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
            source("mem:petclinic"),
            tables,
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    wait_for_signal(cx, "the tables of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            !panel.tables(&SourceId::new(SOURCE)).is_empty()
        })
    });
    draw(cx, window);
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    (window, panel)
}

#[ui_kit::gpui::test]
fn the_cached_schema_survives_a_restart_and_shows_at_once(cx: &mut TestAppContext) {
    let root = sample_project("data-schema-cache-restart");
    let state_dir = scratch("state-data-schema-cache-restart");
    let saved = source("jdbc:h2:mem:owners");
    let store = SourceStore {
        sources: vec![saved.clone()],
        tree_width: None,
    };
    store.save(&state_dir).unwrap();
    let cache = SourceSchemaCache {
        url: saved.url.clone(),
        kind: saved.kind,
        tables: vec![owners()],
        databases: Vec::new(),
        current_schema: Some("PUBLIC".into()),
        database_tables: BTreeMap::new(),
    };
    database::save_schema_cache(&state_dir, &saved, &cache).unwrap();

    let window = open_window_with_state(
        cx,
        root,
        project_setup(scratch("cache-data-schema-cache-restart")),
        state_dir,
    );
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    wait_for_signal(cx, "the saved sources", |cx| {
        panel.read_with(cx, |panel, _| !panel.sources().is_empty())
    });
    // The source has no driver, so no connection can hide the cached tables behind an error.
    panel.update(cx, |panel, _| {
        panel.set_support_for_test(StandIn::support("data-schema-cache-restart-support"));
    });
    // The schema cache is read in the background once the sources are on screen.
    wait_for_signal(cx, "the cached schema of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .tables(&SourceId::new(SOURCE))
                .iter()
                .any(|table| table.name == "OWNERS")
        })
    });
    draw(cx, window);

    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "OWNERS"),
        "the cached table is not shown after the restart: {rows:#?}"
    );
    assert!(
        !reading(&rows),
        "the cached table shows a reading notice: {rows:#?}"
    );

    // Collapsing and expanding the source keeps the cached table.
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "OWNERS"),
        "the cached table went away after another expand: {rows:#?}"
    );
    assert!(
        !reading(&rows),
        "another expand shows a reading notice over the cache: {rows:#?}"
    );
}

#[ui_kit::gpui::test]
fn a_background_refresh_keeps_the_shown_tables_until_the_new_schema_is_whole(
    cx: &mut TestAppContext,
) {
    let (window, panel) = open_scripted(cx, "data-schema-cache-refresh", vec![owners()]);
    let saved = source("mem:petclinic");
    let state_dir = panel.read_with(cx, |panel, _| panel.state_dir_for_test());

    panel.update(cx, |panel, cx| {
        panel.begin_schema_refresh_for_test(&SourceId::new(SOURCE), cx);
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "OWNERS"),
        "the shown table is gone while the reading runs: {rows:#?}"
    );
    assert!(
        !reading(&rows),
        "a reading with tables on screen shows the reading notice: {rows:#?}"
    );

    // The new tables stay in the staging buffer until the reading is done.
    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::Schema {
                id: 0,
                schema: Schema {
                    catalog: None,
                    schema: "PUBLIC".into(),
                    tables: vec![vets()],
                },
            },
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "OWNERS"),
        "a partial reading replaced the shown table: {rows:#?}"
    );
    assert!(
        !has_table(&rows, "VETS"),
        "a partial reading mixed its table into the shown list: {rows:#?}"
    );
    assert!(
        !reading(&rows),
        "a partial reading shows the reading notice over the tables: {rows:#?}"
    );

    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::SchemaDone {
                id: 0,
                truncated: false,
                partial: false,
                current_schema: Some("PUBLIC".into()),
                databases: Vec::new(),
            },
            cx,
        );
    });
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "VETS"),
        "the finished reading does not replace the tables: {rows:#?}"
    );
    assert!(
        !has_table(&rows, "OWNERS"),
        "the old table stays after the finished reading: {rows:#?}"
    );
    wait_for_signal(cx, "the saved schema cache", |_| {
        database::load_schema_cache(&state_dir, &saved)
            .is_some_and(|cache| cache.tables.iter().any(|table| table.name == "VETS"))
    });

    // Explicit Refresh Schema keeps the tables on screen as well.
    panel.update(cx, |panel, cx| {
        panel.begin_schema_refresh_for_test(&SourceId::new(SOURCE), cx);
    });
    click(cx, window, "database-refresh");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        has_table(&rows, "VETS"),
        "Refresh Schema hid the loaded tables: {rows:#?}"
    );
    assert!(
        !reading(&rows),
        "Refresh Schema shows the reading notice over the loaded tables: {rows:#?}"
    );
}

#[ui_kit::gpui::test]
fn a_schema_cached_for_another_address_is_not_shown(cx: &mut TestAppContext) {
    let root = sample_project("data-schema-cache-moved");
    let state_dir = scratch("state-data-schema-cache-moved");
    let old = source("jdbc:h2:mem:old");
    let cache = SourceSchemaCache {
        url: old.url.clone(),
        kind: old.kind,
        tables: vec![owners()],
        databases: Vec::new(),
        current_schema: None,
        database_tables: BTreeMap::new(),
    };
    database::save_schema_cache(&state_dir, &old, &cache).unwrap();
    let moved = source("jdbc:h2:mem:moved");
    let store = SourceStore {
        sources: vec![moved.clone()],
        tree_width: None,
    };
    store.save(&state_dir).unwrap();
    assert_eq!(database::load_schema_cache(&state_dir, &moved), None);

    let window = open_window_with_state(
        cx,
        root,
        project_setup(scratch("cache-data-schema-cache-moved")),
        state_dir,
    );
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    wait_for_signal(cx, "the saved sources", |cx| {
        panel.read_with(cx, |panel, _| !panel.sources().is_empty())
    });
    panel.update(cx, |panel, _| {
        panel.set_support_for_test(StandIn::support("data-schema-cache-moved-support"));
    });
    draw(cx, window);
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        !has_table(&rows, "OWNERS"),
        "the schema of another address is shown: {rows:#?}"
    );
}
