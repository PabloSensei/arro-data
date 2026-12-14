//! The Query History window of the Database tool: the queries that ran, the search over
//! them, the source, the errors and the markers, and the full SQL of the chosen query.
//!
//! The window reads the history of the project from the state folder and writes a marker
//! back as soon as the user puts one. It never runs a query itself: the console that asked
//! for the window gets the chosen SQL back through its callback and decides what to do
//! with it.

use std::path::PathBuf;
use std::sync::Arc;

use database::{HistoryEntry, HistoryFilter, HistoryStore, SourceId};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::prompt::TextField;

/// The width of the window.
const WIDTH: f32 = 1000.;
/// The height of the list of queries.
const LIST_WIDTH: f32 = 360.;
/// The height of one row of the list.
const ROW_HEIGHT_TALL: f32 = ROW_HEIGHT + SPACE_L;

/// What the user chose in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HistoryAction {
    /// The SQL goes into the console that opened the window.
    Insert(String),
    /// The SQL opens in a console of the source of the entry, on its database.
    NewConsole {
        source: SourceId,
        database: Option<String>,
        sql: String,
    },
}

/// The callback of the window: what the user chose, once the window is gone.
pub(crate) type HistoryPick = Arc<dyn Fn(HistoryAction, &mut Window, &mut App) + Send + Sync>;

/// The dialog over the window: the list of the queries and the SQL of the chosen one.
pub(crate) struct QueryHistoryDialog {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened: the console that asked for it.
    return_focus: Option<FocusHandle>,
    state_dir: PathBuf,
    store: HistoryStore,
    /// The source of the console that opened the window; the source filter keeps it alone.
    active_source: Option<SourceId>,
    sources: Vec<(SourceId, String)>,
    on_pick: HistoryPick,
    search: TextField,
    search_editing: bool,
    restrict_source: bool,
    only_starred: bool,
    only_errors: bool,
    /// The entry the right pane shows, while the filter still keeps it.
    selected: Option<u64>,
    /// `Clear History` was pressed once and only the marked entries are left.
    clear_armed: bool,
    message: Option<SharedString>,
    scroll_list: ScrollHandle,
    scroll_preview: ScrollHandle,
}

impl QueryHistoryDialog {
    /// Opens the window over the workspace. The sources come from the caller, so the
    /// window knows the name of a source that is no longer open, and the history stays a
    /// file of the project.
    pub(crate) fn show(
        state_dir: PathBuf,
        active_source: Option<SourceId>,
        sources: Vec<(SourceId, String)>,
        on_pick: HistoryPick,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let store = HistoryStore::load(&state_dir);
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let view = cx.new(|cx| {
            let mut dialog = Self {
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                state_dir,
                store,
                active_source,
                sources,
                on_pick,
                search: TextField::default(),
                search_editing: false,
                restrict_source: false,
                only_starred: false,
                only_errors: false,
                selected: None,
                clear_armed: false,
                message: None,
                scroll_list: ScrollHandle::new(),
                scroll_preview: ScrollHandle::new(),
            };
            dialog.selected = dialog.visible_ids().first().copied();
            dialog
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// The filter of the search field and the switches.
    fn current_filter(&self) -> HistoryFilter {
        HistoryFilter {
            query: self.search.text.clone(),
            source: self
                .restrict_source
                .then(|| self.active_source.clone())
                .flatten(),
            only_starred: self.only_starred,
            only_errors: self.only_errors,
        }
    }

    /// The SQL the search and the switches keep, the newest first.
    fn visible_ids(&self) -> Vec<u64> {
        self.store
            .filter(&self.current_filter())
            .into_iter()
            .map(|entry| entry.id)
            .collect()
    }

    /// A change of the search or of a switch keeps the chosen query when it still stands in
    /// the list, and otherwise shows the first query the filter keeps.
    fn refresh_visible(&mut self, cx: &mut Context<Self>) {
        let ids = self.visible_ids();
        if self.selected.is_some_and(|id| ids.contains(&id)) {
            cx.notify();
            return;
        }
        self.selected = ids.first().copied();
        cx.notify();
    }

    fn select(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.store.get(id).is_some() {
            self.selected = Some(id);
            cx.notify();
        }
    }

    /// Moves the choice through the list the filter keeps, by `step` rows.
    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        let ids = self.visible_ids();
        if ids.is_empty() {
            return;
        }
        let at = self
            .selected
            .and_then(|id| ids.iter().position(|known| *known == id));
        let last = ids.len() as isize - 1;
        let next = match at {
            Some(at) => (at as isize + step).clamp(0, last) as usize,
            None if step < 0 => last as usize,
            None => 0,
        };
        self.selected = Some(ids[next]);
        cx.notify();
    }

    /// The SQL of the chosen query, when the window shows one.
    fn selected_entry(&self) -> Option<&HistoryEntry> {
        self.selected.and_then(|id| self.store.get(id))
    }

    /// Puts the chosen SQL into the console and closes the window.
    fn insert_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = self.selected_entry().map(|entry| entry.sql.clone()) else {
            return;
        };
        self.pick(HistoryAction::Insert(sql), window, cx);
    }

    /// Opens the chosen SQL in a new console of its source and closes the window.
    fn open_in_new_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let action = HistoryAction::NewConsole {
            source: entry.source_id.clone(),
            database: entry.database.clone(),
            sql: entry.sql.clone(),
        };
        self.pick(action, window, cx);
    }

    /// Gives the choice to the caller and closes the window.
    fn pick(&mut self, action: HistoryAction, window: &mut Window, cx: &mut Context<Self>) {
        let on_pick = self.on_pick.clone();
        self.close(window, cx);
        on_pick(action, window, cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(sql) = self.selected_entry().map(|entry| entry.sql.clone()) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(sql));
    }

    /// Copies the SQL of the entry with `id` without changing the choice.
    fn copy_entry(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(sql) = self.store.get(id).map(|entry| entry.sql.clone()) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(sql));
    }

    /// Removes the entry with `id`. When the chosen query goes, the next query of the
    /// visible list takes its place, or the one before it when the last row was chosen.
    fn remove_entry(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.store.get(id).is_none() {
            return;
        }
        let before = self.visible_ids();
        let index = before.iter().position(|known| *known == id);
        let was_selected = self.selected == Some(id);
        if !self.store.remove(id) {
            return;
        }
        self.persist(cx);
        if !was_selected {
            self.refresh_visible(cx);
            return;
        }
        let after = self.visible_ids();
        self.selected = match index {
            Some(index) if index < after.len() => Some(after[index]),
            Some(_) => after.last().copied(),
            None => after.first().copied(),
        };
        cx.notify();
    }

    fn remove_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        self.remove_entry(id, cx);
    }

    fn toggle_star(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.store.get(id).is_none() {
            return;
        }
        self.store.toggle_star(id);
        self.persist(cx);
        self.refresh_visible(cx);
    }

    /// `Clear History` drops the queries without a marker first. When the marked ones are
    /// left alone, a second press asks to drop them too: the button says so.
    fn clear_history(&mut self, cx: &mut Context<Self>) {
        if self.clear_armed {
            self.store.clear(false);
            self.clear_armed = false;
        } else {
            let unstarred = self
                .store
                .entries()
                .iter()
                .filter(|entry| !entry.starred)
                .count();
            if unstarred > 0 {
                self.store.clear(true);
            }
            self.clear_armed = self.store.entries().iter().any(|entry| entry.starred);
        }
        self.selected = None;
        self.persist(cx);
        self.refresh_visible(cx);
    }

    /// Writes the history away from the frame, so a slow disk does not hold the window.
    fn persist(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let state_dir = self.state_dir.clone();
        let job = cx
            .background_executor()
            .spawn(async move { store.save(&state_dir) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            if let Err(error) = result {
                this.update(cx, |this, cx| {
                    this.message = Some(format!("The history is not saved: {error}").into());
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn toggle_source_filter(&mut self, cx: &mut Context<Self>) {
        if self.active_source.is_none() {
            return;
        }
        self.restrict_source = !self.restrict_source;
        self.refresh_visible(cx);
    }

    /// Closes the window and gives the focus back to the console it was asked from: the
    /// workspace would give it to the editor.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.search_editing {
            if key.key == "escape" {
                if self.search.text.is_empty() {
                    self.close(window, cx);
                } else {
                    self.search = TextField::default();
                    self.refresh_visible(cx);
                }
                cx.stop_propagation();
                return;
            }
            if key.key == "enter" {
                self.insert_selected(window, cx);
                cx.stop_propagation();
                return;
            }
            if self.search.key_tool_field(event, false, cx) {
                self.refresh_visible(cx);
            }
            cx.stop_propagation();
            return;
        }
        // A letter starts the search, as the search fields of the other windows do. A named
        // key keeps its own meaning: Enter picks a query, the arrows walk the list.
        let typing = !key.modifiers.control
            && !key.modifiers.alt
            && !key.modifiers.platform
            && key
                .key_char
                .as_ref()
                .is_some_and(|text| !text.is_empty() && !text.chars().any(char::is_control));
        if typing {
            self.search_editing = true;
            if self.search.key_tool_field(event, false, cx) {
                self.refresh_visible(cx);
            }
            cx.stop_propagation();
            return;
        }
        match key.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.insert_selected(window, cx);
                cx.stop_propagation();
            }
            "up" => {
                self.step(-1, cx);
                cx.stop_propagation();
            }
            "down" => {
                self.step(1, cx);
                cx.stop_propagation();
            }
            "delete" => {
                self.remove_selected(cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    /// A small text button for a switch of the filter row.
    fn filter_button(
        id: &'static str,
        label: impl Into<String>,
        active: bool,
        theme: &Theme,
    ) -> Stateful<Div> {
        let (hover, selection) = (theme.pressed, theme.selection);
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .flex()
            .flex_none()
            .items_center()
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .text_color(if active { theme.accent } else { theme.text })
            .when(active, move |this| this.bg(selection))
            .hover(move |style| style.bg(hover))
            .child(label.into())
    }

    /// The name of the source of the entry, from the list the caller gave, or the name the
    /// entry kept when the source is gone.
    fn source_name(&self, entry: &HistoryEntry) -> String {
        self.sources
            .iter()
            .find(|(id, _)| id == &entry.source_id)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| entry.source_name.clone())
    }

    /// The time, the rows and the error of an entry, as a row and the preview show them.
    fn status_text(entry: &HistoryEntry) -> String {
        if let Some(error) = &entry.error {
            let first = error.lines().next().unwrap_or_default();
            return format!("Error: {first}");
        }
        let mut parts = Vec::new();
        if let Some(elapsed) = entry.elapsed_ms {
            parts.push(if elapsed >= 1000 {
                format!("{:.1} s", elapsed as f64 / 1000.)
            } else {
                format!("{elapsed} ms")
            });
        }
        if let Some(rows) = entry.rows {
            parts.push(format!("{rows} rows"));
        }
        if let Some(updated) = entry.update_count {
            parts.push(format!("{updated} updated"));
        }
        parts.join(" · ")
    }

    fn search_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let empty = self.search.text.is_empty();
        let color = if empty {
            theme.text_secondary
        } else {
            theme.text
        };
        let source_label = match (&self.active_source, self.restrict_source) {
            (Some(id), true) => self
                .sources
                .iter()
                .find(|(known, _)| known == id)
                .map(|(_, name)| name.clone())
                .unwrap_or_else(|| "This Source".to_owned()),
            _ => "All Sources".to_owned(),
        };
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .flex_none()
            .child(
                div()
                    .id("database-history-search")
                    .debug_selector(|| "database-history-search".to_owned())
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .h(px(CONTROL_HEIGHT))
                    .px(px(SPACE_M))
                    .rounded(px(CONTROL_RADIUS))
                    .border_2()
                    .border_color(if self.search_editing {
                        theme.accent
                    } else {
                        theme.border
                    })
                    .text_color(color)
                    .children(text_field_children_named(
                        FieldMouse::with_edit(
                            cx,
                            |this| Some(&mut this.search),
                            |this, cx| this.refresh_visible(cx),
                        ),
                        "database-history-search-field",
                        &self.search,
                        theme.text,
                        theme.text,
                        theme.selection,
                        theme.caret,
                        16.,
                        self.search_editing,
                    ))
                    .when(empty, |this| this.child("Search queries"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.search_editing = true;
                        cx.notify();
                    })),
            )
            .child(
                Self::filter_button(
                    "database-history-source-filter",
                    source_label,
                    self.active_source.is_some() && self.restrict_source,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_source_filter(cx))),
            )
            .child(
                Self::filter_button(
                    "database-history-starred-filter",
                    "Starred",
                    self.only_starred,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.only_starred = !this.only_starred;
                    this.refresh_visible(cx);
                })),
            )
            .child(
                Self::filter_button(
                    "database-history-errors-filter",
                    "Errors",
                    self.only_errors,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.only_errors = !this.only_errors;
                    this.refresh_visible(cx);
                })),
            )
    }

    fn list(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let entries: Vec<HistoryEntry> = self
            .store
            .filter(&self.current_filter())
            .into_iter()
            .cloned()
            .collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let id = entry.id;
            let chosen = self.selected == Some(id);
            let hover = theme.selection_hover;
            let star_name = if entry.starred {
                "general/star"
            } else {
                "general/starOutline"
            };
            let star_label = if entry.starred { "Starred" } else { "Star" };
            let status = Self::status_text(entry);
            let is_error = entry.is_error();
            let star = icon_button(
                format!("database-history-star-{index}"),
                star_name,
                star_label,
                None,
                theme,
            )
            .debug_selector(move || format!("database-history-star-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_star(id, cx);
            }));
            let copy = icon_button(
                format!("database-history-copy-{index}"),
                "general/copy",
                "Copy SQL",
                None,
                theme,
            )
            .debug_selector(move || format!("database-history-copy-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.copy_entry(id, cx);
            }));
            let delete = icon_button(
                format!("database-history-delete-{index}"),
                "general/delete",
                "Delete Query",
                None,
                theme,
            )
            .debug_selector(move || format!("database-history-delete-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.remove_entry(id, cx);
            }));
            let row = div()
                .id(("database-history-row", index))
                .debug_selector(move || format!("database-history-row-{index}"))
                .flex()
                .items_center()
                .gap(px(SPACE_S))
                .h(px(ROW_HEIGHT_TALL))
                .px(px(SPACE_M))
                .when(chosen, |row| row.bg(theme.selection_inactive))
                .when(!chosen, |row| row.hover(move |style| style.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(div().truncate().child(entry.first_line().to_owned()))
                        .child(
                            div()
                                .text_color(theme.text_secondary)
                                .text_size(px(TEXT_SMALL))
                                .truncate()
                                .child(match &entry.database {
                                    Some(database) => {
                                        format!("{} · {database}", self.source_name(entry))
                                    }
                                    None => self.source_name(entry),
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(140.))
                        .truncate()
                        .text_size(px(TEXT_SMALL))
                        .text_color(if is_error {
                            theme.close_hover
                        } else {
                            theme.text_secondary
                        })
                        .child(status),
                )
                .child(star)
                .child(copy)
                .child(delete);
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            let text = if self.store.is_empty() {
                "No queries have run yet"
            } else {
                "No query matches the filter"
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
            "database-history-list",
            &self.scroll_list,
            div()
                .id("database-history-list")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll_list)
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

    fn preview(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(entry) = self.selected_entry().cloned() else {
            return div()
                .id("database-history-preview")
                .debug_selector(|| "database-history-preview".to_owned())
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .p(px(SPACE_L))
                .text_color(theme.text_secondary)
                .child("Pick a query to see its SQL");
        };
        let source = self.source_name(&entry);
        let database = entry.database.clone().unwrap_or_else(|| "—".to_owned());
        let status = Self::status_text(&entry);
        let status_color = if entry.is_error() {
            theme.close_hover
        } else {
            theme.text_secondary
        };
        let sql = entry.sql.clone();
        let header = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(SPACE_XS))
            .child(
                div()
                    .debug_selector(|| "database-history-preview-meta".to_owned())
                    .text_color(theme.text_secondary)
                    .child(format!("{source} · {database}")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .child(HistoryStore::format_timestamp(entry.timestamp_ms)),
                    )
                    .child(div().text_color(status_color).child(status)),
            );
        #[cfg(test)]
        let measured = bounds_probe("database-history-preview-text", Some(sql.clone().into()));
        let body = scrollable(
            "database-history-preview-scroll",
            &self.scroll_preview,
            div()
                .id("database-history-preview-scroll")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll_preview)
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .child(
                    div()
                        .debug_selector(|| "database-history-preview".to_owned())
                        .child(sql),
                ),
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h_0()
        .min_w_0();
        let pane = div()
            .id("database-history-preview-pane")
            .flex()
            .flex_col()
            .gap(px(SPACE_M))
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(SPACE_L))
            .child(header)
            .child(body);
        #[cfg(test)]
        let pane = pane.child(measured);
        pane
    }
}

impl Render for QueryHistoryDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let viewport = window.viewport_size();
        let width = px(WIDTH).min(viewport.width - px(40.));
        let height = viewport.height * 0.72;
        let left = (viewport.width - width) / 2.;
        let top = viewport.height * 0.08;

        let can_pick = self.selected_entry().is_some();
        let clear_label = if self.clear_armed {
            "Clear Starred Too"
        } else {
            "Clear History"
        };
        let mut buttons = DialogButtons::new().extra(
            dialog_button(
                "database-history-clear",
                "database-history-clear".to_owned(),
                clear_label,
                false,
                !self.store.is_empty(),
                &theme,
            )
            .on_click(cx.listener(|this, _, _, cx| this.clear_history(cx))),
        );
        let paste = dialog_button(
            "database-history-paste",
            "database-history-paste".to_owned(),
            "Paste to Console",
            true,
            can_pick,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.insert_selected(window, cx)));
        let copy = dialog_button(
            "database-history-copy",
            "database-history-copy".to_owned(),
            "Copy SQL",
            false,
            can_pick,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.copy(cx)));
        let new_console = dialog_button(
            "database-history-new-console",
            "database-history-new-console".to_owned(),
            "Open in New Console",
            false,
            can_pick,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open_in_new_console(window, cx)));
        let close = dialog_button(
            "database-history-close",
            "database-history-close".to_owned(),
            "Close",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        buttons = buttons
            .primary(paste)
            .other(copy)
            .other(new_console)
            .other(close);

        let message = self.message.clone().map(|message| {
            div()
                .flex_none()
                .text_color(theme.close_hover)
                .child(message)
        });
        let shell = surface(&theme)
            .id("database-history")
            .debug_selector(|| "database-history".to_owned())
            .key_context("DatabaseHistory")
            .track_focus(&self.focus)
            .text_size(px(UI_SIZE))
            .text_color(theme.text)
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| this.key(event, window, cx)),
            )
            .on_action(cx.listener(|this, _: &workspace::Dismiss, _, cx| {
                // Escape clears the search first, as the search fields of the other windows
                // do, and closes the window when there is nothing to clear.
                let cleared = !this.search.text.is_empty();
                if cleared {
                    this.search = TextField::default();
                    this.search_editing = false;
                    this.refresh_visible(cx);
                }
                workspace::forward_dismiss(cleared, cx);
            }));
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(self.search_row(&theme, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(theme.border)
                    .child(self.list(&theme, window, cx))
                    .child(self.preview(&theme, window, cx)),
            )
            .children(message)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-history",
                title: "Query History".into(),
                extra: None,
                place: DialogPlace {
                    left: f32::from(left),
                    top: f32::from(top),
                    width: f32::from(width),
                    height: Some(f32::from(height)),
                },
                min: (720., 420.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
    }
}

#[cfg(test)]
impl QueryHistoryDialog {
    /// The ids of the queries the filter keeps, for the window tests.
    pub(crate) fn visible_ids_for_test(&self) -> Vec<u64> {
        self.visible_ids()
    }

    /// The id of the query the right pane shows, for the window tests.
    pub(crate) fn selected_id_for_test(&self) -> Option<u64> {
        self.selected
    }

    /// The stored entry with `id`, for the window tests.
    pub(crate) fn entry_for_test(&self, id: u64) -> Option<HistoryEntry> {
        self.store.get(id).cloned()
    }

    /// Whether every marked query is gone and only the rest was cleared, for the window
    /// tests.
    pub(crate) fn clear_armed_for_test(&self) -> bool {
        self.clear_armed
    }
}
