//! The Compare Query Results window of the Database tool: two snapshots of a result, row by
//! row and cell by cell.
//!
//! The window owns no panel: the caller hands it the named snapshots it holds, and the window
//! compares the two chosen ones with [`database::compare_results`]. The table shows the rows
//! of both sides with the status of each one, Only Differences leaves the matching rows out,
//! and Copy Markdown Diff writes the report of [`database::format_diff_markdown`].

use database::{
    ResultCellDiff, ResultDiff, ResultRowDiff, ResultRowDiffKind, ResultSet, compare_results,
    format_diff_markdown,
};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the window.
const WIDTH: f32 = 960.;
/// The height of the table of the differences.
const TABLE_HEIGHT: f32 = 320.;
/// The height of the list of the results a selector opens.
const SIDES_HEIGHT: f32 = 132.;
/// The height of a badge.
const BADGE_HEIGHT: f32 = 16.;
/// The width of the column of the status of a row.
const STATUS_WIDTH: f32 = 20.;

/// Which selector of the top row is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// The window over the window: the snapshots, the two chosen ones and their compare.
pub(crate) struct ResultDiffModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the window opened.
    return_focus: Option<FocusHandle>,
    snapshots: Vec<(String, ResultSet)>,
    left: usize,
    right: usize,
    only_differences: bool,
    diff: ResultDiff,
    picking: Option<Side>,
    /// Whether the report went to the clipboard, so the window can say so.
    copied: bool,
    table_scroll: ScrollHandle,
    sides_scroll: ScrollHandle,
}

impl ResultDiffModal {
    /// Opens the compare of two of the snapshots. The indices are the snapshots to compare,
    /// which the caller usually takes as `(0, 1)`.
    pub(crate) fn show(
        snapshots: Vec<(String, ResultSet)>,
        left_index: usize,
        right_index: usize,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let last = snapshots.len().saturating_sub(1);
        let view = cx.new(|cx| {
            let mut modal = Self {
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                snapshots,
                left: left_index.min(last),
                right: right_index.min(last),
                only_differences: false,
                diff: ResultDiff::default(),
                picking: None,
                copied: false,
                table_scroll: ScrollHandle::new(),
                sides_scroll: ScrollHandle::new(),
            };
            modal.recalculate();
            modal
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// Compares the two chosen snapshots as they are now.
    fn recalculate(&mut self) {
        let (Some((left_label, left)), Some((right_label, right))) = (
            self.snapshots.get(self.left),
            self.snapshots.get(self.right),
        ) else {
            self.diff = ResultDiff::default();
            return;
        };
        self.diff = compare_results(left, right, left_label, right_label);
    }

    fn label(&self, index: usize) -> String {
        self.snapshots
            .get(index)
            .map(|(label, _)| label.clone())
            .unwrap_or_else(|| "Choose a result".to_owned())
    }

    fn choose_side(&mut self, side: Side, index: usize, cx: &mut Context<Self>) {
        if index >= self.snapshots.len() {
            return;
        }
        match side {
            Side::Left => self.left = index,
            Side::Right => self.right = index,
        }
        self.picking = None;
        self.copied = false;
        self.recalculate();
        cx.notify();
    }

    fn set_only_differences(&mut self, only: bool, cx: &mut Context<Self>) {
        self.only_differences = only;
        cx.notify();
    }

    /// Puts the report of the compare on the clipboard: the table as it is shown, so Only
    /// Differences writes the differences alone.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let report = format_diff_markdown(&self.diff, self.only_differences);
        cx.write_to_clipboard(ClipboardItem::new_string(report));
        self.copied = true;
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
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            if self.picking.take().is_some() {
                cx.notify();
            } else {
                self.close(window, cx);
            }
        }
    }

    /// A selector of the top row: the name of the snapshot and the chevron of its list.
    fn side_button(
        &self,
        selector: &'static str,
        title: &'static str,
        side: Side,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let index = match side {
            Side::Left => self.left,
            Side::Right => self.right,
        };
        let label = self.label(index);
        let open = self.picking == Some(side);
        let hover = theme.hover;
        let button = div()
            .id(selector)
            .debug_selector(move || selector.to_owned())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(SPACE_S))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(if open {
                theme.accent
            } else {
                theme.control_border
            })
            .text_color(theme.text)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(div().min_w(px(0.)).flex_1().truncate().child(label.clone()))
            .child(icon(
                if open {
                    "general/chevronUp"
                } else {
                    "general/chevronDown"
                },
                theme,
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.picking = if this.picking == Some(side) {
                    None
                } else {
                    Some(side)
                };
                cx.notify();
            }));
        #[cfg(test)]
        let button = button.child(bounds_probe(
            format!("{selector}-label"),
            Some(label.into()),
        ));
        div()
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .flex_1()
            .min_w(px(0.))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(title),
            )
            .child(button)
    }

    /// The list of the snapshots a selector opens.
    fn sides_list(
        &mut self,
        side: Side,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = match side {
            Side::Left => self.left,
            Side::Right => self.right,
        };
        let prefix = match side {
            Side::Left => "database-result-diff-left",
            Side::Right => "database-result-diff-right",
        };
        let rows = self
            .snapshots
            .iter()
            .enumerate()
            .map(|(index, (label, result))| {
                let chosen = index == selected;
                let selector = format!("{prefix}-{index}");
                let debug = selector.clone();
                let hover = theme.hover;
                let row = div()
                    .id(("database-result-diff-side", index))
                    .debug_selector(move || debug.clone())
                    .flex()
                    .items_center()
                    .h(px(CONTROL_HEIGHT))
                    .px(px(SPACE_M))
                    .rounded(px(CONTROL_RADIUS))
                    .when(chosen, |this| this.bg(theme.selection))
                    .hover(move |style| style.bg(hover))
                    .cursor_pointer()
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .truncate()
                            .text_color(theme.text)
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child(format!("{} rows", result.rows.len())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_side(side, index, cx)));
                #[cfg(test)]
                let row = row.child(bounds_probe(
                    selector,
                    Some(format!("{label} · {} rows", result.rows.len()).into()),
                ));
                row.into_any_element()
            })
            .collect::<Vec<_>>();
        scrollable(
            "database-result-diff-sides",
            &self.sides_scroll,
            div()
                .id("database-result-diff-sides-list")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.sides_scroll)
                .children(rows),
            theme,
            window,
            cx,
        )
        .h(px(SIDES_HEIGHT))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.control_border)
        .bg(theme.popup_bg)
    }

    fn controls(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let selectors = (self.snapshots.len() > 1).then(|| {
            div()
                .flex()
                .items_end()
                .gap(px(SPACE_M))
                .child(self.side_button("database-result-diff-left", "Left", Side::Left, theme, cx))
                .child(self.side_button(
                    "database-result-diff-right",
                    "Right",
                    Side::Right,
                    theme,
                    cx,
                ))
        });
        let only = checkbox_row(
            "database-result-diff-only",
            "Only Differences",
            self.only_differences,
            theme,
        )
        .debug_selector(|| "database-result-diff-only".to_owned())
        .tooltip(|_, cx| tooltip("Show only rows with differences", None, cx))
        .on_click(
            cx.listener(|this, _, _, cx| this.set_only_differences(!this.only_differences, cx)),
        );
        let badges = self.badges(theme);
        let mut controls = div().flex().flex_col().gap(px(SPACE_M));
        controls = controls.children(selectors);
        controls.child(
            div()
                .flex()
                .items_center()
                .gap(px(SPACE_L))
                .child(only)
                .child(div().flex_1())
                .child(badges),
        )
    }

    /// The counts of the rows of each kind.
    fn badges(&self, theme: &Theme) -> Div {
        let items = [
            (
                ResultRowDiffKind::Same,
                self.diff.summary.same,
                "database-result-diff-badge-same",
            ),
            (
                ResultRowDiffKind::Modified,
                self.diff.summary.modified,
                "database-result-diff-badge-modified",
            ),
            (
                ResultRowDiffKind::LeftOnly,
                self.diff.summary.left_only,
                "database-result-diff-badge-left-only",
            ),
            (
                ResultRowDiffKind::RightOnly,
                self.diff.summary.right_only,
                "database-result-diff-badge-right-only",
            ),
        ];
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .children(items.map(|(kind, count, selector)| {
                let text = format!("{} {} {count}", kind.sign(), kind.label());
                let badge = div()
                    .id((selector, 0usize))
                    .debug_selector(move || selector.to_owned())
                    .flex()
                    .items_center()
                    .h(px(BADGE_HEIGHT))
                    .px(px(SPACE_S))
                    .rounded(px(CONTROL_RADIUS))
                    .bg(theme.selection)
                    .text_size(px(TEXT_SMALL))
                    .text_color(kind_color(kind, theme))
                    .child(text.clone());
                #[cfg(test)]
                let badge =
                    badge.child(bounds_probe(format!("{selector}-text"), Some(text.into())));
                badge
            }))
    }

    /// The table of the differences: the header of the columns and the rows of the compare.
    fn table(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let shown: Vec<(usize, ResultRowDiff)> = self
            .diff
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !self.only_differences || row.kind.is_difference())
            .map(|(index, row)| (index, row.clone()))
            .collect();
        let mut children: Vec<AnyElement> = vec![self.header_row(theme)];
        if shown.is_empty() {
            children.push(
                div()
                    .p(px(SPACE_L))
                    .text_color(theme.text_secondary)
                    .child(if self.snapshots.len() < 2 {
                        "Choose two results to compare."
                    } else if self.diff.rows.is_empty() {
                        "Both results are empty."
                    } else {
                        "The two results have no difference."
                    })
                    .into_any_element(),
            );
        }
        children.extend(
            shown
                .into_iter()
                .map(|(index, row)| self.table_row(index, &row, theme)),
        );
        let area = scrollable(
            "database-result-diff-table-scroll",
            &self.table_scroll,
            div()
                .id("database-result-diff-rows")
                .flex()
                .flex_col()
                .gap(px(SPACE_XS))
                .p(px(SPACE_S))
                .overflow_y_scroll()
                .track_scroll(&self.table_scroll)
                .children(children),
            theme,
            window,
            cx,
        );
        div()
            .id("database-result-diff-table")
            .debug_selector(|| "database-result-diff-table".to_owned())
            .flex()
            .flex_col()
            .h(px(TABLE_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .bg(theme.popup_bg)
            .child(area)
    }

    fn header_row(&self, theme: &Theme) -> AnyElement {
        let mut cells: Vec<AnyElement> =
            vec![div().flex_none().w(px(STATUS_WIDTH)).into_any_element()];
        cells.extend(self.diff.columns.iter().map(|name| {
            div()
                .min_w(px(0.))
                .flex_1()
                .truncate()
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_muted)
                .child(name.clone())
                .into_any_element()
        }));
        let row = div()
            .id("database-result-diff-header")
            .debug_selector(|| "database-result-diff-header".to_owned())
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .h(px(ROW_HEIGHT))
            .px(px(SPACE_S))
            .children(cells);
        #[cfg(test)]
        let row = row.child(bounds_probe(
            "database-result-diff-header-text",
            Some(self.diff.columns.join("  ").into()),
        ));
        row.into_any_element()
    }

    fn table_row(&self, index: usize, row: &ResultRowDiff, theme: &Theme) -> AnyElement {
        let color = kind_color(row.kind, theme);
        let mut cells: Vec<AnyElement> = vec![
            div()
                .flex_none()
                .w(px(STATUS_WIDTH))
                .text_color(color)
                .child(row.kind.sign())
                .into_any_element(),
        ];
        cells.extend(
            row.cells
                .iter()
                .map(|cell| self.cell(cell, row.kind, theme)),
        );
        let row_element = div()
            .id(("database-result-diff-row", index))
            .debug_selector(move || format!("database-result-diff-row-{index}"))
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .h(px(ROW_HEIGHT))
            .px(px(SPACE_S))
            .rounded(px(ROW_RADIUS))
            .children(cells);
        #[cfg(test)]
        let row_element = row_element.child(bounds_probe(
            format!("database-result-diff-row-{index}-text"),
            Some(row_text(row).into()),
        ));
        row_element.into_any_element()
    }

    /// One cell of a pair: a changed cell shows the old value and the new one, with the
    /// accent of a difference.
    fn cell(&self, cell: &ResultCellDiff, kind: ResultRowDiffKind, theme: &Theme) -> AnyElement {
        let text = cell_text(cell);
        let color = if cell.changed {
            theme.accent
        } else if kind == ResultRowDiffKind::Same {
            theme.text_secondary
        } else {
            theme.text
        };
        div()
            .min_w(px(0.))
            .flex_1()
            .truncate()
            .text_color(color)
            .child(text)
            .into_any_element()
    }

    fn buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let copy = dialog_button(
            "database-result-diff-copy",
            "database-result-diff-copy".to_owned(),
            "Copy Markdown Diff",
            true,
            !self.diff.rows.is_empty(),
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.copy(cx)));
        let close = dialog_button(
            "database-result-diff-close-button",
            "database-result-diff-close".to_owned(),
            "Close",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let mut row = DialogButtons::new().primary(copy).other(close);
        if self.copied {
            row = row.extra(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("Copied to the clipboard."),
            );
        }
        row.into_row()
    }
}

/// The color the window paints a kind with.
fn kind_color(kind: ResultRowDiffKind, theme: &Theme) -> Hsla {
    match kind {
        ResultRowDiffKind::Same => theme.text_muted,
        ResultRowDiffKind::Modified => theme.accent,
        ResultRowDiffKind::LeftOnly => theme.error,
        ResultRowDiffKind::RightOnly => theme.success,
    }
}

/// The text of a cell: `left → right` for a changed cell of a pair.
fn cell_text(cell: &ResultCellDiff) -> String {
    match (&cell.left, &cell.right) {
        (Some(left), Some(right)) if cell.changed => format!("{left} → {right}"),
        (Some(text), _) => text.clone(),
        (None, Some(text)) => text.clone(),
        (None, None) => String::new(),
    }
}

/// The text one row of the table draws, for the window tests.
#[cfg(test)]
fn row_text(row: &ResultRowDiff) -> String {
    let mut text = row.kind.sign().to_owned();
    for cell in &row.cells {
        text.push(' ');
        text.push_str(&cell_text(cell));
    }
    text
}

impl Render for ResultDiffModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let viewport = window.viewport_size();
        let (view_width, view_height) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = WIDTH.min(view_width - 2. * DIALOG_PADDING);
        let place = DialogPlace {
            left: ((view_width - width) / 2.).max(0.),
            top: (view_height * 0.06).max(0.),
            width,
            height: None,
        };

        let controls = self.controls(&theme, cx);
        let sides = self
            .picking
            .map(|side| self.sides_list(side, &theme, window, cx));
        let table = self.table(&theme, window, cx);
        let buttons = self.buttons(&theme, cx);

        let shell = surface(&theme)
            .id("database-result-diff")
            .debug_selector(|| "database-result-diff".to_owned())
            .key_context("DatabaseResultDiff")
            .track_focus(&self.focus)
            .text_size(px(UI_SIZE))
            .text_color(theme.text)
            // A press inside the window is not a press on the backdrop behind it.
            .on_mouse_down(
                MouseButton::Left,
                |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation(),
            )
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| this.key(event, window, cx)),
            );
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(controls)
            .children(sides)
            .child(table)
            .child(buttons);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        let frame = dialog_window(
            DialogSpec {
                key: "database-result-diff",
                title: "Compare Query Results".into(),
                extra: None,
                place,
                min: (760., 480.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        );
        // The backdrop covers the window: a click beside the window closes it.
        frame.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, window, cx| this.close(window, cx)),
        )
    }
}

#[cfg(all(test, windows))]
impl ResultDiffModal {
    /// The compare the window shows, for the window tests.
    pub(crate) fn diff_for_test(&self) -> &ResultDiff {
        &self.diff
    }
}
