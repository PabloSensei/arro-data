//! T-2017: the Save password flag of the Data Sources window. A click turns the flag on and
//! off, OK writes the typed password to the store of passwords, and Apply with the flag
//! taken away removes it. A machine without a store shows the reason beside the flag
//! instead of a checkbox that does nothing.
//!
//! The store of every test is a stand-in: no test writes a password of a user.
//!
//! `cargo test -p panels window_tests_data_sources_pw`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use database::{DriverKind, PasswordStore, Secret, Source, SourceId};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, ActivePasswords, DatabasePanel};
use crate::window_tests::{
    click, draw, open_window, press, sample_project, type_text, wait_for_settled_bounds,
    wait_for_signal,
};
use crate::window_tests_database_connect::project_with_h2;
use crate::window_tests_database_sources::{data_sources_of, on_screen};

const SERVICE: &str = "Arro/database/owners";
const ACCOUNT: &str = "sa";
const PASSWORD: &str = "hunter2";

fn source() -> Source {
    Source {
        id: SourceId::new("owners"),
        name: "PetClinic".into(),
        kind: DriverKind::H2,
        url: "mem:petclinic".into(),
        user: ACCOUNT.into(),
        module: None,
        driver_jar: None,
    }
}

/// The store of the test: an optional reason that keeps it unavailable and the entries
/// it holds in memory.
struct FakePasswords {
    unavailable: Option<String>,
    entries: Mutex<HashMap<(String, String), String>>,
}

impl FakePasswords {
    fn ready() -> Arc<Self> {
        Arc::new(Self {
            unavailable: None,
            entries: Mutex::new(HashMap::new()),
        })
    }

    fn unavailable(reason: &str) -> Arc<Self> {
        Arc::new(Self {
            unavailable: Some(reason.to_owned()),
            entries: Mutex::new(HashMap::new()),
        })
    }

    fn password(&self, service: &str, account: &str) -> Option<String> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&(service.to_owned(), account.to_owned()))
            .cloned()
    }
}

impl PasswordStore for FakePasswords {
    fn available(&self) -> Result<(), String> {
        match &self.unavailable {
            Some(reason) => Err(reason.clone()),
            None => Ok(()),
        }
    }

    fn store(&self, service: &str, account: &str, password: &Secret) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                (service.to_owned(), account.to_owned()),
                password.expose().to_owned(),
            );
        Ok(())
    }

    fn load(&self, service: &str, account: &str) -> Option<Secret> {
        self.password(service, account).map(Secret::new)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(service.to_owned(), account.to_owned()));
        Ok(())
    }
}

/// Opens the window, shows the Database tool, and gives it the language side and the store.
fn open(
    cx: &mut TestAppContext,
    name: &str,
    store: Arc<FakePasswords>,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let dynamic: Arc<dyn PasswordStore> = store;
    cx.update(|cx| cx.set_global(ActivePasswords(dynamic)));
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = cx.update(|cx| cx.global::<ActiveDatabase>().0.clone());
    panel.update(cx, |panel, _| {
        panel.set_support_for_test(project_with_h2(name));
    });
    // The toolbar and the tree need a bottom dock that shows them whole, as a user would
    // drag it.
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    crate::window_tests::with_window(cx, window, |window, cx| window.focus(&focus, cx));
    for _ in 0..6 {
        press(cx, window, "ctrl-shift-up");
    }
    draw(cx, window);
    wait_for_settled_bounds(cx, window, "database-panel");
    draw(cx, window);
    (window, panel)
}

/// The Save password flag of the Data Sources window, when it is open.
fn save_flag(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<bool> {
    let dialog = data_sources_of(cx, window)?;
    dialog.read_with(cx, |dialog, _| dialog.save_password_for_test())
}

/// The password the panel's store holds, as the window reads it.
fn stored_password(cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| cx.global::<ActivePasswords>().0.load(SERVICE, ACCOUNT))
        .map(|secret| secret.expose().to_owned())
}

/// F4 on the connection the tree has selected, as a user opens the window on it.
fn edit_source(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
) {
    click(cx, window, "database-source-owners");
    crate::window_tests::with_window(cx, window, |window, cx| {
        let focus = panel.read(cx).focus();
        window.focus(&focus, cx);
    });
    press(cx, window, "f4");
    draw(cx, window);
}

/// The two clicks of the flag, the password and OK: the password of the source is stored.
#[ui_kit::gpui::test]
fn the_flag_saves_the_password_with_ok(cx: &mut TestAppContext) {
    let store = FakePasswords::ready();
    let (window, panel) = open(cx, "data-sources-pw-ok", store.clone());
    wait_for_signal(cx, "the store of passwords", |cx| {
        panel.read_with(cx, |panel, _| panel.password_storage_ready_for_test())
    });
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(vec![source()], cx);
    });
    draw(cx, window);

    edit_source(cx, window, &panel);
    assert_eq!(
        save_flag(cx, window),
        Some(false),
        "a connection without a stored password starts with the flag off"
    );

    click(cx, window, "database-save-password");
    draw(cx, window);
    assert_eq!(
        save_flag(cx, window),
        Some(true),
        "the click turns the flag on"
    );
    click(cx, window, "database-save-password");
    draw(cx, window);
    assert_eq!(
        save_flag(cx, window),
        Some(false),
        "the next click turns the flag off again"
    );
    click(cx, window, "database-save-password");
    draw(cx, window);

    click(cx, window, "database-field-3");
    press(cx, window, "ctrl-a");
    type_text(cx, window, PASSWORD);
    draw(cx, window);

    click(cx, window, "database-dialog-add");
    wait_for_signal(cx, "the saved password", |cx| stored_password(cx).is_some());
    assert_eq!(store.password(SERVICE, ACCOUNT).as_deref(), Some(PASSWORD));
    assert_eq!(stored_password(cx).as_deref(), Some(PASSWORD));
    assert!(
        data_sources_of(cx, window).is_none(),
        "OK closes the window"
    );
}

/// The flag of a connection whose password the store holds is on, and Apply with the flag
/// taken away removes the password.
#[ui_kit::gpui::test]
fn an_unchecked_flag_with_apply_removes_the_password(cx: &mut TestAppContext) {
    let store = FakePasswords::ready();
    let (window, panel) = open(cx, "data-sources-pw-apply", store.clone());
    wait_for_signal(cx, "the store of passwords", |cx| {
        panel.read_with(cx, |panel, _| panel.password_storage_ready_for_test())
    });
    panel.update(cx, |panel, cx| {
        panel.sources_for_test(vec![source()], cx);
    });
    draw(cx, window);

    // The first save puts the password in the store, as the user typed it.
    edit_source(cx, window, &panel);
    click(cx, window, "database-save-password");
    draw(cx, window);
    click(cx, window, "database-field-3");
    press(cx, window, "ctrl-a");
    type_text(cx, window, PASSWORD);
    draw(cx, window);
    click(cx, window, "database-dialog-add");
    wait_for_signal(cx, "the saved password", |cx| {
        stored_password(cx).as_deref() == Some(PASSWORD)
    });

    // The window now reads the stored password and offers the flag on.
    edit_source(cx, window, &panel);
    assert_eq!(
        save_flag(cx, window),
        Some(true),
        "the flag of a stored password is on"
    );
    click(cx, window, "database-save-password");
    draw(cx, window);
    assert_eq!(
        save_flag(cx, window),
        Some(false),
        "the click takes the flag away"
    );

    click(cx, window, "database-dialog-apply");
    wait_for_signal(cx, "the removed password", |cx| {
        stored_password(cx).is_none()
    });
    assert_eq!(store.password(SERVICE, ACCOUNT), None);
    assert!(
        data_sources_of(cx, window).is_some(),
        "Apply keeps the window open"
    );
}

/// A machine without a store shows the reason beside the flag, and the flag never turns on.
#[ui_kit::gpui::test]
fn without_a_store_the_reason_is_beside_the_flag(cx: &mut TestAppContext) {
    let reason = "The password storage needs the `secret-tool` program. \
                  Install the `libsecret-tools` package for the Secret Service.";
    let store = FakePasswords::unavailable(reason);
    let (window, panel) = open(cx, "data-sources-pw-reason", store);
    wait_for_signal(cx, "the reason of the missing store", |cx| {
        panel
            .read_with(cx, |panel, _| panel.password_storage_reason_for_test())
            .is_some()
    });

    click(cx, window, "database-add");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "database-save-password-reason"),
        "the reason of the missing store is on screen"
    );
    assert_eq!(
        save_flag(cx, window),
        Some(false),
        "the flag starts off without a store"
    );

    click(cx, window, "database-save-password");
    draw(cx, window);
    assert_eq!(
        save_flag(cx, window),
        Some(false),
        "a click does not turn the flag of a missing store on"
    );
    assert!(
        on_screen(cx, window, "database-save-password-reason"),
        "the reason stays beside the flag"
    );
}
