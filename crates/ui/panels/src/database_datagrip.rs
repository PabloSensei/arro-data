//! The Import DataGrip Consoles window of the Database tool: the consoles found in the
//! configuration folders of DataGrip, a checkbox for each one, the source of Arro Data
//! that receives them and the Import button.
//!
//! The window writes nothing itself: it hands the chosen consoles to the panel, which
//! imports them and sets the status of the window.

use std::collections::HashSet;

use database::Source;
use database::datagrip::DataGripConsole;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;
use crate::database_panel::{DatabasePanel, small_button};

/// The width of the window.
const WIDTH: f32 = 760.;
/// The height of the list of the consoles.
const LIST_HEIGHT: f32 = 280.;
/// The column of the labels of the form.
const LABEL_WIDTH: f32 = 120.;
/// How many characters of the first line of SQL the row shows.
const PREVIEW_CHARS: usize = 72;

/// The dialog over the window: the consoles, their checkboxes and the target source.
pub struct DataGripImportModal {
    workspace: WeakEntity<Workspace>,
    panel: Entity<DatabasePanel>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    consoles: Vec<DataGripConsole>,
    selected: Vec<bool>,
    imported: Vec<bool>,
    sources: Vec<Source>,
    /// The index of the target source in `sources`.
    target: usize,
    source_open: bool,
    scroll: ScrollHandle,
    error: Option<String>,
}

impl DataGripImportModal {
    /// Opens the window over the workspace with the consoles found and the sources of
    /// the panel.
    pub(crate) fn show(
        panel: Entity<DatabasePanel>,
        consoles: Vec<DataGripConsole>,
        pending_ids: HashSet<String>,
        imported_ids: HashSet<String>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let active_path = workspace.active_path();
        let (sources, imported_sources, preferred) = {
            let panel = panel.read(cx);
            (
                panel.sources(),
                panel.datagrip_source_map(),
                panel.preferred_import_source(active_path.as_deref()),
            )
        };
        let target = consoles
            .iter()
            .find_map(|console| {
                let key = database::datagrip::source_id_of_console(console)?;
                let mapped = imported_sources.get(key)?;
                sources
                    .iter()
                    .position(|source| source.id.as_str() == mapped.as_str())
            })
            .or_else(|| {
                consoles.iter().find_map(|console| {
                    let name = console.source_name.as_deref()?.trim().to_lowercase();
                    sources
                        .iter()
                        .position(|source| source.name.trim().to_lowercase() == name)
                })
            })
            .or_else(|| preferred.and_then(|id| sources.iter().position(|source| source.id == id)))
            .unwrap_or(0);
        let selected = consoles
            .iter()
            .map(|console| pending_ids.contains(&console.id))
            .collect();
        let imported = consoles
            .iter()
            .map(|console| imported_ids.contains(&console.id))
            .collect();
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let view = cx.new(|cx| Self {
            workspace: weak,
            panel,
            focus: cx.focus_handle(),
            return_focus,
            consoles,
            selected,
            imported,
            sources,
            target,
            source_open: false,
            scroll: ScrollHandle::new(),
            error: None,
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

    fn toggle_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(on) = self.selected.get_mut(index) {
            *on = !*on;
            cx.notify();
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected.fill(true);
        cx.notify();
    }

    fn select_none(&mut self, cx: &mut Context<Self>) {
        self.selected.fill(false);
        cx.notify();
    }

    fn choose_source(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.sources.len() {
            self.target = index;
            self.source_open = false;
            cx.notify();
        }
    }

    fn selected_count(&self) -> usize {
        self.selected.iter().filter(|on| **on).count()
    }

    fn can_import(&self) -> bool {
        !self.sources.is_empty() && self.selected_count() > 0
    }

    /// Imports the checked consoles into the target source and closes the window on
    /// success. A failed write keeps the window open and leaves the error on the panel.
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        let Some(source) = self
            .sources
            .get(self.target)
            .map(|source| source.id.clone())
        else {
            return;
        };
        let chosen: Vec<DataGripConsole> = self
            .consoles
            .iter()
            .zip(&self.selected)
            .filter(|(_, on)| **on)
            .map(|(console, _)| console.clone())
            .collect();
        let panel = self.panel.clone();
        let outcome = panel.update(cx, |panel, cx| {
            panel.import_datagrip_consoles(chosen, source.clone(), cx)
        });
        if let Some(paths) = outcome {
            self.close(window, cx);
            panel.update(cx, |panel, cx| {
                panel.open_imported_consoles(&source, &paths, window, cx);
            });
        } else {
            self.error = Some("The consoles were not imported.".to_owned());
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.import(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn source_view(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.sources.is_empty() {
            return div()
                .debug_selector(|| "datagrip-no-source".to_owned())
                .text_color(theme.text_secondary)
                .child("Add a data source first.")
                .into_any_element();
        }
        let current = self
            .sources
            .get(self.target)
            .map(|source| source.name.clone())
            .unwrap_or_default();
        let picker = div()
            .id("datagrip-source")
            .debug_selector(|| "datagrip-source".to_owned())
            .flex()
            .items_center()
            .justify_between()
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .text_color(theme.text)
            .cursor_pointer()
            .child(current)
            .child(icon("general/chevronDown", theme))
            .on_click(cx.listener(|this, _, _, cx| {
                this.source_open = !this.source_open;
                cx.notify();
            }));
        let mut column = div().flex().flex_col().gap(px(SPACE_XS)).child(picker);
        if self.source_open {
            let mut list = div().flex().flex_col();
            for (index, source) in self.sources.iter().enumerate() {
                let chosen = index == self.target;
                list = list.child(
                    div()
                        .id(("datagrip-source-item", index))
                        .debug_selector(move || format!("datagrip-source-{index}"))
                        .flex()
                        .items_center()
                        .h(px(ROW_HEIGHT))
                        .px(px(SPACE_M))
                        .rounded(px(ROW_RADIUS))
                        .text_color(theme.text)
                        .when(chosen, |this| this.bg(theme.selection))
                        .hover(move |style| style.bg(theme.hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_source(index, cx)))
                        .child(source.name.clone()),
                );
            }
            column = column.child(list);
        }
        column.into_any_element()
    }

    fn list(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, console) in self.consoles.iter().enumerate() {
            let on = self.selected.get(index).copied().unwrap_or(false);
            let name = console.name.clone();
            let source = console
                .source_name
                .clone()
                .unwrap_or_else(|| "DataGrip".to_owned());
            let preview = first_line(&console.sql);
            let lines = console.sql.lines().count().max(1);
            let imported = self.imported.get(index).copied().unwrap_or(false);
            let detail = format!(
                "{} {} · {} B{}",
                lines,
                if lines == 1 { "line" } else { "lines" },
                console.sql.len(),
                if imported { " · imported" } else { "" }
            );
            let row = div()
                .id(("datagrip-row", index))
                .debug_selector(move || format!("datagrip-row-{index}"))
                .flex()
                .items_start()
                .gap(px(SPACE_M))
                .w_full()
                .min_w(px(0.))
                .px(px(SPACE_M))
                .py(px(SPACE_S))
                .rounded(px(ROW_RADIUS))
                .cursor_pointer()
                .hover(move |style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_row(index, cx)))
                .child(div().pt(px(SPACE_XS)).child(checkbox(on, theme)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(SPACE_XS))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(SPACE_M))
                                .min_w(px(0.))
                                .child(div().truncate().text_color(theme.text).child(name))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(TEXT_SMALL))
                                        .text_color(theme.text_muted)
                                        .child(source),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(MONO_FONT)
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_secondary)
                                .child(preview),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child(detail),
                );
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .p(px(SPACE_L))
                    .text_color(theme.text_secondary)
                    .child("No DataGrip consoles with queries were found.")
                    .into_any_element(),
            );
        }
        scrollable(
            "datagrip-list",
            &self.scroll,
            div()
                .id("datagrip-rows")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .children(rows),
            theme,
            window,
            cx,
        )
        .flex_none()
        .h(px(LIST_HEIGHT))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
    }
}

impl Render for DataGripImportModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let select_all = small_button("datagrip-select-all", "Select All", &theme)
            .debug_selector(|| "datagrip-select-all".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.select_all(cx)));
        let select_none = small_button("datagrip-select-none", "None", &theme)
            .debug_selector(|| "datagrip-select-none".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.select_none(cx)));
        let count = format!(
            "{} of {} selected",
            self.selected_count(),
            self.consoles.len()
        );
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(select_all)
            .child(select_none)
            .child(
                div()
                    .ml(px(SPACE_S))
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(count),
            );

        let can_import = self.can_import();
        let import = dialog_button(
            "datagrip-import-confirm",
            "datagrip-import-confirm".to_owned(),
            "Import",
            true,
            can_import,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.import(window, cx)));
        let cancel = dialog_button(
            "datagrip-import-cancel",
            "datagrip-import-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(div().flex_1())
            .child(cancel)
            .child(import);

        let shell = surface(&theme)
            .id("datagrip-import")
            .debug_selector(|| "datagrip-import".to_owned())
            .key_context("DataGripImport")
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
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_secondary)
                    .child("Choose the DataGrip consoles to import as SQL consoles."),
            )
            .child(form_row(
                LABEL_WIDTH,
                "Target data source",
                self.source_view(&theme, cx),
                &theme,
            ))
            .child(toolbar)
            .child(self.list(&theme, window, cx))
            .children(self.error.as_ref().map(|error| {
                div()
                    .debug_selector(|| "datagrip-error".to_owned())
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.error)
                    .child(error.clone())
            }))
            .child(buttons);

        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "datagrip-import",
                title: "Import DataGrip Consoles".into(),
                extra: None,
                place: place(window, WIDTH, 560.),
                min: (520., 420.),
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

/// The first non-empty line of the SQL of a console, shortened for the row.
fn first_line(sql: &str) -> String {
    let line = sql
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    if line.chars().count() > PREVIEW_CHARS {
        let shortened: String = line.chars().take(PREVIEW_CHARS).collect();
        format!("{shortened}…")
    } else {
        line.to_owned()
    }
}

#[cfg(all(test, windows))]
impl DataGripImportModal {
    /// The names of the consoles the window offers, for the window tests.
    pub(crate) fn names_for_test(&self) -> Vec<String> {
        self.consoles
            .iter()
            .map(|console| console.name.clone())
            .collect()
    }

    /// Whether each console is checked, for the window tests.
    pub(crate) fn selected_for_test(&self) -> Vec<bool> {
        self.selected.clone()
    }

    /// Whether each console was imported before, for the window tests.
    pub(crate) fn imported_for_test(&self) -> Vec<bool> {
        self.imported.clone()
    }

    /// The source the window would import into, for the window tests.
    pub(crate) fn target_for_test(&self) -> Option<database::SourceId> {
        self.sources
            .get(self.target)
            .map(|source| source.id.clone())
    }

    /// Whether the Import button applies, for the window tests.
    pub(crate) fn can_import_for_test(&self) -> bool {
        self.can_import()
    }

    /// Toggles the checkbox of a row, for the window tests.
    #[allow(dead_code)]
    pub(crate) fn toggle_row_for_test(&mut self, index: usize, cx: &mut Context<Self>) {
        self.toggle_row(index, cx);
    }

    /// Chooses the target source, for the window tests.
    #[allow(dead_code)]
    pub(crate) fn choose_source_for_test(&mut self, index: usize, cx: &mut Context<Self>) {
        self.choose_source(index, cx);
    }
}
