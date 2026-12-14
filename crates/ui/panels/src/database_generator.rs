//! The Generate Data dialog of the Database tool: how many rows to make, the generator of
//! each column, the preview of the first rows and the `INSERT` statements that write them.
//!
//! The dialog builds the statements itself as plain functions of the plan and the schema,
//! and it writes nothing: the statements go to the callback the window gives it, which runs
//! them against the source or opens them in its console. The same seed of the plan gives
//! the same rows, so the preview is the beginning of the script.

use std::sync::Arc;

use database::{
    ColumnGenerator, Dialect, GeneratorKind, GeneratorPlan, Table, choices_for, default_plan,
    generate_insert_batches,
};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the dialog.
const WIDTH: f32 = 720.;
/// The column of the labels of the form.
const LABEL_WIDTH: f32 = 120.;
/// How many rows the preview draws.
const PREVIEW_ROWS: usize = 5;
/// The rows the dialog offers with one click.
const ROW_CHOICES: [usize; 4] = [10, 50, 100, 500];
/// The rows a new dialog generates.
const DEFAULT_ROWS: usize = 100;
/// The height of the list of the columns.
const COLUMNS_HEIGHT: f32 = ROW_HEIGHT * 5. + 2.;
/// The height of the preview of the statement.
const SQL_HEIGHT: f32 = 168.;
/// The width of the column of the kind of a column in the list.
const KIND_WIDTH: f32 = 150.;
/// The width of the column of the type of a column in the list.
const TYPE_WIDTH: f32 = 130.;

/// What the dialog does with the statements it builds: the window runs them in the source or
/// opens them in its console. `true` asks for the console.
#[allow(clippy::type_complexity)]
pub(crate) type GeneratorAction =
    Arc<dyn Fn(Vec<String>, bool, &mut Window, &mut App) + Send + Sync>;

/// The reason the last attempt did not build the statements.
struct Status {
    text: String,
}

/// The dialog over the window: the row count, the generator of each column and the preview.
pub(crate) struct DataGeneratorDialog {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened: the tree or the editor.
    return_focus: Option<FocusHandle>,
    source_name: String,
    database: Option<String>,
    table: Table,
    dialect: Dialect,
    on_run: GeneratorAction,
    row_count: usize,
    seed: u64,
    batch_size: usize,
    columns: Vec<ColumnGenerator>,
    status: Option<Status>,
    column_scroll: ScrollHandle,
    sql_scroll: ScrollHandle,
}

impl DataGeneratorDialog {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show(
        source_name: String,
        database: Option<String>,
        table: Table,
        dialect: Dialect,
        on_run: GeneratorAction,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let plan = default_plan(&table, DEFAULT_ROWS);
        let view = cx.new(|cx| Self {
            workspace: weak,
            focus: cx.focus_handle(),
            return_focus,
            source_name,
            database,
            table,
            dialect,
            on_run,
            row_count: plan.row_count,
            seed: plan.seed,
            batch_size: plan.batch_size,
            columns: plan.columns,
            status: None,
            column_scroll: ScrollHandle::new(),
            sql_scroll: ScrollHandle::new(),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn plan(&self) -> GeneratorPlan {
        GeneratorPlan {
            row_count: self.row_count,
            seed: self.seed,
            batch_size: self.batch_size,
            columns: self.columns.clone(),
        }
    }

    fn choose_rows(&mut self, rows: usize, cx: &mut Context<Self>) {
        if self.row_count != rows {
            self.row_count = rows;
            self.status = None;
            cx.notify();
        }
    }

    /// The next generator of a column, in the order [`choices_for`] gives them.
    fn cycle_kind(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(column) = self.table.columns.get(index) else {
            return;
        };
        let choices = choices_for(column);
        let Some(generator) = self.columns.get_mut(index) else {
            return;
        };
        let position = choices
            .iter()
            .position(|kind| kind.same_kind(&generator.kind))
            .unwrap_or(0);
        let next = choices[(position + 1) % choices.len()].clone();
        generator.kind = next;
        generator.null_percent = 0;
        self.status = None;
        cx.notify();
    }

    /// The first statement of the plan as the preview shows it: only the first rows, so a
    /// long plan costs the preview the same as a short one.
    fn preview(&self) -> Result<String, String> {
        let mut plan = self.plan();
        plan.row_count = plan.row_count.min(PREVIEW_ROWS);
        let batches = generate_insert_batches(&self.table, self.dialect, &plan)?;
        Ok(batches.into_iter().next().unwrap_or_default())
    }

    fn statements(&self) -> Result<Vec<String>, String> {
        generate_insert_batches(&self.table, self.dialect, &self.plan())
    }

    fn confirm(&mut self, to_console: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.statements() {
            Ok(statements) => {
                let on_run = self.on_run.clone();
                on_run(statements, to_console, window, cx);
                self.close(window, cx);
            }
            Err(reason) => {
                self.status = Some(Status { text: reason });
                cx.notify();
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.close(window, cx);
            }
            "enter" => {
                cx.stop_propagation();
                self.confirm(false, window, cx);
            }
            _ => {}
        }
    }

    fn rows_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let buttons = ROW_CHOICES
            .into_iter()
            .map(|rows| {
                let selected = self.row_count == rows;
                let selector = format!("database-generator-rows-{rows}");
                div()
                    .id(("database-generator-rows", rows))
                    .debug_selector(move || selector.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(CONTROL_HEIGHT))
                    .px(px(SPACE_L))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(if selected {
                        theme.accent
                    } else {
                        theme.control_border
                    })
                    .when(selected, |this| this.bg(theme.selection))
                    .cursor_pointer()
                    .hover(move |style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_rows(rows, cx)))
                    .child(rows.to_string())
            })
            .collect::<Vec<_>>();
        let count = div()
            .debug_selector(|| "database-generator-count".to_owned())
            .text_size(px(TEXT_SMALL))
            .text_color(theme.text_muted)
            .child(format!("{} row(s)", self.row_count));
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .children(buttons)
            .child(count)
    }

    fn columns_list(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = if self.columns.is_empty() {
            vec![
                div()
                    .px(px(ROW_PADDING_X))
                    .py(px(SPACE_S))
                    .text_color(theme.text_muted)
                    .child("The table has no columns to generate.")
                    .into_any_element(),
            ]
        } else {
            self.columns
                .iter()
                .enumerate()
                .map(|(index, generator)| {
                    let column = self.table.columns.get(index);
                    let type_name = column
                        .map(|column| column.type_name.clone())
                        .unwrap_or_default();
                    let note = if generator.primary_key {
                        "PK"
                    } else if !generator.nullable {
                        "NOT NULL"
                    } else {
                        ""
                    };
                    div()
                        .id(("database-generator-col", index))
                        .debug_selector(move || format!("database-generator-col-{index}"))
                        .flex()
                        .items_center()
                        .gap(px(SPACE_M))
                        .h(px(ROW_HEIGHT))
                        .px(px(ROW_PADDING_X))
                        .rounded(px(ROW_RADIUS))
                        .cursor_pointer()
                        .hover(move |style| style.bg(theme.hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.cycle_kind(index, cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .child(generator.column.clone()),
                        )
                        .child(
                            div()
                                .w(px(TYPE_WIDTH))
                                .flex_none()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
                                .child(type_name),
                        )
                        .child(
                            div()
                                .w(px(KIND_WIDTH))
                                .flex_none()
                                .text_color(if generator.kind == GeneratorKind::Skip {
                                    theme.text_muted
                                } else {
                                    theme.text
                                })
                                .child(generator.kind.title()),
                        )
                        .child(
                            div()
                                .w(px(64.))
                                .flex_none()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
                                .child(note),
                        )
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        };
        let area = scrollable(
            "database-generator-columns-list",
            &self.column_scroll,
            div()
                .id("database-generator-columns-rows")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.column_scroll)
                .children(rows),
            theme,
            window,
            cx,
        );
        div()
            .h(px(COLUMNS_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .debug_selector(|| "database-generator-columns".to_owned())
            .child(area)
    }

    fn sql_view(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (text, failed) = match self.preview() {
            Ok(statement) => (statement, false),
            Err(reason) => (reason, true),
        };
        let area = scrollable(
            "database-generator-sql-lines",
            &self.sql_scroll,
            div()
                .id("database-generator-sql-text")
                .overflow_y_scroll()
                .track_scroll(&self.sql_scroll)
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(if failed { theme.text_muted } else { theme.code })
                .child(text),
            theme,
            window,
            cx,
        );
        div()
            .h(px(SQL_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .debug_selector(|| "database-generator-preview".to_owned())
            .child(area)
    }

    fn status_view(&self, theme: &Theme) -> Option<Div> {
        let status = self.status.as_ref()?;
        Some(
            div()
                .debug_selector(|| "database-generator-status".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(theme.error)
                .child(status.text.clone()),
        )
    }

    fn buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let run = dialog_button(
            "database-generator-run",
            "database-generator-run".to_owned(),
            "Generate & Insert",
            true,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.confirm(false, window, cx)));
        let console = dialog_button(
            "database-generator-console",
            "database-generator-console".to_owned(),
            "Open in Console",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.confirm(true, window, cx)));
        let cancel = dialog_button(
            "database-generator-cancel",
            "database-generator-cancel".to_owned(),
            "Cancel",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        DialogButtons::new()
            .primary(run)
            .other(console)
            .other(cancel)
            .into_row()
    }

    fn badge(&self) -> String {
        let mut parts = vec![self.source_name.clone()];
        if let Some(database) = &self.database
            && !database.is_empty()
        {
            parts.push(database.clone());
        }
        if !self.table.schema.is_empty() {
            parts.push(self.table.schema.clone());
        }
        parts.push(self.table.name.clone());
        parts.join(" · ")
    }
}

#[cfg(all(test, windows))]
impl DataGeneratorDialog {
    /// How many rows the form asks for, for the tests of the window.
    pub(crate) fn row_count_for_test(&self) -> usize {
        self.row_count
    }

    /// The generator of each column, for the tests of the window.
    pub(crate) fn kinds_for_test(&self) -> Vec<GeneratorKind> {
        self.columns
            .iter()
            .map(|column| column.kind.clone())
            .collect()
    }

    /// The preview as the dialog builds it, for the tests of the window.
    pub(crate) fn preview_for_test(&self) -> Result<String, String> {
        self.preview()
    }
}

impl Render for DataGeneratorDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let viewport = window.viewport_size();
        let (view_width, view_height) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = WIDTH.min(view_width - 2. * DIALOG_PADDING);
        let place = DialogPlace {
            left: ((view_width - width) / 2.).max(0.),
            top: (view_height * 0.08).max(0.),
            width,
            height: None,
        };

        let badge = div()
            .text_size(px(TEXT_SMALL))
            .text_color(theme.text_muted)
            .child(self.badge());
        let rows = form_row(LABEL_WIDTH, "Rows", self.rows_row(&theme, cx), &theme);
        let columns_label = div()
            .text_size(px(TEXT_SMALL))
            .text_color(theme.text_muted)
            .child("Click a column to change its generator.");
        let columns = self.columns_list(&theme, window, cx);
        let preview = self.sql_view(&theme, window, cx);
        let status = self.status_view(&theme);
        let buttons = self.buttons(&theme, cx);

        let shell = surface(&theme)
            .id("database-generator")
            .debug_selector(|| "database-generator".to_owned())
            .key_context("DatabaseGenerator")
            .track_focus(&self.focus)
            .text_size(px(UI_SIZE))
            .text_color(theme.text)
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| this.key(event, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation(),
            );
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(rows)
            .child(columns_label)
            .child(columns)
            .child(preview)
            .children(status)
            .child(buttons);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        let frame = dialog_window(
            DialogSpec {
                key: "database-generator",
                title: format!("Generate Data into {}", self.table.name).into(),
                extra: Some(badge.into_any_element()),
                place,
                min: (640., 480.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        );
        frame.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, window, cx| this.close(window, cx)),
        )
    }
}
