//! The SQL Consoles tool window: every console file of every source, open or closed, with
//! the active tab marked. A click switches the window to that console or opens its tab.
//! The toolbar creates a console and opens the DataGrip import window.

use std::collections::HashSet;
use std::path::PathBuf;

use database::SourceId;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::{DATABASE_CONSOLES_TOOL, Workspace};

use crate::database_panel::DatabasePanel;
use crate::database_panel::small_button;

const GROUP: &str = "database-consoles-panel";

/// The SQL Consoles panel of the window, for scripts and tests.
pub struct ActiveDatabaseConsoles(#[allow(dead_code)] pub Entity<DatabaseConsolesPanel>);

impl Global for ActiveDatabaseConsoles {}

/// One row of the list: a console file of a source, open in a tab of the window or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConsoleEntry {
    pub source: SourceId,
    pub path: PathBuf,
    pub title: String,
    pub open: bool,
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

    /// Every console file of every source, with the open ones and the active tab marked.
    pub(crate) fn entries(&self, cx: &App) -> Vec<ConsoleEntry> {
        let database = self.database.read(cx);
        let consoles = database::list_all_consoles(&self.state_dir, &database.sources());
        let (open_tabs, active_path) = match self.workspace.upgrade() {
            Some(workspace) => {
                let workspace = workspace.read(cx);
                let open = workspace
                    .open_tabs()
                    .into_iter()
                    .flatten()
                    .map(|path| ::platform::path_key(&path))
                    .collect::<HashSet<_>>();
                (open, workspace.active_path())
            }
            None => (HashSet::new(), None),
        };
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for console in consoles {
            if !seen.insert(::platform::path_key(&console.path)) {
                continue;
            }
            let source_name = database.source_title(&console.source);
            let title = database::console_display_title(&source_name, &console.path);
            let open = open_tabs.contains(&::platform::path_key(&console.path));
            let active = open && active_path.as_deref() == Some(console.path.as_path());
            entries.push(ConsoleEntry {
                source: console.source,
                path: console.path,
                title,
                open,
                active,
            });
        }
        entries
    }

    /// The rows as tests check them: the title of each console, whether it is open and
    /// whether it is the active tab.
    #[cfg(test)]
    pub(crate) fn rows_for_test(&self, cx: &App) -> Vec<(String, bool, bool)> {
        self.entries(cx)
            .into_iter()
            .map(|entry| (entry.title, entry.open, entry.active))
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

    fn open_entry(
        &mut self,
        source: SourceId,
        path: PathBuf,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if open {
            let _ = self.workspace.update(cx, |workspace, cx| {
                workspace.open_file(path, window, cx);
            });
        } else {
            self.database.update(cx, |panel, cx| {
                panel.open_console_from_list(source, path, window, cx)
            });
        }
        cx.notify();
    }

    fn new_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.database
            .update(cx, |panel, cx| panel.new_console_from_list(window, cx));
        cx.notify();
    }

    fn import_datagrip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.database
            .update(cx, |panel, cx| panel.show_datagrip_import(window, cx));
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
        let new_console = small_button("database-consoles-new", "+ New Console", &theme)
            .debug_selector(|| "database-consoles-new".to_owned())
            .tooltip(|_, cx| tooltip("New Console", None, cx))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_console(window, cx)));
        let import = small_button("database-consoles-import", "Import DataGrip…", &theme)
            .debug_selector(|| "database-consoles-import".to_owned())
            .tooltip(|_, cx| tooltip("Import DataGrip Consoles", None, cx))
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.import_datagrip(window, cx)),
            );
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .flex_none()
            .px(px(SPACE_S))
            .pb(px(SPACE_S))
            .text_size(px(UI_SIZE))
            .child(new_console)
            .child(import);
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
                .child("No consoles")
                .child(
                    div()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child("Create a console with + New Console or from the Database tool."),
                )
                .into_any_element()
        } else {
            let rows = entries.into_iter().enumerate().map(|(index, entry)| {
                let active = entry.active;
                let open = entry.open;
                let hover = if active {
                    theme.selection_hover
                } else {
                    theme.hover
                };
                let text_color = if active {
                    theme.accent
                } else if open {
                    theme.text
                } else {
                    theme.text_secondary
                };
                let source = entry.source;
                let path = entry.path;
                let icon = if open {
                    "general/logs"
                } else {
                    "general/openInToolWindow"
                };
                let row = div()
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
                    .text_color(text_color)
                    .when(active, move |this| {
                        this.bg(theme.selection)
                            .border_l_1()
                            .border_color(theme.accent)
                    })
                    .hover(move |style| style.bg(hover))
                    .child(icon_sized(icon, TEXT_SMALL, &theme))
                    .child(div().min_w_0().truncate().child(entry.title))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_entry(source.clone(), path.clone(), open, window, cx)
                    }));
                let row = if open && !active {
                    row.child(div().flex_1().flex().justify_end().child(icon_sized(
                        "general/check",
                        TEXT_SMALL,
                        &theme,
                    )))
                } else {
                    row
                };
                row.into_any_element()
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
            .child(toolbar)
            .child(body)
    }
}
