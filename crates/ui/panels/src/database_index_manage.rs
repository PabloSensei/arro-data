//! The Rename Index and Drop Index windows of the Database tool: the new name of an index
//! or its drop, with the statement the product turns it into under the fields, as DataGrip
//! manages the indexes of a table.
//!
//! The windows reach no database: the primary button hands the statement to the Database
//! window, which runs it against the database of the table and reads the schema again.

use database::{Dialect, Index, SourceId, Table};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;
use crate::database_panel::ActiveDatabase;
use crate::prompt::TextField;

/// The width of the windows.
const WIDTH: f32 = 620.;
/// The height of a field of the form.
const FIELD_HEIGHT: f32 = 28.;

/// The table as the windows name it: `schema.table`, or the name alone without a schema.
fn table_label(table: &Table) -> String {
    if table.schema.is_empty() {
        table.name.clone()
    } else {
        format!("{}.{}", table.schema, table.name)
    }
}

/// The Rename Index window.
pub struct RenameIndexModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    source: SourceId,
    database: Option<String>,
    dialect: Dialect,
    table: Table,
    old_name: String,
    name: TextField,
    /// The statement of the draft, when the draft is valid.
    sql: Option<String>,
    /// Why the draft cannot become a rename of the index.
    error: Option<String>,
    sql_scroll: ScrollHandle,
}

impl RenameIndexModal {
    /// Opens the window over the workspace to rename `index` of `table`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show(
        source: SourceId,
        database: Option<String>,
        table: Table,
        index: Index,
        dialect: Dialect,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let old_name = index.name.clone();
        let mut name = TextField::from_text(index.name);
        name.select_all();
        let view = cx.new(|cx| Self {
            workspace: weak,
            focus: cx.focus_handle(),
            return_focus,
            source,
            database,
            dialect,
            table,
            old_name,
            name,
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
        match database::rename_index_statement(
            &self.table.schema,
            &self.table.name,
            &self.old_name,
            &self.name.text,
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
    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let database = self.database.clone();
        panel.update(cx, |panel, cx| {
            panel.run_index_statement(source, database, sql, cx)
        });
        self.close(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.rename(window, cx);
                cx.stop_propagation();
            }
            _ => {
                if self.name.key_with_clipboard(event, false, cx) {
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

impl Render for RenameIndexModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let name_mouse = FieldMouse::new(cx, |this| Some(&mut this.name));
        let name = self
            .field_box("rename-index-name", true, &self.name, name_mouse, &theme)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            );
        let preview = match (&self.sql, &self.error) {
            (Some(sql), _) => div()
                .debug_selector(|| "rename-index-sql".to_owned())
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text)
                .child(sql.clone())
                .into_any_element(),
            (None, Some(error)) => div()
                .debug_selector(|| "rename-index-error".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_secondary)
                .child(error.clone())
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        let preview = scrollable(
            "rename-index-preview",
            &self.sql_scroll,
            div()
                .id("rename-index-preview-text")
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
        let rename = dialog_button(
            "rename-index-rename",
            "rename-index-rename".to_owned(),
            "Rename",
            true,
            enabled,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx)));
        let cancel = dialog_button(
            "rename-index-cancel",
            "rename-index-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(rename).other(cancel);

        let shell = surface(&theme)
            .id("rename-index")
            .debug_selector(|| "rename-index".to_owned())
            .key_context("RenameIndex")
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
        let label_width = form_label_width(window, &["New Name"]);
        let table_label = table_label(&self.table);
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
                    .child(format!("Table: {table_label}")),
            )
            .child(form_row(label_width, "New Name", name, &theme))
            .child(preview)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "rename-index",
                title: format!("Rename Index in {table_label}").into(),
                extra: None,
                place: place(window, WIDTH, 360.),
                min: (460., 280.),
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

/// The Drop Index window.
pub struct DropIndexModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    source: SourceId,
    database: Option<String>,
    dialect: Dialect,
    table: Table,
    index_name: String,
    /// The statement of the drop, when the product can build one.
    sql: Option<String>,
    /// Why the index cannot be dropped with a statement.
    error: Option<String>,
    sql_scroll: ScrollHandle,
}

impl DropIndexModal {
    /// Opens the window over the workspace to drop `index` of `table`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show(
        source: SourceId,
        database: Option<String>,
        table: Table,
        index: Index,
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
            database,
            dialect,
            table,
            index_name: index.name,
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
        match database::drop_index_statement(
            &self.table.schema,
            &self.table.name,
            &self.index_name,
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
    fn drop_index(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let database = self.database.clone();
        panel.update(cx, |panel, cx| {
            panel.run_index_statement(source, database, sql, cx)
        });
        self.close(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.drop_index(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Render for DropIndexModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let preview = match (&self.sql, &self.error) {
            (Some(sql), _) => div()
                .debug_selector(|| "drop-index-sql".to_owned())
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text)
                .child(sql.clone())
                .into_any_element(),
            (None, Some(error)) => div()
                .debug_selector(|| "drop-index-error".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_secondary)
                .child(error.clone())
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        let preview = scrollable(
            "drop-index-preview",
            &self.sql_scroll,
            div()
                .id("drop-index-preview-text")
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
        let drop = dialog_button(
            "drop-index-drop",
            "drop-index-drop".to_owned(),
            "Drop",
            true,
            enabled,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.drop_index(window, cx)));
        let cancel = dialog_button(
            "drop-index-cancel",
            "drop-index-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(drop).other(cancel);

        let shell = surface(&theme)
            .id("drop-index")
            .debug_selector(|| "drop-index".to_owned())
            .key_context("DropIndex")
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
        let table_label = table_label(&self.table);
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(
                div()
                    .debug_selector(|| "drop-index-name".to_owned())
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(format!("Index: {}", self.index_name)),
            )
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(format!("Table: {table_label}")),
            )
            .child(preview)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "drop-index",
                title: format!("Drop Index in {table_label}").into(),
                extra: None,
                place: place(window, WIDTH, 320.),
                min: (460., 260.),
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
impl RenameIndexModal {
    /// The statement of the preview, for the window tests.
    pub(crate) fn sql_for_test(&self) -> Option<String> {
        self.sql.clone()
    }
}

#[cfg(all(test, windows))]
impl DropIndexModal {
    /// The statement of the preview, for the window tests.
    pub(crate) fn sql_for_test(&self) -> Option<String> {
        self.sql.clone()
    }
}
