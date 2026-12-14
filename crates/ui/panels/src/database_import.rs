//! The Import Data dialog of the Database tool: a file of comma-separated, tab-separated or
//! JSON values, the mapping of its columns to the columns of a table, a preview of the rows
//! and of the first `INSERT` statement, and the statements that write the file.
//!
//! The dialog reads the file only when the user asks for it, and it writes nothing itself:
//! the statements go to the callback the window gives it, so the same dialog serves the
//! console and any other writer of the product.

use std::path::Path;
use std::sync::Arc;

use database::{
    ColumnMapping, Dialect, ImportFormat, ImportOptions, ParsedImport, Table, auto_map_columns,
    build_insert_batches, parse_import_file,
};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the dialog.
const WIDTH: f32 = 760.;
/// The column of the labels of the form.
const LABEL_WIDTH: f32 = 120.;
/// How many rows of the file the preview draws.
const PREVIEW_ROWS: usize = 20;
/// The height of the list of the mapping.
const MAPPING_HEIGHT: f32 = ROW_HEIGHT * 5. + 2.;
/// The height of the preview of the rows.
const PREVIEW_HEIGHT: f32 = 140.;
/// The height of the preview of the statement.
const SQL_HEIGHT: f32 = 92.;

/// What the dialog does with the statements it builds: the window runs them.
#[allow(clippy::type_complexity)]
pub(crate) type ImportAction = Arc<dyn Fn(Vec<String>, &mut Window, &mut App) + Send + Sync>;

/// The outcome of the last load or of the last attempt to import.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Status {
    good: bool,
    text: String,
}

/// The dialog over the window: the file, the options of its format, the mapping of the
/// columns and the preview of the rows and of the statement.
pub(crate) struct ImportDataDialog {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened: the tree or the editor.
    return_focus: Option<FocusHandle>,
    source_name: String,
    database: Option<String>,
    table: Table,
    dialect: Dialect,
    on_run: ImportAction,
    path: TextField,
    options: ImportOptions,
    parsed: Option<ParsedImport>,
    mapping: Vec<ColumnMapping>,
    status: Option<Status>,
    mapping_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    sql_scroll: ScrollHandle,
}

impl ImportDataDialog {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show(
        source_name: String,
        database: Option<String>,
        table: Table,
        dialect: Dialect,
        on_run: ImportAction,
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
            source_name,
            database,
            table,
            dialect,
            on_run,
            path: TextField::default(),
            options: ImportOptions::default(),
            parsed: None,
            mapping: Vec::new(),
            status: None,
            mapping_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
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

    fn set_error(&mut self, reason: &str) {
        self.status = Some(Status {
            good: false,
            text: reason.to_owned(),
        });
    }

    /// A new path chooses the format of the file by its suffix.
    fn path_edited(&mut self, cx: &mut Context<Self>) {
        let path = Path::new(self.path.text.trim());
        if let Some(format) = ImportFormat::from_path(path)
            && format != self.options.format
        {
            self.options = self.options.with_format(format);
            cx.notify();
        }
    }

    /// Asks the system for the file to import and loads it.
    fn browse(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose the File to Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                this.path = TextField::from_text(chosen.display().to_string());
                this.path_edited(cx);
                this.load(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Reads the file of the path with the options of the form and maps its columns to the
    /// columns of the table again.
    fn load(&mut self, cx: &mut Context<Self>) {
        let path = Path::new(self.path.text.trim()).to_path_buf();
        if path.as_os_str().is_empty() {
            self.set_error("Choose the file to import.");
            cx.notify();
            return;
        }
        match parse_import_file(&path, &self.options) {
            Ok(parsed) => {
                self.mapping = auto_map_columns(&parsed.columns, &self.table);
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.status = Some(Status {
                    good: true,
                    text: format!("Loaded {} row(s) from {name}.", parsed.total_rows),
                });
                self.parsed = Some(parsed);
            }
            Err(reason) => {
                self.parsed = None;
                self.mapping.clear();
                self.set_error(&reason);
            }
        }
        cx.notify();
    }

    /// Reads the file again after an option of its format changed. A path without a file
    /// that was read yet does nothing.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.parsed.is_some() {
            self.load(cx);
        } else {
            cx.notify();
        }
    }

    fn choose_format(&mut self, format: ImportFormat, cx: &mut Context<Self>) {
        if self.options.format != format {
            self.options = self.options.with_format(format);
            self.reload(cx);
        }
    }

    fn choose_delimiter(&mut self, delimiter: char, cx: &mut Context<Self>) {
        if self.options.delimiter != delimiter {
            self.options.delimiter = delimiter;
            self.reload(cx);
        }
    }

    fn toggle_header(&mut self, cx: &mut Context<Self>) {
        self.options.has_header = !self.options.has_header;
        self.reload(cx);
    }

    fn toggle_trim(&mut self, cx: &mut Context<Self>) {
        self.options.trim_values = !self.options.trim_values;
        self.reload(cx);
    }

    /// The target a click on a row of the mapping chooses: the columns of the table in their
    /// order, then `(skip)`, and back to the first one.
    fn cycle_target(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut choices: Vec<Option<String>> = self
            .table
            .columns
            .iter()
            .map(|column| Some(column.name.clone()))
            .collect();
        choices.push(None);
        let Some(mapping) = self.mapping.get(index) else {
            return;
        };
        let current = mapping.target_column.clone();
        let position = choices
            .iter()
            .position(|choice| *choice == current)
            .unwrap_or(choices.len() - 1);
        let next = choices[(position + 1) % choices.len()].clone();
        if let Some(mapping) = self.mapping.get_mut(index) {
            mapping.target_column = next;
        }
        self.status = None;
        cx.notify();
    }

    /// The first statement of the import, for the preview, or the reason it cannot be built.
    /// It reads as many rows as one batch holds, so a long file costs the same as a short one.
    fn preview_statement(&self) -> Result<String, String> {
        let Some(parsed) = &self.parsed else {
            return Err("Choose a file and load it.".to_owned());
        };
        let rows = &parsed.rows[..parsed.rows.len().min(self.options.batch_size)];
        build_insert_batches(
            &self.table,
            self.dialect,
            &self.mapping,
            rows,
            self.options.batch_size,
        )
        .map(|batches| batches.into_iter().next().unwrap_or_default())
    }

    /// The statements of the whole file, or the reason they cannot be built.
    fn statements(&self) -> Result<Vec<String>, String> {
        let Some(parsed) = &self.parsed else {
            return Err("Choose a file and load it.".to_owned());
        };
        build_insert_batches(
            &self.table,
            self.dialect,
            &self.mapping,
            &parsed.rows,
            self.options.batch_size,
        )
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.statements() {
            Ok(statements) => {
                let on_run = self.on_run.clone();
                on_run(statements, window, cx);
                self.close(window, cx);
            }
            Err(reason) => {
                self.set_error(&reason);
                cx.notify();
            }
        }
    }

    fn type_into(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let before = self.path.text.clone();
        if !self.path.key_with_clipboard(event, false, cx) {
            return;
        }
        if self.path.text != before {
            self.path_edited(cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.close(window, cx);
            }
            "enter" => {
                cx.stop_propagation();
                self.confirm(window, cx);
            }
            _ => self.type_into(event, cx),
        }
    }

    /// A field of the form: the border of the active field is the accent.
    fn field_view(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("database-import-path")
            .debug_selector(|| "database-import-path".to_owned())
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(0.))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .overflow_hidden()
            .cursor_text()
            .text_color(theme.text)
            .children(text_field_children_named(
                FieldMouse::with_edit(
                    cx,
                    |this| Some(&mut this.path),
                    |this, cx| this.path_edited(cx),
                ),
                "database-import-field",
                &self.path,
                theme.text,
                theme.text,
                theme.selection,
                theme.caret,
                TEXT_SMALL,
                true,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
    }

    /// The field of the path with the buttons that choose the file and read it.
    fn file_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let browse = dialog_button(
            "database-import-browse",
            "database-import-browse".to_owned(),
            "Browse…",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.browse(cx)));
        let load = dialog_button(
            "database-import-load",
            "database-import-load".to_owned(),
            "Load",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.load(cx)));
        form_row(
            LABEL_WIDTH,
            "File",
            div()
                .flex()
                .items_center()
                .gap(px(SPACE_M))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(self.field_view(theme, cx)),
                )
                .child(browse)
                .child(load),
            theme,
        )
    }

    fn format_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let choices = ImportFormat::all()
            .into_iter()
            .enumerate()
            .map(|(index, format)| {
                let selected = self.options.format == format;
                let selector = format!("database-import-format-{}", export_name(format));
                div()
                    .id(("database-import-format", index))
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
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_format(format, cx)))
                    .child(format.title())
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .children(choices)
    }

    fn delimiter_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let choices = [(",", ','), (";", ';'), ("Tab", '\t')]
            .into_iter()
            .enumerate()
            .map(|(index, (label, delimiter))| {
                let selected = self.options.delimiter == delimiter;
                let selector = match delimiter {
                    ',' => "database-import-delimiter-comma".to_owned(),
                    ';' => "database-import-delimiter-semicolon".to_owned(),
                    _ => "database-import-delimiter-tab".to_owned(),
                };
                div()
                    .id(("database-import-delimiter", index))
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
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.choose_delimiter(delimiter, cx)),
                    )
                    .child(label.to_owned())
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .children(choices)
    }

    fn options_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let header = checkbox_row(
            "database-import-header",
            "First row is header",
            self.options.has_header,
            theme,
        )
        .debug_selector(|| "database-import-header".to_owned())
        .on_click(cx.listener(|this, _, _, cx| this.toggle_header(cx)));
        let trim = checkbox_row(
            "database-import-trim",
            "Trim whitespace",
            self.options.trim_values,
            theme,
        )
        .debug_selector(|| "database-import-trim".to_owned())
        .on_click(cx.listener(|this, _, _, cx| this.toggle_trim(cx)));
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_L))
            .child(header)
            .child(trim)
    }

    fn mapping_list(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = if self.mapping.is_empty() {
            vec![
                div()
                    .px(px(ROW_PADDING_X))
                    .py(px(SPACE_S))
                    .text_color(theme.text_muted)
                    .child("Load a file to map its columns.")
                    .into_any_element(),
            ]
        } else {
            self.mapping
                .iter()
                .enumerate()
                .map(|(index, mapping)| {
                    let target = mapping
                        .target_column
                        .clone()
                        .unwrap_or_else(|| "(skip)".to_owned());
                    let selected = mapping.target_column.is_some();
                    div()
                        .id(("database-import-map", index))
                        .debug_selector(move || format!("database-import-map-{index}"))
                        .flex()
                        .items_center()
                        .gap(px(SPACE_M))
                        .h(px(ROW_HEIGHT))
                        .px(px(ROW_PADDING_X))
                        .rounded(px(ROW_RADIUS))
                        .cursor_pointer()
                        .hover(move |style| style.bg(theme.hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.cycle_target(index, cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .child(mapping.source_name.clone()),
                        )
                        .child(div().text_color(theme.text_muted).child("→"))
                        .child(
                            div()
                                .w(px(180.))
                                .flex_none()
                                .text_color(if selected {
                                    theme.text
                                } else {
                                    theme.text_muted
                                })
                                .child(target),
                        )
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        };
        let area = scrollable(
            "database-import-mapping-list",
            &self.mapping_scroll,
            div()
                .id("database-import-mapping-rows")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.mapping_scroll)
                .children(rows),
            theme,
            window,
            cx,
        );
        div()
            .h(px(MAPPING_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .debug_selector(|| "database-import-mapping".to_owned())
            .child(area)
    }

    fn preview_view(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = match &self.parsed {
            Some(parsed) if !parsed.rows.is_empty() => parsed
                .rows
                .iter()
                .take(PREVIEW_ROWS)
                .map(|row| {
                    let line = row
                        .iter()
                        .map(|value| value.clone().unwrap_or_else(|| "NULL".to_owned()))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    div().child(line).into_any_element()
                })
                .collect::<Vec<_>>(),
            _ => vec![
                div()
                    .text_color(theme.text_muted)
                    .child("The rows of the file appear here.")
                    .into_any_element(),
            ],
        };
        let area = scrollable(
            "database-import-preview-rows",
            &self.preview_scroll,
            div()
                .id("database-import-preview-lines")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.preview_scroll)
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.code)
                .children(rows),
            theme,
            window,
            cx,
        );
        div()
            .h(px(PREVIEW_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .debug_selector(|| "database-import-preview".to_owned())
            .child(area)
    }

    fn count_view(&self, theme: &Theme) -> Div {
        let (count, warnings) = match &self.parsed {
            Some(parsed) => (parsed.total_rows, parsed.warnings.len()),
            None => (0, 0),
        };
        let mut text = format!("{count} row(s)");
        if warnings > 0 {
            text.push_str(&format!(" · {warnings} warning(s)"));
        }
        div()
            .debug_selector(|| "database-import-count".to_owned())
            .text_size(px(TEXT_SMALL))
            .text_color(if warnings > 0 {
                theme.error
            } else {
                theme.text_muted
            })
            .child(text)
    }

    fn sql_view(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (text, failed) = match self.preview_statement() {
            Ok(statement) => (statement, false),
            Err(reason) => (reason, true),
        };
        let area = scrollable(
            "database-import-sql-lines",
            &self.sql_scroll,
            div()
                .id("database-import-sql-text")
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
            .debug_selector(|| "database-import-sql".to_owned())
            .child(area)
    }

    fn status_view(&self, theme: &Theme) -> Option<Div> {
        let status = self.status.as_ref()?;
        Some(
            div()
                .debug_selector(|| "database-import-status".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(if status.good {
                    theme.success
                } else {
                    theme.error
                })
                .child(status.text.clone()),
        )
    }

    fn buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let rows = self
            .parsed
            .as_ref()
            .map(|parsed| parsed.total_rows)
            .unwrap_or(0);
        let enabled = rows > 0
            && build_insert_batches(
                &self.table,
                self.dialect,
                &self.mapping,
                &self
                    .parsed
                    .as_ref()
                    .map(|parsed| {
                        parsed.rows[..parsed.rows.len().min(self.options.batch_size)].to_vec()
                    })
                    .unwrap_or_default(),
                self.options.batch_size,
            )
            .is_ok();
        let confirm = dialog_button(
            "database-import-confirm",
            "database-import-confirm".to_owned(),
            &format!("Import {rows} Rows"),
            true,
            enabled,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx)));
        let cancel = dialog_button(
            "database-import-cancel",
            "database-import-cancel".to_owned(),
            "Cancel",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        DialogButtons::new()
            .primary(confirm)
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
        parts.join(" · ")
    }
}

#[cfg(all(test, windows))]
impl ImportDataDialog {
    /// The format the form reads the file with, for the tests of the window.
    pub(crate) fn format_for_test(&self) -> ImportFormat {
        self.options.format
    }

    /// The mapping of the columns, for the tests of the window.
    pub(crate) fn mapping_for_test(&self) -> Vec<ColumnMapping> {
        self.mapping.clone()
    }

    /// How many rows the last load read.
    pub(crate) fn rows_for_test(&self) -> usize {
        self.parsed
            .as_ref()
            .map(|parsed| parsed.total_rows)
            .unwrap_or(0)
    }
}

impl Render for ImportDataDialog {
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
        let file = self.file_row(&theme, cx);
        let format = form_row(LABEL_WIDTH, "Format", self.format_row(&theme, cx), &theme);
        let delimiter = form_row(
            LABEL_WIDTH,
            "Delimiter",
            self.delimiter_row(&theme, cx),
            &theme,
        );
        let options = form_aligned(LABEL_WIDTH, self.options_row(&theme, cx));
        let mapping = self.mapping_list(&theme, window, cx);
        let preview_label = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("Preview"),
            )
            .child(self.count_view(&theme));
        let preview = self.preview_view(&theme, window, cx);
        let sql = self.sql_view(&theme, window, cx);
        let status = self.status_view(&theme);
        let buttons = self.buttons(&theme, cx);

        let shell = surface(&theme)
            .id("database-import")
            .debug_selector(|| "database-import".to_owned())
            .key_context("DatabaseImport")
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
            .child(file)
            .child(format)
            .child(delimiter)
            .child(options)
            .child(mapping)
            .child(preview_label)
            .child(preview)
            .child(sql)
            .children(status)
            .child(buttons);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        let frame = dialog_window(
            DialogSpec {
                key: "database-import",
                title: format!("Import Data into {}", self.table.name).into(),
                extra: Some(badge.into_any_element()),
                place,
                min: (640., 520.),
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

/// The part of a format in a selector: `csv`, `tsv` or `json`.
fn export_name(format: ImportFormat) -> &'static str {
    match format {
        ImportFormat::Csv => "csv",
        ImportFormat::Tsv => "tsv",
        ImportFormat::Json => "json",
    }
}
