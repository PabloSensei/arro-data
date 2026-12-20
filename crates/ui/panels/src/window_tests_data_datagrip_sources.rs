//! T-2104: importing the data sources of DataGrip. The Database window finds the
//! connections under a temporary DataGrip root, offers them in the Import DataGrip Data
//! Sources window, creates the chosen ones, records the mapping of their DataGrip ids and
//! skips the ones the project already has. Imported consoles use the recorded mapping
//! before matching the DataGrip source name.
//!
//! `cargo test -p panels window_tests_data_datagrip_sources`
//!
//! No test reads the real configuration folders of DataGrip or the real state of the user.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use database::{DriverKind, Source, SourceId, SourceStore};
use test_support::TempDir;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::data_window::DataGripRoots;
use crate::database_datagrip::DataGripImportModal;
use crate::database_datagrip_sources::DataGripSourcesModal;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{click, draw, press};
use crate::window_tests_data::open_data_window;
use crate::window_tests_run::wait_for;

const UUID: &str = "11111111-1111-1111-1111-111111111111";
const SECOND_UUID: &str = "22222222-2222-2222-2222-222222222222";
const EXISTING_UUID: &str = "33333333-3333-3333-3333-333333333333";
const EMPTY_UUID: &str = "44444444-4444-4444-4444-444444444444";

fn write(path: &Path, text: &str) {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory).unwrap();
    }
    fs::write(path, text).unwrap();
}

fn source(id: &str, name: &str, kind: DriverKind, url: &str) -> Source {
    Source {
        id: SourceId::new(id),
        name: name.to_owned(),
        kind,
        url: url.to_owned(),
        user: String::new(),
        module: None,
        driver_jar: None,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Arro Data window over a state folder of its own and a project root inside it.
fn open(cx: &mut TestAppContext, state: &Path) -> WindowHandle<Workspace> {
    let root = state.join("workspace");
    fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state.to_path_buf(), root);
    draw(cx, window);
    cx.run_until_parked();
    draw(cx, window);
    window
}

fn sources_modal_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<DataGripSourcesModal>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DataGripSourcesModal>().ok())
}

fn consoles_modal_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<DataGripImportModal>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DataGripImportModal>().ok())
}

fn run_command(cx: &mut TestAppContext, window: WindowHandle<Workspace>, command: &'static str) {
    window
        .update(cx, |workspace, window, cx| {
            assert!(workspace.run_command(command, window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

/// A DataGrip configuration folder with two new connections, one the project already has
/// by address and a self-closing one without an address.
fn sources_fixture(name: &str) -> TempDir {
    let directory = TempDir::new(name);
    write(
        &directory.path().join("options").join("dataSources.xml"),
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <application>\n\
             <component name=\"DataSourceManagerImpl\">\n\
             <data-source source=\"LOCAL\" name=\"Shop DB\" uuid=\"{UUID}\">\n\
               <driver-ref>postgresql</driver-ref>\n\
               <jdbc-url>jdbc:postgresql://localhost:5432/shop?ssl=true&amp;mode=require</jdbc-url>\n\
               <user-name>shop_user</user-name>\n\
               <password>never-read</password>\n\
             </data-source>\n\
             <data-source source=\"LOCAL\" name=\"Local Notes\" uuid=\"{SECOND_UUID}\">\n\
               <driver-ref>sqlite</driver-ref>\n\
               <jdbc-url>jdbc:sqlite:C:/data/notes.db</jdbc-url>\n\
               <user-name></user-name>\n\
             </data-source>\n\
             <data-source source=\"LOCAL\" name=\"Already Here\" uuid=\"{EXISTING_UUID}\">\n\
               <driver-ref>postgresql</driver-ref>\n\
               <jdbc-url>jdbc:postgresql://localhost:5432/existing</jdbc-url>\n\
               <user-name>existing_user</user-name>\n\
             </data-source>\n\
             <data-source source=\"LOCAL\" name=\"No Address\" uuid=\"{EMPTY_UUID}\" />\n\
             </component>\n\
             </application>\n"
        ),
    );
    directory
}

/// A DataGrip configuration folder with one connection and one console in its folder.
fn console_fixture(name: &str, uuid: &str, source_name: &str, url: &str, sql: &str) -> TempDir {
    let directory = TempDir::new(name);
    write(
        &directory.path().join("options").join("dataSources.xml"),
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <application>\n\
             <data-source source=\"LOCAL\" name=\"{source_name}\" uuid=\"{uuid}\">\n\
               <driver-ref>postgresql</driver-ref>\n\
               <jdbc-url>{url}</jdbc-url>\n\
             </data-source>\n\
             </application>\n"
        ),
    );
    write(
        &directory
            .path()
            .join("consoles")
            .join("db")
            .join(uuid)
            .join("console.sql"),
        sql,
    );
    directory
}

#[gpui::test]
fn datagrip_sources_modal_imports_sources_records_mapping_and_skips_duplicates(
    cx: &mut TestAppContext,
) {
    let data = sources_fixture("data-datagrip-sources-root");
    let state = TempDir::new("data-datagrip-sources-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(
            vec![source(
                "existing",
                "Existing",
                DriverKind::PostgreSql,
                "jdbc:postgresql://localhost:5432/existing",
            )],
            cx,
        );
    });
    draw(cx, window);

    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);

    run_command(cx, window, "database.import_datagrip_sources");
    let modal =
        sources_modal_of(cx, window).expect("the Import DataGrip Data Sources window is open");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.names_for_test()),
        ["Local Notes", "Shop DB"],
        "the existing connection and the one without an address are not offered"
    );
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [true, true]
    );
    assert!(modal.read_with(cx, |modal, _| modal.can_import_for_test()));

    click(cx, window, "datagrip-sources-row-1");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [true, false],
        "a click on a row toggles its checkbox"
    );
    click(cx, window, "datagrip-sources-row-1");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [true, true]
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        sources_modal_of(cx, window).is_none(),
        "Escape closes the window"
    );

    run_command(cx, window, "database.import_datagrip_sources");
    assert!(sources_modal_of(cx, window).is_some());
    click(cx, window, "datagrip-sources-import");
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        sources_modal_of(cx, window).is_none(),
        "the window closes after the import"
    );
    assert_eq!(
        panel
            .read_with(cx, |panel, _| panel.status_for_test())
            .as_deref(),
        Some("Imported 2 DataGrip data source(s).")
    );

    let sources = panel.read_with(cx, |panel, _| panel.sources());
    assert_eq!(sources.len(), 3, "two new sources were added: {sources:?}");
    let shop = sources
        .iter()
        .find(|source| source.name == "Shop DB")
        .expect("the PostgreSQL source was added");
    assert_eq!(shop.kind, DriverKind::PostgreSql);
    assert_eq!(
        shop.url,
        "jdbc:postgresql://localhost:5432/shop?ssl=true&mode=require"
    );
    assert_eq!(shop.user, "shop_user");
    assert_eq!(shop.module, None);
    assert_eq!(shop.driver_jar, None);
    let notes = sources
        .iter()
        .find(|source| source.name == "Local Notes")
        .expect("the SQLite source was added");
    assert_eq!(notes.kind, DriverKind::Sqlite);
    assert_eq!(notes.url, "jdbc:sqlite:C:/data/notes.db");
    assert_eq!(notes.user, "");
    assert_eq!(
        sources
            .iter()
            .filter(|source| source.name == "Existing")
            .count(),
        1,
        "the existing source is not duplicated"
    );

    let imported = database::datagrip::imported_sources(state.path());
    assert_eq!(
        imported.get(UUID).map(String::as_str),
        Some(shop.id.as_str())
    );
    assert_eq!(
        imported.get(SECOND_UUID).map(String::as_str),
        Some(notes.id.as_str())
    );
    assert_eq!(
        imported.get(EXISTING_UUID).map(String::as_str),
        Some("existing"),
        "the source that matches an existing one maps to it"
    );

    wait_for(cx, "the saved sources", |_| {
        SourceStore::load(state.path()).sources.len() == 3
    });
    let saved = SourceStore::load(state.path());
    assert!(
        saved.sources.iter().any(|source| source.name == "Shop DB")
            && saved
                .sources
                .iter()
                .any(|source| source.name == "Local Notes"),
        "the new sources are in sources.json: {:?}",
        saved.sources
    );

    run_command(cx, window, "database.import_datagrip_sources");
    assert!(
        sources_modal_of(cx, window).is_none(),
        "a repeat lookup offers no window"
    );
    assert_eq!(
        panel
            .read_with(cx, |panel, _| panel.status_for_test())
            .as_deref(),
        Some("No new DataGrip data sources were found.")
    );
}

#[gpui::test]
fn a_console_targets_the_source_mapped_by_its_datagrip_uuid(cx: &mut TestAppContext) {
    let data = console_fixture(
        "data-datagrip-console-mapped-root",
        UUID,
        "DataGrip Shop",
        "jdbc:postgresql://localhost:5432/datagrip",
        "SELECT 1;\n",
    );
    let state = TempDir::new("data-datagrip-console-mapped-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(
            vec![
                source(
                    "local-shop",
                    "Renamed Shop",
                    DriverKind::PostgreSql,
                    "jdbc:postgresql://localhost:5432/local",
                ),
                source(
                    "same-name",
                    "DataGrip Shop",
                    DriverKind::PostgreSql,
                    "jdbc:postgresql://localhost:5432/same",
                ),
            ],
            cx,
        );
        // Even when another source is selected and has the DataGrip name, the mapping wins.
        panel.select_source_for_test(Some(SourceId::new("same-name")), cx);
    });
    database::datagrip::record_imported_source(state.path(), UUID, &SourceId::new("local-shop"))
        .unwrap();
    draw(cx, window);

    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);

    run_command(cx, window, "database.import_datagrip");
    let modal = consoles_modal_of(cx, window).expect("the Import DataGrip Consoles window is open");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.target_for_test()),
        Some(SourceId::new("local-shop")),
        "the mapped source is the target before the name match and the selected source"
    );
    click(cx, window, "datagrip-import-confirm");
    cx.run_until_parked();
    draw(cx, window);
    assert!(consoles_modal_of(cx, window).is_none());
    assert_eq!(
        fs::read_to_string(
            state
                .path()
                .join("database")
                .join("console")
                .join("local-shop")
                .join("datagrip-console.sql")
        )
        .unwrap(),
        "SELECT 1;\n",
        "the console lands in the mapped source"
    );
    assert!(
        !state
            .path()
            .join("database")
            .join("console")
            .join("same-name")
            .exists(),
        "the source with the DataGrip name stays empty"
    );
}

#[gpui::test]
fn a_console_without_a_mapping_still_targets_the_source_with_its_name(cx: &mut TestAppContext) {
    let data = console_fixture(
        "data-datagrip-console-named-root",
        SECOND_UUID,
        "Reporting",
        "jdbc:postgresql://localhost:5432/reporting",
        "SELECT 2;\n",
    );
    let state = TempDir::new("data-datagrip-console-named-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(
            vec![
                source(
                    "other",
                    "Other",
                    DriverKind::PostgreSql,
                    "jdbc:postgresql://localhost:5432/other",
                ),
                source(
                    "reporting",
                    "Reporting",
                    DriverKind::PostgreSql,
                    "jdbc:postgresql://localhost:5432/local-reporting",
                ),
            ],
            cx,
        );
        panel.select_source_for_test(Some(SourceId::new("other")), cx);
    });
    draw(cx, window);

    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);

    run_command(cx, window, "database.import_datagrip");
    let modal = consoles_modal_of(cx, window).expect("the Import DataGrip Consoles window is open");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.target_for_test()),
        Some(SourceId::new("reporting")),
        "without a mapping the source with the DataGrip name is still the target"
    );
    click(cx, window, "datagrip-import-confirm");
    cx.run_until_parked();
    draw(cx, window);
    assert!(consoles_modal_of(cx, window).is_none());
    assert_eq!(
        fs::read_to_string(
            state
                .path()
                .join("database")
                .join("console")
                .join("reporting")
                .join("datagrip-console.sql")
        )
        .unwrap(),
        "SELECT 2;\n"
    );
    assert!(
        !state
            .path()
            .join("database")
            .join("console")
            .join("other")
            .exists()
    );
}

/// A DataGrip configuration folder with one PostgreSQL connection.
fn notice_fixture(name: &str, uuid: &str, source_name: &str, url: &str) -> TempDir {
    let directory = TempDir::new(name);
    write(
        &directory.path().join("options").join("dataSources.xml"),
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <application>\n\
             <component name=\"DataSourceManagerImpl\">\n\
             <data-source source=\"LOCAL\" name=\"{source_name}\" uuid=\"{uuid}\">\n\
               <driver-ref>postgresql</driver-ref>\n\
               <jdbc-url>{url}</jdbc-url>\n\
               <user-name>shop_user</user-name>\n\
             </data-source>\n\
             </component>\n\
             </application>\n"
        ),
    );
    directory
}

#[gpui::test]
fn pending_datagrip_sources_offer_a_notice_and_the_import_clears_it(cx: &mut TestAppContext) {
    let data = notice_fixture(
        "data-datagrip-source-notice-root",
        UUID,
        "Shop DB",
        "jdbc:postgresql://localhost:5432/shop",
    );
    let state = TempDir::new("data-datagrip-source-notice-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots.clone(), cx);
    });
    draw(cx, window);

    let (title, text) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .expect("the DataGrip data sources have a notice");
    assert_eq!(title, "DataGrip data sources");
    assert_eq!(text, "Found 1 DataGrip data source(s) to import.");
    let buttons: Vec<String> = window
        .read_with(cx, |workspace, _| workspace.last_notification_buttons())
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(buttons, ["Import…"]);

    run_command(cx, window, "database.import_datagrip_sources");
    assert!(
        sources_modal_of(cx, window).is_some(),
        "the command opens the Import DataGrip Data Sources window"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(sources_modal_of(cx, window).is_none());

    click(cx, window, "notification-action");
    draw(cx, window);
    let modal = sources_modal_of(cx, window)
        .expect("the notice button opens the Import DataGrip Data Sources window");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.names_for_test()),
        ["Shop DB"]
    );
    click(cx, window, "datagrip-sources-import");
    cx.run_until_parked();
    draw(cx, window);
    assert!(sources_modal_of(cx, window).is_none());

    let sources = panel.read_with(cx, |panel, _| panel.sources());
    let shop = sources
        .iter()
        .find(|source| source.name == "Shop DB")
        .expect("the DataGrip source was added");
    assert_eq!(shop.kind, DriverKind::PostgreSql);
    assert_eq!(shop.url, "jdbc:postgresql://localhost:5432/shop");
    assert_eq!(shop.user, "shop_user");
    let imported = database::datagrip::imported_sources(state.path());
    assert_eq!(
        imported.get(UUID).map(String::as_str),
        Some(shop.id.as_str())
    );

    let serial = window
        .read_with(cx, |workspace, _| workspace.notification_serial())
        .unwrap();
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.notification_serial())
            .unwrap(),
        serial,
        "a repeat check with no pending source shows no notice"
    );
}

#[gpui::test]
fn an_existing_source_takes_the_datagrip_mapping_without_a_notice(cx: &mut TestAppContext) {
    let url = "jdbc:postgresql://localhost:5432/existing";
    let data = notice_fixture(
        "data-datagrip-source-existing-root",
        EXISTING_UUID,
        "Already Here",
        url,
    );
    let state = TempDir::new("data-datagrip-source-existing-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(
            vec![source("existing", "Existing", DriverKind::PostgreSql, url)],
            cx,
        );
    });
    draw(cx, window);
    let serial = window
        .read_with(cx, |workspace, _| workspace.notification_serial())
        .unwrap();
    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.notification_serial())
            .unwrap(),
        serial,
        "a source that matches an existing one shows no notice"
    );
    let imported = database::datagrip::imported_sources(state.path());
    assert_eq!(
        imported.get(EXISTING_UUID).map(String::as_str),
        Some("existing"),
        "the matching DataGrip source records its mapping"
    );
    let existing_ids: HashSet<String> = ["existing".to_owned()].into_iter().collect();
    assert_eq!(
        database::datagrip::mapped_source_for_console(
            state.path(),
            &format!("{EXISTING_UUID}/console.sql"),
            &existing_ids,
        ),
        Some(SourceId::new("existing"))
    );
}

#[gpui::test]
fn startup_waits_for_saved_sources_before_offering_datagrip_sources(cx: &mut TestAppContext) {
    let existing_url = "jdbc:postgresql://localhost:5432/existing";
    let data = TempDir::new("data-datagrip-source-startup-root");
    write(
        &data.path().join("options").join("dataSources.xml"),
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <application>\n\
             <data-source source=\"LOCAL\" name=\"Already Here\" uuid=\"{EXISTING_UUID}\">\n\
               <driver-ref>postgresql</driver-ref>\n\
               <jdbc-url>{existing_url}</jdbc-url>\n\
             </data-source>\n\
             <data-source source=\"LOCAL\" name=\"New One\" uuid=\"{SECOND_UUID}\">\n\
               <driver-ref>postgresql</driver-ref>\n\
               <jdbc-url>jdbc:postgresql://localhost:5432/new</jdbc-url>\n\
             </data-source>\n\
             </application>\n"
        ),
    );
    let state = TempDir::new("data-datagrip-source-startup-state");
    SourceStore {
        sources: vec![source(
            "existing",
            "Existing",
            DriverKind::PostgreSql,
            existing_url,
        )],
        tree_width: None,
    }
    .save(state.path())
    .unwrap();
    cx.update(|cx| cx.set_global(DataGripRoots(vec![data.path().to_path_buf()])));
    let window = open(cx, state.path());
    wait_for(cx, "the DataGrip data sources notice", |cx| {
        window
            .read_with(cx, |workspace, _| {
                workspace
                    .last_notification()
                    .is_some_and(|(title, _)| title == "DataGrip data sources")
            })
            .unwrap()
    });
    let (_, text) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .unwrap();
    assert_eq!(
        text, "Found 1 DataGrip data source(s) to import.",
        "the check runs after the saved project sources load, so only the new source counts"
    );
    let imported = database::datagrip::imported_sources(state.path());
    assert_eq!(
        imported.get(EXISTING_UUID).map(String::as_str),
        Some("existing"),
        "the saved source matching a DataGrip source gets its mapping at startup"
    );
    assert!(
        !imported.contains_key(SECOND_UUID),
        "the new source stays pending until the user imports it"
    );
}
