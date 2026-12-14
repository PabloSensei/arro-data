//! The New Trigger window of the Database tool: the name of a trigger, when it runs, on
//! which statement, and the trigger function or the SQL body it runs, with the
//! `CREATE TRIGGER` statement it becomes under the fields, as the New Trigger form of
//! DataGrip works.
//!
//! The window reaches no database: Create hands the statement to the Database window, which
//! runs it and reads the schema again.

use database::{Dialect, SourceId, Table, TriggerEvent, TriggerTiming};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;
use crate::database_panel::{ActiveDatabase, small_button};
use crate::prompt::TextField;

/// The width of the window.
const WIDTH: f32 = 640.;
/// The height of a field of the form.
const FIELD_HEIGHT: f32 = 28.;

/// Which field of the form takes the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Active {
    Name,
    Body,
}

/// The New Trigger window.
pub struct CreateTriggerModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    source: SourceId,
    dialect: Dialect,
    table: Table,
    name: TextField,
    body: TextField,
    timing: TriggerTiming,
    event: TriggerEvent,
    active: Active,
    /// The statement of the draft, when the draft is valid.
    sql: Option<String>,
    /// Why the draft cannot become a trigger.
    error: Option<String>,
    sql_scroll: ScrollHandle,
}

/// A choice of the form, drawn as a small button that is highlighted when it is selected.
fn choice(selector: &'static str, label: &str, selected: bool, theme: &Theme) -> Stateful<Div> {
    small_button(selector, label, theme)
        .debug_selector(move || selector.to_owned())
        .when(selected, |this| this.bg(theme.tab_selected))
}

impl CreateTriggerModal {
    /// Opens the window over the workspace to build a trigger on `table`.
    pub(crate) fn show(
        source: SourceId,
        table: Table,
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
            table,
            name: TextField::default(),
            body: TextField::default(),
            timing: TriggerTiming::Before,
            event: TriggerEvent::Insert,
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
        match database::create_trigger_statement(
            &self.table.schema,
            &self.table.name,
            &self.name.text,
            self.timing,
            self.event,
            &self.body.text,
            self.dialect,
        ) {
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
        panel.update(cx, |panel, cx| panel.run_create_trigger(source, sql, cx));
        self.close(window, cx);
    }

    fn focus_field(&mut self, active: Active, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn select_timing(&mut self, timing: TriggerTiming, cx: &mut Context<Self>) {
        self.timing = timing;
        self.refresh();
        cx.notify();
    }

    fn select_event(&mut self, event: TriggerEvent, cx: &mut Context<Self>) {
        self.event = event;
        self.refresh();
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
                        self.active = Active::Body;
                        cx.notify();
                    }
                    Active::Body => self.create(window, cx),
                }
                cx.stop_propagation();
            }
            _ => {
                let handled = match self.active {
                    Active::Name => self.name.key_with_clipboard(event, false, cx),
                    Active::Body => self.body.key_with_clipboard(event, false, cx),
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

impl Render for CreateTriggerModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let name_mouse = FieldMouse::new(cx, |this| Some(&mut this.name));
        let name = self
            .field_box(
                "create-trigger-name",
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
        let body_mouse = FieldMouse::new(cx, |this| Some(&mut this.body));
        let body = self
            .field_box(
                "create-trigger-body",
                self.active == Active::Body,
                &self.body,
                body_mouse,
                &theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_field(Active::Body, window, cx);
                }),
            );
        let timing = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(
                choice(
                    "create-trigger-timing-before",
                    "Before",
                    self.timing == TriggerTiming::Before,
                    &theme,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.select_timing(TriggerTiming::Before, cx)),
                ),
            )
            .child(
                choice(
                    "create-trigger-timing-after",
                    "After",
                    self.timing == TriggerTiming::After,
                    &theme,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.select_timing(TriggerTiming::After, cx)),
                ),
            )
            .child(
                choice(
                    "create-trigger-timing-instead-of",
                    "Instead of",
                    self.timing == TriggerTiming::InsteadOf,
                    &theme,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.select_timing(TriggerTiming::InsteadOf, cx)),
                ),
            );
        let event = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(
                choice(
                    "create-trigger-event-insert",
                    "Insert",
                    self.event == TriggerEvent::Insert,
                    &theme,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.select_event(TriggerEvent::Insert, cx)),
                ),
            )
            .child(
                choice(
                    "create-trigger-event-update",
                    "Update",
                    self.event == TriggerEvent::Update,
                    &theme,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.select_event(TriggerEvent::Update, cx)),
                ),
            )
            .child(
                choice(
                    "create-trigger-event-delete",
                    "Delete",
                    self.event == TriggerEvent::Delete,
                    &theme,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.select_event(TriggerEvent::Delete, cx)),
                ),
            );
        let preview = match (&self.sql, &self.error) {
            (Some(sql), _) => div()
                .debug_selector(|| "create-trigger-sql".to_owned())
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text)
                .child(sql.clone())
                .into_any_element(),
            (None, Some(error)) => div()
                .debug_selector(|| "create-trigger-error".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_secondary)
                .child(error.clone())
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        let preview = scrollable(
            "create-trigger-preview",
            &self.sql_scroll,
            div()
                .id("create-trigger-preview-text")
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
        .h(px(96.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(theme.hover);
        let enabled = self.sql.is_some();
        let create = dialog_button(
            "create-trigger-create",
            "create-trigger-create".to_owned(),
            "Create",
            true,
            enabled,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx)));
        let cancel = dialog_button(
            "create-trigger-cancel",
            "create-trigger-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(create).other(cancel);

        let shell = surface(&theme)
            .id("create-trigger")
            .debug_selector(|| "create-trigger".to_owned())
            .key_context("CreateTrigger")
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
        let label_width = form_label_width(window, &["Name", "Timing", "Event", "Function"]);
        let table_name = if self.table.schema.is_empty() {
            self.table.name.clone()
        } else {
            format!("{}.{}", self.table.schema, self.table.name)
        };
        let (body_label, body_hint) = if self.dialect == Dialect::PostgreSql {
            (
                "Function",
                "The trigger function to run, with its parentheses: my_trigger_function()",
            )
        } else {
            ("Body", "The SQL statements the trigger runs")
        };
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
                    .child(format!("Table: {table_name}")),
            )
            .child(form_row(label_width, "Name", name, &theme))
            .child(form_row(label_width, "Timing", timing, &theme))
            .child(form_row(label_width, "Event", event, &theme))
            .child(form_row(label_width, body_label, body, &theme))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(body_hint),
            )
            .child(preview)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "create-trigger",
                title: format!("New Trigger on {table_name}").into(),
                extra: None,
                place: place(window, WIDTH, 470.),
                min: (480., 360.),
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
impl CreateTriggerModal {
    /// The statement of the preview, for the window tests.
    pub(crate) fn sql_for_test(&self) -> Option<String> {
        self.sql.clone()
    }
}
