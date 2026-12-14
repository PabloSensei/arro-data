//! The New Sequence window of the Database tool: the name of a sequence, the number it
//! starts with and the step between its numbers, with the `CREATE SEQUENCE` statement it
//! becomes under the fields, as the New Sequence form of DataGrip works.
//!
//! The window reaches no database: Create hands the statement to the Database window, which
//! runs it and reads the schema again.

use database::{Dialect, SourceId};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;
use crate::database_panel::ActiveDatabase;
use crate::prompt::TextField;

/// The width of the window.
const WIDTH: f32 = 620.;
/// The height of a field of the form.
const FIELD_HEIGHT: f32 = 28.;

/// Which field of the form takes the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Active {
    Name,
    Start,
    Increment,
}

/// The New Sequence window.
pub struct CreateSequenceModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    source: SourceId,
    dialect: Dialect,
    schema: String,
    name: TextField,
    start: TextField,
    increment: TextField,
    active: Active,
    /// The statement of the draft, when the draft is valid.
    sql: Option<String>,
    /// Why the draft cannot become a sequence.
    error: Option<String>,
    sql_scroll: ScrollHandle,
}

/// A whole number of the form: an empty field is the default, any other text must parse.
fn whole_number(text: &str, what: &str) -> Result<Option<i64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<i64>()
        .map(Some)
        .map_err(|_| format!("The {what} of the sequence is not a whole number."))
}

impl CreateSequenceModal {
    /// Opens the window over the workspace to build a sequence of `schema`.
    pub(crate) fn show(
        source: SourceId,
        schema: String,
        dialect: Dialect,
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
            source,
            dialect,
            schema,
            name: TextField::default(),
            start: TextField::from_text("1"),
            increment: TextField::from_text("1"),
            active: Active::Name,
            sql: None,
            error: None,
            sql_scroll: ScrollHandle::new(),
        });
        view.update(cx, |dialog, cx| {
            dialog.refresh();
            cx.notify();
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn refresh(&mut self) {
        let draft = whole_number(&self.start.text, "start").and_then(|start| {
            whole_number(&self.increment.text, "increment").map(|inc| (start, inc))
        });
        match draft.and_then(|(start, increment)| {
            database::create_sequence_statement(
                &self.schema,
                &self.name.text,
                start,
                increment,
                self.dialect,
            )
        }) {
            Ok(sql) => {
                self.sql = Some(sql);
                self.error = None;
            }
            Err(error) => {
                self.sql = None;
                self.error = Some(error);
            }
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    /// Runs the statement of the preview and lets the Database window read the schema again.
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = self.sql.clone() else {
            return;
        };
        let Some(active) = cx.try_global::<ActiveDatabase>() else {
            self.error = Some("The Database tool is not open.".to_owned());
            cx.notify();
            return;
        };
        let panel = active.0.clone();
        let source = self.source.clone();
        panel.update(cx, |panel, cx| panel.run_create_sequence(source, sql, cx));
        self.close(window, cx);
    }

    fn focus_field(&mut self, active: Active, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                match self.active {
                    Active::Name => {
                        window.focus(&self.focus, cx);
                        self.active = Active::Start;
                        cx.notify();
                    }
                    Active::Start => {
                        window.focus(&self.focus, cx);
                        self.active = Active::Increment;
                        cx.notify();
                    }
                    Active::Increment => self.create(window, cx),
                }
                cx.stop_propagation();
            }
            _ => {
                let handled = match self.active {
                    Active::Name => self.name.key_with_clipboard(event, false, cx),
                    Active::Start => self.start.key_with_clipboard(event, false, cx),
                    Active::Increment => self.increment.key_with_clipboard(event, false, cx),
                };
                if handled {
                    self.refresh();
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }
    }

    fn field_box(
        &self,
        selector: &'static str,
        active: bool,
        field: &TextField,
        mouse: FieldMouse,
        theme: &Theme,
    ) -> Stateful<Div> {
        div()
            .id(selector)
            .debug_selector(move || selector.to_owned())
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .h(px(FIELD_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(if active {
                theme.accent
            } else {
                theme.control_border
            })
            .overflow_hidden()
            .cursor_text()
            .children(text_field_children(
                mouse,
                field,
                theme.text,
                theme.text,
                theme.selection,
                theme.caret,
                TEXT_SMALL,
                active,
            ))
    }
}

impl Render for CreateSequenceModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let name_mouse = FieldMouse::new(cx, |this| Some(&mut this.name));
        let name = self
            .field_box(
                "create-sequence-name",
                self.active == Active::Name,
                &self.name,
                name_mouse,
                &theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_field(Active::Name, window, cx);
                }),
            );
        let start_mouse = FieldMouse::new(cx, |this| Some(&mut this.start));
        let start = self
            .field_box(
                "create-sequence-start",
                self.active == Active::Start,
                &self.start,
                start_mouse,
                &theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_field(Active::Start, window, cx);
                }),
            );
        let increment_mouse = FieldMouse::new(cx, |this| Some(&mut this.increment));
        let increment = self
            .field_box(
                "create-sequence-increment",
                self.active == Active::Increment,
                &self.increment,
                increment_mouse,
                &theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_field(Active::Increment, window, cx);
                }),
            );
        let preview = match (&self.sql, &self.error) {
            (Some(sql), _) => div()
                .debug_selector(|| "create-sequence-sql".to_owned())
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text)
                .child(sql.clone())
                .into_any_element(),
            (None, Some(error)) => div()
                .debug_selector(|| "create-sequence-error".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_secondary)
                .child(error.clone())
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        let preview = scrollable(
            "create-sequence-preview",
            &self.sql_scroll,
            div()
                .id("create-sequence-preview-text")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.sql_scroll)
                .p(px(SPACE_M))
                .child(preview),
            &theme,
            window,
            cx,
        )
        .flex_none()
        .h(px(72.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(theme.hover);
        let enabled = self.sql.is_some();
        let create = dialog_button(
            "create-sequence-create",
            "create-sequence-create".to_owned(),
            "Create",
            true,
            enabled,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx)));
        let cancel = dialog_button(
            "create-sequence-cancel",
            "create-sequence-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(create).other(cancel);

        let shell = surface(&theme)
            .id("create-sequence")
            .debug_selector(|| "create-sequence".to_owned())
            .key_context("CreateSequence")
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
        let label_width = form_label_width(window, &["Name", "Start", "Increment"]);
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(format!("Schema: {}", self.schema)),
            )
            .child(form_row(label_width, "Name", name, &theme))
            .child(form_row(label_width, "Start", start, &theme))
            .child(form_row(label_width, "Increment", increment, &theme))
            .child(preview)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "create-sequence",
                title: format!("New Sequence in {}", self.schema).into(),
                extra: None,
                place: place(window, WIDTH, 420.),
                min: (460., 320.),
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
impl CreateSequenceModal {
    /// The statement of the preview, for the window tests.
    pub(crate) fn sql_for_test(&self) -> Option<String> {
        self.sql.clone()
    }
}
