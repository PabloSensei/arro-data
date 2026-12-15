//! The SQL Consoles tool window: the open console tabs of the window, whatever source they
//! belong to, with the active one marked. A click switches the window to that console.

use std::collections::HashSet;
use std::path::PathBuf;

use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::{DATABASE_CONSOLES_TOOL, Workspace};

use crate::database_panel::DatabasePanel;

const GROUP: &str = "database-consoles-panel";

/// The SQL Consoles panel of the window, for scripts and tests.
pub struct ActiveDatabaseConsoles(#[allow(dead_code)] pub Entity<DatabaseConsolesPanel>);

impl Global for ActiveDatabaseConsoles {}

/// One row of the list: a console file that is open in a tab of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConsoleEntry {
    pub path: PathBuf,
    pub title: String,
    pub active: bool,
}

/// The selector of a row: the first rows keep static names so window tests can click them.
fn row_selector(index: usize) -> String {
    match index {
        0 => "database-consoles-row-0".to_owned(),
        1 => "database-consoles-row-1".to_owned(),
        2 => "database-consoles-row-2".to_owned(),
        3 => "database-consoles-row-3".to_owned(),
        4 => "database-consoles-row-4".to_owned(),
        5 => "database-consoles-row-5".to_owned(),
        _ => format!("database-consoles-row-{index}"),
    }
}

pub struct DatabaseConsolesPanel {
    workspace: WeakEntity<Workspace>,
    database: Entity<DatabasePanel>,
    state_dir: PathBuf,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _workspace: Option<Subscription>,
    _database: Subscription,
}

impl DatabaseConsolesPanel {
    pub(crate) fn create(
        workspace: WeakEntity<Workspace>,
        database: Entity<DatabasePanel>,
        state_dir: PathBuf,
        cx: &mut App,
    ) -> Entity<Self> {
        let observed_workspace = workspace.clone();
        let observed_database = database.clone();
        cx.new(|cx| {
            let workspace_subscription = observed_workspace
                .upgrade()
                .map(|workspace| cx.observe(&workspace, |_, _, cx| cx.notify()));
            let database_subscription = cx.observe(&observed_database, |_, _, cx| cx.notify());
            Self {
                workspace,
                database,
                state_dir,
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                _workspace: workspace_subscription,
                _database: database_subscription,
            }
        })
    }

    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The open tabs that are SQL consoles, in tab order, with the active one marked.
    pub(crate) fn entries(&self, cx: &App) -> Vec<ConsoleEntry> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let database = self.database.read(cx);
        let active = workspace.active_path();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for path in workspace.open_tabs().into_iter().flatten() {
            let Some(source) = database::source_of_console(&self.state_dir, &path) else {
                continue;
            };
            if !seen.insert(::platform::path_key(&path)) {
                continue;
            }
            let source_name = database.source_title(&source);
            let title = database::console_display_title(&source_name, &path);
            let active = active.as_deref() == Some(path.as_path());
            entries.push(ConsoleEntry {
                path,
                title,
                active,
            });
        }
        entries
    }

    /// The rows as tests check them: the title of each console and whether it is active.
    #[cfg(test)]
    pub(crate) fn rows_for_test(&self, cx: &App) -> Vec<(String, bool)> {
        self.entries(cx)
            .into_iter()
            .map(|entry| (entry.title, entry.active))
            .collect()
    }

    /// The title of the active console, as tests check the selection after a click.
    #[cfg(test)]
    pub(crate) fn active_for_test(&self, cx: &App) -> Option<String> {
        self.entries(cx)
            .into_iter()
            .find(|entry| entry.active)
            .map(|entry| entry.title)
    }

    fn open_entry(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.open_file(path, window, cx);
        });
        cx.notify();
    }
}

impl Render for DatabaseConsolesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let entries = self.entries(cx);
        let count = entries.len();
        let workspace = self.workspace.clone();
        let hide = {
            let workspace = workspace.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.toggle_tool(DATABASE_CONSOLES_TOOL, window, cx)
                    })
                    .ok();
            }
        };
        let options =
            crate::tool_menu::options_menu(workspace, DATABASE_CONSOLES_TOOL, |_| Vec::new());
        let header = tool_header(
            div()
                .flex()
                .items_center()
                .gap(px(SPACE_S))
                .child(icon("general/logs", &theme))
                .child(div().font_weight(FontWeight::MEDIUM).child("SQL Consoles"))
                .child(
                    div()
                        .text_color(theme.text_secondary)
                        .text_size(px(TEXT_SMALL))
                        .child(format!("{count}")),
                ),
            div(),
            GROUP,
            "database-consoles",
            options,
            hide,
            &theme,
        )
        .debug_selector(|| "database-consoles-header".to_owned());
        let body: AnyElement = if entries.is_empty() {
            div()
                .id("database-consoles-empty")
                .debug_selector(|| "database-consoles-empty".to_owned())
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(SPACE_S))
                .px(px(SPACE_L))
                .text_color(theme.text_secondary)
                .child("No open consoles")
                .child(
                    div()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child("Open a console from the Database tool."),
                )
                .into_any_element()
        } else {
            let rows = entries.into_iter().enumerate().map(|(index, entry)| {
                let active = entry.active;
                let hover = if active {
                    theme.selection_hover
                } else {
                    theme.hover
                };
                let path = entry.path;
                div()
                    .id(("database-consoles-row", index))
                    .debug_selector(move || row_selector(index))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .flex_none()
                    .h(px(ROW_HEIGHT))
                    .px(px(ROW_PADDING_X))
                    .rounded(px(ROW_RADIUS))
                    .cursor_pointer()
                    .text_color(if active { theme.accent } else { theme.text })
                    .when(active, move |this| this.bg(theme.selection))
                    .hover(move |style| style.bg(hover))
                    .child(icon_sized("general/logs", TEXT_SMALL, &theme))
                    .child(div().min_w_0().truncate().child(entry.title))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_entry(path.clone(), window, cx)
                    }))
                    .into_any_element()
            });
            scrollable(
                "database-consoles-list",
                &self.scroll,
                div()
                    .id("database-consoles-list")
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_XS))
                    .py(px(SPACE_S))
                    .px(px(SPACE_S))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
                &theme,
                window,
                cx,
            )
            .flex_1()
            .min_h_0()
            .into_any_element()
        };
        island(&theme)
            .id("database-consoles-panel")
            .debug_selector(|| "database-consoles-panel".to_owned())
            .key_context("SQLConsolesPanel ToolWindow")
            .track_focus(&self.focus)
            .group(GROUP)
            .flex()
            .flex_col()
            .h_full()
            .child(header)
            .child(body)
    }
}
