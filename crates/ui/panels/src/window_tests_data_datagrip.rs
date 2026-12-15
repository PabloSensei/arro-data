//! T-2078: importing the SQL consoles of DataGrip. The Database window finds the consoles
//! under a temporary DataGrip root, offers the Import window in a notice and through the
//! command, checks the rows, chooses the target source and writes the console files into
//! the state folder. A repeat check finds nothing until the SQL of a console changes.
//!
//! `cargo test -p panels window_tests_data_datagrip`
//!
//! No test reads the real configuration folders of DataGrip or the real state of the user.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::{Path, PathBuf};

use database::{DriverKind, Source, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::data_window::DataGripRoots;
use crate::database_datagrip::DataGripImportModal;
use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{buffer_of, click, draw, editor_of, open_path, press};
use crate::window_tests_data::open_data_window;
use crate::window_tests_run::wait_for;

const UUID: &str = "11111111-1111-1111-1111-111111111111";

fn write(path: &Path, text: &str) {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory).unwrap();
    }
    fs::write(path, text).unwrap();
}

/// A DataGrip configuration folder with two consoles that hold SQL, an empty one and files
/// the import must ignore.
fn datagrip_fixture(name: &str) -> test_support::TempDir {
    let directory = test_support::TempDir::new(name);
    let root = directory.path();
    let folder = root.join("consoles").join("db").join(UUID);
    write(&folder.join("console.sql"), "SELECT 1;\n");
    write(&folder.join("console_1.sql"), "SELECT 2;\n");
    write(&folder.join("console_2.sql"), "  \n\t ");
    write(&folder.join(".history").join("console.sql"), "SELECT 9;\n");
    write(&folder.join(".hidden.sql"), "SELECT 8;\n");
    directory
}

fn source(id: &str, name: &str) -> Source {
    Source {
        id: SourceId::new(id),
        name: name.into(),
        kind: DriverKind::H2,
        url: format!("mem:{id}"),
        user: "sa".into(),
        module: None,
        driver_jar: None,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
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

fn on_screen(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// Opens the Arro Data window over a state folder of its own and a project root inside it.
fn open(cx: &mut TestAppContext, state: &Path) -> WindowHandle<Workspace> {
    let root = state.join("workspace");
    fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state.to_path_buf(), root);
    draw(cx, window);
    // The window reads the saved sources in the background as it opens; that read lands
    // before the test puts its own sources in place.
    cx.run_until_parked();
    draw(cx, window);
    window
}

#[gpui::test]
fn found_consoles_open_the_import_window_and_are_written_to_the_chosen_source(
    cx: &mut TestAppContext,
) {
    let data = datagrip_fixture("data-datagrip-root");
    let state = test_support::TempDir::new("data-datagrip-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(
            vec![
                source("owners", "PetClinic"),
                source("analytics", "Analytics"),
            ],
            cx,
        );
    });
    draw(cx, window);

    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots.clone(), cx);
    });
    draw(cx, window);

    let (title, text) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .expect("the DataGrip consoles have a notice");
    assert_eq!(title, "DataGrip consoles");
    assert_eq!(text, "Found 2 DataGrip console(s) with queries.");
    let buttons: Vec<String> = window
        .read_with(cx, |workspace, _| workspace.last_notification_buttons())
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(buttons, ["Import…"]);
    assert_eq!(
        panel
            .read_with(cx, |panel, _| panel.datagrip_consoles_for_test())
            .len(),
        2,
        "the empty console and the hidden files are left out"
    );

    click(cx, window, "notification-action");
    draw(cx, window);
    let modal = modal_of(cx, window).expect("the Import DataGrip Consoles window is open");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.names_for_test()),
        ["console", "console 1"]
    );
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [true, true]
    );
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.target_for_test()),
        Some(SourceId::new("owners")),
        "a console without a matching name starts at the selected source"
    );

    click(cx, window, "datagrip-row-1");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [true, false]
    );
    click(cx, window, "datagrip-select-none");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [false, false]
    );
    assert!(
        !modal.read_with(cx, |modal, _| modal.can_import_for_test()),
        "Import does not apply with no console checked"
    );
    click(cx, window, "datagrip-select-all");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [true, true]
    );
    click(cx, window, "datagrip-row-0");
    draw(cx, window);
    click(cx, window, "datagrip-row-0");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [true, true]
    );

    click(cx, window, "datagrip-source");
    draw(cx, window);
    assert!(on_screen(cx, window, "datagrip-source-1"));
    click(cx, window, "datagrip-source-1");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.target_for_test()),
        Some(SourceId::new("analytics"))
    );

    click(cx, window, "datagrip-import-confirm");
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        modal_of(cx, window).is_none(),
        "the window closes after the import"
    );
    let status = panel
        .read_with(cx, |panel, _| panel.status_for_test())
        .expect("the import sets the status");
    assert_eq!(status, "Imported 2 DataGrip console(s) into Analytics.");
    let folder = state
        .path()
        .join("database")
        .join("console")
        .join("analytics");
    let first = folder.join("datagrip-console.sql");
    let second = folder.join("datagrip-console-1.sql");
    assert_eq!(fs::read_to_string(&first).unwrap(), "SELECT 1;\n");
    assert_eq!(fs::read_to_string(&second).unwrap(), "SELECT 2;\n");
    let tabs: Vec<PathBuf> = window
        .read_with(cx, |workspace, _| {
            workspace.open_tabs().into_iter().flatten().collect()
        })
        .unwrap();
    assert!(
        tabs.contains(&first) && tabs.contains(&second),
        "both imported consoles open in tabs: {tabs:?}"
    );
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.active_path())
            .unwrap(),
        Some(second.clone()),
        "the imported console is the active tab"
    );
    assert_eq!(buffer_of(cx, &editor_of(cx, window, &first)), "SELECT 1;\n");
    assert_eq!(
        buffer_of(cx, &editor_of(cx, window, &second)),
        "SELECT 2;\n"
    );

    let serial = window
        .read_with(cx, |workspace, _| workspace.notification_serial())
        .unwrap();
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots.clone(), cx);
    });
    draw(cx, window);
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.notification_serial())
            .unwrap(),
        serial,
        "a repeat check with nothing pending shows no notice"
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.datagrip_consoles_for_test())
            .is_empty()
    );

    write(
        &data
            .path()
            .join("consoles")
            .join("db")
            .join(UUID)
            .join("console.sql"),
        "SELECT 10;\n",
    );
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);
    let pending = panel.read_with(cx, |panel, _| panel.datagrip_consoles_for_test());
    assert_eq!(pending.len(), 1, "the changed console is found again");
    assert_eq!(pending[0].name, "console");
    assert_eq!(pending[0].sql, "SELECT 10;\n");
    assert!(
        window
            .read_with(cx, |workspace, _| workspace.notification_serial())
            .unwrap()
            > serial,
        "the changed console shows the notice again"
    );
}

#[gpui::test]
fn a_console_without_a_source_name_targets_the_active_console_source(cx: &mut TestAppContext) {
    let data = datagrip_fixture("data-datagrip-active-root");
    let state = test_support::TempDir::new("data-datagrip-active-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(
            vec![
                source("analytics", "Analytics"),
                source("owners", "PetClinic"),
            ],
            cx,
        );
        panel.select_source_for_test(None, cx);
    });
    draw(cx, window);

    let owners = SourceId::new("owners");
    let active_console = database::new_console(state.path(), &owners).unwrap();
    open_path(cx, window, &active_console);
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| {
            panel.preferred_import_source(Some(active_console.as_path()))
        }),
        Some(owners.clone()),
        "without a selected source the active console picks the target"
    );
    panel.update(cx, |panel, cx| {
        panel.select_source_for_test(Some(SourceId::new("analytics")), cx);
    });
    assert_eq!(
        panel.read_with(cx, |panel, _| {
            panel.preferred_import_source(Some(active_console.as_path()))
        }),
        Some(SourceId::new("analytics")),
        "the selected source wins over the active console"
    );
    panel.update(cx, |panel, cx| panel.select_source_for_test(None, cx));

    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);
    click(cx, window, "notification-action");
    draw(cx, window);
    let modal = modal_of(cx, window).expect("the Import DataGrip Consoles window is open");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.target_for_test()),
        Some(owners.clone()),
        "a console without a matching name starts at the source of the active console, not the first source"
    );
    assert!(on_screen(cx, window, "datagrip-source"));

    click(cx, window, "datagrip-import-confirm");
    cx.run_until_parked();
    draw(cx, window);
    assert!(modal_of(cx, window).is_none());
    let folder = state.path().join("database").join("console").join("owners");
    let first = folder.join("datagrip-console.sql");
    let second = folder.join("datagrip-console-1.sql");
    assert!(first.is_file());
    assert!(second.is_file());
    assert!(
        !state
            .path()
            .join("database")
            .join("console")
            .join("analytics")
            .exists(),
        "the first source stays empty"
    );
    let tabs: Vec<PathBuf> = window
        .read_with(cx, |workspace, _| {
            workspace.open_tabs().into_iter().flatten().collect()
        })
        .unwrap();
    assert!(tabs.contains(&first) && tabs.contains(&second));
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.active_path())
            .unwrap(),
        Some(second.clone()),
        "the imported console opens as the active tab"
    );
    assert_eq!(
        buffer_of(cx, &editor_of(cx, window, &second)),
        "SELECT 2;\n"
    );
}

#[gpui::test]
fn already_imported_consoles_show_in_the_command_window_and_can_be_imported_again(
    cx: &mut TestAppContext,
) {
    let data = datagrip_fixture("data-datagrip-repeat-root");
    let state = test_support::TempDir::new("data-datagrip-repeat-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(
            vec![
                source("owners", "PetClinic"),
                source("analytics", "Analytics"),
            ],
            cx,
        );
    });
    draw(cx, window);
    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);

    click(cx, window, "notification-action");
    draw(cx, window);
    let modal = modal_of(cx, window).expect("the Import DataGrip Consoles window is open");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.target_for_test()),
        Some(SourceId::new("owners"))
    );
    click(cx, window, "datagrip-import-confirm");
    cx.run_until_parked();
    draw(cx, window);
    assert!(modal_of(cx, window).is_none());
    let owners = state.path().join("database").join("console").join("owners");
    assert_eq!(
        fs::read_to_string(owners.join("datagrip-console.sql")).unwrap(),
        "SELECT 1;\n"
    );
    assert_eq!(
        fs::read_to_string(owners.join("datagrip-console-1.sql")).unwrap(),
        "SELECT 2;\n"
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.datagrip_consoles_for_test())
            .is_empty()
    );

    window
        .update(cx, |workspace, window, cx| {
            assert!(workspace.run_command("database.import_datagrip", window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    let modal =
        modal_of(cx, window).expect("the command opens the Import DataGrip Consoles window");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.names_for_test()),
        ["console", "console 1"],
        "the window lists the already imported consoles too"
    );
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.imported_for_test()),
        [true, true]
    );
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [false, false],
        "imported consoles are not checked by default"
    );
    assert!(!modal.read_with(cx, |modal, _| modal.can_import_for_test()));

    click(cx, window, "datagrip-select-all");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.selected_for_test()),
        [true, true]
    );
    click(cx, window, "datagrip-source");
    draw(cx, window);
    assert!(on_screen(cx, window, "datagrip-source-1"));
    click(cx, window, "datagrip-source-1");
    draw(cx, window);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.target_for_test()),
        Some(SourceId::new("analytics"))
    );
    click(cx, window, "datagrip-import-confirm");
    cx.run_until_parked();
    draw(cx, window);
    assert!(modal_of(cx, window).is_none());
    let analytics = state
        .path()
        .join("database")
        .join("console")
        .join("analytics");
    let first = analytics.join("datagrip-console.sql");
    let second = analytics.join("datagrip-console-1.sql");
    assert_eq!(fs::read_to_string(&first).unwrap(), "SELECT 1;\n");
    assert_eq!(fs::read_to_string(&second).unwrap(), "SELECT 2;\n");
    assert_eq!(
        fs::read_to_string(owners.join("datagrip-console.sql")).unwrap(),
        "SELECT 1;\n",
        "the console files of the first source stay"
    );
    let status = panel
        .read_with(cx, |panel, _| panel.status_for_test())
        .expect("the repeated import sets the status");
    assert_eq!(status, "Imported 2 DataGrip console(s) into Analytics.");
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.active_path())
            .unwrap(),
        Some(second),
        "the console of the repeated import opens as the active tab"
    );
}

#[gpui::test]
fn without_sources_import_is_disabled_and_escape_closes_the_window(cx: &mut TestAppContext) {
    let data = datagrip_fixture("data-datagrip-no-sources-root");
    let state = test_support::TempDir::new("data-datagrip-no-sources-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);

    click(cx, window, "notification-action");
    draw(cx, window);
    let modal = modal_of(cx, window).expect("the Import DataGrip Consoles window is open");
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.target_for_test()),
        None,
        "there is no target source"
    );
    assert!(
        !modal.read_with(cx, |modal, _| modal.can_import_for_test()),
        "Import does not apply without a source"
    );
    assert!(on_screen(cx, window, "datagrip-no-source"));
    assert!(on_screen(cx, window, "datagrip-import-confirm"));

    click(cx, window, "datagrip-import-confirm");
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        modal_of(cx, window).is_some(),
        "a click on the disabled Import leaves the window open"
    );
    assert!(!state.path().join("database").join("console").exists());

    press(cx, window, "escape");
    draw(cx, window);
    assert!(modal_of(cx, window).is_none(), "Escape closes the window");
    assert!(!state.path().join("database").join("console").exists());
}

#[gpui::test]
fn a_failed_write_keeps_the_window_open_and_sets_the_status(cx: &mut TestAppContext) {
    let data = datagrip_fixture("data-datagrip-failed-root");
    let state = test_support::TempDir::new("data-datagrip-failed-state");
    let window = open(cx, state.path());
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(vec![source("owners", "PetClinic")], cx);
    });
    // A file where the folder of the consoles goes makes the write fail.
    write(&state.path().join("database"), "not a folder");
    let roots = vec![data.path().to_path_buf()];
    panel.update(cx, |panel, cx| {
        panel.check_datagrip_consoles(roots, cx);
    });
    draw(cx, window);
    click(cx, window, "notification-action");
    draw(cx, window);

    click(cx, window, "datagrip-import-confirm");
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        modal_of(cx, window).is_some(),
        "the window stays open when the write fails"
    );
    let status = panel
        .read_with(cx, |panel, _| panel.status_for_test())
        .expect("the failed import sets the status");
    assert!(
        status.starts_with("The DataGrip consoles are not imported:"),
        "the status names the failure: {status}"
    );
    assert_eq!(
        panel
            .read_with(cx, |panel, _| panel.datagrip_consoles_for_test())
            .len(),
        2,
        "the consoles stay pending"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.selected_source_for_test()),
        Some(SourceId::new("owners"))
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(modal_of(cx, window).is_none());
}

#[gpui::test]
fn the_roots_global_starts_the_background_check_when_the_window_opens(cx: &mut TestAppContext) {
    let data = datagrip_fixture("data-datagrip-roots-root");
    let state = test_support::TempDir::new("data-datagrip-roots-state");
    cx.update(|cx| cx.set_global(DataGripRoots(vec![data.path().to_path_buf()])));
    let window = open(cx, state.path());
    wait_for(cx, "the notice of the DataGrip consoles", |cx| {
        window
            .read_with(cx, |workspace, _| {
                workspace
                    .last_notification()
                    .is_some_and(|(title, _)| title == "DataGrip consoles")
            })
            .unwrap()
    });
    let panel = panel(cx);
    wait_for(cx, "the consoles of the background check", |cx| {
        panel.read_with(cx, |panel, _| panel.datagrip_consoles_for_test().len() == 2)
    });
}
