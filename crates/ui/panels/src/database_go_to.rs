//! The Go to Database Object window of the Database tool: the search over the databases,
//! schemas, tables, views and columns of every source the tree loaded, with the filter of
//! the kind of the object.
//!
//! The window reads the entries the panel collected and reaches no database; the search is
//! the pure function of [`database::search_database_objects`] and runs again on every
//! keystroke. Enter, `Open Data` and `Reveal in Tree` give the chosen entry to the callback
//! the window was opened with, and the window closes; Escape closes it and gives nothing.

use std::sync::Arc;

use database::{ObjectEntry, ObjectKind, ObjectMatch, search_database_objects};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the window.
const WIDTH: f32 = 760.;
/// The height of the list of the objects.
const LIST_HEIGHT: f32 = 320.;
/// How many matches the window keeps.
const LIMIT: usize = 200;
/// The side of the badge of the kind of a row.
const BADGE_SIZE: f32 = 18.;
/// The widest the detail of a row may be.
const DETAIL_WIDTH: f32 = 220.;

/// What the window does with the chosen object: `true` reveals it in the tree instead of
/// opening its data.
pub(crate) type OpenObject = Arc<dyn Fn(ObjectEntry, bool, &mut Window, &mut App) + Send + Sync>;

/// The categories the filter row offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KindFilter {
    All,
    Tables,
    Views,
    Columns,
}

impl KindFilter {
    const ALL: [KindFilter; 4] = [
        KindFilter::All,
        KindFilter::Tables,
        KindFilter::Views,
        KindFilter::Columns,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Tables => "Tables",
            Self::Views => "Views",
            Self::Columns => "Columns",
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::All => "database-go-to-filter-all",
            Self::Tables => "database-go-to-filter-tables",
            Self::Views => "database-go-to-filter-views",
            Self::Columns => "database-go-to-filter-columns",
        }
    }

    /// The kind the search keeps, or nothing for every kind.
    fn kind(self) -> Option<ObjectKind> {
        match self {
            Self::All => None,
            Self::Tables => Some(ObjectKind::Table),
            Self::Views => Some(ObjectKind::View),
            Self::Columns => Some(ObjectKind::Column),
        }
    }
}

/// The dialog over the window: the query, the filter of the kind and the rows it keeps.
pub struct GoToObjectModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    entries: Vec<ObjectEntry>,
    query: TextField,
    filter: KindFilter,
    matches: Vec<ObjectMatch>,
    /// The row Enter opens, while the matches hold it.
    selected: usize,
    on_open: OpenObject,
    scroll: ScrollHandle,
}

impl GoToObjectModal {
    /// Opens the window over the workspace with the objects of every source.
    pub(crate) fn show(
        entries: Vec<ObjectEntry>,
        on_open: OpenObject,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let view = cx.new(|cx| {
            let mut modal = Self {
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                entries,
                query: TextField::default(),
                filter: KindFilter::All,
                matches: Vec::new(),
                selected: 0,
                on_open,
                scroll: ScrollHandle::new(),
            };
            modal.refresh(cx);
            modal
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// Runs the query again and chooses its best row, as a new query and a new filter do.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.matches =
            search_database_objects(&self.entries, &self.query.text, self.filter.kind(), LIMIT);
        self.selected = 0;
        cx.notify();
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.matches.len() {
            self.selected = index;
            cx.notify();
        }
    }

    /// Moves the choice over the rows the query keeps, by `step` rows.
    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        let last = self.matches.len() as isize - 1;
        self.selected = (self.selected as isize + step).clamp(0, last) as usize;
        cx.notify();
    }

    fn selected_entry(&self) -> Option<ObjectEntry> {
        self.matches
            .get(self.selected)
            .map(|found| found.entry.clone())
    }

    /// Gives the chosen object to the caller and closes the window.
    fn open(&mut self, reveal: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let on_open = self.on_open.clone();
        self.close(window, cx);
        on_open(entry, reveal, window, cx);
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
                return;
            }
            "enter" => {
                self.open(false, window, cx);
                cx.stop_propagation();
                return;
            }
            "down" => {
                self.step(1, cx);
                cx.stop_propagation();
                return;
            }
            "up" => {
                self.step(-1, cx);
                cx.stop_propagation();
                return;
            }
            _ => {}
        }
        if self.query.key_tool_field(event, false, cx) {
            self.refresh(cx);
            cx.stop_propagation();
        }
    }

    /// The text of the query, with the placeholder while it is empty.
    fn query_row(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let empty = self.query.text.is_empty();
        let mut filters = div().flex().flex_none().items_center().gap(px(SPACE_XS));
        for filter in KindFilter::ALL {
            let active = self.filter == filter;
            filters = filters.child(
                filter_button(filter, active, theme)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_filter(filter, cx))),
            );
        }
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .flex_none()
            .child(
                div()
                    .id("database-go-to-query")
                    .debug_selector(|| "database-go-to-query".to_owned())
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .h(px(CONTROL_HEIGHT))
                    .px(px(SPACE_M))
                    .rounded(px(CONTROL_RADIUS))
                    .border_2()
                    .border_color(theme.accent)
                    .text_color(theme.text)
                    .children(text_field_children_named(
                        FieldMouse::with_edit(
                            cx,
                            |this| Some(&mut this.query),
                            |this, cx| this.refresh(cx),
                        ),
                        "database-go-to-query-field",
                        &self.query,
                        theme.text,
                        theme.text,
                        theme.selection,
                        theme.caret,
                        16.,
                        true,
                    ))
                    .when(empty, |this| this.child("Search tables, views and columns"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        cx.notify();
                    })),
            )
            .child(filters)
    }

    fn set_filter(&mut self, filter: KindFilter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.refresh(cx);
    }

    /// The list of the rows the query and the filter keep.
    fn list(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let hover = theme.selection_hover;
        for (index, found) in self.matches.iter().enumerate() {
            let chosen = index == self.selected;
            let entry = &found.entry;
            let path = object_path(entry);
            let detail = entry.detail.clone();
            let name = name_text(&entry.name, &found.positions, theme);
            let row = div()
                .id(("database-go-to-row", index))
                .debug_selector(move || format!("database-go-to-row-{index}"))
                .flex()
                .items_center()
                .gap(px(SPACE_M))
                .h(px(ROW_HEIGHT + SPACE_M))
                .px(px(SPACE_M))
                .when(chosen, |row| row.bg(theme.selection_inactive))
                .when(!chosen, move |row| row.hover(move |style| style.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
                .child(kind_badge(entry.kind, theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(div().truncate().child(name))
                        .child(
                            div()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_secondary)
                                .truncate()
                                .child(path),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(DETAIL_WIDTH))
                        .truncate()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child(detail),
                );
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            let text = if self.entries.is_empty() {
                "The tree has no objects yet"
            } else {
                "No object matches the query"
            };
            rows.push(
                div()
                    .p(px(SPACE_L))
                    .text_color(theme.text_secondary)
                    .child(text)
                    .into_any_element(),
            );
        }
        scrollable(
            "database-go-to-list",
            &self.scroll,
            div()
                .id("database-go-to-list")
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

#[cfg(all(test, windows))]
impl GoToObjectModal {
    /// The names of the rows the query and the filter keep, for the window tests.
    pub(crate) fn names_for_test(&self) -> Vec<String> {
        self.matches
            .iter()
            .map(|found| found.entry.name.clone())
            .collect()
    }

    /// How many rows the query and the filter keep, for the window tests.
    pub(crate) fn entries_count_for_test(&self) -> usize {
        self.matches.len()
    }

    /// The name of the row Enter opens, for the window tests.
    pub(crate) fn selected_name_for_test(&self) -> Option<String> {
        self.matches
            .get(self.selected)
            .map(|found| found.entry.name.clone())
    }
}

impl Render for GoToObjectModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let can_open = self.selected_entry().is_some();
        let open = dialog_button(
            "database-go-to-open",
            "database-go-to-open".to_owned(),
            "Open Data",
            true,
            can_open,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open(false, window, cx)));
        let reveal = dialog_button(
            "database-go-to-reveal",
            "database-go-to-reveal".to_owned(),
            "Reveal in Tree",
            false,
            can_open,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open(true, window, cx)));
        let close_button = dialog_button(
            "database-go-to-close",
            "database-go-to-close".to_owned(),
            "Close",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new()
            .primary(open)
            .other(reveal)
            .other(close_button);

        let shell = surface(&theme)
            .id("database-go-to")
            .debug_selector(|| "database-go-to".to_owned())
            .key_context("DatabaseGoTo")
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
            .child(self.query_row(&theme, cx))
            .child(self.list(&theme, window, cx))
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-go-to",
                title: "Go to Database Object".into(),
                extra: None,
                place: place(window, WIDTH, 460.),
                min: (480., 300.),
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

/// A button of the filter row: the categories the query keeps.
fn filter_button(filter: KindFilter, active: bool, theme: &Theme) -> Stateful<Div> {
    let (hover, selection) = (theme.pressed, theme.selection);
    div()
        .id(filter.selector())
        .debug_selector(move || filter.selector().to_owned())
        .flex()
        .flex_none()
        .items_center()
        .h(px(CONTROL_HEIGHT))
        .px(px(SPACE_M))
        .rounded(px(CONTROL_RADIUS))
        .text_color(if active { theme.accent } else { theme.text })
        .when(active, move |this| this.bg(selection))
        .hover(move |style| style.bg(hover))
        .child(filter.title())
}

/// The badge of the kind of a row: `T` for a table, `V` for a view and `C` for a column.
fn kind_badge(kind: ObjectKind, theme: &Theme) -> Div {
    let (letter, color) = match kind {
        ObjectKind::Table => ("T", theme.accent),
        ObjectKind::View => ("V", theme.info),
        ObjectKind::Column => ("C", theme.text_secondary),
        ObjectKind::Database => ("D", theme.text_muted),
        ObjectKind::Schema => ("S", theme.text_muted),
    };
    div()
        .w(px(BADGE_SIZE))
        .h(px(BADGE_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CONTROL_RADIUS))
        .bg(theme.hover)
        .font_family(MONO_FONT)
        .text_size(px(TEXT_SMALL))
        .text_color(color)
        .child(letter)
}

/// Where an object lives: the source, then the database, the schema and the table of a
/// column, without the part that the name of the row already says.
fn object_path(entry: &ObjectEntry) -> String {
    let mut parts = vec![entry.source_name.clone()];
    if entry.kind != ObjectKind::Database
        && let Some(database) = entry.database.as_ref().filter(|name| !name.is_empty())
    {
        parts.push(database.clone());
    }
    if entry.kind != ObjectKind::Schema && !entry.schema.is_empty() {
        parts.push(entry.schema.clone());
    }
    if entry.kind == ObjectKind::Column && !entry.table.is_empty() {
        parts.push(entry.table.clone());
    }
    parts.join(" · ")
}

/// The name of the object as one run of text, with the characters the query matched in the
/// accent colour and bold. The positions are character indices.
fn name_text(name: &str, matched: &[usize], theme: &Theme) -> StyledText {
    let ranges = name
        .char_indices()
        .enumerate()
        .filter(|(at, _)| matched.binary_search(at).is_ok())
        .map(|(_, (offset, character))| offset..offset + character.len_utf8());
    let style = HighlightStyle {
        color: Some(theme.accent),
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };
    highlighted_text(name.to_owned(), ranges, style)
}
