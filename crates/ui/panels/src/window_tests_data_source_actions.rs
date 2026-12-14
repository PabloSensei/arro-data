//! T-2058: the actions of a source in the menu of the Database tree and the F5 key of the
//! tree. Connect reads the schema through a scripted connection, Disconnect closes the
//! helper, Refresh Schema and F5 read the schema again, and the copy rows put the name and
//! the address of the source on the clipboard.
//!
//! `cargo test -p panels window_tests_data_source_actions`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use database::{
    Column, ColumnKind, Driver, DriverKind, Launch, PasswordStore, ResultSet, Secret, Source,
    SourceId, Suggestion, Support, Table, TableKind, VendorTemplate,
};
use ui_kit::gpui;
use ui_kit::gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext, WindowHandle,
};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, ActivePasswords, DatabasePanel};
use crate::window_tests::{
    bounds_of, draw, open_window, press, sample_project, wait_for_signal, with_window,
};
use crate::window_tests_menus::click_menu_row;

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

fn panel(cx: &TestAppContext) -> Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the Database tool with a scripted connection of the source and its tables.
fn open_scripted(
    cx: &mut TestAppContext,
    name: &str,
    tables: Vec<Table>,
) -> (WindowHandle<Workspace>, Entity<DatabasePanel>) {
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
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    with_window(cx, window, |window, cx| window.focus(&focus, cx));
    for _ in 0..6 {
        press(cx, window, "ctrl-shift-up");
    }
    draw(cx, window);
    (window, panel)
}

/// The names of the tables of the source in the tree.
fn table_names(cx: &mut TestAppContext, panel: &Entity<DatabasePanel>) -> Vec<String> {
    panel.read_with(cx, |panel, _| {
        panel
            .tree_for_test(&SourceId::new(SOURCE))
            .into_iter()
            .flat_map(|(_, names)| names)
            .collect()
    })
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// A right click on the middle of the element, as the menu of a source opens.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Right,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Right,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
    });
    cx.run_until_parked();
    draw(cx, window);
}

fn menu_labels(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| entry.label.to_string())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

/// A store of passwords that is ready and keeps nothing: a test never touches the store of
/// the machine.
struct NoKeys;

impl PasswordStore for NoKeys {
    fn available(&self) -> Result<(), String> {
        Ok(())
    }

    fn store(&self, _service: &str, _account: &str, _password: &Secret) -> Result<(), String> {
        Ok(())
    }

    fn load(&self, _service: &str, _account: &str) -> Option<Secret> {
        None
    }

    fn delete(&self, _service: &str, _account: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A helper that stays alive without answering: the source has an open session, so the menu
/// offers Disconnect and Connect switches the session on and off.
struct HelperProcess {
    _folder: test_support::TempDir,
    jar: PathBuf,
    calls: Mutex<usize>,
}

impl HelperProcess {
    fn new(name: &str) -> Arc<Self> {
        let folder = test_support::TempDir::new(name);
        let jar = folder.path().join("h2-2.5.252.jar");
        fs::write(&jar, b"the stand-in jar").expect("the jar of the stand-in driver");
        Arc::new(Self {
            _folder: folder,
            jar,
            calls: Mutex::new(0),
        })
    }

    fn calls(&self) -> usize {
        *self.calls.lock().expect("the calls of the stand-in helper")
    }
}

impl Support for HelperProcess {
    fn vendors(&self) -> Vec<VendorTemplate> {
        Vec::new()
    }

    fn drivers(&self) -> Vec<Driver> {
        vec![Driver {
            kind: DriverKind::H2,
            label: "H2".into(),
            jars: vec![self.jar.clone()],
            module: None,
        }]
    }

    fn suggestions(&self) -> Vec<Suggestion> {
        Vec::new()
    }

    fn helper(&self, _jars: &[PathBuf]) -> Result<Launch, String> {
        *self.calls.lock().expect("the calls of the stand-in helper") += 1;
        let shell = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
        Ok(Launch::new(shell).args(["/C", "more >nul"]))
    }
}

#[ui_kit::gpui::test]
fn the_source_menu_connects_refreshes_and_copies_the_source(cx: &mut TestAppContext) {
    let (window, panel) = open_scripted(cx, "source-menu-actions", vec![owners()]);

    right_click(cx, window, "database-source-owners");
    let labels = menu_labels(cx, window);
    for label in ["Connect", "Refresh Schema", "Copy Name", "Copy URL"] {
        assert!(
            labels.iter().any(|known| known == label),
            "the menu of a source that is not connected has {label}: {labels:?}"
        );
    }
    assert!(
        !labels.iter().any(|known| known == "Disconnect"),
        "a source that is not connected offers no Disconnect: {labels:?}"
    );

    click_menu_row(cx, window, "Copy Name");
    draw(cx, window);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("PetClinic"),
        "Copy Name puts the name of the source on the clipboard"
    );

    right_click(cx, window, "database-source-owners");
    click_menu_row(cx, window, "Copy URL");
    draw(cx, window);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("mem:petclinic"),
        "Copy URL puts the address of the source on the clipboard"
    );

    // Refresh Schema reads the schema of the source again through the scripted connection.
    panel.update(cx, |panel, _| {
        panel.scripted_schema_for_test(vec![vets()]);
    });
    right_click(cx, window, "database-source-owners");
    click_menu_row(cx, window, "Refresh Schema");
    draw(cx, window);
    assert_eq!(
        table_names(cx, &panel),
        vec!["VETS".to_owned()],
        "Refresh Schema shows the tables the new reading answers"
    );

    // Connect reads the schema of the source as the toolbar button does.
    panel.update(cx, |panel, _| {
        panel.scripted_schema_for_test(vec![owners()]);
    });
    right_click(cx, window, "database-source-owners");
    click_menu_row(cx, window, "Connect");
    draw(cx, window);
    assert_eq!(
        table_names(cx, &panel),
        vec!["OWNERS".to_owned()],
        "Connect reads the schema of a source that is not connected"
    );
}

#[ui_kit::gpui::test]
fn f5_refreshes_the_schema_of_the_selected_source(cx: &mut TestAppContext) {
    let (window, panel) = open_scripted(cx, "source-actions-f5", vec![owners()]);
    panel.update(cx, |panel, _| {
        panel.scripted_schema_for_test(vec![vets()]);
    });
    press(cx, window, "f5");
    draw(cx, window);
    assert_eq!(
        table_names(cx, &panel),
        vec!["VETS".to_owned()],
        "F5 reads the schema of the selected source again"
    );
}

#[ui_kit::gpui::test]
fn the_source_menu_disconnects_and_connects_the_helper(cx: &mut TestAppContext) {
    let file = HelperProcess::new("source-actions-helper");
    let support: Arc<dyn Support> = file.clone();
    cx.update(|cx| cx.set_global(ActivePasswords(Arc::new(NoKeys))));
    let root = sample_project("source-actions-connect");
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    cx.run_until_parked();
    panel.update(cx, |panel, cx| {
        panel.set_support_for_test(support);
        let mut source = source();
        source.user = String::new();
        panel.sources_for_test(vec![source], cx);
    });
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    with_window(cx, window, |window, cx| window.focus(&focus, cx));
    draw(cx, window);

    let source_id = SourceId::new(SOURCE);
    right_click(cx, window, "database-source-owners");
    let labels = menu_labels(cx, window);
    assert!(
        labels.iter().any(|known| known == "Connect"),
        "a source without a session offers Connect: {labels:?}"
    );
    assert!(
        !labels.iter().any(|known| known == "Disconnect"),
        "a source without a session offers no Disconnect: {labels:?}"
    );

    click_menu_row(cx, window, "Connect");
    draw(cx, window);
    wait_for_signal(cx, "the helper of the source", |cx| {
        panel.read_with(cx, |panel, _| panel.is_connected_for_test(&source_id))
    });
    assert_eq!(file.calls(), 1, "Connect starts one helper of the source");

    right_click(cx, window, "database-source-owners");
    let labels = menu_labels(cx, window);
    assert!(
        labels.iter().any(|known| known == "Disconnect"),
        "a connected source offers Disconnect: {labels:?}"
    );
    assert!(
        !labels.iter().any(|known| known == "Connect"),
        "a connected source offers no Connect: {labels:?}"
    );

    click_menu_row(cx, window, "Disconnect");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| !panel.is_connected_for_test(&source_id)),
        "Disconnect closes the session of the source"
    );

    right_click(cx, window, "database-source-owners");
    let labels = menu_labels(cx, window);
    assert!(
        labels.iter().any(|known| known == "Connect"),
        "a disconnected source offers Connect again: {labels:?}"
    );
    click_menu_row(cx, window, "Connect");
    draw(cx, window);
    wait_for_signal(cx, "the second helper of the source", |cx| {
        panel.read_with(cx, |panel, _| panel.is_connected_for_test(&source_id))
    });
    assert_eq!(file.calls(), 2, "Connect starts a helper again");
}
