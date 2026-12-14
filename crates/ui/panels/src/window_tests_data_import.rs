//! T-2025: the Import Data dialog of the Database tool. A CSV file of a temporary folder is
//! read, its columns map to the columns of the table, a click on a row of the mapping
//! changes the target, and Import sends the `INSERT` statements of the file; a JSON file
//! chooses its format by its suffix and fills the same mapping.
//!
//! No database is reached: the callback of the dialog takes the statements, and the file
//! lives in a temporary folder of the test.
//!
//! `cargo test -p panels window_tests_data_import`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::{Arc, Mutex};

use database::{Column, ColumnKind, Dialect, ImportFormat, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_import::{ImportAction, ImportDataDialog};
use crate::window_tests::{click, draw, open_window, sample_project};
use crate::window_tests_database_sources::{on_screen, retype};

fn column(name: &str, kind: ColumnKind, nullable: bool, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: "VARCHAR".into(),
        kind,
        nullable,
        primary_key,
    }
}

/// `PUBLIC.OWNERS` with a key, a name and a nullable note.
fn owners() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", ColumnKind::Integer, false, true),
            column("NAME", ColumnKind::Text, false, false),
            column("NOTE", ColumnKind::Text, true, false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// The statements the dialog sent, for the test that clicks Import.
type Sent = Arc<Mutex<Vec<String>>>;

fn open_dialog(
    cx: &mut TestAppContext,
    name: &str,
) -> (
    WindowHandle<Workspace>,
    gpui::Entity<ImportDataDialog>,
    Sent,
) {
    let root = sample_project(name);
    let window = open_window(cx, root);
    let sent: Sent = Arc::new(Mutex::new(Vec::new()));
    let sink = sent.clone();
    let on_run: ImportAction = Arc::new(move |statements, _, _| {
        *sink.lock().expect("the statements are kept") = statements;
    });
    window
        .update(cx, |workspace, window, cx| {
            ImportDataDialog::show(
                "PetClinic".into(),
                Some("petclinic".into()),
                owners(),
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
) -> Option<gpui::Entity<ImportDataDialog>> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ImportDataDialog>().ok())
}

#[ui_kit::gpui::test]
fn a_csv_file_loads_maps_its_columns_and_imports_the_sent_statements(cx: &mut TestAppContext) {
    let folder = test_support::TempDir::new("database-import-csv");
    let path = folder.path().join("owners.csv");
    fs::write(
        &path,
        "id,name,extra\n1,Ann,\"a,b\"\n2,\"Bob \"\"B\"\"\",\n",
    )
    .expect("the CSV file is written");
    let (window, dialog, sent) = open_dialog(cx, "database-import-csv");

    assert!(
        on_screen(cx, window, "database-import-title"),
        "the dialog opens"
    );
    retype(
        cx,
        window,
        "database-import-path",
        &path.display().to_string(),
    );
    click(cx, window, "database-import-load");
    draw(cx, window);

    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.rows_for_test()), 2);
    let mapping = dialog.read_with(cx, |dialog, _| dialog.mapping_for_test());
    assert_eq!(mapping.len(), 3);
    assert_eq!(mapping[0].target_column.as_deref(), Some("ID"));
    assert_eq!(mapping[1].target_column.as_deref(), Some("NAME"));
    assert_eq!(
        mapping[2].target_column, None,
        "a column the table does not know stays unmapped"
    );
    assert!(
        on_screen(cx, window, "database-import-preview"),
        "the dialog shows the rows of the file"
    );
    assert!(
        on_screen(cx, window, "database-import-sql"),
        "the dialog shows the first statement"
    );

    // The extra column cycles through the columns of the table: ID, NAME, NOTE.
    for _ in 0..3 {
        click(cx, window, "database-import-map-2");
        draw(cx, window);
    }
    let mapping = dialog.read_with(cx, |dialog, _| dialog.mapping_for_test());
    assert_eq!(mapping[2].target_column.as_deref(), Some("NOTE"));

    click(cx, window, "database-import-confirm");
    draw(cx, window);

    let statements = sent.lock().expect("the statements are kept").clone();
    assert_eq!(statements.len(), 1);
    assert_eq!(
        statements[0],
        concat!(
            "INSERT INTO \"PUBLIC\".\"OWNERS\" (\"ID\", \"NAME\", \"NOTE\") VALUES\n",
            "  (1, 'Ann', 'a,b'),\n",
            "  (2, 'Bob \"B\"', NULL);"
        )
    );
    assert!(
        dialog_of(cx, window).is_none(),
        "Import closes the dialog after it sends the statements"
    );
}

#[ui_kit::gpui::test]
fn a_json_file_chooses_its_format_by_the_suffix_and_fills_the_mapping(cx: &mut TestAppContext) {
    let folder = test_support::TempDir::new("database-import-json");
    let path = folder.path().join("owners.json");
    fs::write(
        &path,
        r#"[{"id": 1, "name": "Ann", "note": "first"}, {"id": 2, "name": "Bob", "note": null}]"#,
    )
    .expect("the JSON file is written");
    let (window, dialog, _sent) = open_dialog(cx, "database-import-json");

    retype(
        cx,
        window,
        "database-import-path",
        &path.display().to_string(),
    );
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.format_for_test()),
        ImportFormat::Json,
        "the suffix of the file chooses JSON"
    );
    click(cx, window, "database-import-load");
    draw(cx, window);

    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.rows_for_test()), 2);
    let mapping = dialog.read_with(cx, |dialog, _| dialog.mapping_for_test());
    assert_eq!(mapping.len(), 3);
    assert_eq!(mapping[0].target_column.as_deref(), Some("ID"));
    assert_eq!(mapping[1].target_column.as_deref(), Some("NAME"));
    assert_eq!(mapping[2].target_column.as_deref(), Some("NOTE"));
    assert!(on_screen(cx, window, "database-import-preview"));
    assert!(on_screen(cx, window, "database-import-sql"));
}
