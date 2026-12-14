//! The Chart window of a result grid: the numbers of one column as bars over the labels of
//! another, with a column picker for each, as the Chart view of DataGrip shows a result.
//!
//! Nothing is queried here: the window draws the rows the result grid already holds through
//! [`database::chart_data`]. A column picker opens the menu of the workspace over the field.

use database::{ChartData, Column, Value, chart_data, numeric_columns};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;

/// The width of the window.
const WIDTH: f32 = 640.;
/// The width of the labels of the bars.
const LABEL_WIDTH: f32 = 150.;
/// The width of the number at the end of a bar.
const VALUE_WIDTH: f32 = 80.;
/// The height of a row of bars.
const BAR_ROW_HEIGHT: f32 = 28.;

/// Which column a picker picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picked {
    Category,
    Value,
}

/// The Chart window of a result.
pub struct ChartModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    columns: Vec<Column>,
    rows: Vec<Vec<Value>>,
    /// The column of the labels of the bars; `None` labels them by row number.
    category: Option<usize>,
    /// The column of the numbers of the bars.
    value: usize,
    scroll: ScrollHandle,
}

impl ChartModal {
    /// Opens the window over the workspace for the rows of a result. The first column that
    /// holds numbers is the value; the first column that holds none is the category. A
    /// result without a number opens no window.
    pub(crate) fn show(
        columns: Vec<Column>,
        rows: Vec<Vec<Value>>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let numeric = numeric_columns(&columns, &rows);
        let Some(&value) = numeric.first() else {
            return;
        };
        let category = columns
            .iter()
            .enumerate()
            .find(|(index, _)| *index != value && !numeric.contains(index))
            .map(|(index, _)| index)
            .or_else(|| {
                columns
                    .iter()
                    .enumerate()
                    .find(|(index, _)| *index != value)
                    .map(|(index, _)| index)
            });
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let view = cx.new(|cx| Self {
            workspace: weak,
            focus: cx.focus_handle(),
            return_focus,
            columns,
            rows,
            category,
            value,
            scroll: ScrollHandle::new(),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// The bars the window draws for the columns it has picked.
    fn data(&self) -> ChartData {
        chart_data(&self.rows, self.category, self.value)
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
        if event.keystroke.key.as_str() == "escape" {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }

    /// Opens the menu of the columns the picker chooses from over the field.
    fn pick(
        &mut self,
        which: Picked,
        position: Point<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let numeric = numeric_columns(&self.columns, &self.rows);
        let mut entries: Vec<MenuEntry> = Vec::new();
        let current = match which {
            Picked::Category => self.category,
            Picked::Value => Some(self.value),
        };
        if which == Picked::Category {
            let v = view.clone();
            let mut entry = MenuEntry::new("Row number", move |_, cx| {
                v.update(cx, |this, cx| {
                    this.category = None;
                    cx.notify();
                });
            });
            if current.is_none() {
                entry = entry.icon("general/check");
            }
            entries.push(entry);
            entries.push(MenuEntry::separator());
        }
        for (index, column) in self.columns.iter().enumerate() {
            if which == Picked::Value && !numeric.contains(&index) {
                continue;
            }
            if which == Picked::Category && index == self.value {
                continue;
            }
            let v = view.clone();
            let mut entry = MenuEntry::new(column.name.clone(), move |_, cx| {
                let picked = index;
                v.update(cx, |this, cx| {
                    match which {
                        Picked::Category => this.category = Some(picked),
                        Picked::Value => this.value = picked,
                    }
                    cx.notify();
                });
            });
            if current == Some(index) {
                entry = entry.icon("general/check");
            }
            entries.push(entry);
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// A picker of a column: the name of the column and a chevron, as a dropdown of the
    /// toolbar looks.
    fn picker(
        &mut self,
        which: Picked,
        label: &'static str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = match which {
            Picked::Category => self.category,
            Picked::Value => Some(self.value),
        };
        let name = current
            .and_then(|index| self.columns.get(index))
            .map_or_else(|| "Row number".to_owned(), |column| column.name.clone());
        let selector = match which {
            Picked::Category => "database-chart-category",
            Picked::Value => "database-chart-value",
        };
        div()
            .id(selector)
            .debug_selector(move || selector.to_owned())
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_S))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.border)
            .cursor_pointer()
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(format!("{label}:")),
            )
            .child(div().text_color(theme.text).child(name))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_secondary)
                    .child("▾"),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.pick(which, event.position, window, cx);
                }),
            )
            .into_any_element()
    }

    /// The bars: the label of the category, the bar against the largest one and the number.
    fn chart(
        &mut self,
        data: &ChartData,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if data.is_empty() {
            rows.push(
                div()
                    .p(px(SPACE_L))
                    .text_color(theme.text_secondary)
                    .child("The value column holds no number in these rows.")
                    .into_any_element(),
            );
        }
        for (index, (category, value)) in data.categories.iter().zip(data.values.iter()).enumerate()
        {
            let share = data.fraction(*value);
            rows.push(
                div()
                    .debug_selector(move || format!("database-chart-bar-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .h(px(BAR_ROW_HEIGHT))
                    .child(
                        div()
                            .flex_none()
                            .w(px(LABEL_WIDTH))
                            .truncate()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_secondary)
                            .child(category.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(14.))
                            .rounded(px(3.))
                            .bg(theme.hover)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(share.max(0.002)))
                                    .rounded(px(3.))
                                    .bg(if *value < 0.0 {
                                        theme.stripe_error
                                    } else {
                                        theme.accent
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(VALUE_WIDTH))
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text)
                            .child(format_number(*value)),
                    )
                    .into_any_element(),
            );
        }
        scrollable(
            "database-chart-bars",
            &self.scroll,
            div()
                .id("database-chart-rows")
                .flex()
                .flex_col()
                .gap(px(2.))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .p(px(SPACE_M))
                .children(rows),
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h(px(220.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
    }
}

/// A number of a bar: a whole number without its fraction, any other with two decimals.
fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.2}")
    }
}

impl Render for ChartModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let data = self.data();
        let category = self.picker(Picked::Category, "Category", &theme, cx);
        let value = self.picker(Picked::Value, "Value", &theme, cx);
        let mut note = format!("{} bars", data.values.len());
        if data.skipped > 0 {
            note.push_str(&format!(" · {} rows without a number", data.skipped));
        }
        if data.truncated {
            note.push_str(" · the first bars of the result are drawn");
        }
        let header = div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .child(category)
            .child(value)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(note),
            );
        let close_button = dialog_button(
            "database-chart-close",
            "database-chart-close".to_owned(),
            "Close",
            true,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let body = self.chart(&data, &theme, window, cx);

        let shell = surface(&theme)
            .id("database-chart")
            .debug_selector(|| "database-chart".to_owned())
            .key_context("DatabaseChart")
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
            .child(header)
            .child(body)
            .child(div().flex().justify_end().child(close_button));
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-chart",
                title: "Chart".into(),
                extra: None,
                place: place(window, WIDTH, 560.),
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

#[cfg(all(test, windows))]
impl ChartModal {
    /// The column of the labels, for the window tests.
    pub(crate) fn category_for_test(&self) -> Option<usize> {
        self.category
    }

    /// The column of the numbers, for the window tests.
    pub(crate) fn value_for_test(&self) -> usize {
        self.value
    }

    /// How many bars the window draws, for the window tests.
    pub(crate) fn bars_for_test(&self) -> usize {
        self.data().values.len()
    }
}
