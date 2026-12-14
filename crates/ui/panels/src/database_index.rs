//! The New Index window of the Database tool: the name of an index, the columns it covers
//! and whether it is unique, with the `CREATE INDEX` statement it becomes under the fields,
//! as the New Index form of DataGrip works.
//!
//! The window reaches no database: Create hands the statement to the Database window, which
//! runs it and reads the schema again.

use database::{Dialect, SourceId, Table};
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
    Columns,
}

/// The New Index window.
pub struct CreateIndexModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    source: SourceId,
    dialect: Dialect,
    table: Table,
    name: TextField,
    columns: TextField,
    unique: bool,
    active: Active,
    /// The statement of the draft, when the draft is valid.
    sql: Option<String>,
    /// Why the draft cannot become an index.
    error: Option<String>,
    sql_scroll: ScrollHandle,
}

/// The names of the columns a user typed, split at the commas.
fn split_columns(text: &str) -> Vec<String> {
    text.split(',')
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .collect()
}

impl CreateIndexModal {
    /// Opens the window over the workspace to build an index on `table`.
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
            columns: TextField::default(),
            unique: false,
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
        let columns = split_columns(&self.columns.text);
        match database::create_index_statement(
            &self.table,
            &self.name.text,
            &columns,
            self.unique,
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
        panel.update(cx, |panel, cx| panel.run_create_index(source, sql, cx));
        self.close(window, cx);
    }

    fn focus_field(&mut self, active: Active, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn toggle_unique(&mut self, cx: &mut Context<Self>) {
        self.unique = !self.unique;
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
                        self.active = Active::Columns;
                        cx.notify();
                    }
                    Active::Columns => self.create(window, cx),
                }
                cx.stop_propagation();
            }
            _ => {
                let handled = match self.active {
                    Active::Name => self.name.key_with_clipboard(event, false, cx),
                    Active::Columns => self.columns.key_with_clipboard(event, false, cx),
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

impl Render for CreateIndexModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let name_mouse = FieldMouse::new(cx, |this| Some(&mut this.name));
        let name = self
            .field_box(
                "create-index-name",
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
        let columns_mouse = FieldMouse::new(cx, |this| Some(&mut this.columns));
        let columns = self
            .field_box(
                "create-index-columns",
                self.active == Active::Columns,
                &self.columns,
                columns_mouse,
                &theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_field(Active::Columns, window, cx);
                }),
            );
        let unique = small_button("create-index-unique", "Unique", &theme)
            .debug_selector(|| "create-index-unique".to_owned())
            .when(self.unique, |this| this.bg(theme.tab_selected))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_unique(cx)));
        let preview = match (&self.sql, &self.error) {
            (Some(sql), _) => div()
                .debug_selector(|| "create-index-sql".to_owned())
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text)
                .child(sql.clone())
                .into_any_element(),
            (None, Some(error)) => div()
                .debug_selector(|| "create-index-error".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_secondary)
                .child(error.clone())
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        let preview = scrollable(
            "create-index-preview",
            &self.sql_scroll,
            div()
                .id("create-index-preview-text")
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
        .h(px(80.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(theme.hover);
        let enabled = self.sql.is_some();
        let create = dialog_button(
            "create-index-create",
            "create-index-create".to_owned(),
            "Create",
            true,
            enabled,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx)));
        let cancel = dialog_button(
            "create-index-cancel",
            "create-index-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(create).other(cancel);

        let shell = surface(&theme)
            .id("create-index")
            .debug_selector(|| "create-index".to_owned())
            .key_context("CreateIndex")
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
        let label_width = form_label_width(window, &["Name", "Columns"]);
        let table_name = if self.table.schema.is_empty() {
            self.table.name.clone()
        } else {
            format!("{}.{}", self.table.schema, self.table.name)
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
            .child(form_row(label_width, "Columns", columns, &theme))
            .child(unique)
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("The columns of the index, separated by commas: NAME, AGE"),
            )
            .child(preview)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "create-index",
                title: format!("New Index on {table_name}").into(),
                extra: None,
                place: place(window, WIDTH, 440.),
                min: (480., 340.),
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
impl CreateIndexModal {
    /// The statement of the preview, for the window tests.
    pub(crate) fn sql_for_test(&self) -> Option<String> {
        self.sql.clone()
    }
}
