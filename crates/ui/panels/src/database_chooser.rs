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
use ui_kit::base::InteractiveElementExt;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the window.
const WIDTH: f32 = 760.;
/// The height of the list of the candidates.
const LIST_HEIGHT: f32 = 220.;
/// The height of the SQL of the chosen candidate under the list.
const PREVIEW_HEIGHT: f32 = 150.;
/// The height of a row: the name of the part over its first line of SQL.
const CANDIDATE_ROW_HEIGHT: f32 = 52.;
/// The square of the dot that marks the kind of a row.
const KIND_DOT: f32 = 8.;

/// What the window does with the chosen part: runs it.
pub(crate) type ChooseScope = Arc<dyn Fn(ExecutionScope, &mut Window, &mut App) + Send + Sync>;

/// The dialog over the window: the candidates and the row Enter runs.
pub struct StatementChooserModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    candidates: Vec<ExecutionScope>,
    /// The text of the console the candidates come from, for the line numbers of a row.
    console: String,
    /// The row Enter runs, while the candidates hold it.
    selected: usize,
    on_choose: ChooseScope,
    scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
}

impl StatementChooserModal {
    /// Opens the window over the workspace with the candidates the console offered and the
    /// text they were read from.
    pub(crate) fn show(
        candidates: Vec<ExecutionScope>,
        console: String,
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
            console,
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

    /// The list of the candidates, the statement under the caret first: the name of the part,
    /// its first line of SQL and the lines of the console it covers.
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
            let detail = detail_of(candidate, &self.console);
            let accent = kind_color(candidate.kind, theme);
            let row = div()
                .id(("database-chooser-row", index))
                .debug_selector(move || format!("database-chooser-row-{index}"))
                .flex()
                .items_center()
                .gap(px(SPACE_L))
                .h(px(CANDIDATE_ROW_HEIGHT))
                .px(px(SPACE_M))
                .when(chosen, |row| row.bg(theme.selection_inactive))
                .when(!chosen, move |row| row.hover(move |style| style.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
                .on_double_click(cx.listener(move |this, _, window, cx| {
                    this.choose(index, cx);
                    this.execute(window, cx);
                }))
                .child(
                    div()
                        .flex_none()
                        .w(px(KIND_DOT))
                        .h(px(KIND_DOT))
                        .rounded(px(KIND_DOT / 2.))
                        .bg(accent),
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
                                .text_size(px(UI_SIZE))
                                .text_color(theme.text)
                                .child(label),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(MONO_FONT)
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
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

    /// The SQL of the chosen candidate under the list: the whole fragment that runs, and the
    /// line where it stands.
    fn preview_box(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let chosen = self.candidates.get(self.selected);
        let (header, body) = match chosen {
            Some(candidate) => (
                format!(
                    "Will run · {} · {} {}",
                    detail_of(candidate, &self.console),
                    candidate.statement_count,
                    if candidate.statement_count == 1 {
                        "statement"
                    } else {
                        "statements"
                    },
                ),
                candidate.sql.clone(),
            ),
            None => ("Nothing to run".to_owned(), String::new()),
        };
        scrollable(
            "database-chooser-preview",
            &self.preview_scroll,
            div()
                .id("database-chooser-preview-text")
                .flex()
                .flex_col()
                .gap(px(SPACE_S))
                .overflow_y_scroll()
                .track_scroll(&self.preview_scroll)
                .p(px(SPACE_M))
                .child(
                    div()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_secondary)
                        .child(header),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text)
                        .child(body),
                ),
            theme,
            window,
            cx,
        )
        .flex_none()
        .h(px(PREVIEW_HEIGHT))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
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
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_secondary)
                    .child(
                        "Ctrl+Enter runs the highlighted fragment. The rest of the console is not executed.",
                    ),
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
pub(crate) fn place(window: &Window, width: f32, height: f32) -> DialogPlace {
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

/// The color of the dot that marks the kind of a row.
fn kind_color(kind: ExecutionScopeKind, theme: &Theme) -> Hsla {
    match kind {
        ExecutionScopeKind::Statement => theme.accent,
        ExecutionScopeKind::Subquery => theme.info,
        ExecutionScopeKind::Script => theme.text_secondary,
    }
}

/// The hint at the right of a row: the lines of the console the candidate covers.
fn detail_of(candidate: &ExecutionScope, console: &str) -> String {
    let first = line_at(console, candidate.start_byte);
    let last = line_at(
        console,
        candidate
            .end_byte
            .saturating_sub(1)
            .max(candidate.start_byte),
    );
    if first == last {
        format!("line {first}")
    } else {
        format!("lines {first}–{last}")
    }
}

/// The line a byte offset stands on, counted from one.
fn line_at(text: &str, byte: usize) -> usize {
    text.get(..byte.min(text.len()))
        .map_or(1, |head| head.matches('\n').count() + 1)
}

#[cfg(test)]
mod tests {
    use database::{ExecutionScope, ExecutionScopeKind};

    use super::{detail_of, line_at};

    fn candidate(
        kind: ExecutionScopeKind,
        start: usize,
        end: usize,
        count: usize,
    ) -> ExecutionScope {
        ExecutionScope {
            kind,
            label: String::new(),
            preview: String::new(),
            sql: String::new(),
            start_byte: start,
            end_byte: end,
            statement_count: count,
        }
    }

    #[test]
    fn the_detail_of_a_row_names_the_lines_it_covers() {
        let console = "SELECT 1;\nSELECT 2;\nSELECT 3;";
        assert_eq!(line_at(console, 10), 2, "a byte on the second line");
        assert_eq!(
            detail_of(
                &candidate(ExecutionScopeKind::Statement, 10, 19, 1),
                console
            ),
            "line 2"
        );
        assert_eq!(
            detail_of(
                &candidate(ExecutionScopeKind::Script, 0, console.len(), 3),
                console
            ),
            "lines 1–3"
        );
        assert_eq!(
            detail_of(&candidate(ExecutionScopeKind::Subquery, 0, 8, 1), console),
            "line 1"
        );
    }
}
