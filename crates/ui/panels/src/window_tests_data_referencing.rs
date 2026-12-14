//! Batch 14: the Referencing Rows window of a data grid. The list offers the tables whose
//! foreign key points at the cell, the arrow keys move the choice, and Enter opens the chosen
//! one. Escape closes the window and opens nothing.
//!
//! `cargo test -p panels window_tests_data_referencing`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::{Arc, Mutex};

use database::ReferencingTable;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_referencing::{OnReferencingPick, ReferencingRowsModal};
use crate::window_tests::{draw, open_window, press, scratch};

fn candidates() -> Vec<ReferencingTable> {
    vec![
        ReferencingTable {
            schema: "PUBLIC".into(),
            table: "OWNERS".into(),
            column: "CITY_ID".into(),
        },
        ReferencingTable {
            schema: "PUBLIC".into(),
            table: "VETS".into(),
            column: "CITY_ID".into(),
        },
    ]
}

type Picked = Arc<Mutex<Vec<usize>>>;

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ReferencingRowsModal>().ok())
        .is_some()
}

#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<ReferencingRowsModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<ReferencingRowsModal>().ok())
        .expect("the Referencing Rows window is open")
}

fn show(cx: &mut TestAppContext, window: WindowHandle<Workspace>, picked: &Picked) {
    let picked = picked.clone();
    let on_pick: OnReferencingPick = Arc::new(move |index, _, _| {
        picked.lock().unwrap().push(index);
    });
    window
        .update(cx, |workspace, window, cx| {
            ReferencingRowsModal::show(candidates(), on_pick, workspace, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

#[gpui::test]
fn enter_opens_the_chosen_referencing_table(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2047-referencing-enter"));
    let picked = Picked::default();
    show(cx, window, &picked);
    let dialog = dialog_of(cx, window);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.candidates_count_for_test()),
        2
    );

    press(cx, window, "down");
    draw(cx, window);
    assert_eq!(
        dialog_of(cx, window).read_with(cx, |dialog, _| dialog.selected_index_for_test()),
        1
    );
    press(cx, window, "enter");
    draw(cx, window);
    assert_eq!(picked.lock().unwrap().as_slice(), [1]);
    assert!(!is_open(cx, window));
}

#[gpui::test]
fn escape_closes_the_window_and_picks_nothing(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2047-referencing-escape"));
    let picked = Picked::default();
    show(cx, window, &picked);
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
    assert!(picked.lock().unwrap().is_empty());
}
