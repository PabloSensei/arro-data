//! The Quick Documentation window: the structure of a table, its columns, indexes and
//! foreign keys, and the DDL the product writes for them, as `Ctrl+Q` shows it.
//!
//! The window is a value over the documentation the backend builds: nothing reaches the
//! database from here. The Structure tab lists what the driver answered, and the DDL
//! Preview tab shows the same object as the statements of its product.

use database::{QuickDoc, QuickDocTarget, build_quick_doc};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

/// The width of the window.
const WIDTH: f32 = 760.;
/// The height of the area of a tab.
const CONTENT_HEIGHT: f32 = 320.;
/// The height of a badge.
const BADGE_HEIGHT: f32 = 16.;

/// The tabs of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Structure,
    Ddl,
}

impl Tab {
    const ALL: [Tab; 2] = [Tab::Structure, Tab::Ddl];

    fn title(self) -> &'static str {
        match self {
            Self::Structure => "Structure",
            Self::Ddl => "DDL Preview",
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::Structure => "database-quick-doc-tab-structure",
            Self::Ddl => "database-quick-doc-tab-ddl",
        }
    }
}

/// The window over the window: the object it documents and the tab on screen.
pub(crate) struct QuickDocModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the window opened.
    return_focus: Option<FocusHandle>,
    doc: QuickDoc,
    tab: Tab,
    /// Whether the DDL went to the clipboard, so the window can say so.
    copied: bool,
    structure_scroll: ScrollHandle,
    ddl_scroll: ScrollHandle,
}

impl QuickDocModal {
    /// Opens the documentation of `target` over the window.
    pub(crate) fn show(
        target: QuickDocTarget,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let doc = build_quick_doc(&target);
        let view = cx.new(|cx| Self {
            workspace: weak,
            focus: cx.focus_handle(),
            return_focus,
            doc,
            tab: Tab::Structure,
            copied: false,
            structure_scroll: ScrollHandle::new(),
            ddl_scroll: ScrollHandle::new(),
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

    /// Puts the DDL on the clipboard.
    fn copy_ddl(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.doc.ddl.clone()));
        self.copied = true;
        cx.notify();
    }

    fn switch_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close(window, cx);
        }
    }

    fn tab_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .children(Tab::ALL.map(|tab| {
                let selected = self.tab == tab;
                div()
                    .id(("database-quick-doc-tab", tab as usize))
                    .debug_selector(move || tab.selector().to_owned())
                    .flex()
                    .items_center()
                    .h(px(CONTROL_HEIGHT))
                    .px(px(SPACE_M))
                    .rounded(px(CONTROL_RADIUS))
                    .cursor_pointer()
                    .text_color(if selected {
                        theme.over_accent
                    } else {
                        theme.text
                    })
                    .when(selected, |this| this.bg(theme.accent))
                    .when(!selected, |this| {
                        this.hover(move |style| style.bg(theme.hover))
                    })
                    .child(tab.title())
                    .on_click(cx.listener(move |this, _, _, cx| this.switch_tab(tab, cx)))
            }))
    }

    fn header(&self, theme: &Theme) -> Div {
        let kind = self.doc.kind.label().to_owned();
        div()
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .child(
                        div()
                            .id("database-quick-doc-kind")
                            .debug_selector(|| "database-quick-doc-kind".to_owned())
                            .flex()
                            .items_center()
                            .h(px(BADGE_HEIGHT))
                            .px(px(SPACE_S))
                            .rounded(px(CONTROL_RADIUS))
                            .bg(theme.accent)
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.over_accent)
                            .child(kind),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .truncate()
                            .text_size(px(TEXT_TITLE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(self.doc.title.clone()),
                    ),
            )
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(self.doc.subtitle.clone()),
            )
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_secondary)
                    .child(self.doc.summary.line()),
            )
    }

    fn structure_tab(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let content = div()
            .id("database-quick-doc-structure")
            .flex()
            .flex_col()
            .gap(px(SPACE_M))
            .p(px(SPACE_M))
            .track_scroll(&self.structure_scroll)
            .child(self.columns_section(theme))
            .child(self.indexes_section(theme))
            .child(self.foreign_keys_section(theme));
        #[cfg(test)]
        let content = content.child(bounds_probe(
            "database-quick-doc-structure-text",
            Some(structure_text(&self.doc).replace('\n', "  ").into()),
        ));
        let area = scrollable(
            "database-quick-doc-structure-scroll",
            &self.structure_scroll,
            content.overflow_y_scroll(),
            theme,
            window,
            cx,
        );
        div()
            .h(px(CONTENT_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .bg(theme.popup_bg)
            .child(area)
    }

    fn columns_section(&self, theme: &Theme) -> Stateful<Div> {
        let rows = self
            .doc
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let mut badges = Vec::new();
                if column.primary_key {
                    badges.push(badge(
                        "PK".to_owned(),
                        format!("database-quick-doc-column-{index}-pk"),
                        true,
                        theme,
                    ));
                }
                if !column.nullable {
                    badges.push(badge(
                        "NOT NULL".to_owned(),
                        format!("database-quick-doc-column-{index}-not-null"),
                        false,
                        theme,
                    ));
                }
                if let Some(reference) = &column.reference {
                    badges.push(badge(
                        format!("FK {reference}"),
                        format!("database-quick-doc-column-{index}-fk"),
                        false,
                        theme,
                    ));
                }
                div()
                    .id(("database-quick-doc-column", index))
                    .debug_selector(move || format!("database-quick-doc-column-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .h(px(CONTROL_HEIGHT))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .truncate()
                            .text_color(theme.text)
                            .child(column.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(MONO_FONT)
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child(column.type_name.clone()),
                    )
                    .children(badges)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        section(
            "database-quick-doc-columns",
            "Columns",
            rows,
            !self.doc.columns.is_empty(),
            "No columns.",
            theme,
        )
    }

    fn indexes_section(&self, theme: &Theme) -> Stateful<Div> {
        let rows = self
            .doc
            .indexes
            .iter()
            .enumerate()
            .map(|(index, key)| {
                let mut badges = Vec::new();
                if key.unique {
                    badges.push(badge(
                        "UNIQUE".to_owned(),
                        format!("database-quick-doc-index-{index}-unique"),
                        true,
                        theme,
                    ));
                }
                div()
                    .id(("database-quick-doc-index", index))
                    .debug_selector(move || format!("database-quick-doc-index-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .h(px(CONTROL_HEIGHT))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .truncate()
                            .text_color(theme.text)
                            .child(key.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(MONO_FONT)
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child(format!("({})", key.columns_line())),
                    )
                    .children(badges)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        section(
            "database-quick-doc-indexes",
            "Indexes",
            rows,
            !self.doc.indexes.is_empty(),
            "No indexes.",
            theme,
        )
    }

    fn foreign_keys_section(&self, theme: &Theme) -> Stateful<Div> {
        let rows = self
            .doc
            .foreign_keys
            .iter()
            .enumerate()
            .map(|(index, key)| {
                div()
                    .id(("database-quick-doc-foreign-key", index))
                    .debug_selector(move || format!("database-quick-doc-foreign-key-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .h(px(CONTROL_HEIGHT))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_none()
                            .truncate()
                            .text_color(theme.text)
                            .child(key.name.clone()),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .truncate()
                            .font_family(MONO_FONT)
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child(key.line()),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        section(
            "database-quick-doc-foreign-keys",
            "Foreign Keys",
            rows,
            !self.doc.foreign_keys.is_empty(),
            "No foreign keys.",
            theme,
        )
    }

    fn ddl_tab(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let content = div()
            .id("database-quick-doc-ddl-lines")
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .p(px(SPACE_M))
            .track_scroll(&self.ddl_scroll)
            .font_family(MONO_FONT)
            .text_size(px(CODE_SIZE))
            .text_color(theme.code)
            .child(self.doc.ddl.clone());
        #[cfg(test)]
        let content = content.child(bounds_probe(
            "database-quick-doc-ddl-text",
            Some(self.doc.ddl.replace('\n', "  ").into()),
        ));
        let area = scrollable(
            "database-quick-doc-ddl-scroll",
            &self.ddl_scroll,
            content.overflow_y_scroll(),
            theme,
            window,
            cx,
        );
        div()
            .id("database-quick-doc-ddl")
            .debug_selector(|| "database-quick-doc-ddl".to_owned())
            .h(px(CONTENT_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .bg(theme.popup_bg)
            .child(area)
    }

    fn buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let copy = dialog_button(
            "database-quick-doc-copy",
            "database-quick-doc-copy".to_owned(),
            "Copy DDL",
            true,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.copy_ddl(cx)));
        let close = dialog_button(
            "database-quick-doc-close-button",
            "database-quick-doc-close".to_owned(),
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

impl Render for QuickDocModal {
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
        let tabs = self.tab_row(&theme, cx);
        let content = match self.tab {
            Tab::Structure => self.structure_tab(&theme, window, cx).into_any_element(),
            Tab::Ddl => self.ddl_tab(&theme, window, cx).into_any_element(),
        };
        let buttons = self.buttons(&theme, cx);

        let shell = surface(&theme)
            .id("database-quick-doc")
            .debug_selector(|| "database-quick-doc".to_owned())
            .key_context("DatabaseQuickDoc")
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
            .child(tabs)
            .child(content)
            .child(buttons);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        let frame = dialog_window(
            DialogSpec {
                key: "database-quick-doc",
                title: format!("{} {}", self.doc.kind.label(), self.doc.title).into(),
                extra: None,
                place,
                min: (640., 420.),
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
impl QuickDocModal {
    /// The documentation the window shows, for the window tests.
    pub(crate) fn doc_for_test(&self) -> &QuickDoc {
        &self.doc
    }
}

/// One section of the Structure tab: its title and its rows, or the line that says there
/// are none.
fn section(
    selector: &'static str,
    title: &'static str,
    rows: Vec<AnyElement>,
    has_rows: bool,
    empty: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id((selector, 0usize))
        .debug_selector(move || selector.to_owned())
        .flex()
        .flex_col()
        .gap(px(SPACE_XS))
        .child(
            div()
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_muted)
                .child(title),
        )
        .when(!has_rows, |this| {
            this.child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(empty),
            )
        })
        .children(rows)
}

/// A short label of a fact about a row: `PK`, `NOT NULL`, `UNIQUE`, or the target of a key.
fn badge(text: String, selector: String, accent: bool, theme: &Theme) -> AnyElement {
    div()
        .debug_selector(move || selector)
        .flex()
        .items_center()
        .h(px(BADGE_HEIGHT))
        .px(px(SPACE_S))
        .rounded(px(CONTROL_RADIUS))
        .when(accent, |this| {
            this.bg(theme.accent).text_color(theme.over_accent)
        })
        .when(!accent, |this| {
            this.bg(theme.selection).text_color(theme.text_secondary)
        })
        .text_size(px(TEXT_SMALL))
        .child(text)
        .into_any_element()
}

/// The text the Structure tab draws, for the window tests.
#[cfg(test)]
fn structure_text(doc: &QuickDoc) -> String {
    let mut lines = vec![doc.summary.line()];
    for column in &doc.columns {
        let mut line = format!("{} {}", column.name, column.type_name);
        if column.primary_key {
            line.push_str(" PK");
        }
        if !column.nullable {
            line.push_str(" NOT NULL");
        }
        if let Some(reference) = &column.reference {
            line.push_str(&format!(" FK {reference}"));
        }
        lines.push(line);
    }
    for index in &doc.indexes {
        let unique = if index.unique { "UNIQUE " } else { "" };
        lines.push(format!("{} {unique}({})", index.name, index.columns_line()));
    }
    for key in &doc.foreign_keys {
        lines.push(format!("{} {}", key.name, key.line()));
    }
    lines.join("\n")
}
