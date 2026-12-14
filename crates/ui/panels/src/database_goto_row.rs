//! The Go to Row window of a data tab: the 1-based number of a row of the table, with the
//! range it can reach under the field.
//!
//! The window reaches no database. Enter and `Go` check the number against the rows the tab
//! knows and hand it to the callback the window was opened with; Escape and `Cancel` close
//! it and give nothing.

use std::sync::Arc;

use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;
use crate::prompt::TextField;

/// The width of the window.
const WIDTH: f32 = 380.;
/// The height of a field of the form.
const FIELD_HEIGHT: f32 = 28.;

/// What the window does with the row the user asks for: the 1-based number of the row.
pub(crate) type GoToRow = Arc<dyn Fn(usize, &mut Window, &mut App) + Send + Sync>;

/// The Go to Row window.
pub struct GoToRowModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    /// The number of rows of the table, when the count has arrived.
    total: Option<u64>,
    /// The rows of the page the grid holds, for a table whose count is not known yet.
    loaded: usize,
    row: TextField,
    /// Why the number cannot be a row of the table.
    error: Option<String>,
    on_go: GoToRow,
}

impl GoToRowModal {
    /// Opens the window over the workspace with the range of the rows the tab knows.
    pub(crate) fn show(
        total: Option<u64>,
        loaded: usize,
        on_go: GoToRow,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let view = cx.new(|cx| Self {
            workspace: weak,
            focus: cx.focus_handle(),
            return_focus,
            total,
            loaded,
            row: TextField::default(),
            error: None,
            on_go,
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// The hint under the field: the range the number can take.
    fn hint(&self) -> String {
        match self.total {
            Some(0) => "The table has no rows".to_owned(),
            Some(total) => format!("1–{total}"),
            None if self.loaded == 0 => "No rows are loaded".to_owned(),
            None => format!("1–{} (loaded)", self.loaded),
        }
    }

    /// The 1-based row the field names, or why the text cannot be one.
    fn row_number(&self) -> Result<usize, String> {
        let text = self.row.text.trim();
        if text.is_empty() {
            return Err("Enter a row number.".to_owned());
        }
        let number: u64 = text
            .parse()
            .map_err(|_| "The row number is not a whole number.".to_owned())?;
        if number == 0 {
            return Err("The row number starts at 1.".to_owned());
        }
        let max = self.total.unwrap_or(self.loaded as u64);
        if number > max {
            return Err(match self.total {
                Some(0) => "The table has no rows.".to_owned(),
                Some(total) => format!("The table has only {total} row(s)."),
                None => format!("Only {} row(s) are loaded.", self.loaded),
            });
        }
        usize::try_from(number).map_err(|_| "The row number is out of range.".to_owned())
    }

    /// Checks the number, gives it to the caller and closes the window.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = match self.row_number() {
            Ok(row) => row,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let on_go = self.on_go.clone();
        self.close(window, cx);
        on_go(row, window, cx);
    }

    /// Closes the window with the focus back where it was.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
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
                if self.row.key_tool_field(event, false, cx) {
                    self.error = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }
    }
}

impl Render for GoToRowModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let mouse = FieldMouse::new(cx, |this| Some(&mut this.row));
        let field = div()
            .id("goto-row-input")
            .debug_selector(|| "goto-row-input".to_owned())
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .h(px(FIELD_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.accent)
            .overflow_hidden()
            .cursor_text()
            .children(text_field_children_named(
                mouse,
                "goto-row-input-field",
                &self.row,
                theme.text,
                theme.text,
                theme.selection,
                theme.caret,
                TEXT_SMALL,
                true,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            );
        let label_width = form_label_width(window, &["Row"]);
        let go = dialog_button(
            "goto-row-go",
            "goto-row-go".to_owned(),
            "Go",
            true,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
        let cancel = dialog_button(
            "goto-row-cancel",
            "goto-row-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(go).other(cancel);
        let shell = surface(&theme)
            .id("goto-row")
            .debug_selector(|| "goto-row".to_owned())
            .key_context("DatabaseGoToRow")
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
        let mut contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(form_row(label_width, "Row", field, &theme))
            .child(
                div()
                    .debug_selector(|| "goto-row-hint".to_owned())
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(self.hint()),
            );
        if let Some(error) = &self.error {
            contents = contents.child(
                div()
                    .debug_selector(|| "goto-row-error".to_owned())
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.stripe_error)
                    .child(error.clone()),
            );
        }
        let contents = contents.child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "goto-row",
                title: "Go to Row".into(),
                extra: None,
                place: place(window, WIDTH, 220.),
                min: (320., 180.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| this.close(window, cx)),
        )
        .into_any_element()
    }
}

#[cfg(all(test, windows))]
impl GoToRowModal {
    /// Why the number was refused, for the window tests.
    pub(crate) fn error_for_test(&self) -> Option<String> {
        self.error.clone()
    }

    /// The range under the field, for the window tests.
    pub(crate) fn hint_for_test(&self) -> String {
        self.hint()
    }
}
