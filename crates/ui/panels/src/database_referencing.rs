//! The Referencing Rows window of a data grid: the tables whose foreign key points at the
//! column of the chosen cell, as `Find Referencing Rows` lists them in DataGrip.
//!
//! The window knows no database: it shows the candidates that `database::referencing_tables`
//! found and hands the chosen row to `on_pick`, which opens that table with the condition of
//! the key.

use std::sync::Arc;

use database::ReferencingTable;
use ui_kit::base::InteractiveElementExt;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;

/// The width of the window.
const WIDTH: f32 = 520.;
/// The height of the list of the candidates.
const LIST_HEIGHT: f32 = 260.;
/// The height of a row of the list.
const ROW_HEIGHT: f32 = 42.;

/// What Open does with the chosen candidate: its index in the list.
pub(crate) type OnReferencingPick = Arc<dyn Fn(usize, &mut Window, &mut App) + Send + Sync>;

/// The Referencing Rows window.
pub struct ReferencingRowsModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    candidates: Vec<ReferencingTable>,
    selected: usize,
    on_pick: OnReferencingPick,
    scroll: ScrollHandle,
}

impl ReferencingRowsModal {
    /// Opens the window over the workspace with the tables that reference the cell.
    pub(crate) fn show(
        candidates: Vec<ReferencingTable>,
        on_pick: OnReferencingPick,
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
            candidates,
            selected: 0,
            on_pick,
            scroll: ScrollHandle::new(),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.candidates.len() {
            self.selected = index;
            cx.notify();
        }
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.candidates.is_empty() {
            return;
        }
        let last = self.candidates.len() as isize - 1;
        self.selected = (self.selected as isize + step).clamp(0, last) as usize;
        cx.notify();
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected >= self.candidates.len() {
            return;
        }
        let on_pick = self.on_pick.clone();
        let selected = self.selected;
        self.close(window, cx);
        on_pick(selected, window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.open(window, cx);
                cx.stop_propagation();
            }
            "down" => {
                self.step(1, cx);
                cx.stop_propagation();
            }
            "up" => {
                self.step(-1, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    /// The list of the tables that reference the cell.
    fn list(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let hover = theme.selection_hover;
        for (index, candidate) in self.candidates.iter().enumerate() {
            let chosen = index == self.selected;
            let table = candidate.table.clone();
            let column = candidate.column.clone();
            let schema = candidate.schema.clone();
            let row = div()
                .id(("database-referencing-row", index))
                .debug_selector(move || format!("database-referencing-row-{index}"))
                .flex()
                .items_center()
                .gap(px(SPACE_L))
                .h(px(ROW_HEIGHT))
                .px(px(SPACE_M))
                .when(chosen, |row| row.bg(theme.selection_inactive))
                .when(!chosen, move |row| row.hover(move |style| style.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
                .on_double_click(cx.listener(move |this, _, window, cx| {
                    this.choose(index, cx);
                    this.open(window, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .justify_center()
                        .child(div().truncate().child(table))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
                                .child(format!("Foreign key column: {column}")),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child(schema),
                );
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .p(px(SPACE_L))
                    .text_color(theme.text_secondary)
                    .child("No table references this column.")
                    .into_any_element(),
            );
        }
        scrollable(
            "database-referencing-list",
            &self.scroll,
            div()
                .id("database-referencing-rows")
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

impl Render for ReferencingRowsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let can_open = !self.candidates.is_empty();
        let open = dialog_button(
            "database-referencing-open",
            "database-referencing-open".to_owned(),
            "Open",
            true,
            can_open,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)));
        let cancel = dialog_button(
            "database-referencing-cancel",
            "database-referencing-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(open).other(cancel);

        let shell = surface(&theme)
            .id("database-referencing")
            .debug_selector(|| "database-referencing".to_owned())
            .key_context("DatabaseReferencingRows")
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
                    .child("Pick the table to open with the rows that reference this cell."),
            )
            .child(self.list(&theme, window, cx))
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-referencing",
                title: "Referencing Rows".into(),
                extra: None,
                place: place(window, WIDTH, 430.),
                min: (400., 320.),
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
impl ReferencingRowsModal {
    /// How many candidates the window offers, for the window tests.
    pub(crate) fn candidates_count_for_test(&self) -> usize {
        self.candidates.len()
    }

    /// The row Open would pick, for the window tests.
    pub(crate) fn selected_index_for_test(&self) -> usize {
        self.selected
    }
}
