//! The modal windows of the Database tool: the Manage form of a database, a schema or a
//! table, the question behind Truncate and Drop, the question behind Clean, the values of a
//! statement with placeholders and the export of a result.
//!
//! Each window is a value over the state of [`crate::database_panel::DatabasePanel`]: the
//! panel keeps the form, and the modal reads and writes it. The tree and the console keep
//! their place, and the window closes on Escape, on Cancel or on a click outside it with the
//! state of the panel reset as the buttons reset it.

use database::Dialect;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_panel::{
    DatabasePanel, ExportDialog, ExportTarget, ManageDialog, ManageKind, TableAction, small_button,
};

/// The height of a text field of a form, as the panel draws it.
const FIELD_HEIGHT: f32 = 26.;

/// The width of the Manage form, which holds the name, the settings of a product and the
/// preview of its statement.
const MANAGE_WIDTH: f32 = 620.;
/// The width of a question of the tree.
const QUESTION_WIDTH: f32 = 520.;
/// The width of the values of a statement.
const PARAMETERS_WIDTH: f32 = 620.;
/// The width of the export form.
const EXPORT_WIDTH: f32 = 640.;
/// The column of the labels of a form.
const LABEL_WIDTH: f32 = 120.;

/// The part of the form a key of the Manage window writes into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ManageField {
    Name,
    Owner,
    Encoding,
    Template,
    Charset,
    Collation,
}

impl ManageField {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Owner => "Owner",
            Self::Encoding => "Encoding",
            Self::Template => "Template",
            Self::Charset => "Charset",
            Self::Collation => "Collation",
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::Name => "database-manage-name",
            Self::Owner => "database-manage-owner",
            Self::Encoding => "database-manage-encoding",
            Self::Template => "database-manage-template",
            Self::Charset => "database-manage-charset",
            Self::Collation => "database-manage-collation",
        }
    }
}

/// The fields of the Manage form the product offers, in the order Tab walks them.
fn manage_fields(kind: &ManageKind, dialect: Dialect) -> Vec<ManageField> {
    if *kind != ManageKind::CreateDatabase {
        return vec![ManageField::Name];
    }
    match dialect {
        Dialect::PostgreSql => vec![
            ManageField::Name,
            ManageField::Owner,
            ManageField::Encoding,
            ManageField::Template,
        ],
        Dialect::MySql | Dialect::MariaDb => {
            vec![
                ManageField::Name,
                ManageField::Charset,
                ManageField::Collation,
            ]
        }
        _ => vec![ManageField::Name],
    }
}

fn manage_field(dialog: &mut ManageDialog, field: ManageField) -> &mut TextField {
    match field {
        ManageField::Name => &mut dialog.name,
        ManageField::Owner => &mut dialog.owner,
        ManageField::Encoding => &mut dialog.encoding,
        ManageField::Template => &mut dialog.template,
        ManageField::Charset => &mut dialog.charset,
        ManageField::Collation => &mut dialog.collation,
    }
}

fn manage_field_ref(dialog: &ManageDialog, field: ManageField) -> &TextField {
    match field {
        ManageField::Name => &dialog.name,
        ManageField::Owner => &dialog.owner,
        ManageField::Encoding => &dialog.encoding,
        ManageField::Template => &dialog.template,
        ManageField::Charset => &dialog.charset,
        ManageField::Collation => &dialog.collation,
    }
}

/// The name of a table or a view as the question of a destructive action says it.
fn table_title(table: &database::Table) -> String {
    if table.schema.is_empty() {
        table.name.clone()
    } else {
        format!("{}.{}", table.schema, table.name)
    }
}

/// Where a modal window stands in the window of the application: in the middle, with the
/// height this kind of window usually takes, so the first frame is close to its place.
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

/// The mouse of a text field of the panel, for the modal that draws it.
fn field_mouse(
    panel: &Entity<DatabasePanel>,
    cx: &mut App,
    field: impl for<'a> Fn(&'a mut DatabasePanel) -> Option<&'a mut TextField> + 'static,
) -> FieldMouse {
    panel.update(cx, |_, cx| FieldMouse::new(cx, field))
}

/// A row of a form: the label in its column and the field that takes the rest.
fn form_field(
    label: &str,
    id: &'static str,
    mouse: FieldMouse,
    field: &TextField,
    active: bool,
    theme: &Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(SPACE_M))
        .child(
            div()
                .w(px(LABEL_WIDTH))
                .flex_none()
                .text_color(theme.text_muted)
                .child(label.to_owned()),
        )
        .child(
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .flex()
                .items_center()
                .flex_1()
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
                )),
        )
}

/// Closes the modal and gives the focus back to the window that had it.
fn dismiss(
    workspace: &WeakEntity<Workspace>,
    return_focus: &mut Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    workspace
        .update(cx, |workspace, cx| workspace.dismiss(window, cx))
        .ok();
    if let Some(focus) = return_focus.take() {
        window.focus(&focus, cx);
    }
}

/// The shell of a modal: the window, its title, its keys and a press on the backdrop that
/// closes it. A press inside the shell never reaches the backdrop.
fn modal_shell(key: &'static str, focus: FocusHandle, theme: &Theme) -> Stateful<Div> {
    surface(theme)
        .id(key)
        .debug_selector(move || key.to_owned())
        .key_context(match key {
            "database-manage" => "DatabaseManage",
            "database-table-action" => "DatabaseTableAction",
            "database-clean" => "DatabaseClean",
            "database-parameters" => "DatabaseParameters",
            _ => "DatabaseExport",
        })
        .track_focus(&focus)
        .text_size(px(UI_SIZE))
        .text_color(theme.text)
}

/// The window of the Manage form: Create, Rename and Drop of a database, a schema or a
/// table, with the settings a new database takes and the statement the form would run.
pub(crate) struct ManageModal {
    panel: Entity<DatabasePanel>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    active: ManageField,
    _panel: Subscription,
}

impl ManageModal {
    pub(crate) fn show(
        panel: Entity<DatabasePanel>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let observed = panel.clone();
        let view = cx.new(|cx| {
            let subscription = cx.observe(&observed, |_, _, cx| cx.notify());
            Self {
                panel,
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                active: ManageField::Name,
                _panel: subscription,
            }
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        dismiss(&self.workspace, &mut self.return_focus, window, cx);
    }

    /// Closes the window and sends nothing.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.update(cx, |panel, cx| panel.cancel_manage(cx));
        self.dismiss(window, cx);
    }

    /// Runs the statement of the form, and keeps the window open when the form cannot build
    /// one, so the name can be corrected.
    fn execute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.panel.update(cx, |panel, cx| {
            panel.confirm_manage(cx);
            panel.manage.is_some()
        });
        if open {
            cx.notify();
        } else {
            self.dismiss(window, cx);
        }
    }

    fn next_field(&mut self, cx: &mut Context<Self>) {
        let fields = self.fields(cx);
        let Some(index) = fields.iter().position(|field| *field == self.active) else {
            self.active = ManageField::Name;
            return;
        };
        self.active = fields[(index + 1) % fields.len()];
    }

    fn fields(&self, cx: &App) -> Vec<ManageField> {
        let Some(dialog) = self.panel.read(cx).manage.as_ref() else {
            return vec![ManageField::Name];
        };
        manage_fields(&dialog.kind, self.panel.read(cx).dialect_of(&dialog.source))
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
                return;
            }
            "enter" => {
                self.execute(window, cx);
                cx.stop_propagation();
                return;
            }
            "tab" => {
                self.next_field(cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            _ => {}
        }
        let field = self.active;
        let changed = self.panel.update(cx, |panel, cx| {
            let Some(dialog) = panel.manage.as_mut() else {
                return false;
            };
            manage_field(dialog, field).key_tool_field(event, false, cx)
        });
        if changed {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn field_row(&mut self, field: ManageField, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let Some(text) = self
            .panel
            .read(cx)
            .manage
            .as_ref()
            .map(|dialog| manage_field_ref(dialog, field).clone())
        else {
            return div();
        };
        let active = self.active == field;
        let mouse = field_mouse(&self.panel, cx, move |panel| {
            panel
                .manage
                .as_mut()
                .map(|dialog| manage_field(dialog, field))
        });
        form_field(field.label(), field.selector(), mouse, &text, active, theme).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.active = field;
                window.focus(&this.focus, cx);
                cx.notify();
            }),
        )
    }
}

impl Render for ManageModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let Some(dialog) = self.panel.read(cx).manage.clone() else {
            cx.defer_in(window, |this, window, cx| this.dismiss(window, cx));
            return div().into_any_element();
        };
        let dialect = self.panel.read(cx).dialect_of(&dialog.source);
        let title = dialog.kind.title();
        let statement = dialog.statement(dialect);
        let option = dialog.kind.option(dialect);
        let preview = match &statement {
            Ok(sql) => sql.clone(),
            Err(error) => error.clone(),
        };
        let force = dialog.force;

        let mut body = div().flex().flex_col().gap(px(SPACE_S));
        for field in manage_fields(&dialog.kind, dialect) {
            body = body.child(self.field_row(field, &theme, cx));
        }
        if let Some(option) = option {
            body = body.child(
                checkbox_row("database-manage-option", option, force, &theme)
                    .debug_selector(|| "database-manage-option".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.panel.update(cx, |panel, cx| {
                            if let Some(dialog) = &mut panel.manage {
                                dialog.force = !dialog.force;
                            }
                            cx.notify();
                        });
                        cx.notify();
                    })),
            );
        }
        body = body
            .child(div().text_color(theme.text_muted).child("SQL Preview"))
            .child(
                div()
                    .id("database-manage-preview")
                    .debug_selector(|| "database-manage-preview".to_owned())
                    .flex()
                    .flex_col()
                    .p(px(SPACE_S))
                    .rounded(px(CONTROL_RADIUS))
                    .bg(theme.hover)
                    .font_family(MONO_FONT)
                    .text_size(px(TEXT_SMALL))
                    .text_color(if statement.is_ok() {
                        theme.text
                    } else {
                        theme.stripe_error
                    })
                    .child(preview),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(SPACE_S))
                    .child(
                        small_button("database-manage-cancel", "Cancel", &theme)
                            .debug_selector(|| "database-manage-cancel".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        small_button("database-manage-execute", "Execute", &theme)
                            .debug_selector(|| "database-manage-execute".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.execute(window, cx))),
                    ),
            );

        let shell = modal_shell("database-manage", self.focus.clone(), &theme)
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
            .child(body);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-manage",
                title: title.into(),
                extra: None,
                place: place(window, MANAGE_WIDTH, 380.),
                min: (400., 220.),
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

/// The question behind Truncate, Drop Table and Drop View.
pub(crate) struct TableActionModal {
    panel: Entity<DatabasePanel>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    _panel: Subscription,
}

impl TableActionModal {
    pub(crate) fn show(
        panel: Entity<DatabasePanel>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let observed = panel.clone();
        let view = cx.new(|cx| {
            let subscription = cx.observe(&observed, |_, _, cx| cx.notify());
            Self {
                panel,
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                _panel: subscription,
            }
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        dismiss(&self.workspace, &mut self.return_focus, window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.update(cx, |panel, cx| {
            panel.table_action = None;
            cx.notify();
        });
        self.dismiss(window, cx);
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel
            .update(cx, |panel, cx| panel.confirm_table_action(cx));
        self.dismiss(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.confirm(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Render for TableActionModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let Some(prompt) = self.panel.read(cx).table_action.clone() else {
            cx.defer_in(window, |this, window, cx| this.dismiss(window, cx));
            return div().into_any_element();
        };
        let title = table_title(&prompt.table);
        let (heading, detail, confirm) = match prompt.action {
            TableAction::Truncate => (
                format!("Truncate {title}"),
                "This removes every row of the table. No undo brings the rows back.".to_owned(),
                "Truncate",
            ),
            TableAction::Drop if prompt.table.kind == database::TableKind::View => (
                format!("Drop view {title}"),
                "This removes the view. No undo brings it back.".to_owned(),
                "Drop View",
            ),
            TableAction::Drop => (
                format!("Drop table {title}"),
                "This removes the table with every row of it. No undo brings it back.".to_owned(),
                "Drop Table",
            ),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.stripe_error)
                    .child(heading),
            )
            .child(detail)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(SPACE_S))
                    .child(
                        small_button("database-table-action-cancel", "Cancel", &theme)
                            .debug_selector(|| "database-table-action-cancel".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        small_button("database-table-action-confirm", confirm, &theme)
                            .text_color(theme.stripe_error)
                            .debug_selector(|| "database-table-action-confirm".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            );
        let shell = modal_shell("database-table-action", self.focus.clone(), &theme)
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
            .child(body);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-table-action",
                title: "Confirm".into(),
                extra: None,
                place: place(window, QUESTION_WIDTH, 200.),
                min: (360., 160.),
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

/// The question behind Clean of a migration tool.
pub(crate) struct CleanModal {
    panel: Entity<DatabasePanel>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    _panel: Subscription,
}

impl CleanModal {
    pub(crate) fn show(
        panel: Entity<DatabasePanel>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let observed = panel.clone();
        let view = cx.new(|cx| {
            let subscription = cx.observe(&observed, |_, _, cx| cx.notify());
            Self {
                panel,
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                _panel: subscription,
            }
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        dismiss(&self.workspace, &mut self.return_focus, window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.update(cx, |panel, cx| {
            panel.clean_pending = None;
            cx.notify();
        });
        self.dismiss(window, cx);
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel
            .update(cx, |panel, cx| panel.confirm_clean(window, cx));
        self.dismiss(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.confirm(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Render for CleanModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let Some(action) = self.panel.read(cx).clean_pending.clone() else {
            cx.defer_in(window, |this, window, cx| this.dismiss(window, cx));
            return div().into_any_element();
        };
        let name = self.panel.read(cx).clean_source_name();
        let title = format!("{} {}", action.tool.name(), action.kind.label());
        let body = div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.stripe_error)
                    .child(title),
            )
            .child(format!(
                "This drops every object of the schema of {name} and every row of its \
                 history. The data does not come back."
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(SPACE_S))
                    .child(
                        small_button("database-clean-cancel", "Cancel", &theme)
                            .debug_selector(|| "database-clean-cancel".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        small_button("database-clean-confirm", "Clean", &theme)
                            .text_color(theme.stripe_error)
                            .debug_selector(|| "database-clean-confirm".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            );
        let shell = modal_shell("database-clean", self.focus.clone(), &theme)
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
            .child(body);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-clean",
                title: "Clean".into(),
                extra: None,
                place: place(window, QUESTION_WIDTH, 200.),
                min: (360., 160.),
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

/// The values of a statement with placeholders, centered over the window as DataGrip asks
/// them.
pub(crate) struct ParametersModal {
    panel: Entity<DatabasePanel>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    _panel: Subscription,
}

impl ParametersModal {
    pub(crate) fn show(
        panel: Entity<DatabasePanel>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let observed = panel.clone();
        let view = cx.new(|cx| {
            let subscription = cx.observe(&observed, |_, _, cx| cx.notify());
            Self {
                panel,
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                _panel: subscription,
            }
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        dismiss(&self.workspace, &mut self.return_focus, window, cx);
    }

    fn answer(&mut self, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.panel
            .update(cx, |panel, cx| panel.answer_parameters(run, cx));
        self.dismiss(window, cx);
    }

    fn next_field(&mut self, cx: &mut Context<Self>) {
        self.panel.update(cx, |panel, cx| {
            if let Some(ask) = &mut panel.params_ask
                && !ask.fields.is_empty()
            {
                ask.focused = (ask.focused + 1) % ask.fields.len();
            }
            cx.notify();
        });
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.answer(false, window, cx);
                cx.stop_propagation();
                return;
            }
            "enter" => {
                self.answer(true, window, cx);
                cx.stop_propagation();
                return;
            }
            "tab" => {
                self.next_field(cx);
                cx.stop_propagation();
                return;
            }
            _ => {}
        }
        let changed = self.panel.update(cx, |panel, cx| {
            let Some(ask) = &mut panel.params_ask else {
                return false;
            };
            let Some(field) = ask.fields.get_mut(ask.focused) else {
                return false;
            };
            field.value.key_with_clipboard(event, false, cx)
        });
        if changed {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn field_row(&mut self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let Some(ask) = self.panel.read(cx).params_ask.clone() else {
            return div();
        };
        let Some(field) = ask.fields.get(index) else {
            return div();
        };
        let active = index == ask.focused;
        let value = field.value.clone();
        let label = field.label.clone();
        let mouse = field_mouse(&self.panel, cx, move |panel| {
            panel
                .params_ask
                .as_mut()
                .and_then(|ask| ask.fields.get_mut(index))
                .map(|field| &mut field.value)
        });
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .child(
                div()
                    .w(px(LABEL_WIDTH))
                    .flex_none()
                    .text_color(theme.text_muted)
                    .child(label),
            )
            .child(
                div()
                    .id(("database-parameter", index))
                    .debug_selector({
                        let name = format!("database-parameter-{index}");
                        move || name.clone()
                    })
                    .flex()
                    .items_center()
                    .flex_1()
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
                        &value,
                        theme.text,
                        theme.text,
                        theme.selection,
                        theme.caret,
                        TEXT_SMALL,
                        active,
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.panel.update(cx, |panel, cx| {
                                if let Some(ask) = &mut panel.params_ask {
                                    ask.focused = index;
                                }
                                cx.notify();
                            });
                            window.focus(&this.focus, cx);
                            cx.notify();
                        }),
                    ),
            )
    }
}

impl Render for ParametersModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let Some(ask) = self.panel.read(cx).params_ask.clone() else {
            cx.defer_in(window, |this, window, cx| this.dismiss(window, cx));
            return div().into_any_element();
        };
        let mut fields = div().flex().flex_col().gap(px(SPACE_S));
        for index in 0..ask.fields.len() {
            fields = fields.child(self.field_row(index, &theme, cx));
        }
        let body = fields
            .child(
                div()
                    .text_color(theme.text_muted)
                    .child("Values of the statement"),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(SPACE_S))
                    .child(
                        small_button("database-parameters-run", "Run", &theme)
                            .debug_selector(|| "database-parameters-run".to_owned())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.answer(true, window, cx)),
                            ),
                    )
                    .child(
                        small_button("database-parameters-cancel", "Cancel", &theme)
                            .debug_selector(|| "database-parameters-cancel".to_owned())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.answer(false, window, cx)),
                            ),
                    ),
            );
        let shell = modal_shell("database-parameters", self.focus.clone(), &theme)
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| this.key(event, window, cx)),
            )
            .on_action(cx.listener(|this, _: &workspace::Dismiss, window, cx| {
                this.answer(false, window, cx);
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .child(body);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.answer(false, window, cx));
        dialog_window(
            DialogSpec {
                key: "database-parameters",
                title: "Parameters".into(),
                extra: None,
                place: place(window, PARAMETERS_WIDTH, 260.),
                min: (420., 200.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| this.answer(false, window, cx)),
        )
        .into_any_element()
    }
}

/// The export of a result: its format, the table of the INSERT statements and where the
/// text goes.
pub(crate) struct ExportModal {
    panel: Entity<DatabasePanel>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    _panel: Subscription,
}

impl ExportModal {
    pub(crate) fn show(
        panel: Entity<DatabasePanel>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let observed = panel.clone();
        let view = cx.new(|cx| {
            let subscription = cx.observe(&observed, |_, _, cx| cx.notify());
            Self {
                panel,
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                _panel: subscription,
            }
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        dismiss(&self.workspace, &mut self.return_focus, window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.update(cx, |panel, cx| {
            panel.export_dialog = None;
            cx.notify();
        });
        self.dismiss(window, cx);
    }

    /// Asks for the file of the export, and closes the window once the export starts.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let Some(dialog) = self.panel.read(cx).export_dialog.clone() else {
            self.dismiss(window, cx);
            return;
        };
        let directory = workspace.read(cx).root().to_path_buf();
        let name = format!("result.{}", dialog.format.extension());
        let chosen = cx.prompt_for_new_path(&directory, Some(&name));
        let panel = self.panel.clone();
        cx.spawn_in(window, async move |modal, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let started = panel.update(cx, |panel, cx| {
                panel.start_export(ExportTarget::File(path), cx)
            });
            if started {
                modal
                    .update_in(cx, |modal, window, cx| modal.dismiss(window, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let started = self.panel.update(cx, |panel, cx| {
            panel.start_export(ExportTarget::Clipboard, cx)
        });
        if started {
            self.dismiss(window, cx);
        } else {
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.close(window, cx);
            cx.stop_propagation();
            return;
        }
        let changed = self.panel.update(cx, |panel, cx| {
            let Some(dialog) = &mut panel.export_dialog else {
                return false;
            };
            if dialog.known_table || dialog.format != database::ExportFormat::SqlInsert {
                return false;
            }
            dialog.table.key_with_clipboard(event, false, cx)
        });
        if changed {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn table_row(&mut self, dialog: &ExportDialog, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let table = dialog.table.clone();
        let mouse = field_mouse(&self.panel, cx, |panel| {
            panel.export_dialog.as_mut().map(|dialog| &mut dialog.table)
        });
        form_field(
            "Table",
            "database-export-table",
            mouse,
            &table,
            false,
            theme,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                cx.notify();
            }),
        )
    }
}

impl Render for ExportModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let Some(dialog) = self.panel.read(cx).export_dialog.clone() else {
            cx.defer_in(window, |this, window, cx| this.dismiss(window, cx));
            return div().into_any_element();
        };
        let title = self
            .panel
            .read(cx)
            .export_title(dialog.tab_id)
            .unwrap_or_else(|| "the result".to_owned());
        let format = dialog.format;
        let known_table = dialog.known_table;
        let table = dialog.table.text.clone();
        let mut formats = div().flex().items_center().gap(px(SPACE_XS));
        for choice in database::ExportFormat::all() {
            formats = formats.child(
                small_button(
                    ("database-export-format", choice as usize),
                    choice.title(),
                    &theme,
                )
                .debug_selector({
                    let name = format!("database-export-format-{}", choice.extension());
                    move || name.clone()
                })
                .when(choice == format, |this| this.bg(theme.tab_selected))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.panel.update(cx, |panel, cx| {
                        if let Some(dialog) = &mut panel.export_dialog {
                            dialog.format = choice;
                        }
                        cx.notify();
                    });
                    cx.notify();
                })),
            );
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(format!("Export {title}"));
        if format == database::ExportFormat::SqlInsert && known_table {
            body = body.child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(format!("INSERT INTO {table}")),
            );
        }
        body = body.child(formats);
        if format == database::ExportFormat::SqlInsert && !known_table {
            body = body.child(self.table_row(&dialog, &theme, cx));
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap(px(SPACE_S))
                .child(
                    small_button("database-export-save", "Save…", &theme)
                        .debug_selector(|| "database-export-save".to_owned())
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                )
                .child(
                    small_button("database-export-copy", "Copy", &theme)
                        .debug_selector(|| "database-export-copy".to_owned())
                        .on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
                )
                .child(
                    small_button("database-export-cancel", "Cancel", &theme)
                        .debug_selector(|| "database-export-cancel".to_owned())
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                ),
        );
        let shell = modal_shell("database-export", self.focus.clone(), &theme)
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
            .child(body);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-export",
                title: "Export".into(),
                extra: None,
                place: place(window, EXPORT_WIDTH, 260.),
                min: (420., 200.),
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
