//! The Local History window of a SQL console: the texts the console held on its runs, the
//! one that is chosen in full, and Restore, which hands the text back to the console.
//!
//! The window knows no files: it shows the revisions that `database::ConsoleHistory` kept
//! and hands the chosen text to `on_restore`, which writes it into the console and closes
//! the window.

use std::sync::Arc;

use database::{ConsoleRevision, HistoryStore};
use ui_kit::base::InteractiveElementExt;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;
use crate::database_panel::small_button;

/// The width of the window.
const WIDTH: f32 = 860.;
/// The height of the list of the revisions.
const LIST_HEIGHT: f32 = 320.;
/// The height of a row of the list.
const REVISION_ROW_HEIGHT: f32 = 46.;

/// What Restore does with the chosen text.
pub(crate) type OnConsoleRestore = Arc<dyn Fn(String, &mut Window, &mut App) + Send + Sync>;

/// The Local History window of a console.
pub struct ConsoleHistoryModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    /// The revisions of the console, newest first.
    revisions: Vec<ConsoleRevision>,
    selected: usize,
    on_restore: OnConsoleRestore,
    list_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
}

impl ConsoleHistoryModal {
    /// Opens the window over the workspace with the revisions of one console.
    pub(crate) fn show(
        revisions: Vec<ConsoleRevision>,
        on_restore: OnConsoleRestore,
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
            revisions,
            selected: 0,
            on_restore,
            list_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.revisions.len() {
            self.selected = index;
            cx.notify();
        }
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.revisions.is_empty() {
            return;
        }
        let last = self.revisions.len() as isize - 1;
        self.selected = (self.selected as isize + step).clamp(0, last) as usize;
        cx.notify();
    }

    /// Restores the chosen text into the console and closes the window.
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(revision) = self.revisions.get(self.selected).cloned() else {
            return;
        };
        let on_restore = self.on_restore.clone();
        self.close(window, cx);
        on_restore(revision.text, window, cx);
    }

    /// Copies the chosen text to the clipboard; the window stays open.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(revision) = self.revisions.get(self.selected) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(revision.text.clone()));
        cx.notify();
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
                self.restore(window, cx);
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

    /// The revisions, newest first: the time of the run and the first line of its text.
    fn list(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let hover = theme.selection_hover;
        for (index, revision) in self.revisions.iter().enumerate() {
            let chosen = index == self.selected;
            let time = HistoryStore::format_timestamp(revision.at);
            let line = revision.first_line().to_owned();
            let lines = revision.text.lines().count();
            let row = div()
                .id(("database-console-history-row", index))
                .debug_selector(move || format!("database-console-history-row-{index}"))
                .flex()
                .items_center()
                .gap(px(SPACE_L))
                .h(px(REVISION_ROW_HEIGHT))
                .px(px(SPACE_M))
                .when(chosen, |row| row.bg(theme.selection_inactive))
                .when(!chosen, move |row| row.hover(move |style| style.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
                .on_double_click(cx.listener(move |this, _, window, cx| {
                    this.choose(index, cx);
                    this.restore(window, cx);
                }))
                .child(
                    div()
                        .flex_none()
                        .w(px(150.))
                        .text_size(px(TEXT_SMALL))
                        .text_color(if chosen {
                            theme.text
                        } else {
                            theme.text_secondary
                        })
                        .child(time),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .justify_center()
                        .child(
                            div()
                                .truncate()
                                .font_family(MONO_FONT)
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text)
                                .child(line),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
                                .child(format!(
                                    "{} {}",
                                    lines,
                                    if lines == 1 { "line" } else { "lines" }
                                )),
                        ),
                );
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .p(px(SPACE_L))
                    .text_color(theme.text_secondary)
                    .child("No revisions yet: the console keeps its text each time it runs.")
                    .into_any_element(),
            );
        }
        scrollable(
            "database-console-history-list",
            &self.list_scroll,
            div()
                .id("database-console-history-rows")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.list_scroll)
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

    /// The chosen revision in full.
    fn preview(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let text = self
            .revisions
            .get(self.selected)
            .map(|revision| revision.text.clone())
            .unwrap_or_default();
        scrollable(
            "database-console-history-preview",
            &self.preview_scroll,
            div()
                .id("database-console-history-preview-text")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.preview_scroll)
                .p(px(SPACE_M))
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(if text.is_empty() {
                    theme.text_muted
                } else {
                    theme.text
                })
                .child(if text.is_empty() {
                    "Choose a revision to read it.".to_owned()
                } else {
                    text
                }),
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h(px(160.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(theme.hover)
    }
}

impl Render for ConsoleHistoryModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let can_restore = !self.revisions.is_empty();
        let restore = dialog_button(
            "database-console-history-restore",
            "database-console-history-restore".to_owned(),
            "Restore",
            true,
            can_restore,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.restore(window, cx)));
        let cancel = dialog_button(
            "database-console-history-cancel",
            "database-console-history-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let copy = small_button("database-console-history-copy", "Copy", &theme)
            .debug_selector(|| "database-console-history-copy".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.copy(cx)));
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(copy)
            .child(div().flex_1())
            .child(cancel)
            .child(restore);

        let shell = surface(&theme)
            .id("database-console-history")
            .debug_selector(|| "database-console-history".to_owned())
            .key_context("DatabaseConsoleHistory")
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
                        "Every run keeps the text of the console. Restore writes it back into the console.",
                    ),
            )
            .child(self.list(&theme, window, cx))
            .child(self.preview(&theme, window, cx))
            .child(buttons);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-console-history",
                title: "Console Local History".into(),
                extra: None,
                place: place(window, WIDTH, 620.),
                min: (560., 420.),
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
impl ConsoleHistoryModal {
    /// How many revisions the window offers, for the window tests.
    pub(crate) fn revisions_count_for_test(&self) -> usize {
        self.revisions.len()
    }

    /// The row Restore would give back, for the window tests.
    pub(crate) fn selected_index_for_test(&self) -> usize {
        self.selected
    }
}
