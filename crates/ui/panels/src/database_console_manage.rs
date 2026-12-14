//! The Rename Console window of the Database tool: the name of a console file without the
//! `.sql` it keeps, Rename and Cancel, and the reason the file kept its name under the field.
//!
//! The window knows no files: it hands the typed name to `on_rename`, which renames the
//! console or says why it cannot, and the window stays open on that answer so the name can
//! be corrected.

use std::sync::Arc;

use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_panel::small_button;
use crate::prompt::TextField;

/// The width of the window, which holds one field and, on a refusal, one line under it.
const WIDTH: f32 = 460.;

/// What Enter and Rename send: the new name of the console, and the reason it keeps the old
/// one when the file cannot be renamed.
pub(crate) type OnConsoleRename =
    Arc<dyn Fn(String, &mut Window, &mut App) -> Result<(), String> + Send + Sync>;

/// The name of a console as the field offers it: the title without the `.sql` the window
/// does not edit. A title of another shape is kept as it is.
fn stem_of(title: &str) -> String {
    let title = title.trim();
    match title.get(title.len().saturating_sub(4)..) {
        Some(tail) if tail.eq_ignore_ascii_case(".sql") => title[..title.len() - 4].to_owned(),
        _ => title.to_owned(),
    }
}

/// Where the window stands on its first frame: in the middle of the window, at the height a
/// question of the Database tool usually takes.
fn place(window: &Window, width: f32, height: f32) -> DialogPlace {
    let viewport = window.viewport_size();
    let (view_width, view_height) = (f32::from(viewport.width), f32::from(viewport.height));
    let width = width.min(view_width - 2. * DIALOG_PADDING);
    DialogPlace {
        left: ((view_width - width) / 2.).max(0.),
        top: ((view_height - height) / 2.).max(0.),
        width,
        height: None,
    }
}

/// The Rename Console window.
pub struct RenameConsoleModal {
    field: TextField,
    error: Option<SharedString>,
    focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
    on_rename: OnConsoleRename,
}

impl RenameConsoleModal {
    pub(crate) fn show(
        current_title: String,
        on_rename: OnConsoleRename,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        // A rename offers the old name selected, so typing replaces it, as the rename of the
        // IDE does.
        let mut field = TextField::from_text(stem_of(&current_title));
        field.select_all();
        let weak = cx.weak_entity();
        let view = cx.new(|cx| Self {
            field,
            error: None,
            focus: cx.focus_handle(),
            workspace: weak,
            on_rename,
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// Hands the typed name to the caller, and closes the window only when the console takes
    /// it; a refusal stays on screen with its reason.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.field.text.trim().to_owned();
        match (self.on_rename)(name, window, cx) {
            Ok(()) => self.close(window, cx),
            Err(reason) => {
                self.error = Some(reason.into());
                cx.notify();
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.submit(window, cx);
                cx.stop_propagation();
            }
            _ => {
                if self.field.key_with_clipboard(event, false, cx) {
                    // The reason of the last refusal belongs to the name that asked for it.
                    self.error = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
    }
}

impl Render for RenameConsoleModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let mouse = FieldMouse::new(cx, |this| Some(&mut this.field));
        let field = div()
            .id("database-rename-console-input")
            .debug_selector(|| "database-rename-console-input".to_owned())
            .flex()
            .items_center()
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.accent)
            .text_color(theme.text)
            .cursor_text()
            .children(text_field_children(
                mouse,
                &self.field,
                theme.text,
                theme.text,
                theme.selection,
                theme.caret,
                TEXT_SMALL,
                true,
            ))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                cx.notify();
            }));
        let error = self.error.clone().map(|error| {
            div()
                .debug_selector(|| "database-rename-console-error".to_owned())
                .text_color(theme.stripe_error)
                .child(error)
                .into_any_element()
        });

        let shell = surface(&theme)
            .id("database-rename-console")
            .debug_selector(|| "database-rename-console".to_owned())
            .key_context("DatabaseRenameConsole")
            .track_focus(&self.focus)
            .text_size(px(UI_SIZE))
            .text_color(theme.text)
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| this.key(event, window, cx)),
            )
            .on_action(cx.listener(|this, _: &workspace::Dismiss, window, cx| {
                this.close(window, cx);
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(form_row(
                form_label_width(window, &["Name"]),
                "Name",
                field,
                &theme,
            ))
            .children(error)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(SPACE_S))
                    .child(
                        small_button("database-rename-console-cancel", "Cancel", &theme)
                            .debug_selector(|| "database-rename-console-cancel".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        small_button("database-rename-console-ok", "Rename", &theme)
                            .debug_selector(|| "database-rename-console-ok".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            );
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-rename-console",
                title: "Rename Console".into(),
                extra: None,
                place: place(window, WIDTH, 200.),
                min: (360., 160.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
    }
}
