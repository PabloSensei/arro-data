//! The Column Statistics window of the Database tool: how many values a column holds,
//! how many of them are missing or repeated, its bounds, the numbers among them and the
//! most frequent values with their share of the rows.
//!
//! The window is a value over a [`ColumnProfile`] the backend builds; it reaches no
//! database itself. A click on a top value hands the value to the callback the window was
//! opened with, so the grid can be filtered by it in one click.

use std::sync::Arc;

use database::{ColumnProfile, format_stats_summary};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the window.
const WIDTH: f32 = 600.;
/// The height of the list of the top values.
const TOP_HEIGHT: f32 = ROW_HEIGHT * 8. + 2. * SPACE_S;
/// The height of the filter button of a top value.
const FILTER_HEIGHT: f32 = 18.;

/// What the window does with a top value the user picks: the text of the value, whether it
/// is `NULL`, and the window the click came from.
#[allow(clippy::type_complexity)]
pub(crate) type StatsFilter = Arc<dyn Fn(String, bool, &mut Window, &mut App) + Send + Sync>;

/// The dialog over the window: the profile of one column.
pub(crate) struct ColumnStatsModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the window opened.
    return_focus: Option<FocusHandle>,
    profile: ColumnProfile,
    /// The filter the window offers for a top value, when the caller wants one.
    on_filter: Option<StatsFilter>,
    /// Whether the summary went to the clipboard, so the window can say so.
    copied: bool,
    top_scroll: ScrollHandle,
}

impl ColumnStatsModal {
    /// Opens the profile of a column over the window.
    pub(crate) fn show(
        profile: ColumnProfile,
        on_filter: Option<StatsFilter>,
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
            profile,
            on_filter,
            copied: false,
            top_scroll: ScrollHandle::new(),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// Closes the window, with the focus back where it was.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    /// Puts the summary of the profile on the clipboard.
    fn copy_summary(&mut self, cx: &mut Context<Self>) {
        let summary = format_stats_summary(&self.profile);
        cx.write_to_clipboard(ClipboardItem::new_string(summary));
        self.copied = true;
        cx.notify();
    }

    /// Hands one top value to the callback and closes the window.
    fn filter_by(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(on_filter) = self.on_filter.clone() else {
            return;
        };
        let Some(value) = self.profile.top_values.get(index) else {
            return;
        };
        let (text, is_null) = (value.display.clone(), value.is_null);
        self.close(window, cx);
        on_filter(text, is_null, window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close(window, cx);
        }
    }

    fn header(&self, theme: &Theme) -> Stateful<Div> {
        let header = div()
            .id("database-col-stats-title")
            .debug_selector(|| "database-col-stats-title".to_owned())
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(TEXT_TITLE))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(self.profile.column_name.clone()),
            )
            .children((!self.profile.type_name.is_empty()).then(|| {
                div()
                    .flex_none()
                    .font_family(MONO_FONT)
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(self.profile.type_name.clone())
            }));
        #[cfg(test)]
        let header = header.child(bounds_probe(
            "database-col-stats-title-text",
            Some(format!("{} {}", self.profile.column_name, self.profile.type_name).into()),
        ));
        header
    }

    fn metrics(&self, theme: &Theme) -> Stateful<Div> {
        let profile = &self.profile;
        let metrics = [
            (
                "Total",
                profile.total_rows.to_string(),
                "database-col-stats-total",
            ),
            (
                "Non-null",
                profile.non_null_count.to_string(),
                "database-col-stats-non-null",
            ),
            (
                "Null",
                profile.null_count.to_string(),
                "database-col-stats-null",
            ),
            (
                "Distinct",
                profile.distinct_count.to_string(),
                "database-col-stats-distinct",
            ),
            (
                "Min",
                profile.min_value.clone().unwrap_or_else(|| "-".to_owned()),
                "database-col-stats-min",
            ),
            (
                "Max",
                profile.max_value.clone().unwrap_or_else(|| "-".to_owned()),
                "database-col-stats-max",
            ),
            (
                "Sum",
                profile
                    .numeric_sum
                    .map(number_text)
                    .unwrap_or_else(|| "-".to_owned()),
                "database-col-stats-sum",
            ),
            (
                "Avg",
                profile
                    .numeric_avg
                    .map(number_text)
                    .unwrap_or_else(|| "-".to_owned()),
                "database-col-stats-avg",
            ),
        ];
        let rows: Vec<Div> =
            metrics
                .chunks(4)
                .map(|chunk| {
                    div().flex().gap(px(SPACE_S)).children(chunk.iter().map(
                        |(label, value, selector)| metric(label, value.clone(), selector, theme),
                    ))
                })
                .collect();
        let grid = div()
            .id("database-col-stats-metrics")
            .debug_selector(|| "database-col-stats-metrics".to_owned())
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .children(rows);
        #[cfg(test)]
        let grid = grid.child(bounds_probe(
            "database-col-stats-metrics-text",
            Some(metrics_text(profile).into()),
        ));
        grid
    }

    fn top_values(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rows: Vec<AnyElement> = self
            .profile
            .top_values
            .iter()
            .enumerate()
            .map(|(index, value)| self.top_row(index, value, theme, cx))
            .collect();
        let content = div()
            .id("database-col-stats-top-lines")
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .p(px(SPACE_S))
            .track_scroll(&self.top_scroll)
            .children(rows);
        #[cfg(test)]
        let content = content.child(bounds_probe(
            "database-col-stats-top-text",
            Some(top_text(&self.profile).into()),
        ));
        let area = scrollable(
            "database-col-stats-top-scroll",
            &self.top_scroll,
            content.overflow_y_scroll(),
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h_0();
        div()
            .id("database-col-stats-top-values")
            .debug_selector(|| "database-col-stats-top-values".to_owned())
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("Top Values"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h(px(TOP_HEIGHT))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(theme.control_border)
                    .bg(theme.popup_bg)
                    .when(self.profile.top_values.is_empty(), |this| {
                        this.child(
                            div()
                                .p(px(SPACE_M))
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
                                .child("No values."),
                        )
                    })
                    .child(area),
            )
    }

    fn top_row(
        &self,
        index: usize,
        value: &database::ValueFrequency,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let share = (value.percent / 100.).clamp(0., 1.);
        let clickable = self.on_filter.is_some();
        let mut row = div()
            .id(("database-col-stats-top", index))
            .debug_selector(move || format!("database-col-stats-top-{index}"))
            .relative()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .h(px(ROW_HEIGHT))
            .px(px(SPACE_S))
            .rounded(px(ROW_RADIUS))
            .when(clickable, |this| {
                let hover = theme.hover;
                this.cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.filter_by(index, window, cx);
                    }))
            })
            // The bar of the share of the rows, under the text of the value.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(relative(share))
                    .rounded(px(ROW_RADIUS))
                    .bg(theme.selection),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .when(value.is_null, |this| this.text_color(theme.text_muted))
                    .child(value.display.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_secondary)
                    .child(value.count.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(56.))
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(format!("{:.1}%", value.percent)),
            );
        if clickable {
            row = row.child(
                div()
                    .id(("database-col-stats-filter", index))
                    .debug_selector(move || format!("database-col-stats-filter-{index}"))
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(FILTER_HEIGHT))
                    .px(px(SPACE_S))
                    .rounded(px(ROW_RADIUS))
                    .border_1()
                    .border_color(theme.control_border)
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text)
                    .hover(move |style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // The row under the button filters too; the button is one action.
                        cx.stop_propagation();
                        this.filter_by(index, window, cx);
                    }))
                    .child("Filter"),
            );
        }
        row.into_any_element()
    }

    fn buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let copy = dialog_button(
            "database-col-stats-copy",
            "database-col-stats-copy".to_owned(),
            "Copy Summary",
            true,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.copy_summary(cx)));
        let close = dialog_button(
            "database-col-stats-close-button",
            "database-col-stats-close".to_owned(),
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

impl Render for ColumnStatsModal {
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

        let header = self.header(&theme);
        let metrics = self.metrics(&theme);
        let top = self.top_values(&theme, window, cx);
        let buttons = self.buttons(&theme, cx);

        let shell = surface(&theme)
            .id("database-col-stats")
            .debug_selector(|| "database-col-stats".to_owned())
            .key_context("DatabaseColumnStats")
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
            .child(header)
            .child(metrics)
            .child(top)
            .child(buttons);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        let frame = dialog_window(
            DialogSpec {
                key: "database-col-stats-window",
                title: "Column Statistics".into(),
                extra: None,
                place,
                min: (520., 420.),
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

#[cfg(test)]
impl ColumnStatsModal {
    /// The profile the window shows, for the window tests.
    pub(crate) fn profile_for_test(&self) -> &ColumnProfile {
        &self.profile
    }
}

/// One box of the summary grid: its name and its value.
fn metric(label: &str, value: String, selector: &'static str, theme: &Theme) -> Stateful<Div> {
    div()
        .id(selector)
        .debug_selector(move || selector.to_owned())
        .flex()
        .flex_col()
        .gap(px(SPACE_XS))
        .flex_1()
        .min_w(px(0.))
        .p(px(SPACE_M))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.control_border)
        .bg(theme.popup_bg)
        .child(
            div()
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_muted)
                .child(label.to_owned()),
        )
        .child(div().truncate().text_color(theme.text).child(value))
}

/// One number without a long tail of binary digits: a whole number as is, the rest with at
/// most six decimals and no trailing zeros.
fn number_text(number: f64) -> String {
    if number.fract() == 0. && number.abs() < 1e15 {
        return format!("{}", number as i64);
    }
    let text = format!("{number:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The metrics the grid draws, for the window tests.
#[cfg(test)]
fn metrics_text(profile: &ColumnProfile) -> String {
    let min = profile.min_value.as_deref().unwrap_or("-");
    let max = profile.max_value.as_deref().unwrap_or("-");
    let sum = profile
        .numeric_sum
        .map(number_text)
        .unwrap_or_else(|| "-".to_owned());
    let avg = profile
        .numeric_avg
        .map(number_text)
        .unwrap_or_else(|| "-".to_owned());
    format!(
        "Total: {}  Non-null: {}  Null: {}  Distinct: {}  Min: {min}  Max: {max}  Sum: {sum}  \
         Avg: {avg}",
        profile.total_rows, profile.non_null_count, profile.null_count, profile.distinct_count,
    )
}

/// The top values the list draws, for the window tests.
#[cfg(test)]
fn top_text(profile: &ColumnProfile) -> String {
    profile
        .top_values
        .iter()
        .map(|value| format!("{} {} {:.1}%", value.display, value.count, value.percent))
        .collect::<Vec<_>>()
        .join("  ")
}
