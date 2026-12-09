//! T-2022: the Quick Documentation window of the Database tool. The Structure tab lists the
//! columns of the object with the PK, NOT NULL and FK badges, and the DDL Preview tab shows
//! the statements of its product. Copy DDL puts them on the clipboard, and the window closes
//! on Escape, on the Close button and on a click on the backdrop.
//!
//! `cargo test -p panels window_tests_data_quick_doc`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::{Column, ColumnKind, Dialect, ForeignKey, Index, QuickDocTarget, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, point, px};
use workspace::Workspace;

use crate::database_quick_doc::QuickDocModal;
use crate::window_tests::{draw, open_window, press, sample_project};
use crate::window_tests_database_sources::on_screen;

fn column(name: &str, type_name: &str, nullable: bool, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable,
        primary_key,
    }
}

/// `PUBLIC.CUSTOMERS` with a key, a name, a key into `TYPES` and one index.
fn customers() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "CUSTOMERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", false, true),
            column("NAME", "VARCHAR(40)", false, false),
            column("TYPE_ID", "INTEGER", true, false),
        ],
        indexes: vec![Index {
            name: "IX_CUSTOMERS_NAME".into(),
            unique: false,
            columns: vec!["NAME".into()],
        }],
        foreign_keys: vec![ForeignKey {
            name: "FK_CUSTOMERS_TYPE".into(),
            columns: vec!["TYPE_ID".into()],
            referenced_table: "TYPES".into(),
            referenced_columns: vec!["ID".into()],
        }],
        partial: false,
    }
}

/// Opens the Quick Documentation window over a fresh workspace.
fn open(cx: &mut TestAppContext, name: &str) -> WindowHandle<Workspace> {
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            QuickDocModal::show(
                QuickDocTarget::Table {
                    source_name: "PetClinic".into(),
                    database: Some("petclinic".into()),
                    table: customers(),
                    dialect: Dialect::H2,
                },
                workspace,
                window,
                cx,
            )
        })
        .unwrap();
    draw(cx, window);
    window
}

/// The label a test probe drew in the last frame.
fn probe(name: &str) -> Option<String> {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(drawn, _)| drawn == name)
        .and_then(|(_, control)| control.label)
        .map(|label| label.to_string())
}

/// Clicks the middle of the element with a debug selector and redraws the window.
fn click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    crate::window_tests::click(cx, window, selector);
    draw(cx, window);
}

fn overlay_is_closed(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .is_none()
}

#[ui_kit::gpui::test]
fn the_structure_tab_shows_the_columns_the_badges_the_keys_and_the_ddl(cx: &mut TestAppContext) {
    let window = open(cx, "database-quick-doc-structure");
    assert!(
        on_screen(cx, window, "database-quick-doc"),
        "the window is on screen"
    );
    assert!(
        on_screen(cx, window, "database-quick-doc-title"),
        "the title bar names the object"
    );
    assert!(on_screen(cx, window, "database-quick-doc-columns"));
    assert!(on_screen(cx, window, "database-quick-doc-column-0"));
    assert!(
        on_screen(cx, window, "database-quick-doc-column-0-pk"),
        "the key column carries its PK badge"
    );
    assert!(
        on_screen(cx, window, "database-quick-doc-column-1-not-null"),
        "a NOT NULL column carries its badge"
    );
    assert!(
        on_screen(cx, window, "database-quick-doc-column-2-fk"),
        "a key column carries the target of its key"
    );
    assert!(on_screen(cx, window, "database-quick-doc-indexes"));
    assert!(on_screen(cx, window, "database-quick-doc-index-0"));
    assert!(on_screen(cx, window, "database-quick-doc-foreign-keys"));
    assert!(on_screen(cx, window, "database-quick-doc-foreign-key-0"));

    let structure = probe("database-quick-doc-structure-text").expect("the structure is drawn");
    assert!(
        structure.contains("3 columns, 1 primary key, 1 index, 1 foreign key"),
        "{structure}"
    );
    assert!(structure.contains("ID INTEGER PK NOT NULL"), "{structure}");
    assert!(
        structure.contains("TYPE_ID INTEGER FK TYPES(ID)"),
        "{structure}"
    );
    assert!(
        structure.contains("FK_CUSTOMERS_TYPE TYPE_ID -> PUBLIC.TYPES(ID)"),
        "{structure}"
    );

    click(cx, window, "database-quick-doc-tab-ddl");
    assert!(on_screen(cx, window, "database-quick-doc-ddl"));
    let ddl = probe("database-quick-doc-ddl-text").expect("the DDL is drawn");
    assert!(
        ddl.contains("CREATE TABLE \"PUBLIC\".\"CUSTOMERS\""),
        "{ddl}"
    );
    assert!(
        ddl.contains("FOREIGN KEY (\"TYPE_ID\") REFERENCES \"TYPES\"(\"ID\")"),
        "{ddl}"
    );
    assert!(
        ddl.contains("CREATE INDEX \"IX_CUSTOMERS_NAME\" ON \"PUBLIC\".\"CUSTOMERS\" (\"NAME\");"),
        "{ddl}"
    );
}

#[ui_kit::gpui::test]
fn copy_ddl_puts_the_statements_on_the_clipboard(cx: &mut TestAppContext) {
    let window = open(cx, "database-quick-doc-copy");
    let expected = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<QuickDocModal>().ok())
        .map(|view| view.read_with(cx, |view, _| view.doc_for_test().ddl.clone()))
        .expect("the window is over the window");

    click(cx, window, "database-quick-doc-copy");
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(expected.as_str()));
}

#[ui_kit::gpui::test]
fn escape_closes_the_window(cx: &mut TestAppContext) {
    let window = open(cx, "database-quick-doc-escape");
    assert!(!overlay_is_closed(cx, window));
    press(cx, window, "escape");
    draw(cx, window);
    assert!(overlay_is_closed(cx, window), "Escape closes the window");
}

#[ui_kit::gpui::test]
fn the_close_button_closes_the_window(cx: &mut TestAppContext) {
    let window = open(cx, "database-quick-doc-close");
    click(cx, window, "database-quick-doc-close");
    assert!(overlay_is_closed(cx, window), "Close closes the window");
}

#[ui_kit::gpui::test]
fn a_click_on_the_backdrop_closes_the_window(cx: &mut TestAppContext) {
    let window = open(cx, "database-quick-doc-backdrop");
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(
        point(px(2.), px(2.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    visual.simulate_mouse_up(
        point(px(2.), px(2.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        overlay_is_closed(cx, window),
        "a click beside the window closes it"
    );
}
