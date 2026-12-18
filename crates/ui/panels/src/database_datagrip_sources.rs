//! The Import DataGrip Data Sources window of the Database tool: the connections found
//! in the configuration folders of DataGrip, a checkbox for each one and the Import
//! button.
//!
//! The window writes nothing itself: it hands the chosen sources to the panel, which
//! creates them, records the mapping of their DataGrip ids and sets the status.

use database::datagrip::DataGripSource;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;
use crate::database_panel::{DatabasePanel, small_button};

/// The width of the window.
const WIDTH: f32 = 760.;
/// The height of the list of the sources.
const LIST_HEIGHT: f32 = 280.;

/// The dialog over the window: the found DataGrip sources with their checkboxes.
pub struct DataGripSourcesModal {
    workspace: WeakEntity<Workspace>,
    panel: Entity<DatabasePanel>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    sources: Vec<DataGripSource>,
    selected: Vec<bool>,
    scroll: ScrollHandle,
}

impl DataGripSourcesModal {
    /// Opens the window over the workspace with the DataGrip sources found.
    pub(crate) fn show(
        panel: Entity<DatabasePanel>,
        sources: Vec<DataGripSource>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let selected = vec![true; sources.len()];
        let view = cx.new(|cx| Self {
            workspace: weak,
            panel,
            focus: cx.focus_handle(),
            return_focus,
            sources,
            selected,
            scroll: ScrollHandle::new(),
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

    fn selected_count(&self) -> usize {
        self.selected.iter().filter(|on| **on).count()
    }

    fn can_import(&self) -> bool {
        !self.sources.is_empty() && self.selected_count() > 0
    }

    /// Hands the checked sources to the panel and closes the window.
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        let chosen: Vec<DataGripSource> = self
            .sources
            .iter()
            .zip(&self.selected)
            .filter(|(_, on)| **on)
            .map(|(source, _)| source.clone())
            .collect();
        self.panel
            .update(cx, |panel, cx| panel.import_datagrip_sources(chosen, cx));
        self.close(window, cx);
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

    fn list(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, source) in self.sources.iter().enumerate() {
            let on = self.selected.get(index).copied().unwrap_or(false);
            let name = source.name.clone();
            let product = source.kind.title();
            let url = source.url.clone();
            let user = if source.user.trim().is_empty() {
                "User: —".to_owned()
            } else {
                format!("User: {}", source.user.trim())
            };
            let row = div()
                .id(("datagrip-sources-row", index))
                .debug_selector(move || format!("datagrip-sources-row-{index}"))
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
                                        .child(product),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(MONO_FONT)
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_secondary)
                                .child(url),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
                                .child(user),
                        ),
                );
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .debug_selector(|| "datagrip-sources-empty".to_owned())
                    .p(px(SPACE_L))
                    .text_color(theme.text_secondary)
                    .child("No DataGrip data sources were found.")
                    .into_any_element(),
            );
        }
        scrollable(
            "datagrip-sources-list",
            &self.scroll,
            div()
                .id("datagrip-sources-rows")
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

impl Render for DataGripSourcesModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let select_all = small_button("datagrip-sources-select-all", "Select All", &theme)
            .debug_selector(|| "datagrip-sources-select-all".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.select_all(cx)));
        let select_none = small_button("datagrip-sources-select-none", "None", &theme)
            .debug_selector(|| "datagrip-sources-select-none".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.select_none(cx)));
        let count = format!(
            "{} of {} selected",
            self.selected_count(),
            self.sources.len()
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
            "datagrip-sources-import",
            "datagrip-sources-import".to_owned(),
            "Import",
            true,
            can_import,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.import(window, cx)));
        let cancel = dialog_button(
            "datagrip-sources-cancel",
            "datagrip-sources-cancel".to_owned(),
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
            .id("datagrip-sources-modal")
            .debug_selector(|| "datagrip-sources-modal".to_owned())
            .key_context("DataGripSources")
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
                    .child(
                        "Choose the DataGrip data sources to import. Passwords are not \
                         imported; they are asked for on the first connection.",
                    ),
            )
            .child(toolbar)
            .child(self.list(&theme, window, cx))
            .child(buttons);

        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "datagrip-sources",
                title: "Import DataGrip Data Sources".into(),
                extra: None,
                place: place(window, WIDTH, 500.),
                min: (520., 380.),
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
impl DataGripSourcesModal {
    /// The names of the sources the window offers, for the window tests.
    pub(crate) fn names_for_test(&self) -> Vec<String> {
        self.sources
            .iter()
            .map(|source| source.name.clone())
            .collect()
    }

    /// Whether each source is checked, for the window tests.
    pub(crate) fn selected_for_test(&self) -> Vec<bool> {
        self.selected.clone()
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
}
