//! The New Function and New Procedure windows of the Database tool: the kind of the routine,
//! its name, parameters, return type, language and body, with the statement it becomes under
//! the fields, as the New Function and New Procedure forms of DataGrip work.
//!
//! The window reaches no database: Create hands the statement to the Database window, which
//! runs it and reads the schema again.

use database::{Dialect, RoutineKind, SourceId};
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
    Parameters,
    Returns,
    Language,
    Body,
}

/// The language a new routine starts with: `plpgsql` for PostgreSQL, `SQL` for MySQL and
/// MariaDB, and an empty field for the products that have no statement here.
fn default_language(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::PostgreSql => "plpgsql",
        Dialect::MySql | Dialect::MariaDb => "SQL",
        _ => "",
    }
}

/// The title of the window for a routine kind and schema.
fn title_of(kind: RoutineKind, schema: &str) -> String {
    let noun = match kind {
        RoutineKind::Function => "Function",
        RoutineKind::Procedure => "Procedure",
    };
    format!("New {noun} in {schema}")
}

/// The New Function / New Procedure window.
pub struct CreateRoutineModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    source: SourceId,
    dialect: Dialect,
    schema: String,
    kind: RoutineKind,
    name: TextField,
    parameters: TextField,
    returns: TextField,
    language: TextField,
    body: TextField,
    active: Active,
    /// The statement of the draft, when the draft is valid.
    sql: Option<String>,
    /// Why the draft cannot become a routine.
    error: Option<String>,
    sql_scroll: ScrollHandle,
}

impl CreateRoutineModal {
    /// Opens the window over the workspace to build a function or a procedure of `schema`.
    pub(crate) fn show(
        source: SourceId,
        schema: String,
        dialect: Dialect,
        kind: RoutineKind,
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
            kind,
            name: TextField::default(),
            parameters: TextField::default(),
            returns: TextField::default(),
            language: TextField::from_text(default_language(dialect)),
            body: TextField::default(),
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
        match database::create_routine_statement(
            self.kind,
            &self.schema,
            &self.name.text,
            &self.parameters.text,
            &self.returns.text,
            &self.language.text,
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
        panel.update(cx, |panel, cx| panel.run_create_routine(source, sql, cx));
        self.close(window, cx);
    }

    fn focus_field(&mut self, active: Active, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn set_kind(&mut self, kind: RoutineKind, cx: &mut Context<Self>) {
        if self.kind == kind {
            return;
        }
        self.kind = kind;
        if self.active == Active::Returns && kind == RoutineKind::Procedure {
            self.active = Active::Language;
        }
        self.refresh();
        cx.notify();
    }

    /// The field the next Enter moves to, or `None` when the form ends and Enter creates.
    fn next_active(&self) -> Option<Active> {
        match self.active {
            Active::Name => Some(Active::Parameters),
            Active::Parameters => {
                if self.kind == RoutineKind::Function {
                    Some(Active::Returns)
                } else {
                    Some(Active::Language)
                }
            }
            Active::Returns => Some(Active::Language),
            Active::Language => Some(Active::Body),
            Active::Body => None,
        }
    }

    fn field(&mut self, active: Active, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        match active {
            Active::Name => self.name.key_with_clipboard(event, false, cx),
            Active::Parameters => self.parameters.key_with_clipboard(event, false, cx),
            Active::Returns => self.returns.key_with_clipboard(event, false, cx),
            Active::Language => self.language.key_with_clipboard(event, false, cx),
            Active::Body => self.body.key_with_clipboard(event, false, cx),
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                match self.next_active() {
                    Some(next) => {
                        window.focus(&self.focus, cx);
                        self.active = next;
                        cx.notify();
                    }
                    None => self.create(window, cx),
                }
                cx.stop_propagation();
            }
            _ => {
                let active = self.active;
                let handled = self.field(active, event, cx);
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

impl Render for CreateRoutineModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let function = small_button("create-routine-function", "Function", &theme)
            .debug_selector(|| "create-routine-function".to_owned())
            .when(self.kind == RoutineKind::Function, |this| {
                this.bg(theme.tab_selected)
            })
            .on_click(cx.listener(|this, _, _, cx| this.set_kind(RoutineKind::Function, cx)));
        let procedure = small_button("create-routine-procedure", "Procedure", &theme)
            .debug_selector(|| "create-routine-procedure".to_owned())
            .when(self.kind == RoutineKind::Procedure, |this| {
                this.bg(theme.tab_selected)
            })
            .on_click(cx.listener(|this, _, _, cx| this.set_kind(RoutineKind::Procedure, cx)));
        let kind = div()
            .flex()
            .flex_1()
            .gap(px(SPACE_S))
            .child(function)
            .child(procedure);

        let name_mouse = FieldMouse::new(cx, |this| Some(&mut this.name));
        let name = self
            .field_box(
                "create-routine-name",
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
        let parameters_mouse = FieldMouse::new(cx, |this| Some(&mut this.parameters));
        let parameters = self
            .field_box(
                "create-routine-parameters",
                self.active == Active::Parameters,
                &self.parameters,
                parameters_mouse,
                &theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_field(Active::Parameters, window, cx);
                }),
            );
        let returns_mouse = FieldMouse::new(cx, |this| Some(&mut this.returns));
        let returns = self
            .field_box(
                "create-routine-returns",
                self.active == Active::Returns,
                &self.returns,
                returns_mouse,
                &theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_field(Active::Returns, window, cx);
                }),
            );
        let language_mouse = FieldMouse::new(cx, |this| Some(&mut this.language));
        let language = self
            .field_box(
                "create-routine-language",
                self.active == Active::Language,
                &self.language,
                language_mouse,
                &theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_field(Active::Language, window, cx);
                }),
            );
        let body_mouse = FieldMouse::new(cx, |this| Some(&mut this.body));
        let body = self
            .field_box(
                "create-routine-body",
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
        let preview = match (&self.sql, &self.error) {
            (Some(sql), _) => div()
                .debug_selector(|| "create-routine-sql".to_owned())
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text)
                .child(sql.clone())
                .into_any_element(),
            (None, Some(error)) => div()
                .debug_selector(|| "create-routine-error".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_secondary)
                .child(error.clone())
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        let preview = scrollable(
            "create-routine-preview",
            &self.sql_scroll,
            div()
                .id("create-routine-preview-text")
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
        .h(px(118.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(theme.hover);
        let enabled = self.sql.is_some();
        let create = dialog_button(
            "create-routine-create",
            "create-routine-create".to_owned(),
            "Create",
            true,
            enabled,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx)));
        let cancel = dialog_button(
            "create-routine-cancel",
            "create-routine-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(create).other(cancel);

        let shell = surface(&theme)
            .id("create-routine")
            .debug_selector(|| "create-routine".to_owned())
            .key_context("CreateRoutine")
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
        let label_width = form_label_width(
            window,
            &["Kind", "Name", "Parameters", "Returns", "Language", "Body"],
        );
        let returns_row = div()
            .when(self.kind == RoutineKind::Function, |this| {
                this.child(form_row(label_width, "Returns", returns, &theme))
            })
            .when(self.kind == RoutineKind::Procedure, |this| {
                this.child(
                    div()
                        .h(px(FIELD_HEIGHT))
                        .flex()
                        .items_center()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child("A procedure has no return type."),
                )
            });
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
            .child(form_row(label_width, "Kind", kind, &theme))
            .child(form_row(label_width, "Name", name, &theme))
            .child(form_row(label_width, "Parameters", parameters, &theme))
            .child(returns_row)
            .child(form_row(label_width, "Language", language, &theme))
            .child(form_row(label_width, "Body", body, &theme))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("Parameters as in the signature: a integer, b text"),
            )
            .child(preview)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "create-routine",
                title: title_of(self.kind, &self.schema).into(),
                extra: None,
                place: place(window, WIDTH, 540.),
                min: (500., 420.),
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
impl CreateRoutineModal {
    /// The statement of the preview, for the window tests.
    pub(crate) fn sql_for_test(&self) -> Option<String> {
        self.sql.clone()
    }
}
