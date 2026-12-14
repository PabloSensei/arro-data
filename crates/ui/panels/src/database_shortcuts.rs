//! The Keyboard Shortcuts window of the Database tool: the keys of the tree, the SQL
//! console and the data grid in one scrollable list, written for the platform of the
//! window.
//!
//! The window reaches no database and binds no key of its own: every row names an action
//! that the Database tool already handles with the key the keymap gives it.

use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_chooser::place;

/// The width of the window.
const WIDTH: f32 = 560.;
/// The height of the list of the keys.
const LIST_HEIGHT: f32 = 420.;
/// The height of a row of the list.
const ROW_HEIGHT: f32 = 28.;
/// The width of the column of the keys.
const KEYS_WIDTH: f32 = 180.;

/// One row of the list: the action and the keys it takes on the platform of the window.
struct ShortcutRow {
    /// The name of the action and the suffix of its selector.
    id: &'static str,
    action: &'static str,
    keys: String,
}

/// A group of rows under its title.
struct ShortcutGroup {
    title: &'static str,
    rows: Vec<ShortcutRow>,
}

/// The keys of one binding on the platform of this process: `windows` on Windows and
/// Linux, `mac` on macOS, written as the menus and the tooltips of the product write them.
fn label(windows: &str, mac: &str) -> String {
    let platform = keymap::platform();
    let keys = if platform.uses_command() {
        mac
    } else {
        windows
    };
    keymap::shortcut_label(keys, platform)
}

fn row(id: &'static str, action: &'static str, keys: String) -> ShortcutRow {
    ShortcutRow { id, action, keys }
}

/// The pairs the window lists, in the order of the groups.
fn groups() -> Vec<ShortcutGroup> {
    vec![
        ShortcutGroup {
            title: "Database",
            rows: vec![
                row(
                    "open-selection",
                    "Open Selection",
                    format!("{} / Double-click", label("enter", "enter")),
                ),
                row(
                    "open-console",
                    "Open Console",
                    label("ctrl-shift-f10", "shift-cmd-f10"),
                ),
                row("refresh-schema", "Refresh Schema", label("f5", "f5")),
                row(
                    "new-source",
                    "New Data Source",
                    label("alt-insert", "ctrl-alt-n"),
                ),
                row("rename", "Rename", label("shift-f6", "shift-f6")),
                row("delete", "Delete", label("delete", "delete")),
                row("quick-doc", "Quick Documentation", label("ctrl-q", "f1")),
                row(
                    "query-history",
                    "Query History",
                    label("ctrl-alt-h", "cmd-alt-h"),
                ),
                row("filter", "Filter Tree or Result", label("ctrl-f", "cmd-f")),
                row("go-to-object", "Go to Object", "—".to_owned()),
            ],
        },
        ShortcutGroup {
            title: "SQL Console",
            rows: vec![
                row("execute", "Execute", label("ctrl-enter", "cmd-enter")),
                row("stop", "Stop", label("ctrl-f2", "cmd-f2")),
                row("format-sql", "Format SQL", label("ctrl-alt-l", "alt-cmd-l")),
                row(
                    "explain-plan",
                    "Explain Plan",
                    label("alt-shift-e", "alt-shift-e"),
                ),
            ],
        },
        ShortcutGroup {
            title: "Data Grid",
            rows: vec![
                row("edit-cell", "Edit Cell", label("enter", "enter")),
                row("submit", "Submit Changes", label("ctrl-enter", "cmd-enter")),
                row("add-row", "Add Row", label("alt-insert", "alt-insert")),
                row("clone-row", "Clone Row", label("ctrl-d", "cmd-d")),
                row(
                    "delete-row",
                    "Delete Row",
                    label("ctrl-delete", "cmd-delete"),
                ),
                row("set-null", "Set NULL", label("ctrl-alt-n", "cmd-alt-n")),
                row("refresh-data", "Refresh Data", label("f5", "f5")),
                row("copy", "Copy", label("ctrl-c", "cmd-c")),
            ],
        },
        ShortcutGroup {
            title: "Window",
            rows: vec![row("close", "Close Dialog", label("escape", "escape"))],
        },
    ]
}

/// The Keyboard Shortcuts window.
pub(crate) struct ShortcutsModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    groups: Vec<ShortcutGroup>,
    scroll: ScrollHandle,
}

impl ShortcutsModal {
    /// Opens the window over the workspace.
    pub(crate) fn show(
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
            groups: groups(),
            scroll: ScrollHandle::new(),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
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
            self.close(window, cx);
            cx.stop_propagation();
        }
    }

    fn list(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (group_index, group) in self.groups.iter().enumerate() {
            rows.push(
                div()
                    .id(("database-shortcuts-group", group_index))
                    .debug_selector(move || format!("database-shortcuts-group-{group_index}"))
                    .pt(px(SPACE_S))
                    .pb(px(SPACE_XS))
                    .px(px(SPACE_S))
                    .text_size(px(TEXT_SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child(group.title)
                    .into_any_element(),
            );
            for row in &group.rows {
                let selector = format!("database-shortcuts-row-{}", row.id);
                let id: SharedString = selector.clone().into();
                rows.push(
                    div()
                        .id(id)
                        .debug_selector(move || selector.clone())
                        .flex()
                        .items_center()
                        .gap(px(SPACE_M))
                        .h(px(ROW_HEIGHT))
                        .px(px(SPACE_S))
                        .rounded(px(CONTROL_RADIUS))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text)
                                .child(row.action),
                        )
                        .child(
                            div()
                                .flex_none()
                                .min_w(px(KEYS_WIDTH))
                                .flex()
                                .justify_end()
                                .font_family(MONO_FONT)
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_secondary)
                                .child(row.keys.clone()),
                        )
                        .into_any_element(),
                );
            }
        }
        scrollable(
            "database-shortcuts-list",
            &self.scroll,
            div()
                .id("database-shortcuts-rows")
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

impl Render for ShortcutsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let shell = surface(&theme)
            .id("database-shortcuts")
            .debug_selector(|| "database-shortcuts".to_owned())
            .key_context("DatabaseShortcuts")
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
                        "Keys of the Database tool, the SQL console and the data grid on this platform.",
                    ),
            )
            .child(self.list(&theme, window, cx));
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-shortcuts",
                title: "Keyboard Shortcuts".into(),
                extra: None,
                place: place(window, WIDTH, 520.),
                min: (420., 320.),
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
impl ShortcutsModal {
    /// Every action and its keys in the order the window lists them, for the window tests.
    pub(crate) fn rows_for_test(&self) -> Vec<(String, String)> {
        self.groups
            .iter()
            .flat_map(|group| {
                group
                    .rows
                    .iter()
                    .map(|row| (row.action.to_owned(), row.keys.clone()))
            })
            .collect()
    }
}
