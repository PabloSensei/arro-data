//! The Schema & Table Compare dialog: two schemas side by side, every table of one against
//! the table of the other, and the migration that takes the target to the source.
//!
//! The dialog owns no panel: the caller hands it the schemas it has loaded, as
//! [`CompareSide`] values, so the same window compares two databases of one source or two
//! sources. The compare itself is the work of [`database::compare_schemas_with`]; the
//! window only shows the entries and the statements and hands the script to the console.

use std::sync::Arc;

use database::{CompareKind, Dialect, ItemDiff, SchemaCompareResult, Table, compare_schemas_with};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the dialog.
const WIDTH: f32 = 900.;
/// The height of the list of tables and of the pane beside it.
const CONTENT_HEIGHT: f32 = 340.;
/// The width of the list of tables.
const LIST_WIDTH: f32 = 320.;
/// The height of the list of the schemas the selector opens.
const SIDES_HEIGHT: f32 = 132.;
/// The height of a badge.
const BADGE_HEIGHT: f32 = 16.;

/// The callback of the dialog: the migration script goes to the console of the window.
pub(crate) type ConsoleOpen = Arc<dyn Fn(String, &mut Window, &mut App) + Send + Sync>;

/// One side of the compare: a source, a database or a schema as the panel loaded it.
pub(crate) struct CompareSide {
    /// The identity of the side, as the caller names it.
    pub id: String,
    pub label: String,
    pub dialect: Dialect,
    pub tables: Vec<Table>,
}

/// Which selector of the top row is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// The dialog over the window: the two sides, the list of the tables that differ and the
/// statements of the migration.
pub(crate) struct SchemaCompareDialog {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened: the tree or the console.
    return_focus: Option<FocusHandle>,
    sides: Vec<CompareSide>,
    left: usize,
    right: usize,
    /// Pair the tables of the two sides by name alone, whatever their schema.
    match_by_name_only: bool,
    show_identical: bool,
    /// Show the whole script instead of the statements of the chosen table.
    whole_script: bool,
    /// The index of the chosen entry in `result.entries`.
    selected: usize,
    result: SchemaCompareResult,
    on_open_console: ConsoleOpen,
    picking: Option<Side>,
    copied: bool,
    list_scroll: ScrollHandle,
    details_scroll: ScrollHandle,
    sql_scroll: ScrollHandle,
    sides_scroll: ScrollHandle,
}

impl SchemaCompareDialog {
    /// Opens the compare of two of the sides.
    pub(crate) fn show(
        sides: Vec<CompareSide>,
        initial_left: usize,
        initial_right: usize,
        on_open_console: ConsoleOpen,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let last = sides.len().saturating_sub(1);
        let view = cx.new(|cx| {
            let mut dialog = Self {
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                sides,
                left: initial_left.min(last),
                right: initial_right.min(last),
                match_by_name_only: false,
                show_identical: false,
                whole_script: false,
                selected: 0,
                result: SchemaCompareResult::default(),
                on_open_console,
                picking: None,
                copied: false,
                list_scroll: ScrollHandle::new(),
                details_scroll: ScrollHandle::new(),
                sql_scroll: ScrollHandle::new(),
                sides_scroll: ScrollHandle::new(),
            };
            dialog.recalculate();
            dialog
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// Compares the two sides as they are now. The statements run on the right side, so its
    /// product decides how they are written.
    fn recalculate(&mut self) {
        let (Some(left), Some(right)) = (self.sides.get(self.left), self.sides.get(self.right))
        else {
            self.result = SchemaCompareResult::default();
            self.selected = 0;
            return;
        };
        self.result = compare_schemas_with(
            left.label.clone(),
            &left.tables,
            right.label.clone(),
            &right.tables,
            right.dialect,
            self.match_by_name_only,
        );
        if self.selected >= self.result.entries.len() {
            self.selected = 0;
        }
    }

    fn side_label(&self, index: usize) -> String {
        self.sides
            .get(index)
            .map(|side| side.label.clone())
            .unwrap_or_else(|| "Choose a schema".to_owned())
    }

    fn choose_side(&mut self, side: Side, index: usize, cx: &mut Context<Self>) {
        if index >= self.sides.len() {
            return;
        }
        match side {
            Side::Left => self.left = index,
            Side::Right => self.right = index,
        }
        self.picking = None;
        self.selected = 0;
        self.copied = false;
        self.recalculate();
        cx.notify();
    }

    fn swap(&mut self, cx: &mut Context<Self>) {
        std::mem::swap(&mut self.left, &mut self.right);
        self.selected = 0;
        self.copied = false;
        self.recalculate();
        cx.notify();
    }

    fn set_show_identical(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_identical = show;
        cx.notify();
    }

    fn set_match_by_name_only(&mut self, by_name: bool, cx: &mut Context<Self>) {
        self.match_by_name_only = by_name;
        self.selected = 0;
        self.copied = false;
        self.recalculate();
        cx.notify();
    }

    fn set_whole_script(&mut self, whole: bool, cx: &mut Context<Self>) {
        self.whole_script = whole;
        cx.notify();
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.result.entries.len() {
            return;
        }
        self.selected = index;
        self.copied = false;
        cx.notify();
    }

    /// The chosen entry, while the list of the tables still holds it.
    fn selected_entry(&self) -> Option<&database::TableCompareEntry> {
        self.result.entries.get(self.selected)
    }

    /// The statements the SQL block shows: those of the chosen table or the whole script.
    fn script(&self) -> String {
        if self.whole_script {
            return self.result.full_migration_sql.clone();
        }
        self.selected_entry()
            .map(|entry| entry.migration_sql.join("\n"))
            .unwrap_or_default()
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let script = self.script();
        if script.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(script));
        self.copied = true;
        cx.notify();
    }

    /// Hands the script to the console of the window and closes the dialog, as the other
    /// dialogs of the Database tool do.
    fn open_in_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let script = self.script();
        if script.is_empty() {
            return;
        }
        let open = self.on_open_console.clone();
        self.close(window, cx);
        open(script, window, cx);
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

    fn side_button(
        &self,
        selector: &'static str,
        title: &'static str,
        side: Side,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = self.side_label(match side {
            Side::Left => self.left,
            Side::Right => self.right,
        });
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
            .child(div().min_w(px(0.)).flex_1().truncate().child(label))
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
            Some(
                self.side_label(match side {
                    Side::Left => self.left,
                    Side::Right => self.right,
                })
                .into(),
            ),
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

    fn controls(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let swap = icon_button(
            "database-compare-swap",
            "general/replace",
            "Swap Sides",
            None,
            theme,
        )
        .debug_selector(|| "database-compare-swap".to_owned())
        .on_click(cx.listener(|this, _, _, cx| this.swap(cx)));
        let selectors = div()
            .flex()
            .items_end()
            .gap(px(SPACE_M))
            .child(self.side_button("database-compare-left", "Source", Side::Left, theme, cx))
            .child(div().flex_none().pb(px(SPACE_XS)).child(swap))
            .child(self.side_button("database-compare-right", "Target", Side::Right, theme, cx));
        let identical = checkbox_row(
            "database-compare-identical",
            "Show Identical",
            self.show_identical,
            theme,
        )
        .debug_selector(|| "database-compare-identical".to_owned())
        .on_click(cx.listener(|this, _, _, cx| this.set_show_identical(!this.show_identical, cx)));
        let by_name = checkbox_row(
            "database-compare-match-by-name",
            "Match by Name",
            self.match_by_name_only,
            theme,
        )
        .debug_selector(|| "database-compare-match-by-name".to_owned())
        .on_click(
            cx.listener(|this, _, _, cx| this.set_match_by_name_only(!this.match_by_name_only, cx)),
        );
        let badges = self.badges(theme);
        div()
            .flex()
            .flex_col()
            .gap(px(SPACE_M))
            .child(selectors)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_L))
                    .child(identical)
                    .child(by_name)
                    .child(div().flex_1())
                    .child(badges),
            )
    }

    fn badges(&self, theme: &Theme) -> Div {
        let items = [
            (
                CompareKind::Added,
                self.result.added_count,
                "database-compare-badge-added",
            ),
            (
                CompareKind::Modified,
                self.result.modified_count,
                "database-compare-badge-modified",
            ),
            (
                CompareKind::Removed,
                self.result.removed_count,
                "database-compare-badge-removed",
            ),
            (
                CompareKind::Identical,
                self.result.identical_count,
                "database-compare-badge-identical",
            ),
        ];
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .children(items.map(|(kind, count, selector)| {
                div()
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
                    .child(format!("{} {} {count}", kind.sign(), kind.label()))
            }))
    }

    /// The list of the schemas a selector opens.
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
        let rows = self
            .sides
            .iter()
            .enumerate()
            .map(|(index, known)| {
                let chosen = index == selected;
                let selector = format!(
                    "{}-{index}",
                    match side {
                        Side::Left => "database-compare-left",
                        Side::Right => "database-compare-right",
                    }
                );
                let hover = theme.hover;
                let row = div()
                    .id(("database-compare-side", index))
                    .debug_selector(move || selector.clone())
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
                            .child(known.label.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child(format!("{} tables", known.tables.len())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_side(side, index, cx)));
                #[cfg(test)]
                let row = row.child(bounds_probe(
                    format!(
                        "{}-{index}",
                        match side {
                            Side::Left => "database-compare-left",
                            Side::Right => "database-compare-right",
                        }
                    ),
                    Some(format!("{} · {} tables", known.label, known.tables.len()).into()),
                ));
                row.into_any_element()
            })
            .collect::<Vec<_>>();
        scrollable(
            "database-compare-sides",
            &self.sides_scroll,
            div()
                .id("database-compare-sides-list")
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

    fn list(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, entry) in self.result.entries.iter().enumerate() {
            if entry.kind == CompareKind::Identical && !self.show_identical {
                continue;
            }
            let chosen = index == self.selected;
            let color = kind_color(entry.kind, theme);
            let title = entry.title();
            let sign = entry.kind.sign().to_owned();
            let count = entry.details.len();
            let hover = theme.selection_hover;
            let row = div()
                .id(("database-compare-row", index))
                .debug_selector(move || format!("database-compare-row-{index}"))
                .flex()
                .items_center()
                .gap(px(SPACE_S))
                .h(px(ROW_HEIGHT))
                .px(px(SPACE_M))
                .rounded(px(ROW_RADIUS))
                .when(chosen, |this| this.bg(theme.selection))
                .hover(move |style| style.bg(hover))
                .cursor_pointer()
                .child(div().flex_none().w(px(12.)).text_color(color).child(sign))
                .child(
                    div()
                        .min_w(px(0.))
                        .flex_1()
                        .truncate()
                        .text_color(if entry.kind == CompareKind::Identical {
                            theme.text_secondary
                        } else {
                            theme.text
                        })
                        .child(title),
                )
                .when(count > 0, |this| {
                    this.child(
                        div()
                            .flex_none()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child(count.to_string()),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)));
            #[cfg(test)]
            let row = {
                let label = format!(
                    "{} {} {}",
                    entry.kind.sign(),
                    entry.title(),
                    entry.details.len()
                );
                row.child(bounds_probe(
                    format!("database-compare-row-{index}"),
                    Some(label.into()),
                ))
            };
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .p(px(SPACE_L))
                    .text_color(theme.text_secondary)
                    .child(if self.result.entries.is_empty() {
                        "Choose two schemas to compare."
                    } else {
                        "No table differs between the two schemas."
                    })
                    .into_any_element(),
            );
        }
        scrollable(
            "database-compare-list",
            &self.list_scroll,
            div()
                .id("database-compare-list-rows")
                .flex()
                .flex_col()
                .gap(px(SPACE_XS))
                .p(px(SPACE_S))
                .overflow_y_scroll()
                .track_scroll(&self.list_scroll)
                .children(rows),
            theme,
            window,
            cx,
        )
        .flex_none()
        .w(px(LIST_WIDTH))
        .h_full()
        .border_r_1()
        .border_color(theme.border)
    }

    fn details(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(entry) = self.selected_entry().cloned() else {
            return div()
                .id("database-compare-details")
                .debug_selector(|| "database-compare-details".to_owned())
                .flex()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .p(px(SPACE_L))
                .text_color(theme.text_secondary)
                .child("Pick a table to see its differences.");
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .child(
                div()
                    .flex_none()
                    .text_color(kind_color(entry.kind, theme))
                    .child(entry.kind.sign()),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(entry.title()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(TEXT_SMALL))
                    .text_color(kind_color(entry.kind, theme))
                    .child(entry.kind.label()),
            );
        let mut lines: Vec<AnyElement> = entry
            .details
            .iter()
            .map(|line| item_line(line, theme))
            .collect();
        if lines.is_empty() {
            lines.push(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_secondary)
                    .child(match entry.kind {
                        CompareKind::Identical => "The tables are identical.",
                        CompareKind::Added => "The target does not have the table.",
                        CompareKind::Removed => "The source does not have the table.",
                        CompareKind::Modified => "The structure differs; the statements are below.",
                    })
                    .into_any_element(),
            );
        }
        let script = self.script();
        let whole = checkbox_row(
            "database-compare-whole-script",
            "Whole Script",
            self.whole_script,
            theme,
        )
        .debug_selector(|| "database-compare-whole-script".to_owned())
        .on_click(cx.listener(|this, _, _, cx| this.set_whole_script(!this.whole_script, cx)));
        let sql_text = if script.is_empty() {
            "No migration is needed.".to_owned()
        } else {
            script
        };
        #[cfg(test)]
        let sql_probe = bounds_probe(
            "database-compare-sql-text",
            Some(sql_text.replace('\n', "  ").into()),
        );
        let sql = scrollable(
            "database-compare-sql-scroll",
            &self.sql_scroll,
            div()
                .id("database-compare-sql-lines")
                .flex()
                .flex_col()
                .p(px(SPACE_M))
                .overflow_y_scroll()
                .track_scroll(&self.sql_scroll)
                .font_family(MONO_FONT)
                .text_size(px(CODE_SIZE))
                .text_color(theme.code)
                .child(sql_text),
            theme,
            window,
            cx,
        );
        #[cfg(test)]
        let sql = sql.child(sql_probe);
        #[cfg(test)]
        let details_probe = bounds_probe(
            "database-compare-details-text",
            Some(
                entry
                    .details
                    .iter()
                    .map(ItemDiff::line)
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into(),
            ),
        );
        let pane = div()
            .id("database-compare-details")
            .debug_selector(|| "database-compare-details".to_owned())
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .p(px(SPACE_L))
            .child(header)
            .child(
                scrollable(
                    "database-compare-details-scroll",
                    &self.details_scroll,
                    div()
                        .id("database-compare-details-lines")
                        .flex()
                        .flex_col()
                        .gap(px(SPACE_XS))
                        .overflow_y_scroll()
                        .track_scroll(&self.details_scroll)
                        .children(lines),
                    theme,
                    window,
                    cx,
                )
                .flex_1()
                .min_h(px(0.)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .child(
                        div()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child("Migration SQL"),
                    )
                    .child(whole),
            )
            .child(
                div()
                    .id("database-compare-sql")
                    .debug_selector(|| "database-compare-sql".to_owned())
                    .flex()
                    .flex_col()
                    .h(px(120.))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(theme.control_border)
                    .bg(theme.popup_bg)
                    .child(sql),
            );
        #[cfg(test)]
        let pane = pane.child(details_probe);
        pane
    }
}

/// The color the window paints a kind with.
fn kind_color(kind: CompareKind, theme: &Theme) -> Hsla {
    match kind {
        CompareKind::Added => theme.success,
        CompareKind::Removed => theme.error,
        CompareKind::Modified => theme.accent,
        CompareKind::Identical => theme.text_muted,
    }
}

/// One line of the differences, colored by what it does to the target.
fn item_line(line: &ItemDiff, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(SPACE_S))
        .text_size(px(TEXT_SMALL))
        .font_family(MONO_FONT)
        .child(
            div()
                .flex_none()
                .w(px(10.))
                .text_color(match line.mark {
                    database::DiffMark::Added => theme.success,
                    database::DiffMark::Removed => theme.error,
                    database::DiffMark::Modified => theme.accent,
                })
                .child(line.mark.sign()),
        )
        .child(
            div()
                .min_w(px(0.))
                .flex_1()
                .text_color(theme.text)
                .child(line.text.clone()),
        )
        .into_any_element()
}

impl Render for SchemaCompareDialog {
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

        let can_script = !self.result.full_migration_sql.is_empty();
        let controls = self.controls(&theme, cx);
        let sides = self
            .picking
            .map(|side| self.sides_list(side, &theme, window, cx));
        let split = div()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .h(px(CONTENT_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.border)
            .child(self.list(&theme, window, cx))
            .child(self.details(&theme, window, cx));
        let copy = dialog_button(
            "database-compare-copy",
            "database-compare-copy".to_owned(),
            "Copy Script",
            false,
            can_script,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.copy(cx)));
        let console = dialog_button(
            "database-compare-console",
            "database-compare-console".to_owned(),
            "Open Migration in Console",
            true,
            can_script,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open_in_console(window, cx)));
        let close = dialog_button(
            "database-compare-close-button",
            "database-compare-close".to_owned(),
            "Close",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let mut buttons = DialogButtons::new()
            .primary(console)
            .other(copy)
            .other(close);
        if self.copied {
            buttons = buttons.extra(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("Copied to the clipboard."),
            );
        }

        let shell = surface(&theme)
            .id("database-compare")
            .debug_selector(|| "database-compare".to_owned())
            .key_context("DatabaseCompare")
            .track_focus(&self.focus)
            .text_size(px(UI_SIZE))
            .text_color(theme.text)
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
            .child(split)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        let frame = dialog_window(
            DialogSpec {
                key: "database-compare",
                title: "Compare Schemas".into(),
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
        // The backdrop covers the window: a click beside the dialog closes it.
        frame.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, window, cx| this.close(window, cx)),
        )
    }
}

#[cfg(all(test, windows))]
impl SchemaCompareDialog {
    /// The entries of the last compare, as the tests read them.
    pub(crate) fn entries_for_test(&self) -> Vec<(String, CompareKind)> {
        self.result
            .entries
            .iter()
            .map(|entry| (entry.title(), entry.kind))
            .collect()
    }

    /// The SQL block the tests read when the dialog is gone.
    pub(crate) fn script_for_test(&self) -> String {
        self.script()
    }
}
