//! The Choose Statement to Execute window of the Database tool: the statement under the
//! caret, the subqueries it holds and the whole console, as DataGrip asks them on
//! Ctrl+Enter while the text holds more than one statement.
//!
//! The window reads the candidates that [`database::execution_candidates`] found and reaches
//! no database. Enter, `Execute` and a click on a row hand the chosen candidate to the
//! callback the window was opened with, and the window closes; Escape and the cross close it
//! and give nothing.

use std::sync::Arc;

use database::{ExecutionScope, ExecutionScopeKind};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the window.
const WIDTH: f32 = 720.;
/// The height of the list of the candidates.
const LIST_HEIGHT: f32 = 260.;
/// The height of the SQL of the chosen candidate under the list.
const PREVIEW_HEIGHT: f32 = 96.;
/// The height of the badge of the kind of a row.
const BADGE_HEIGHT: f32 = 18.;

/// What the window does with the chosen part: runs it.
pub(crate) type ChooseScope = Arc<dyn Fn(ExecutionScope, &mut Window, &mut App) + Send + Sync>;

/// The dialog over the window: the candidates and the row Enter runs.
pub struct StatementChooserModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    candidates: Vec<ExecutionScope>,
    /// The row Enter runs, while the candidates hold it.
    selected: usize,
    on_choose: ChooseScope,
    scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
}

impl StatementChooserModal {
    /// Opens the window over the workspace with the candidates the console offered.
    pub(crate) fn show(
        candidates: Vec<ExecutionScope>,
        on_choose: ChooseScope,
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
            on_choose,
            scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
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

    /// Moves the choice over the rows by `step` rows and stops at the ends.
    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.candidates.is_empty() {
            return;
        }
        let last = self.candidates.len() as isize - 1;
        self.selected = (self.selected as isize + step).clamp(0, last) as usize;
        cx.notify();
    }

    /// Gives the chosen part to the caller and closes the window.
    fn execute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(candidate) = self.candidates.get(self.selected).cloned() else {
            return;
        };
        let on_choose = self.on_choose.clone();
        self.close(window, cx);
        on_choose(candidate, window, cx);
    }

    /// Closes the window with the focus back where it was.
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
                self.execute(window, cx);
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

    /// The list of the candidates, the statement under the caret first.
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
            let label = candidate.label.clone();
            let preview = candidate.preview.clone();
            let detail = detail_of(candidate);
            let row = div()
                .id(("database-chooser-row", index))
                .debug_selector(move || format!("database-chooser-row-{index}"))
                .flex()
                .items_center()
                .gap(px(SPACE_M))
                .h(px(ROW_HEIGHT + SPACE_M))
                .px(px(SPACE_M))
                .when(chosen, |row| row.bg(theme.selection_inactive))
                .when(!chosen, move |row| row.hover(move |style| style.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
                .child(kind_badge(candidate, theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(div().truncate().child(label))
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_secondary)
                                .truncate()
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
                    .child("The console holds no statement to run")
                    .into_any_element(),
            );
        }
        scrollable(
            "database-chooser-list",
            &self.scroll,
            div()
                .id("database-chooser-rows")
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

    /// The SQL of the chosen candidate under the list, while it says more than its row.
    fn preview_box(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let chosen = self.candidates.get(self.selected);
        let differs = chosen.is_some_and(|candidate| candidate.sql != candidate.preview);
        let body = match chosen {
            Some(candidate) if differs => div()
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text)
                .child(candidate.sql.clone()),
            _ => div()
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_muted)
                .child("The whole fragment is on its row above."),
        };
        scrollable(
            "database-chooser-preview",
            &self.preview_scroll,
            div()
                .id("database-chooser-preview-text")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.preview_scroll)
                .p(px(SPACE_M))
                .child(body),
            theme,
            window,
            cx,
        )
        .flex_none()
        .h(px(PREVIEW_HEIGHT))
        .rounded(px(CONTROL_RADIUS))
        .bg(theme.hover)
    }
}

#[cfg(all(test, windows))]
impl StatementChooserModal {
    /// The row Enter runs, for the window tests.
    pub(crate) fn selected_index_for_test(&self) -> usize {
        self.selected
    }

    /// How many candidates the window offers, for the window tests.
    pub(crate) fn candidates_count_for_test(&self) -> usize {
        self.candidates.len()
    }
}

impl Render for StatementChooserModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let can_execute = !self.candidates.is_empty();
        let execute = dialog_button(
            "database-chooser-execute",
            "database-chooser-execute".to_owned(),
            "Execute",
            true,
            can_execute,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.execute(window, cx)));
        let cancel = dialog_button(
            "database-chooser-cancel",
            "database-chooser-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new().primary(execute).other(cancel);

        let shell = surface(&theme)
            .id("database-chooser")
            .debug_selector(|| "database-chooser".to_owned())
            .key_context("DatabaseStatementChooser")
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
                    .text_color(theme.text_secondary)
                    .child("Pick the SQL fragment or run the whole console."),
            )
            .child(self.list(&theme, window, cx))
            .child(self.preview_box(&theme, window, cx))
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-chooser",
                title: "Choose Statement to Execute".into(),
                extra: None,
                place: place(window, WIDTH, 520.),
                min: (480., 360.),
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

/// Where the window stands in the window of the application: in the middle, with the height
/// this kind of window usually takes, so the first frame is close to its place.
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

/// The badge of the kind of a row: what the candidate is, and for the script how many
/// statements it runs.
fn kind_badge(candidate: &ExecutionScope, theme: &Theme) -> Div {
    let (text, color) = match candidate.kind {
        ExecutionScopeKind::Statement => ("Statement".to_owned(), theme.accent),
        ExecutionScopeKind::Subquery => ("Subquery".to_owned(), theme.info),
        ExecutionScopeKind::Script => (
            format!("All ({})", candidate.statement_count),
            theme.text_secondary,
        ),
    };
    div()
        .flex_none()
        .h(px(BADGE_HEIGHT))
        .px(px(SPACE_M))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CONTROL_RADIUS))
        .bg(theme.hover)
        .text_size(px(TEXT_SMALL))
        .text_color(color)
        .child(text)
}

/// The hint at the right of a row: how many statements it runs, or the byte range of it in
/// the console.
fn detail_of(candidate: &ExecutionScope) -> String {
    match candidate.kind {
        ExecutionScopeKind::Script => format!("{} statements", candidate.statement_count),
        _ => format!("bytes {}-{}", candidate.start_byte, candidate.end_byte),
    }
}
