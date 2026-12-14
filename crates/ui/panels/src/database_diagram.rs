//! The ER diagram tab: the cards of the tables of a schema or of one table with its
//! neighbours, the edges of their foreign keys, the zoom and the pan of the drawing, and
//! the Mermaid export on the clipboard.
//!
//! The model and its layout come from `database::build_er_diagram`; this view draws the
//! answer and keeps the zoom, the filter and the selection of the user.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use database::{ErColumn, ErDiagram, ErNode, Table, build_er_diagram, export_mermaid_er};
use ui_kit::gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, canvas, point};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::diagram_canvas::{self, MAX_ZOOM, MIN_ZOOM, ZOOM_STEP};

/// The height of the header of a card, as the layout of `database` counts it.
const HEADER_HEIGHT: f32 = 30.;
/// The height of one column of a card, as the layout of `database` counts it.
const COLUMN_ROW_HEIGHT: f32 = 20.;
/// The space inside a card around its rows, as the layout of `database` counts it.
const NODE_PADDING: f32 = 8.;
/// The width of the filter field.
const FILTER_WIDTH: f32 = 220.;
/// The height of the field of the filter.
const FIELD_HEIGHT: f32 = 26.;
/// The folder of the tab path of an ER diagram.
const TAB_FOLDER: &str = ".database";
/// The smallest size of a text of the card, so that a zoomed-out card keeps its rows.
const MIN_TEXT: f32 = 4.;

/// One edge of the drawing in window units.
struct PaintEdge {
    from: Point<f32>,
    to: Point<f32>,
    label: SharedString,
    font_size: f32,
    color: Hsla,
}

/// The ER diagram of a schema or a table in a tab of the workspace.
pub(crate) struct DatabaseDiagramView {
    focus: FocusHandle,
    title: String,
    diagram: ErDiagram,
    keys_only: bool,
    filter: TextField,
    filter_active: bool,
    zoom: f32,
    pan: Point<f32>,
    /// The box of the drawing area of the last frame, in window coordinates.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pan_from: Option<Point<Pixels>>,
    selected: Option<String>,
    note: Option<SharedString>,
}

impl DatabaseDiagramView {
    fn create(
        title: String,
        tables: Vec<Table>,
        focus: Option<Table>,
        neighbors_only: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let diagram = build_er_diagram(&tables, focus.as_ref(), neighbors_only);
        Self {
            focus: cx.focus_handle(),
            title,
            diagram,
            keys_only: false,
            filter: TextField::default(),
            filter_active: false,
            zoom: 1.,
            pan: point(0., 0.),
            bounds: Rc::new(Cell::new(None)),
            pan_from: None,
            selected: None,
            note: None,
        }
    }

    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Opens the diagram in a tab of `workspace`, or shows the tab of the same title.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_for_workspace(
        workspace: &Entity<Workspace>,
        title: String,
        tables: Vec<Table>,
        focus: Option<Table>,
        neighbors_only: bool,
        window: &mut Window,
        cx: &mut impl AppContext,
    ) {
        let path = tab_path(&title);
        let view = cx.new(|cx| Self::create(title.clone(), tables, focus, neighbors_only, cx));
        let focus_handle = view.read_with(cx, |view, _| view.focus());
        workspace.update(cx, |workspace, cx| {
            workspace.open_view_tab(
                path,
                title,
                "toolwindows/database",
                view.into(),
                focus_handle,
                window,
                cx,
            );
        });
    }

    /// The names of the tables of the diagram, for tests and scripts.
    #[cfg(all(test, windows))]
    pub(crate) fn node_names(&self) -> Vec<String> {
        self.diagram
            .nodes
            .iter()
            .map(|node| node.name.clone())
            .collect()
    }

    /// Whether the cards show the key columns only, for tests and scripts.
    #[cfg(all(test, windows))]
    pub(crate) fn is_keys_only(&self) -> bool {
        self.keys_only
    }

    /// The zoom of the drawing, for tests and scripts.
    #[cfg(all(test, windows))]
    pub(crate) fn zoom(&self) -> f32 {
        self.zoom
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if !self.filter_active {
            return;
        }
        if event.keystroke.key == "escape" {
            self.filter_active = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.filter.key_tool_field(event, false, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn zoom_at(&mut self, factor: f32, around: Point<Pixels>) {
        diagram_canvas::zoom_at(
            &mut self.zoom,
            &mut self.pan,
            factor,
            around,
            self.bounds.get(),
        );
    }

    fn fit(&mut self) {
        let (left, top, right, bottom) = self.content_bounds();
        diagram_canvas::fit(
            &mut self.zoom,
            &mut self.pan,
            self.bounds.get(),
            (left, top, right, bottom),
        );
    }

    /// The box of the visible cards in diagram units.
    fn content_bounds(&self) -> (f32, f32, f32, f32) {
        let mut left = f32::MAX;
        let mut top = f32::MAX;
        let mut right = f32::MIN;
        let mut bottom = f32::MIN;
        for node in self
            .diagram
            .nodes
            .iter()
            .filter(|node| self.is_visible(node))
        {
            left = left.min(node.x);
            top = top.min(node.y);
            right = right.max(node.x + node.width);
            bottom = bottom.max(node.y + self.node_height(node));
        }
        if right <= left || bottom <= top {
            return (0., 0., 0., 0.);
        }
        (left, top, right, bottom)
    }

    /// The columns a card shows: all of them, or the keys only.
    fn visible_columns<'a>(&self, node: &'a ErNode) -> Vec<&'a ErColumn> {
        node.columns
            .iter()
            .filter(|column| !self.keys_only || column.primary_key || column.foreign_key)
            .collect()
    }

    fn node_height(&self, node: &ErNode) -> f32 {
        HEADER_HEIGHT
            + NODE_PADDING * 2.
            + self.visible_columns(node).len() as f32 * COLUMN_ROW_HEIGHT
    }

    /// Whether the filter lets the card through. An empty filter shows every card.
    fn is_visible(&self, node: &ErNode) -> bool {
        let query = self.filter.text.trim().to_lowercase();
        query.is_empty() || node.name.to_lowercase().contains(&query)
    }

    /// Whether the card is a neighbour of the selected one on either end of an edge.
    fn is_neighbour(&self, id: &str) -> bool {
        let Some(selected) = self.selected.as_deref() else {
            return false;
        };
        self.diagram.edges.iter().any(|edge| {
            (edge.from_node == selected && edge.to_node == id)
                || (edge.to_node == selected && edge.from_node == id)
        })
    }

    fn node_of(&self, id: &str) -> Option<&ErNode> {
        self.diagram.nodes.iter().find(|node| node.id == id)
    }

    fn copy_mermaid(&mut self, cx: &mut Context<Self>) {
        let text = export_mermaid_er(&self.diagram);
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(text));
        self.note = Some("Mermaid copied to the clipboard".into());
        cx.notify();
    }

    fn drawing(&self, theme: &Theme, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let edges = self.edge_elements(theme);
        let nodes: Vec<AnyElement> = self
            .diagram
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| self.is_visible(node))
            .filter_map(|(index, node)| self.node_element(index, node, theme, cx))
            .collect();
        div()
            .id("database-diagram-canvas")
            .debug_selector(|| "database-diagram-canvas".to_owned())
            .absolute()
            .inset_0()
            .bg(theme.editor_bg)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.pan_from = Some(event.position);
                    this.filter_active = false;
                    this.selected = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.pan_from = Some(event.position);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(from) = this.pan_from else {
                    return;
                };
                if !matches!(
                    event.pressed_button,
                    Some(MouseButton::Left | MouseButton::Middle)
                ) {
                    return;
                }
                this.pan = point(
                    this.pan.x + f32::from(event.position.x - from.x),
                    this.pan.y + f32::from(event.position.y - from.y),
                );
                this.pan_from = Some(event.position);
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pan_from = None;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    this.pan_from = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pan_from = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    this.pan_from = None;
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let delta = match event.delta {
                    ScrollDelta::Pixels(delta) => point(f32::from(delta.x), f32::from(delta.y)),
                    ScrollDelta::Lines(delta) => {
                        point(delta.x * COLUMN_ROW_HEIGHT, delta.y * COLUMN_ROW_HEIGHT)
                    }
                };
                if event.modifiers.control {
                    let factor = if delta.y > 0. {
                        ZOOM_STEP
                    } else if delta.y < 0. {
                        1. / ZOOM_STEP
                    } else {
                        1.
                    };
                    this.zoom_at(factor, event.position);
                } else {
                    this.pan = point(this.pan.x + delta.x, this.pan.y + delta.y);
                }
                cx.notify();
            }))
            .child(
                canvas(
                    {
                        let bounds = self.bounds.clone();
                        move |area, _, _| bounds.set(Some(area))
                    },
                    {
                        let bounds = self.bounds.clone();
                        let edges = edges.clone();
                        move |area, _, window, cx| {
                            bounds.set(Some(area));
                            paint_edges(&edges, area, window, cx);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .children(nodes)
            .into_any_element()
    }

    fn node_element(
        &self,
        index: usize,
        node: &ErNode,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let zoom = self.zoom;
        let left = node.x * zoom + self.pan.x;
        let top = node.y * zoom + self.pan.y;
        let width = node.width * zoom;
        let height = self.node_height(node) * zoom;
        let selected = self.selected.as_deref() == Some(node.id.as_str());
        let neighbour = !selected && self.is_neighbour(&node.id);
        let border = if selected || neighbour {
            theme.accent
        } else {
            theme.border
        };
        let background = if neighbour {
            theme.hover
        } else {
            theme.island_bg
        };
        let title_size = (12. * zoom).max(MIN_TEXT);
        let row_size = (11. * zoom).max(MIN_TEXT);
        let mut card = div()
            .id(("database-diagram-node", index))
            .debug_selector({
                let name = node.name.clone();
                move || format!("database-diagram-node-{name}")
            })
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(CONTROL_RADIUS))
            .bg(background)
            .border_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(SPACE_XS * zoom))
                    .h(px(HEADER_HEIGHT * zoom))
                    .px(px(SPACE_S * zoom))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(title_size))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child(node.name.clone()),
                    )
                    .when(node.is_view, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .text_size(px(row_size))
                                .text_color(theme.text_muted)
                                .child("VIEW"),
                        )
                    })
                    .when(!node.schema.is_empty(), |this| {
                        this.child(
                            div()
                                .flex_none()
                                .text_size(px(row_size))
                                .text_color(theme.text_muted)
                                .child(node.schema.clone()),
                        )
                    }),
            );
        for (row_index, column) in self.visible_columns(node).into_iter().enumerate() {
            let name = column.name.clone();
            let mut row = div()
                .id(ElementId::NamedInteger(
                    node.id.clone().into(),
                    row_index as u64,
                ))
                .debug_selector({
                    let table = node.name.clone();
                    let column = column.name.clone();
                    move || format!("database-diagram-column-{table}-{column}")
                })
                .flex()
                .flex_none()
                .items_center()
                .gap(px(SPACE_XS * zoom))
                .h(px(COLUMN_ROW_HEIGHT * zoom))
                .px(px(SPACE_XS * zoom))
                .text_size(px(row_size))
                .text_color(theme.code);
            if column.primary_key {
                row = row.child(badge("PK", theme.accent, theme.selection, zoom));
            }
            if column.foreign_key {
                row = row.child(badge("FK", theme.text_secondary, theme.fold_bg, zoom));
            }
            row = row.child(div().flex_1().truncate().child(name)).child(
                div()
                    .flex_none()
                    .text_color(theme.text_muted)
                    .child(column.type_name.clone()),
            );
            card = card.child(row);
        }
        let down_id = node.id.clone();
        let click_id = node.id.clone();
        Some(
            card.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.selected = Some(down_id.clone());
                    this.pan_from = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(click_id.clone());
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element(),
        )
    }

    fn edge_elements(&self, theme: &Theme) -> Rc<Vec<PaintEdge>> {
        let mut edges = Vec::new();
        for edge in &self.diagram.edges {
            let (Some(from), Some(to)) =
                (self.node_of(&edge.from_node), self.node_of(&edge.to_node))
            else {
                continue;
            };
            if !self.is_visible(from) || !self.is_visible(to) {
                continue;
            }
            let Some((start, end)) = self.edge_route(from, to) else {
                continue;
            };
            let selected = self
                .selected
                .as_deref()
                .is_some_and(|id| edge.from_node == id || edge.to_node == id);
            let color = if selected {
                theme.accent
            } else {
                theme.text_muted
            };
            edges.push(PaintEdge {
                from: screen(start, self.zoom, self.pan),
                to: screen(end, self.zoom, self.pan),
                label: edge.name.replace(['\n', '\r'], " ").into(),
                font_size: (11. * self.zoom).max(MIN_TEXT),
                color,
            });
        }
        Rc::new(edges)
    }

    /// The two ends of an edge: the sides of the cards that face each other.
    fn edge_route(&self, from: &ErNode, to: &ErNode) -> Option<(Point<f32>, Point<f32>)> {
        let from_height = self.node_height(from);
        let to_height = self.node_height(to);
        let from_center = point(from.x + from.width / 2., from.y + from_height / 2.);
        let to_center = point(to.x + to.width / 2., to.y + to_height / 2.);
        let dx = to_center.x - from_center.x;
        let dy = to_center.y - from_center.y;
        if dx.abs() >= dy.abs() {
            if dx >= 0. {
                Some((
                    point(from.x + from.width, from_center.y),
                    point(to.x, to_center.y),
                ))
            } else {
                Some((
                    point(from.x, from_center.y),
                    point(to.x + to.width, to_center.y),
                ))
            }
        } else if dy >= 0. {
            Some((
                point(from_center.x, from.y + from_height),
                point(to_center.x, to.y),
            ))
        } else {
            Some((
                point(from_center.x, from.y),
                point(to_center.x, to.y + to_height),
            ))
        }
    }

    fn toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let toggle = |id: &'static str,
                      label: &'static str,
                      on: bool,
                      theme: &Theme,
                      cx: &mut Context<Self>,
                      run: fn(&mut Self, &mut Context<Self>)| {
            let theme = *theme;
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .cursor_pointer()
                .when(on, |this| this.bg(theme.selection))
                .when(!on, |this| this.text_color(theme.text_secondary))
                .tooltip(move |_, cx| tooltip(SharedString::from(label), None, cx))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| run(this, cx)))
        };
        let text_button = |id: &'static str,
                           label: &'static str,
                           hint: &'static str,
                           theme: &Theme,
                           cx: &mut Context<Self>,
                           run: fn(&mut Self, &mut Context<Self>)| {
            let theme = *theme;
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .flex()
                .items_center()
                .justify_center()
                .h(px(24.))
                .px(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .cursor_pointer()
                .text_color(theme.text_secondary)
                .hover(move |style| style.bg(theme.hover))
                .tooltip(move |_, cx| tooltip(SharedString::from(hint), None, cx))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| run(this, cx)))
        };
        let filter_empty = self.filter.text.is_empty();
        let zoom_text = format!("{}%", (self.zoom * 100.).round() as i32);
        let bar = div()
            .id("database-diagram-toolbar")
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(SPACE_XS))
            .px(px(SPACE_M))
            .py(px(SPACE_XS))
            .border_b_1()
            .border_color(theme.toolbar_border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .text_size(px(TEXT_SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(self.title.clone()),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .w(px(FILTER_WIDTH))
                    .h(px(FIELD_HEIGHT))
                    .px(px(SPACE_S))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(if self.filter_active {
                        theme.accent
                    } else {
                        theme.control_border
                    })
                    .debug_selector(|| "database-diagram-filter".to_owned())
                    .cursor_text()
                    .children(text_field_children_named(
                        FieldMouse::new(cx, |this| Some(&mut this.filter)),
                        "database-diagram-filter-field",
                        &self.filter,
                        theme.text,
                        theme.text,
                        theme.selection,
                        theme.caret,
                        TEXT_SMALL,
                        self.filter_active,
                    ))
                    .when(filter_empty, |this| {
                        this.child(
                            div()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
                                .child("Filter tables"),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.filter_active = true;
                            window.focus(&this.focus, cx);
                            cx.notify();
                        }),
                    ),
            )
            .child(toggle(
                "database-diagram-keys-only",
                if self.keys_only {
                    "Keys Only"
                } else {
                    "Show All Columns"
                },
                self.keys_only,
                theme,
                cx,
                |this, cx| {
                    this.keys_only = !this.keys_only;
                    cx.notify();
                },
            ))
            .child(text_button(
                "database-diagram-zoom-out",
                "-",
                "Zoom Out",
                theme,
                cx,
                |this, cx| {
                    this.zoom = (this.zoom / ZOOM_STEP).clamp(MIN_ZOOM, MAX_ZOOM);
                    cx.notify();
                },
            ))
            .child(
                div()
                    .id("database-diagram-zoom-reset")
                    .debug_selector(|| "database-diagram-zoom-reset".to_owned())
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(24.))
                    .px(px(SPACE_S))
                    .rounded(px(CONTROL_RADIUS))
                    .cursor_pointer()
                    .text_color(theme.text_secondary)
                    .hover(move |style| style.bg(theme.hover))
                    .tooltip(|_, cx| tooltip(SharedString::from("Reset Zoom"), None, cx))
                    .child(zoom_text)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.zoom = 1.;
                        cx.notify();
                    })),
            )
            .child(text_button(
                "database-diagram-zoom-in",
                "+",
                "Zoom In",
                theme,
                cx,
                |this, cx| {
                    this.zoom = (this.zoom * ZOOM_STEP).clamp(MIN_ZOOM, MAX_ZOOM);
                    cx.notify();
                },
            ))
            .child(text_button(
                "database-diagram-fit",
                "Fit",
                "Fit the Diagram",
                theme,
                cx,
                |this, cx| {
                    this.fit();
                    cx.notify();
                },
            ))
            .child(text_button(
                "database-diagram-copy-mermaid",
                "Copy Mermaid",
                "Copy Mermaid",
                theme,
                cx,
                |this, cx| this.copy_mermaid(cx),
            ));
        bar.into_any_element()
    }
}

impl Render for DatabaseDiagramView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let toolbar = self.toolbar(&theme, cx);
        let drawing = self.drawing(&theme, window, cx);
        let note = self.note.clone();
        div()
            .id("database-diagram-tab")
            .key_context("DatabaseDiagramTab")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.editor_bg)
            .on_key_down(cx.listener(|this, event, _, cx| this.key(event, cx)))
            .child(toolbar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(drawing),
            )
            .when_some(note, |this, note| {
                this.child(
                    div()
                        .px(px(SPACE_M))
                        .py(px(SPACE_XS))
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_secondary)
                        .child(note),
                )
            })
    }
}

impl Focusable for DatabaseDiagramView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The path of the tab of a diagram: the title with the characters a file name does not
/// take replaced by underscores, so that two schemas open two tabs.
fn tab_path(title: &str) -> PathBuf {
    let name: String = title
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    let name = if name.is_empty() {
        "diagram".to_owned()
    } else {
        name
    };
    PathBuf::from(TAB_FOLDER).join(format!("{name}.diagram"))
}

/// A small key badge of a column row.
fn badge(label: &'static str, color: Hsla, background: Hsla, zoom: f32) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(SPACE_XS * zoom))
        .rounded(px(CONTROL_RADIUS * zoom))
        .bg(background)
        .text_size(px((9. * zoom).max(MIN_TEXT)))
        .text_color(color)
        .child(label)
}

/// Where a point of the diagram lands in the window.
fn screen(at: Point<f32>, zoom: f32, pan: Point<f32>) -> Point<f32> {
    point(at.x * zoom + pan.x, at.y * zoom + pan.y)
}

/// Paints the edges of the visible part of the drawing, each with a head at its target and
/// the name of its key in the middle.
fn paint_edges(
    edges: &Rc<Vec<PaintEdge>>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    for edge in edges.iter() {
        let left = edge.from.x.min(edge.to.x);
        let right = edge.from.x.max(edge.to.x);
        let top = edge.from.y.min(edge.to.y);
        let bottom = edge.from.y.max(edge.to.y);
        if right < 0. || bottom < 0. || left > width || top > height {
            continue;
        }
        let from = point(
            bounds.left() + px(edge.from.x),
            bounds.top() + px(edge.from.y),
        );
        let to = point(bounds.left() + px(edge.to.x), bounds.top() + px(edge.to.y));
        let dx = f32::from(to.x - from.x);
        let dy = f32::from(to.y - from.y);
        let length = (dx * dx + dy * dy).sqrt();
        if length < 1. {
            continue;
        }
        let mut path = PathBuilder::stroke(px(1.2));
        path.move_to(from);
        path.line_to(to);
        if let Ok(path) = path.build() {
            window.paint_path(path, edge.color);
        }
        let (ux, uy) = (dx / length, dy / length);
        let base = point(to.x - px(ux * 9.), to.y - px(uy * 9.));
        let (nx, ny) = (-uy * 5., ux * 5.);
        let mut head = PathBuilder::fill();
        head.move_to(to);
        head.line_to(point(base.x + px(nx), base.y + px(ny)));
        head.line_to(point(base.x - px(nx), base.y - px(ny)));
        head.line_to(to);
        if let Ok(path) = head.build() {
            window.paint_path(path, edge.color);
        }
        if !edge.label.is_empty() {
            let style = window.text_style();
            let run = style.to_run(edge.label.len());
            let line = window.text_system().shape_line(
                edge.label.clone(),
                px(edge.font_size),
                &[run],
                None,
            );
            let middle = point(
                bounds.left() + px((edge.from.x + edge.to.x) / 2. + 4.),
                bounds.top() + px((edge.from.y + edge.to.y) / 2. - edge.font_size - 2.),
            );
            line.paint(
                middle,
                px(edge.font_size + 2.),
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
        }
    }
}
