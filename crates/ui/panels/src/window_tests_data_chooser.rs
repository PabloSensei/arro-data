//! T-2037: the Choose Statement to Execute window of the Database tool. The console offers
//! the statement under the caret, the subqueries it holds and the whole script; the list
//! runs the first row by default, the arrow keys move the choice, and Enter hands it to the
//! caller. Escape closes the window and gives nothing.
//!
//! `cargo test -p panels window_tests_data_chooser`
//!
//! No database is connected: the candidates come from the text of a console, and the
//! callback only records what the window gave it.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::{Arc, Mutex};

use database::{ExecutionScope, ExecutionScopeKind, execution_candidates};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::database_chooser::{ChooseScope, StatementChooserModal};
use crate::window_tests::{draw, open_window, press, scratch};

/// The text of a console with two statements and a subquery under the caret.
const CONSOLE: &str = "SELECT * FROM users WHERE id IN (SELECT user_id FROM orders);\nSELECT 2;\n";

/// The three candidates of the console: the statement, its subquery and the script.
fn candidates() -> Vec<ExecutionScope> {
    let caret = CONSOLE.find("user_id FROM orders").expect("the subquery");
    let found = execution_candidates(CONSOLE, caret);
    assert_eq!(found.len(), 3, "the console offers three rows: {found:?}");
    found
}

/// What the window gave the caller, in order.
type Chosen = Arc<Mutex<Vec<ExecutionScope>>>;

/// The dialog over the window, when it is open.
#[track_caller]
fn dialog_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
) -> gpui::Entity<StatementChooserModal> {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<StatementChooserModal>().ok())
        .expect("the Choose Statement to Execute window is open")
}

fn is_open(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .ok()
        .flatten()
        .and_then(|view| view.downcast::<StatementChooserModal>().ok())
        .is_some()
}

/// Opens the window over a fresh workspace with the candidates of [`CONSOLE`].
fn show(cx: &mut TestAppContext, window: WindowHandle<Workspace>, chosen: &Chosen) {
    let chosen = chosen.clone();
    let on_choose: ChooseScope = Arc::new(move |scope, _, _| {
        chosen.lock().unwrap().push(scope);
    });
    window
        .update(cx, |workspace, window, cx| {
            StatementChooserModal::show(
                candidates(),
                CONSOLE.to_owned(),
                on_choose,
                workspace,
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

#[track_caller]
fn selected(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> usize {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.selected_index_for_test())
}

#[track_caller]
fn count(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> usize {
    dialog_of(cx, window).read_with(cx, |dialog, _| dialog.candidates_count_for_test())
}

#[gpui::test]
fn the_down_key_and_enter_hand_the_subquery_to_the_callback(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2037-chooser-down"));
    let chosen = Chosen::default();
    show(cx, window, &chosen);

    assert_eq!(count(cx, window), 3, "the console offers three rows");
    assert_eq!(
        selected(cx, window),
        0,
        "the statement under the caret is chosen first"
    );
    let expected = candidates()[1].clone();
    assert_eq!(expected.kind, ExecutionScopeKind::Subquery);

    press(cx, window, "down");
    draw(cx, window);
    assert_eq!(
        selected(cx, window),
        1,
        "Down moves the choice one row down"
    );

    press(cx, window, "enter");
    draw(cx, window);
    {
        let chosen = chosen.lock().unwrap();
        assert_eq!(chosen.len(), 1, "Enter gives the chosen row once");
        assert_eq!(chosen[0], expected, "the second row reached the caller");
        assert_eq!(chosen[0].sql, "SELECT user_id FROM orders");
    }
    assert!(!is_open(cx, window), "the window closes after the choice");
}

#[gpui::test]
fn enter_runs_the_statement_under_the_caret_and_escape_gives_nothing(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2037-chooser-enter"));
    let chosen = Chosen::default();
    show(cx, window, &chosen);

    press(cx, window, "enter");
    draw(cx, window);
    {
        let chosen = chosen.lock().unwrap();
        assert_eq!(chosen.len(), 1);
        assert_eq!(
            chosen[0].kind,
            ExecutionScopeKind::Statement,
            "Enter without arrows runs the first row"
        );
        assert_eq!(
            chosen[0].sql,
            "SELECT * FROM users WHERE id IN (SELECT user_id FROM orders)"
        );
        assert_eq!(chosen[0].start_byte, 0);
    }
    assert!(!is_open(cx, window), "the window closes after the run");

    // Escape closes the window without a choice.
    show(cx, window, &chosen);
    press(cx, window, "escape");
    draw(cx, window);
    assert!(!is_open(cx, window));
    assert_eq!(
        chosen.lock().unwrap().len(),
        1,
        "Escape gives nothing to the caller"
    );
}

#[gpui::test]
fn the_arrow_keys_stop_at_the_ends_of_the_list(cx: &mut TestAppContext) {
    let window = open_window(cx, scratch("t2037-chooser-ends"));
    let chosen = Chosen::default();
    show(cx, window, &chosen);

    press(cx, window, "up");
    draw(cx, window);
    assert_eq!(selected(cx, window), 0, "Up on the first row keeps it");

    press(cx, window, "down");
    press(cx, window, "down");
    press(cx, window, "down");
    draw(cx, window);
    assert_eq!(selected(cx, window), 2, "the last row is the script");

    press(cx, window, "enter");
    draw(cx, window);
    let chosen = chosen.lock().unwrap();
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].kind, ExecutionScopeKind::Script);
    assert_eq!(chosen[0].statement_count, 2);
}
