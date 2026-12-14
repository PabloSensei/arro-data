//! T-2030: the Generate Data dialog of the Database tool. The dialog opens on a table, the
//! row count changes with one click, a click on a column cycles its generator, and the
//! preview shows the first `INSERT` statement of the plan. Generate & Insert sends the
//! statements for the source and Open in Console sends them and asks for the console.
//!
//! No database is reached: the callback of the dialog takes the statements and whether the
//! window should open them in the console.
//!
//! `cargo test -p panels window_tests_data_generator`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::{Arc, Mutex};

use database::{Column, ColumnKind, Dialect, GeneratorKind, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_generator::{DataGeneratorDialog, GeneratorAction};
use crate::window_tests::{click, draw, open_window, sample_project};
use crate::window_tests_database_sources::on_screen;

fn column(
    name: &str,
    type_name: &str,
    kind: ColumnKind,
    nullable: bool,
    primary_key: bool,
) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind,
        nullable,
        primary_key,
    }
}

/// `PUBLIC.CUSTOMERS`: an identity key and the columns a customer has.
fn customers() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "CUSTOMERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", ColumnKind::Integer, false, true),
            column("EMAIL", "VARCHAR", ColumnKind::Text, false, false),
            column("FULL_NAME", "VARCHAR", ColumnKind::Text, false, false),
            column("CITY", "VARCHAR", ColumnKind::Text, true, false),
            column("CREATED", "TIMESTAMP", ColumnKind::Timestamp, false, false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// `PUBLIC.ORDERS`: an identity key, an enumerated state, a price and a note.
fn orders() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "ORDERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", ColumnKind::Integer, false, true),
            column("STATUS", "VARCHAR", ColumnKind::Text, false, false),
            column("TOTAL", "NUMERIC", ColumnKind::Decimal, false, false),
            column("NOTE", "VARCHAR", ColumnKind::Text, true, false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// What the dialog sent: the statements and whether it asked for the console.
type Sent = Arc<Mutex<Option<(Vec<String>, bool)>>>;

fn open_dialog(
    cx: &mut TestAppContext,
    name: &str,
    table: Table,
) -> (
    WindowHandle<Workspace>,
    gpui::Entity<DataGeneratorDialog>,
    Sent,
) {
    let root = sample_project(name);
    let window = open_window(cx, root);
    let sent: Sent = Arc::new(Mutex::new(None));
    let sink = sent.clone();
    let on_run: GeneratorAction = Arc::new(move |statements, to_console, _, _| {
        *sink.lock().expect("the statements are kept") = Some((statements, to_console));
    });
    window
        .update(cx, |workspace, window, cx| {
            DataGeneratorDialog::show(
                "PetClinic".into(),
                Some("petclinic".into()),
                table,
                Dialect::H2,
                on_run,
                workspace,
                window,
                cx,
            );
        })
        .unwrap();
    draw(cx, window);
    let dialog = dialog_of(cx, window).expect("the dialog is open");
    (window, dialog, sent)
}

fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> Option<gpui::Entity<DataGeneratorDialog>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<DataGeneratorDialog>().ok())
}

fn sent_of(sent: &Sent) -> (Vec<String>, bool) {
    sent.lock()
        .expect("the statements are kept")
        .clone()
        .expect("the dialog sent the statements")
}

#[ui_kit::gpui::test]
fn the_dialog_opens_with_the_generators_of_its_columns_and_a_preview(cx: &mut TestAppContext) {
    let (window, dialog, _sent) = open_dialog(cx, "database-generator-open", customers());

    assert!(
        on_screen(cx, window, "database-generator-title"),
        "the dialog opens"
    );
    assert!(
        on_screen(cx, window, "database-generator-columns"),
        "the dialog lists the columns"
    );
    assert!(
        on_screen(cx, window, "database-generator-preview"),
        "the dialog shows the first statement"
    );

    let kinds = dialog.read_with(cx, |dialog, _| dialog.kinds_for_test());
    assert_eq!(
        kinds,
        vec![
            GeneratorKind::Skip,
            GeneratorKind::Email,
            GeneratorKind::FullName,
            GeneratorKind::City,
            GeneratorKind::TimestampRecent,
        ]
    );

    let preview = dialog
        .read_with(cx, |dialog, _| dialog.preview_for_test())
        .expect("the preview builds");
    assert!(
        preview.starts_with(
            "INSERT INTO \"PUBLIC\".\"CUSTOMERS\" (\"EMAIL\", \"FULL_NAME\", \"CITY\", \"CREATED\") VALUES"
        ),
        "{preview}"
    );
    assert!(!preview.contains("\"ID\""), "the key is skipped: {preview}");
    assert_eq!(preview.matches("  (").count(), 5, "five rows: {preview}");
}

#[ui_kit::gpui::test]
fn a_click_on_the_row_count_changes_the_script(cx: &mut TestAppContext) {
    let (window, dialog, sent) = open_dialog(cx, "database-generator-rows", customers());

    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.row_count_for_test()),
        100,
        "a new dialog asks for a hundred rows"
    );
    click(cx, window, "database-generator-rows-50");
    draw(cx, window);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.row_count_for_test()),
        50
    );

    click(cx, window, "database-generator-run");
    draw(cx, window);
    let (statements, to_console) = sent_of(&sent);
    assert!(!to_console, "Generate & Insert runs against the source");
    assert_eq!(statements.len(), 1);
    assert_eq!(statements[0].matches("  (").count(), 50);
}

#[ui_kit::gpui::test]
fn a_click_on_a_column_cycles_its_generator(cx: &mut TestAppContext) {
    let (window, dialog, _sent) = open_dialog(cx, "database-generator-cycle", customers());

    click(cx, window, "database-generator-col-1");
    draw(cx, window);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.kinds_for_test())[1],
        GeneratorKind::City,
        "an Email column goes on to a City"
    );

    click(cx, window, "database-generator-col-0");
    draw(cx, window);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.kinds_for_test())[0],
        GeneratorKind::Sequence { start: 1, step: 1 },
        "a skipped key may still be written by a sequence"
    );
    let preview = dialog
        .read_with(cx, |dialog, _| dialog.preview_for_test())
        .expect("the preview builds");
    assert!(preview.contains("\"ID\""), "{preview}");
}

#[ui_kit::gpui::test]
fn the_enum_and_the_price_of_an_order_have_generators_of_their_own(cx: &mut TestAppContext) {
    let (window, dialog, _sent) = open_dialog(cx, "database-generator-orders", orders());

    assert!(on_screen(cx, window, "database-generator-columns"));
    let kinds = dialog.read_with(cx, |dialog, _| dialog.kinds_for_test());
    assert_eq!(kinds[0], GeneratorKind::Skip);
    assert!(matches!(kinds[1], GeneratorKind::EnumChoice(_)));
    assert!(matches!(
        kinds[2],
        GeneratorKind::DecimalRange { scale: 2, .. }
    ));
    assert!(matches!(kinds[3], GeneratorKind::TextPattern { .. }));

    let preview = dialog
        .read_with(cx, |dialog, _| dialog.preview_for_test())
        .expect("the preview builds");
    assert!(
        preview.starts_with("INSERT INTO \"PUBLIC\".\"ORDERS\" (\"STATUS\", \"TOTAL\", \"NOTE\")"),
        "{preview}"
    );
}

#[ui_kit::gpui::test]
fn generate_and_insert_sends_the_statements_and_closes_the_dialog(cx: &mut TestAppContext) {
    let (window, _dialog, sent) = open_dialog(cx, "database-generator-run", orders());

    click(cx, window, "database-generator-run");
    draw(cx, window);

    let (statements, to_console) = sent_of(&sent);
    assert!(!to_console);
    assert_eq!(statements.len(), 1);
    assert!(
        statements[0].starts_with("INSERT INTO \"PUBLIC\".\"ORDERS\""),
        "{}",
        statements[0]
    );
    assert!(statements[0].ends_with(';'), "{}", statements[0]);
    assert!(dialog_of(cx, window).is_none(), "the dialog closes");
}

#[ui_kit::gpui::test]
fn open_in_console_sends_the_statements_and_asks_for_the_console(cx: &mut TestAppContext) {
    let (window, _dialog, sent) = open_dialog(cx, "database-generator-console", customers());

    click(cx, window, "database-generator-console");
    draw(cx, window);

    let (statements, to_console) = sent_of(&sent);
    assert!(to_console, "the window opens the script in the console");
    assert!(!statements.is_empty());
    assert!(dialog_of(cx, window).is_none(), "the dialog closes");
}

#[ui_kit::gpui::test]
fn cancel_closes_the_dialog_without_sending_anything(cx: &mut TestAppContext) {
    let (window, _dialog, sent) = open_dialog(cx, "database-generator-cancel", customers());

    click(cx, window, "database-generator-cancel");
    draw(cx, window);

    assert!(sent.lock().expect("the statements are kept").is_none());
    assert!(dialog_of(cx, window).is_none(), "the dialog closes");
}
