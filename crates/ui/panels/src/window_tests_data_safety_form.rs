//! T-2033: the color tag and the Read-only flag of a connection. The Data Sources window
//! shows the two marks under the driver of the connection, OK keeps them with the source,
//! and the next opening of the window shows the marks the user left.
//!
//! `cargo test -p panels window_tests_data_safety_form`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;

use database::{
    DriverKind, Source, SourceColor, SourceId, SourceSafety, SourceSafetyStore, state_folder,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::database_panel::DatabasePanel;
use crate::window_tests::{click, draw, press, with_window};
use crate::window_tests_database_sources::{
    StandIn, data_sources_of, open as open_sources, retype,
};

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

/// Whether the element with a debug selector is on screen.
fn on_screen(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// Opens the Data Sources window on the connection of the tree, as F4 does.
fn open_dialog_on_source(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
) {
    click(cx, window, "database-source-owners");
    with_window(cx, window, |window, cx| {
        let focus = panel.read(cx).focus();
        window.focus(&focus, cx);
    });
    press(cx, window, "f4");
    draw(cx, window);
}

/// The safety the window holds for the selected connection.
fn dialog_safety(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<SourceSafety> {
    let dialog = data_sources_of(cx, window)?;
    dialog.read_with(cx, |dialog, _| dialog.safety_for_test())
}

#[ui_kit::gpui::test]
fn ok_saves_the_read_only_flag_and_the_tag_color_with_the_connection(cx: &mut TestAppContext) {
    let (window, panel) = open_sources(
        cx,
        "data-safety-form",
        StandIn::support("data-safety-form"),
        Vec::new(),
    );

    click(cx, window, "database-add");
    draw(cx, window);
    retype(cx, window, "database-field-0", "Owners");
    assert!(
        on_screen(cx, window, "database-source-read-only"),
        "the form shows the Read-only flag"
    );
    assert!(
        on_screen(cx, window, "database-source-color-red"),
        "the form shows the tag colors"
    );
    click(cx, window, "database-source-read-only");
    draw(cx, window);
    click(cx, window, "database-source-color-red");
    draw(cx, window);
    assert_eq!(
        dialog_safety(cx, window),
        Some(SourceSafety {
            read_only: true,
            color: SourceColor::Red,
        }),
        "the form holds the marks the user picked"
    );

    click(cx, window, "database-dialog-add");
    draw(cx, window);
    assert!(
        data_sources_of(cx, window).is_none(),
        "OK closes the window"
    );

    let id = SourceId::new(SOURCE);
    let expected = SourceSafety {
        read_only: true,
        color: SourceColor::Red,
    };
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.safety_for(&id)),
        expected,
        "OK keeps the marks with the connection the panel added"
    );
    let state_dir = panel.read_with(cx, |panel, _| panel.state_dir_for_test());
    assert_eq!(
        SourceSafetyStore::load(&state_dir).get(&id),
        expected,
        "the marks are in the file of the safety of the sources"
    );
    let text = fs::read_to_string(state_folder(&state_dir).join("source-safety.json"))
        .expect("the file of the safety is written");
    assert!(text.contains("\"read_only\": true"), "{text}");
    assert!(text.contains("\"Red\""), "{text}");
}

#[ui_kit::gpui::test]
fn reopening_the_window_shows_the_read_only_flag_and_the_tag_color(cx: &mut TestAppContext) {
    let (window, panel) = open_sources(
        cx,
        "data-safety-form-reopen",
        StandIn::support("data-safety-form-reopen"),
        vec![source()],
    );
    let id = SourceId::new(SOURCE);
    let saved = SourceSafety {
        read_only: true,
        color: SourceColor::Red,
    };
    panel.update(cx, |panel, cx| {
        panel.set_safety(id.clone(), saved.clone(), cx)
    });

    open_dialog_on_source(cx, window, &panel);
    assert_eq!(
        dialog_safety(cx, window),
        Some(saved.clone()),
        "the form shows the marks of the connection"
    );

    // The user takes the flag off and picks another color: OK keeps the new marks, and the
    // next opening shows them again.
    click(cx, window, "database-source-read-only");
    draw(cx, window);
    click(cx, window, "database-source-color-green");
    draw(cx, window);
    click(cx, window, "database-dialog-add");
    draw(cx, window);

    let changed = SourceSafety {
        read_only: false,
        color: SourceColor::Green,
    };
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.safety_for(&id)),
        changed,
        "OK keeps the marks the user left"
    );
    let state_dir = panel.read_with(cx, |panel, _| panel.state_dir_for_test());
    assert_eq!(
        SourceSafetyStore::load(&state_dir).get(&id),
        changed,
        "the changed marks are in the file of the safety of the sources"
    );

    open_dialog_on_source(cx, window, &panel);
    assert_eq!(
        dialog_safety(cx, window),
        Some(changed),
        "the second opening shows the marks the user left"
    );
}
