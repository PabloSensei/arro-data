//! T-2062: the HTML export of a result and `Copy as HTML` of the grids. The grid toolbar
//! and the context menu write the selected cells as an HTML table, the result cell menu
//! writes the whole result, and the Export modal offers HTML and copies it.
//!
//! `cargo test -p panels window_tests_data_html`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Value};
use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{bounds_of, click, draw, open_window, sample_project, wait_for_signal};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};
use crate::window_tests_database_sources::on_screen;
use crate::window_tests_menus::{click_menu_path, click_menu_row};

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

fn result() -> ResultSet {
    ResultSet {
        columns: vec![
            Column {
                name: "ID".into(),
                type_name: "INTEGER".into(),
                kind: ColumnKind::Integer,
                nullable: false,
                primary_key: true,
            },
            Column {
                name: "NAME".into(),
                type_name: "VARCHAR".into(),
                kind: ColumnKind::Text,
                nullable: true,
                primary_key: false,
            },
        ],
        rows: vec![
            vec![Value::Integer(1), Value::Text("Ann, \"A\"".into())],
            vec![Value::Integer(2), Value::Text("it's <b>".into())],
        ],
        update_count: None,
        truncated: false,
    }
}

/// The text on the clipboard now.
fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

/// Right-clicks the middle of the element with a debug selector.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// Opens the Database tool with a scripted source, runs a statement and leaves its result
/// tab active.
fn result_window(
    cx: &mut TestAppContext,
    name: &str,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = cx.update(|cx| cx.global::<ActiveDatabase>().0.clone());
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            vec![table()],
            result(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
        panel.scripted_console_replies_for_test(vec![result()]);
    });
    draw(cx, window);
    wait_for_signal(cx, "the table of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            !panel.tables(&SourceId::new(SOURCE)).is_empty()
        })
    });
    panel.update(cx, |panel, cx| {
        panel.run_statement_for_test(
            SourceId::new(SOURCE),
            "SELECT ID, NAME FROM OWNERS".to_owned(),
            cx,
        );
    });
    cx.run_until_parked();
    draw(cx, window);
    (window, panel)
}

const RESULT_HTML: &str = "<table>\n\
<thead>\n\
<tr><th>ID</th><th>NAME</th></tr>\n\
</thead>\n\
<tbody>\n\
<tr><td>1</td><td>Ann, &quot;A&quot;</td></tr>\n\
<tr><td>2</td><td>it&#39;s &lt;b&gt;</td></tr>\n\
</tbody>\n\
</table>\n";

#[gpui::test]
fn copy_as_html_is_in_the_grid_menu_and_writes_a_table(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-html-grid",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    click(cx, window, "database-data-cell-0-1");
    draw(cx, window);

    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string("before".into())));
    click(cx, window, "data-copy-as");
    draw(cx, window);
    click_menu_row(cx, window, "HTML");
    let expected = "<table>\n\
         <thead>\n\
         <tr><th>NAME</th></tr>\n\
         </thead>\n\
         <tbody>\n\
         <tr><td>Ann</td></tr>\n\
         </tbody>\n\
         </table>\n";
    assert_eq!(clipboard(cx).as_deref(), Some(expected));

    right_click(cx, window, "database-data-cell-0-1");
    click_menu_row(cx, window, "Copy as HTML");
    assert_eq!(clipboard(cx).as_deref(), Some(expected));
}

#[gpui::test]
fn copy_as_html_is_in_the_result_menu_and_the_export_modal(cx: &mut TestAppContext) {
    let (window, panel) = result_window(cx, "database-data-html-result");
    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string("before".into())));

    right_click(cx, window, "database-cell-0-0");
    click_menu_path(cx, window, &["Copy As", "Copy as HTML"]);
    assert_eq!(clipboard(cx).as_deref(), Some(RESULT_HTML));

    click(cx, window, "database-result-export");
    draw(cx, window);
    assert!(on_screen(cx, window, "database-export"));
    assert!(
        on_screen(cx, window, "database-export-format-html"),
        "the export modal offers HTML"
    );
    click(cx, window, "database-export-format-html");
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.export_dialog_for_test()),
        Some(database::ExportFormat::Html),
        "the modal selects HTML"
    );

    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string("before".into())));
    click(cx, window, "database-export-copy");
    draw(cx, window);
    assert_eq!(clipboard(cx).as_deref(), Some(RESULT_HTML));
}
