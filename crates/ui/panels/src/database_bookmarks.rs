//! The Saved Queries window of the Database tool: the library of SQL a user keeps under a
//! name and a folder, with the search over the library, the preview of a query and the two
//! ways to use it — insert it into the console, or run it right away.
//!
//! The window reads the library from the state folder when it opens and writes it back on
//! every save and every delete; it reaches no database. Insert, Run and the Enter key hand
//! the SQL to the callback the window was opened with and close the window; Escape closes
//! it and gives nothing. A draft SQL, such as the query of the console, opens the save form
//! at once, so the current query is one name away from the library.

use std::path::PathBuf;
use std::sync::Arc;

use database::{BookmarkStore, SavedQuery};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the window.
const WIDTH: f32 = 880.;
/// The height of the window.
const HEIGHT: f32 = 560.;
/// The width of the list of the saved queries.
const LIST_WIDTH: f32 = 300.;
/// The height of the fields of the window, as the other windows of the Database tool draw them.
const FIELD_HEIGHT: f32 = 26.;
/// The widest a row of the list may be before its text is cut.
const ROW_DETAIL_WIDTH: f32 = 120.;
/// The smallest size of the window.
const MIN_WIDTH: f32 = 620.;
const MIN_HEIGHT: f32 = 360.;

/// What the window does with the chosen query: put its SQL into the console, or run it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookmarkAction {
    Insert(String),
    Execute(String),
}

/// The callback the window was opened with.
pub(crate) type OnBookmark = Arc<dyn Fn(BookmarkAction, &mut Window, &mut App) + Send + Sync>;

/// The field of the window the keyboard types into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Search,
    Name,
    Folder,
}

/// The dialog over the window: the search, the folder filter, the save form, the list of the
/// saved queries and the preview of the chosen one.
pub struct SavedQueriesModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    /// The folder of the state the library is read from and written to.
    state_dir: PathBuf,
    store: BookmarkStore,
    /// The dialect of the console the window was opened from, kept with a saved query.
    dialect: Option<String>,
    search: TextField,
    /// The folder the list keeps; `None` is the whole library.
    folder: Option<String>,
    /// The ids of the queries the search and the folder keep, in the order of the library.
    matches: Vec<String>,
    /// The row of `matches` the preview and the buttons use.
    selected: usize,
    /// The form of `Save Current SQL`, open while the user names the query.
    form_open: bool,
    /// The id of the library query the form edits; `None` saves the draft SQL as a new query.
    editing_id: Option<String>,
    name: TextField,
    folder_field: TextField,
    /// The SQL the window was opened with, waiting for a name.
    draft_sql: Option<String>,
    active: Field,
    /// The last failure, such as a name without SQL or a library that cannot be written.
    status: Option<String>,
    list_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    on_action: OnBookmark,
}

impl SavedQueriesModal {
    /// Opens the window over the workspace. `draft_sql` is the SQL the save form keeps, and
    /// `dialect` the dialect of the console it comes from.
    pub fn show(
        state_dir: PathBuf,
        draft_sql: Option<String>,
        dialect: Option<String>,
        on_action: OnBookmark,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let view = cx.new(|cx| {
            let store = BookmarkStore::load(&state_dir);
            let mut modal = Self {
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                state_dir,
                store,
                dialect,
                search: TextField::default(),
                folder: None,
                matches: Vec::new(),
                selected: 0,
                form_open: draft_sql.is_some(),
                editing_id: None,
                name: TextField::default(),
                folder_field: TextField::default(),
                draft_sql,
                active: Field::Search,
                status: None,
                list_scroll: ScrollHandle::new(),
                preview_scroll: ScrollHandle::new(),
                on_action,
            };
            if modal.form_open {
                modal.active = Field::Name;
            }
            modal.refresh(cx);
            modal
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// Runs the search again and keeps the chosen row when it is still there.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let wanted = self.selected_id().map(str::to_owned);
        self.matches = self
            .store
            .search(&self.search.text, self.folder.as_deref())
            .iter()
            .map(|query| query.id.clone())
            .collect();
        self.selected = wanted
            .and_then(|id| self.matches.iter().position(|matched| *matched == id))
            .unwrap_or(0);
        cx.notify();
    }

    fn selected_id(&self) -> Option<&str> {
        self.matches.get(self.selected).map(String::as_str)
    }

    fn selected_query(&self) -> Option<&SavedQuery> {
        let id = self.selected_id()?;
        self.store.all().iter().find(|query| query.id == id)
    }

    /// The queries of the list, in the order the window draws them.
    fn visible_queries(&self) -> Vec<&SavedQuery> {
        self.matches
            .iter()
            .filter_map(|id| self.store.all().iter().find(|query| &query.id == id))
            .collect()
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.matches.len() {
            self.selected = index;
            cx.notify();
        }
    }

    /// Moves the choice over the rows of the list.
    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        let last = self.matches.len() as isize - 1;
        self.selected = (self.selected as isize + step).clamp(0, last) as usize;
        cx.notify();
    }

    fn set_folder(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        self.folder = folder;
        self.refresh(cx);
    }

    fn toggle_form(&mut self, cx: &mut Context<Self>) {
        self.form_open = !self.form_open;
        self.editing_id = None;
        self.status = None;
        self.active = if self.form_open {
            Field::Name
        } else {
            Field::Search
        };
        cx.notify();
    }

    /// Opens the form with the fields of the chosen query, so Save replaces that query in place.
    fn edit_selected(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.selected_query().cloned() else {
            return;
        };
        self.editing_id = Some(query.id);
        self.name = TextField::from_text(query.name);
        self.folder_field = TextField::from_text(query.folder);
        self.draft_sql = Some(query.sql);
        self.form_open = true;
        self.active = Field::Name;
        self.status = None;
        cx.notify();
    }

    /// Saves the draft SQL under the name and the folder of the form, writes the library and
    /// keeps the saved query chosen. When the form edits a query of the library, that query is
    /// replaced in place; otherwise the SQL is saved by its name and folder as before.
    fn save_current(&mut self, cx: &mut Context<Self>) {
        let Some(sql) = self.draft_sql.clone() else {
            self.status = Some("There is no SQL to save.".to_owned());
            cx.notify();
            return;
        };
        let result = match self.editing_id.clone() {
            Some(id) => self.store.update_query(
                &id,
                &self.name.text,
                &self.folder_field.text,
                &sql,
                self.dialect.clone(),
            ),
            None => self.store.save_query(
                &self.name.text,
                &self.folder_field.text,
                &sql,
                self.dialect.clone(),
            ),
        };
        let saved = match result {
            Ok(saved) => saved,
            Err(reason) => {
                self.status = Some(reason);
                cx.notify();
                return;
            }
        };
        self.editing_id = None;
        self.name = TextField::default();
        self.folder_field = TextField::default();
        self.form_open = false;
        self.active = Field::Search;
        self.write(cx);
        self.refresh(cx);
        if let Some(index) = self.matches.iter().position(|id| *id == saved.id) {
            self.selected = index;
        }
        cx.notify();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_id().map(str::to_owned) else {
            return;
        };
        if self.store.delete(&id) {
            if self.editing_id.as_deref() == Some(id.as_str()) {
                self.editing_id = None;
                self.form_open = false;
                self.name = TextField::default();
                self.folder_field = TextField::default();
                self.active = Field::Search;
            }
            self.write(cx);
            self.refresh(cx);
        }
    }

    /// Writes the library back to the state folder; a failure stays on screen and keeps the
    /// change of this session in memory.
    fn write(&mut self, cx: &mut Context<Self>) {
        match self.store.save(&self.state_dir) {
            Ok(()) => self.status = None,
            Err(error) => {
                self.status = Some(format!("The saved queries are not written: {error}"));
            }
        }
        cx.notify();
    }

    /// Hands the chosen query to the caller and closes the window.
    fn hand(&mut self, execute: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = self.selected_query().map(|query| query.sql.clone()) else {
            return;
        };
        let on_action = self.on_action.clone();
        self.close(window, cx);
        let action = if execute {
            BookmarkAction::Execute(sql)
        } else {
            BookmarkAction::Insert(sql)
        };
        on_action(action, window, cx);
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
                if self.form_open && self.active != Field::Search {
                    self.save_current(cx);
                } else {
                    self.hand(false, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "up" => {
                self.step(-1, cx);
                cx.stop_propagation();
                return;
            }
            "down" => {
                self.step(1, cx);
                cx.stop_propagation();
                return;
            }
            _ => {}
        }
        let typed = match self.active {
            Field::Search => self.search.key_with_clipboard(event, false, cx),
            Field::Name => self.name.key_with_clipboard(event, false, cx),
            Field::Folder => self.folder_field.key_with_clipboard(event, false, cx),
        };
        if typed {
            self.status = None;
            if self.active == Field::Search {
                self.refresh(cx);
            } else {
                cx.notify();
            }
            cx.stop_propagation();
        }
    }

    /// The field of a form or of the search row: the border of the active field is the accent.
    fn field(
        &self,
        id: &'static str,
        name: &'static str,
        field: Field,
        text: &TextField,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.active == field;
        div()
            .id(id)
            .debug_selector({
                let selector = name.to_owned();
                move || selector.clone()
            })
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(0.))
            .h(px(FIELD_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(if selected {
                theme.accent
            } else {
                theme.control_border
            })
            .overflow_hidden()
            .cursor_text()
            .text_color(theme.text)
            .children(text_field_children(
                FieldMouse::with_edit(
                    cx,
                    move |this: &mut Self| match field {
                        Field::Search => Some(&mut this.search),
                        Field::Name => Some(&mut this.name),
                        Field::Folder => Some(&mut this.folder_field),
                    },
                    move |this: &mut Self, cx| {
                        this.status = None;
                        if field == Field::Search {
                            this.refresh(cx);
                        } else {
                            cx.notify();
                        }
                    },
                ),
                text,
                theme.text,
                theme.text,
                theme.selection,
                theme.caret,
                TEXT_SMALL,
                selected,
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.active = field;
                window.focus(&this.focus, cx);
                cx.notify();
            }))
    }

    /// The search field and the folder filter.
    fn search_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let empty = self.search.text.is_empty();
        let all = self.folder.is_none();
        let mut filters = div().flex().flex_none().items_center().gap(px(SPACE_XS));
        filters = filters.child(
            folder_button(
                "database-bookmarks-folder-all",
                "database-bookmarks-folder-all".to_owned(),
                "All",
                all,
                theme,
            )
            .on_click(cx.listener(|this, _, _, cx| this.set_folder(None, cx))),
        );
        for (index, folder) in self.store.folders().into_iter().enumerate() {
            let active = self.folder.as_deref() == Some(folder.as_str());
            let selector = format!("database-bookmarks-folder-{index}");
            filters = filters.child(
                folder_button(
                    ("database-bookmarks-folder-filter", index),
                    selector,
                    &folder,
                    active,
                    theme,
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.set_folder(Some(folder.clone()), cx)),
                ),
            );
        }
        let mut search = self.field(
            "database-bookmarks-search",
            "database-bookmarks-search",
            Field::Search,
            &self.search,
            theme,
            cx,
        );
        if empty {
            search = search.child(
                div()
                    .text_color(theme.text_muted)
                    .child("Search the saved queries"),
            );
        }
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .flex_none()
            .child(div().flex_1().min_w(px(0.)).child(search))
            .child(filters)
    }

    /// The `Save Current SQL` button and the form it opens.
    fn save_row(&mut self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let has_draft = self.draft_sql.is_some();
        let toggle = dialog_button(
            "database-bookmarks-save-toggle",
            "database-bookmarks-save-toggle".to_owned(),
            "Save Current SQL",
            false,
            has_draft,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_form(cx)));
        if !self.form_open {
            return div().flex().flex_none().items_center().child(toggle);
        }
        let label_width = form_label_width(window, &["Name", "Folder"]);
        let name = self.field(
            "database-bookmarks-name",
            "database-bookmarks-name",
            Field::Name,
            &self.name,
            theme,
            cx,
        );
        let folder = self.field(
            "database-bookmarks-folder",
            "database-bookmarks-folder",
            Field::Folder,
            &self.folder_field,
            theme,
            cx,
        );
        let save = dialog_button(
            "database-bookmarks-save",
            "database-bookmarks-save".to_owned(),
            "Save",
            true,
            has_draft,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.save_current(cx)));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(DIALOG_GAP))
            .p(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.border)
            .child(form_row(label_width, "Name", name, theme))
            .child(form_row(label_width, "Folder", folder, theme))
            .child(form_aligned(
                label_width,
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .child(save)
                    .child(toggle)
                    .child(div().text_color(theme.text_muted).child(
                        if self.editing_id.is_some() {
                            "The saved query is updated in place"
                        } else {
                            "The query of the console is saved with its dialect"
                        },
                    )),
            ))
    }

    /// The list of the saved queries on the left and the preview of the chosen one on the
    /// right, with the buttons that use it.
    fn split(&mut self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let list = self.list(theme, window, cx);
        let preview = self.preview(theme, window, cx);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(DIALOG_GAP))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(LIST_WIDTH))
                    .min_h_0()
                    .child(list),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .min_h_0()
                    .gap(px(DIALOG_GAP))
                    .child(preview),
            )
    }

    /// The list of the queries the search and the folder keep.
    fn list(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = theme.selection_hover;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, query) in self.visible_queries().into_iter().enumerate() {
            let chosen = index == self.selected;
            let name = query.name.clone();
            let detail = if query.folder.is_empty() {
                query.first_line().to_owned()
            } else {
                query.folder.clone()
            };
            let row = div()
                .id(("database-bookmarks-row", index))
                .debug_selector({
                    let selector = format!("database-bookmarks-row-{index}");
                    move || selector.clone()
                })
                .flex()
                .items_center()
                .gap(px(SPACE_M))
                .h(px(ROW_HEIGHT + SPACE_L))
                .px(px(SPACE_M))
                .when(chosen, |row| row.bg(theme.selection_inactive))
                .when(!chosen, move |row| row.hover(move |style| style.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(div().truncate().child(name))
                        .child(
                            div()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_secondary)
                                .truncate()
                                .child(detail),
                        ),
                );
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            let text = if self.store.all().is_empty() {
                "The library has no saved query yet"
            } else {
                "No saved query matches the search"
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
            "database-bookmarks-list",
            &self.list_scroll,
            div()
                .id("database-bookmarks-list")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.list_scroll)
                .children(rows),
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h_0()
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border)
    }

    /// The SQL of the chosen query and the buttons that insert it, run it or drop it.
    fn preview(&mut self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let selected = self.selected_query().cloned();
        let has_selection = selected.is_some();
        let heading = match &selected {
            Some(query) => query.name.clone(),
            None => "No query is chosen".to_owned(),
        };
        let detail = selected
            .as_ref()
            .map(|query| {
                if query.folder.is_empty() {
                    "Without a folder".to_owned()
                } else {
                    query.folder.clone()
                }
            })
            .unwrap_or_default();
        let sql = selected
            .as_ref()
            .map(|query| query.sql.clone())
            .unwrap_or_default();
        let body = div()
            .id("database-bookmarks-preview-body")
            .flex()
            .flex_col()
            .p(px(SPACE_M))
            // scrollbar-exempt: the area is drawn by the scrollable below, with its bars
            .overflow_y_scroll()
            .track_scroll(&self.preview_scroll)
            .when(sql.is_empty(), |this| {
                this.child(
                    div()
                        .text_color(theme.text_secondary)
                        .child("Choose a query of the list"),
                )
            })
            .when(!sql.is_empty(), move |this| {
                this.child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(CODE_SIZE))
                        .child(sql),
                )
            });
        let sql_box = scrollable(
            "database-bookmarks-preview",
            &self.preview_scroll,
            body,
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h_0()
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.border);

        let insert = dialog_button(
            "database-bookmarks-insert",
            "database-bookmarks-insert".to_owned(),
            "Insert into Console",
            true,
            has_selection,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.hand(false, window, cx)));
        let run = dialog_button(
            "database-bookmarks-run",
            "database-bookmarks-run".to_owned(),
            "Run Query",
            false,
            has_selection,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.hand(true, window, cx)));
        let edit = dialog_button(
            "database-bookmarks-edit",
            "database-bookmarks-edit".to_owned(),
            "Edit",
            false,
            has_selection,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.edit_selected(cx)));
        let delete = dialog_button(
            "database-bookmarks-delete",
            "database-bookmarks-delete".to_owned(),
            "Delete",
            false,
            has_selection,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx)));
        let close = dialog_button(
            "database-bookmarks-close",
            "database-bookmarks-close".to_owned(),
            "Close",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let buttons = DialogButtons::new()
            .primary(insert)
            .other(run)
            .other(edit)
            .other(delete)
            .other(close)
            .into_row();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(SPACE_M))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .flex_none()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(heading),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(ROW_DETAIL_WIDTH))
                            .truncate()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child(detail),
                    ),
            )
            .child(sql_box)
            .child(buttons)
    }

    /// The last failure, such as a name without SQL or a library that cannot be written.
    fn status_row(&self, theme: &Theme) -> Option<Div> {
        self.status.as_ref().map(|status| {
            div()
                .flex_none()
                .text_size(px(TEXT_SMALL))
                .text_color(theme.error)
                .child(status.clone())
        })
    }
}

#[cfg(all(test, windows))]
impl SavedQueriesModal {
    /// The names of the rows of the list, for the window tests.
    pub(crate) fn names_for_test(&self) -> Vec<String> {
        self.visible_queries()
            .iter()
            .map(|query| query.name.clone())
            .collect()
    }

    /// The name of the row the preview and the buttons use, for the window tests.
    pub(crate) fn selected_name_for_test(&self) -> Option<String> {
        self.selected_query().map(|query| query.name.clone())
    }

    /// The SQL the preview shows, for the window tests.
    pub(crate) fn preview_for_test(&self) -> Option<String> {
        self.selected_query().map(|query| query.sql.clone())
    }

    /// The folder the list keeps, for the window tests.
    pub(crate) fn folder_for_test(&self) -> Option<String> {
        self.folder.clone()
    }

    /// Whether the save form is open, for the window tests.
    pub(crate) fn form_open_for_test(&self) -> bool {
        self.form_open
    }

    /// The last failure on screen, for the window tests.
    pub(crate) fn status_for_test(&self) -> Option<String> {
        self.status.clone()
    }

    /// The text of the name field of the form, for the window tests.
    pub(crate) fn name_field_for_test(&self) -> String {
        self.name.text.clone()
    }

    /// The text of the folder field of the form, for the window tests.
    pub(crate) fn folder_field_for_test(&self) -> String {
        self.folder_field.text.clone()
    }
}

impl Render for SavedQueriesModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let shell = surface(&theme)
            .id("database-bookmarks")
            .debug_selector(|| "database-bookmarks".to_owned())
            .key_context("DatabaseBookmarks")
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
            .child(self.search_row(&theme, cx))
            .child(self.save_row(&theme, window, cx))
            .children(self.status_row(&theme))
            .child(self.split(&theme, window, cx));
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-bookmarks",
                title: "Saved Queries".into(),
                extra: None,
                place: place(window, WIDTH, HEIGHT),
                min: (MIN_WIDTH, MIN_HEIGHT),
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

/// Where the window stands on its first opening: in the middle of the window of the
/// application, with the size this kind of window usually takes.
fn place(window: &Window, width: f32, height: f32) -> DialogPlace {
    let viewport = window.viewport_size();
    let (view_width, view_height) = (f32::from(viewport.width), f32::from(viewport.height));
    let width = width.min(view_width - 2. * DIALOG_PADDING);
    let height = height.min(view_height - 2. * DIALOG_PADDING);
    DialogPlace {
        left: ((view_width - width) / 2.).max(0.),
        top: ((view_height - height) / 2.).max(0.),
        width,
        height: Some(height),
    }
}

/// A button of the folder filter of the search row.
fn folder_button(
    id: impl Into<ElementId>,
    selector: String,
    title: &str,
    active: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, selection) = (theme.pressed, theme.selection);
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex()
        .flex_none()
        .items_center()
        .h(px(CONTROL_HEIGHT))
        .px(px(SPACE_M))
        .rounded(px(CONTROL_RADIUS))
        .text_color(if active { theme.accent } else { theme.text })
        .when(active, move |this| this.bg(selection))
        .hover(move |style| style.bg(hover))
        .child(title.to_owned())
}
