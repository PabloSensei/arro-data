//! The Modify Table dialog: the columns, keys, foreign keys and indexes of a table as
//! DataGrip edits them, with every statement the edit would run in a preview, and the
//! statements run as one script when the user presses Execute.
//!
//! The dialog is a value over the draft of the table: a field writes into the draft, and
//! [`database::diff_table_ddl`] answers what the draft would do. Nothing reaches the
//! database until Execute: the preview is the same function the run uses.

use database::{
    ColumnDraft, Dialect, ForeignKeyDraft, IndexDraft, ReferentialAction, SourceId, Table,
    TableDraft, create_table_ddl, diff_table_ddl,
};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_panel::ActiveDatabase;

/// The width of the dialog.
const WIDTH: f32 = 900.;
/// The column of the labels of the form.
const LABEL_WIDTH: f32 = 110.;
/// The width of the list of the rows of a tab.
const LIST_WIDTH: f32 = 280.;
/// The height of the list of the rows of a tab.
const LIST_HEIGHT: f32 = 220.;
/// The height of the editor beside the list, which holds the list and the form.
const TAB_HEIGHT: f32 = LIST_HEIGHT + CONTROL_HEIGHT + SPACE_S;
/// The height of the SQL preview.
const SQL_HEIGHT: f32 = 150.;

/// The tabs of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Columns,
    Keys,
    ForeignKeys,
    Indexes,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Columns, Tab::Keys, Tab::ForeignKeys, Tab::Indexes];

    fn title(self) -> &'static str {
        match self {
            Self::Columns => "Columns",
            Self::Keys => "Keys",
            Self::ForeignKeys => "Foreign Keys",
            Self::Indexes => "Indexes",
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::Columns => "modify-table-tab-columns",
            Self::Keys => "modify-table-tab-keys",
            Self::ForeignKeys => "modify-table-tab-foreign-keys",
            Self::Indexes => "modify-table-tab-indexes",
        }
    }
}

/// The field of the dialog that takes the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    TableName,
    ColumnName,
    ColumnType,
    ColumnDefault,
    ForeignKeyName,
    ForeignKeyColumns,
    ForeignKeySchema,
    ForeignKeyTable,
    ForeignKeyTargets,
    IndexName,
    IndexColumns,
}

impl Field {
    fn selector(self) -> &'static str {
        match self {
            Self::TableName => "modify-table-name",
            Self::ColumnName => "modify-table-column-name",
            Self::ColumnType => "modify-table-column-type",
            Self::ColumnDefault => "modify-table-column-default",
            Self::ForeignKeyName => "modify-table-fk-name",
            Self::ForeignKeyColumns => "modify-table-fk-columns",
            Self::ForeignKeySchema => "modify-table-fk-schema",
            Self::ForeignKeyTable => "modify-table-fk-target-table",
            Self::ForeignKeyTargets => "modify-table-fk-target-columns",
            Self::IndexName => "modify-table-index-name",
            Self::IndexColumns => "modify-table-index-columns",
        }
    }
}

/// The dialog over the window: the draft of the table, the tab and the row the user is
/// editing, the SQL of the draft and the reason the draft cannot run.
pub(crate) struct ModifyTableDialog {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened.
    return_focus: Option<FocusHandle>,
    source: SourceId,
    dialect: Dialect,
    /// The dialog builds a table from nothing rather than changes an existing one.
    creating: bool,
    original: Table,
    draft: TableDraft,
    tab: Tab,
    selected_column: Option<usize>,
    selected_foreign_key: Option<usize>,
    selected_index: Option<usize>,
    active: Option<Field>,
    table_name: TextField,
    column_name: TextField,
    column_type: TextField,
    column_default: TextField,
    foreign_key_name: TextField,
    foreign_key_columns: TextField,
    foreign_key_schema: TextField,
    foreign_key_table: TextField,
    foreign_key_targets: TextField,
    index_name: TextField,
    index_columns: TextField,
    /// The statements of the draft, oldest first.
    sql: Vec<String>,
    /// Why the draft cannot become statements.
    error: Option<String>,
    list_scroll: ScrollHandle,
    sql_scroll: ScrollHandle,
}

impl ModifyTableDialog {
    /// Opens the dialog over the window for the table of `source`.
    pub(crate) fn show(
        source: SourceId,
        table: Table,
        dialect: Dialect,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let draft = TableDraft::from_table(&table);
        Self::open(source, table, draft, false, dialect, workspace, window, cx);
    }

    /// Opens the dialog over the window to build a table of `schema` from nothing.
    pub(crate) fn show_new(
        source: SourceId,
        schema: String,
        dialect: Dialect,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let draft = TableDraft {
            schema: schema.clone(),
            ..TableDraft::default()
        };
        let original = Table {
            schema,
            ..Table::default()
        };
        Self::open(
            source, original, draft, true, dialect, workspace, window, cx,
        );
    }

    /// Opens the dialog over the window for a draft, either of an existing table or of one
    /// the user builds from nothing.
    #[allow(clippy::too_many_arguments)]
    fn open(
        source: SourceId,
        original: Table,
        draft: TableDraft,
        creating: bool,
        dialect: Dialect,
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
            source,
            dialect,
            creating,
            original,
            selected_column: (!draft.columns.is_empty()).then_some(0),
            selected_foreign_key: (!draft.foreign_keys.is_empty()).then_some(0),
            selected_index: (!draft.indexes.is_empty()).then_some(0),
            tab: Tab::Columns,
            active: Some(Field::TableName),
            table_name: TextField::from_text(draft.name.clone()),
            draft,
            column_name: TextField::default(),
            column_type: TextField::default(),
            column_default: TextField::default(),
            foreign_key_name: TextField::default(),
            foreign_key_columns: TextField::default(),
            foreign_key_schema: TextField::default(),
            foreign_key_table: TextField::default(),
            foreign_key_targets: TextField::default(),
            index_name: TextField::default(),
            index_columns: TextField::default(),
            sql: Vec::new(),
            error: None,
            list_scroll: ScrollHandle::new(),
            sql_scroll: ScrollHandle::new(),
        });
        view.update(cx, |dialog, cx| {
            dialog.load_fields();
            dialog.refresh();
            cx.notify();
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// The table and the source as the draft leaves them.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    /// Runs the statements of the preview as one script, and lets the Database window read
    /// the schema of the source again.
    fn execute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.error.is_some() || self.sql.is_empty() {
            return;
        }
        let Some(active) = cx.try_global::<ActiveDatabase>() else {
            self.error = Some("The Database tool is not open.".to_owned());
            cx.notify();
            return;
        };
        let panel = active.0.clone();
        let statements = self.sql.clone();
        let source = self.source.clone();
        panel.update(cx, |panel, cx| {
            panel.run_modify_table(source, statements, cx)
        });
        self.close(window, cx);
    }

    /// A press on a field: the field takes the keys.
    fn focus_field(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(field);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn field_ref(&self, field: Field) -> Option<&TextField> {
        match field {
            Field::TableName => Some(&self.table_name),
            Field::ColumnName => Some(&self.column_name),
            Field::ColumnType => Some(&self.column_type),
            Field::ColumnDefault => Some(&self.column_default),
            Field::ForeignKeyName => Some(&self.foreign_key_name),
            Field::ForeignKeyColumns => Some(&self.foreign_key_columns),
            Field::ForeignKeySchema => Some(&self.foreign_key_schema),
            Field::ForeignKeyTable => Some(&self.foreign_key_table),
            Field::ForeignKeyTargets => Some(&self.foreign_key_targets),
            Field::IndexName => Some(&self.index_name),
            Field::IndexColumns => Some(&self.index_columns),
        }
    }

    fn field_mut(&mut self, field: Field) -> Option<&mut TextField> {
        match field {
            Field::TableName => Some(&mut self.table_name),
            Field::ColumnName => Some(&mut self.column_name),
            Field::ColumnType => Some(&mut self.column_type),
            Field::ColumnDefault => Some(&mut self.column_default),
            Field::ForeignKeyName => Some(&mut self.foreign_key_name),
            Field::ForeignKeyColumns => Some(&mut self.foreign_key_columns),
            Field::ForeignKeySchema => Some(&mut self.foreign_key_schema),
            Field::ForeignKeyTable => Some(&mut self.foreign_key_table),
            Field::ForeignKeyTargets => Some(&mut self.foreign_key_targets),
            Field::IndexName => Some(&mut self.index_name),
            Field::IndexColumns => Some(&mut self.index_columns),
        }
    }

    /// Writes the fields into the draft. Every edit goes through here, so the preview is
    /// the draft the Execute button would run.
    fn sync(&mut self) {
        self.draft.name = self.table_name.text.clone();
        if let Some(index) = self.selected_column
            && let Some(column) = self.draft.columns.get_mut(index)
        {
            column.name = self.column_name.text.clone();
            column.data_type = self.column_type.text.clone();
            column.default_value = self.column_default.text.clone();
        }
        if let Some(index) = self.selected_foreign_key
            && let Some(key) = self.draft.foreign_keys.get_mut(index)
        {
            key.name = self.foreign_key_name.text.clone();
            key.columns = split_names(&self.foreign_key_columns.text);
            key.target_schema = self.foreign_key_schema.text.clone();
            key.target_table = self.foreign_key_table.text.clone();
            key.target_columns = split_names(&self.foreign_key_targets.text);
        }
        if let Some(index) = self.selected_index
            && let Some(index) = self.draft.indexes.get_mut(index)
        {
            index.name = self.index_name.text.clone();
            index.columns = split_names(&self.index_columns.text);
        }
    }

    /// Reads the draft of the selected rows into the fields.
    fn load_fields(&mut self) {
        if let Some(index) = self.selected_column
            && let Some(column) = self.draft.columns.get(index)
        {
            self.column_name = TextField::from_text(column.name.clone());
            self.column_type = TextField::from_text(column.data_type.clone());
            self.column_default = TextField::from_text(column.default_value.clone());
        }
        if let Some(index) = self.selected_foreign_key
            && let Some(key) = self.draft.foreign_keys.get(index)
        {
            self.foreign_key_name = TextField::from_text(key.name.clone());
            self.foreign_key_columns = TextField::from_text(key.columns.join(", "));
            self.foreign_key_schema = TextField::from_text(key.target_schema.clone());
            self.foreign_key_table = TextField::from_text(key.target_table.clone());
            self.foreign_key_targets = TextField::from_text(key.target_columns.join(", "));
        }
        if let Some(index) = self.selected_index
            && let Some(index) = self.draft.indexes.get(index)
        {
            self.index_name = TextField::from_text(index.name.clone());
            self.index_columns = TextField::from_text(index.columns.join(", "));
        }
    }

    /// Builds the preview from the draft. A draft the statements cannot carry keeps the
    /// reason, and Execute stays disabled.
    fn refresh(&mut self) {
        let statements = if self.creating {
            create_table_ddl(&self.draft, self.dialect)
        } else {
            diff_table_ddl(&self.original, &self.draft, self.dialect)
        };
        match statements {
            Ok(sql) => {
                self.sql = sql;
                self.error = None;
            }
            Err(error) => {
                self.sql.clear();
                self.error = Some(error);
            }
        }
    }

    fn edited(&mut self) {
        self.sync();
        self.refresh();
    }

    fn switch_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.sync();
        self.tab = tab;
        self.load_fields();
        self.refresh();
        cx.notify();
    }

    fn select_column(&mut self, index: usize, cx: &mut Context<Self>) {
        self.sync();
        self.selected_column = Some(index);
        self.load_fields();
        cx.notify();
    }

    fn add_column(&mut self, cx: &mut Context<Self>) {
        self.sync();
        self.draft.columns.push(ColumnDraft {
            name: String::new(),
            data_type: "VARCHAR(255)".to_owned(),
            nullable: true,
            ..ColumnDraft::default()
        });
        self.selected_column = Some(self.draft.columns.len() - 1);
        self.active = Some(Field::ColumnName);
        self.load_fields();
        self.refresh();
        cx.notify();
    }

    fn remove_column(&mut self, cx: &mut Context<Self>) {
        self.sync();
        let Some(index) = self.selected_column else {
            return;
        };
        if index >= self.draft.columns.len() {
            return;
        }
        self.draft.columns.remove(index);
        self.selected_column =
            (!self.draft.columns.is_empty()).then_some(index.min(self.draft.columns.len() - 1));
        self.load_fields();
        self.refresh();
        cx.notify();
    }

    fn toggle_primary_key(&mut self, index: usize, cx: &mut Context<Self>) {
        self.sync();
        if let Some(column) = self.draft.columns.get_mut(index) {
            column.primary_key = !column.primary_key;
        }
        self.refresh();
        cx.notify();
    }

    fn select_foreign_key(&mut self, index: usize, cx: &mut Context<Self>) {
        self.sync();
        self.selected_foreign_key = Some(index);
        self.load_fields();
        cx.notify();
    }

    fn add_foreign_key(&mut self, cx: &mut Context<Self>) {
        self.sync();
        let number = self.draft.foreign_keys.len() + 1;
        self.draft.foreign_keys.push(ForeignKeyDraft {
            name: format!("FK_{}_{}", self.draft.name.trim(), number),
            target_schema: self.draft.schema.clone(),
            ..ForeignKeyDraft::default()
        });
        self.selected_foreign_key = Some(self.draft.foreign_keys.len() - 1);
        self.active = Some(Field::ForeignKeyName);
        self.load_fields();
        self.refresh();
        cx.notify();
    }

    fn remove_foreign_key(&mut self, cx: &mut Context<Self>) {
        self.sync();
        let Some(index) = self.selected_foreign_key else {
            return;
        };
        if index >= self.draft.foreign_keys.len() {
            return;
        }
        self.draft.foreign_keys.remove(index);
        self.selected_foreign_key = (!self.draft.foreign_keys.is_empty())
            .then_some(index.min(self.draft.foreign_keys.len() - 1));
        self.load_fields();
        self.refresh();
        cx.notify();
    }

    fn select_index(&mut self, index: usize, cx: &mut Context<Self>) {
        self.sync();
        self.selected_index = Some(index);
        self.load_fields();
        cx.notify();
    }

    fn add_index(&mut self, cx: &mut Context<Self>) {
        self.sync();
        let number = self.draft.indexes.len() + 1;
        self.draft.indexes.push(IndexDraft {
            name: format!("IX_{}_{}", self.draft.name.trim(), number),
            ..IndexDraft::default()
        });
        self.selected_index = Some(self.draft.indexes.len() - 1);
        self.active = Some(Field::IndexName);
        self.load_fields();
        self.refresh();
        cx.notify();
    }

    fn remove_index(&mut self, cx: &mut Context<Self>) {
        self.sync();
        let Some(index) = self.selected_index else {
            return;
        };
        if index >= self.draft.indexes.len() {
            return;
        }
        self.draft.indexes.remove(index);
        self.selected_index =
            (!self.draft.indexes.is_empty()).then_some(index.min(self.draft.indexes.len() - 1));
        self.load_fields();
        self.refresh();
        cx.notify();
    }

    fn toggle_unique(&mut self, index: usize, cx: &mut Context<Self>) {
        self.sync();
        if let Some(index) = self.draft.indexes.get_mut(index) {
            index.unique = !index.unique;
        }
        self.refresh();
        cx.notify();
    }

    fn set_referential_action(
        &mut self,
        index: usize,
        on_delete: bool,
        action: ReferentialAction,
        cx: &mut Context<Self>,
    ) {
        self.sync();
        if let Some(key) = self.draft.foreign_keys.get_mut(index) {
            if on_delete {
                key.on_delete = action;
            } else {
                key.on_update = action;
            }
        }
        self.refresh();
        cx.notify();
    }

    fn type_into(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(field) = self.active else {
            return;
        };
        let before = self
            .field_ref(field)
            .map(|field| field.text.clone())
            .unwrap_or_default();
        let taken = self
            .field_mut(field)
            .is_some_and(|field| field.key_with_clipboard(event, false, cx));
        if !taken {
            return;
        }
        let changed = self
            .field_ref(field)
            .is_some_and(|field| field.text != before);
        if changed {
            self.edited();
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.close(window, cx);
            }
            "enter" => {
                cx.stop_propagation();
                self.execute(window, cx);
            }
            _ => self.type_into(event, cx),
        }
    }

    /// A field of the form: the border of the active field is the accent.
    fn field(&self, field: Field, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.active == Some(field);
        let shown = self.field_ref(field).cloned().unwrap_or_default();
        div()
            .id(("modify-table-field", field as usize))
            .debug_selector(move || field.selector().to_owned())
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(0.))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(if active {
                theme.accent
            } else {
                theme.control_border
            })
            .overflow_hidden()
            .cursor_text()
            .text_color(theme.text)
            .children(text_field_children_named(
                FieldMouse::new(cx, move |this| this.field_mut(field)),
                "modify-table-field",
                &shown,
                theme.text,
                theme.text,
                theme.selection,
                theme.caret,
                TEXT_SMALL,
                active,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.focus_field(field, window, cx)
                }),
            )
    }

    fn tab_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .children(Tab::ALL.map(|tab| {
                let selected = self.tab == tab;
                div()
                    .id(("modify-table-tab", tab as usize))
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

    #[allow(clippy::too_many_arguments)]
    fn list_row(
        &self,
        index: usize,
        selector: &'static str,
        label: String,
        hint: Option<String>,
        selected: bool,
        theme: &Theme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        div()
            .id((selector, index))
            .debug_selector(move || format!("{selector}-{index}"))
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .px(px(SPACE_S))
            .py(px(SPACE_XS))
            .rounded(px(ROW_RADIUS))
            .cursor_pointer()
            .when(selected, |this| this.bg(theme.selection))
            .when(!selected, |this| {
                this.hover(move |style| style.bg(theme.hover))
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.text)
                    .child(label),
            )
            .children(hint.map(|hint| {
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(MONO_FONT)
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(hint)
            }))
            .on_click(on_click)
    }

    #[allow(clippy::too_many_arguments)]
    fn list_toolbar(
        &self,
        add: &'static str,
        add_label: &str,
        remove: &'static str,
        remove_enabled: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
        on_add: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        on_remove: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(
                dialog_button(add, add.to_owned(), add_label, false, true, theme)
                    .on_click(cx.listener(move |this, _, _, cx| on_add(this, cx))),
            )
            .child(
                dialog_button(
                    remove,
                    remove.to_owned(),
                    "- Remove",
                    false,
                    remove_enabled,
                    theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| on_remove(this, cx))),
            )
    }

    fn columns_tab(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = self
            .draft
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let label = column.name.clone();
                let hint = Some(column.data_type.clone());
                self.list_row(
                    index,
                    "modify-table-column-row",
                    label,
                    hint,
                    self.selected_column == Some(index),
                    theme,
                    cx.listener(move |this, _, _, cx| this.select_column(index, cx)),
                )
                .into_any_element()
            })
            .collect::<Vec<_>>();
        let toolbar = self.list_toolbar(
            "modify-table-add-column",
            "+ Add Column",
            "modify-table-remove-column",
            self.selected_column.is_some(),
            theme,
            cx,
            Self::add_column,
            Self::remove_column,
        );
        let list = self.tab_list("modify-table-columns", toolbar, rows, theme, window, cx);
        let editor = self.column_editor(theme, cx);
        self.tab_split(list, editor)
    }

    fn keys_tab(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = self
            .draft
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let label = format!("{}  {}", column.name, column.data_type);
                checkbox_row(
                    ("modify-table-key", index),
                    label,
                    column.primary_key,
                    theme,
                )
                .debug_selector(move || format!("modify-table-key-{index}"))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_primary_key(index, cx)))
                .into_any_element()
            })
            .collect::<Vec<_>>();
        let list = self.tab_list("modify-table-keys", div(), rows, theme, window, cx);
        self.tab_split(list, div().into_any_element())
    }

    fn foreign_keys_tab(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = self
            .draft
            .foreign_keys
            .iter()
            .enumerate()
            .map(|(index, key)| {
                let label = key.name.clone();
                let hint = (!key.target_table.is_empty())
                    .then(|| format!("{} ({})", key.target_table, key.columns.join(", ")));
                self.list_row(
                    index,
                    "modify-table-fk-row",
                    label,
                    hint,
                    self.selected_foreign_key == Some(index),
                    theme,
                    cx.listener(move |this, _, _, cx| this.select_foreign_key(index, cx)),
                )
                .into_any_element()
            })
            .collect::<Vec<_>>();
        let toolbar = self.list_toolbar(
            "modify-table-add-fk",
            "+ Add FK",
            "modify-table-remove-fk",
            self.selected_foreign_key.is_some(),
            theme,
            cx,
            Self::add_foreign_key,
            Self::remove_foreign_key,
        );
        let list = self.tab_list(
            "modify-table-foreign-keys",
            toolbar,
            rows,
            theme,
            window,
            cx,
        );
        let editor = self.foreign_key_editor(theme, cx);
        self.tab_split(list, editor)
    }

    fn indexes_tab(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = self
            .draft
            .indexes
            .iter()
            .enumerate()
            .map(|(index, key)| {
                let label = key.name.clone();
                let hint = Some(format!(
                    "{}{}",
                    if key.unique { "UNIQUE " } else { "" },
                    key.columns.join(", ")
                ));
                self.list_row(
                    index,
                    "modify-table-index-row",
                    label,
                    hint,
                    self.selected_index == Some(index),
                    theme,
                    cx.listener(move |this, _, _, cx| this.select_index(index, cx)),
                )
                .into_any_element()
            })
            .collect::<Vec<_>>();
        let toolbar = self.list_toolbar(
            "modify-table-add-index",
            "+ Add Index",
            "modify-table-remove-index",
            self.selected_index.is_some(),
            theme,
            cx,
            Self::add_index,
            Self::remove_index,
        );
        let list = self.tab_list("modify-table-indexes", toolbar, rows, theme, window, cx);
        let editor = self.index_editor(theme, cx);
        self.tab_split(list, editor)
    }

    /// The column of the rows of a tab, with its toolbar and its scrollbars.
    fn tab_list(
        &self,
        id: &'static str,
        toolbar: Div,
        rows: Vec<AnyElement>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let area = scrollable(
            id,
            &self.list_scroll,
            div()
                .id(id)
                .flex()
                .flex_col()
                .gap(px(SPACE_XS))
                .overflow_y_scroll()
                .track_scroll(&self.list_scroll)
                .children(rows),
            theme,
            window,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(SPACE_S))
            .w(px(LIST_WIDTH))
            .child(toolbar)
            .child(
                div()
                    .h(px(LIST_HEIGHT))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(theme.control_border)
                    .child(area),
            )
    }

    fn tab_split(&self, list: Div, editor: AnyElement) -> Div {
        div()
            .flex()
            .items_start()
            .gap(px(SPACE_L))
            .h(px(TAB_HEIGHT))
            .child(list)
            .child(editor)
    }

    fn column_editor(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(index) = self.selected_column else {
            return div()
                .flex_1()
                .text_color(theme.text_muted)
                .child("Choose a column, or add one.")
                .into_any_element();
        };
        let Some(column) = self.draft.columns.get(index) else {
            return div().into_any_element();
        };
        let mut form = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap(px(SPACE_S))
            .child(form_row(
                LABEL_WIDTH,
                "Name",
                self.field(Field::ColumnName, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "Type",
                self.field(Field::ColumnType, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "Default",
                self.field(Field::ColumnDefault, theme, cx),
                theme,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(SPACE_L))
                    .child(
                        checkbox_row(
                            ("modify-table-column-not-null", index),
                            "NOT NULL",
                            !column.nullable,
                            theme,
                        )
                        .debug_selector(|| "modify-table-column-not-null".to_owned())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sync();
                            if let Some(column) = this.draft.columns.get_mut(index) {
                                column.nullable = !column.nullable;
                            }
                            this.refresh();
                            cx.notify();
                        })),
                    )
                    .child(
                        checkbox_row(
                            ("modify-table-column-pk", index),
                            "Primary Key",
                            column.primary_key,
                            theme,
                        )
                        .debug_selector(|| "modify-table-column-pk".to_owned())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sync();
                            if let Some(column) = this.draft.columns.get_mut(index) {
                                column.primary_key = !column.primary_key;
                            }
                            this.refresh();
                            cx.notify();
                        })),
                    )
                    .child(
                        checkbox_row(
                            ("modify-table-column-auto", index),
                            "Auto-increment",
                            column.auto_increment,
                            theme,
                        )
                        .debug_selector(|| "modify-table-column-auto".to_owned())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sync();
                            if let Some(column) = this.draft.columns.get_mut(index) {
                                column.auto_increment = !column.auto_increment;
                            }
                            this.refresh();
                            cx.notify();
                        })),
                    ),
            );
        if self.draft.columns.get(index).is_some_and(|column| {
            self.original
                .columns
                .iter()
                .any(|original| Some(&original.name) == column.original_name.as_ref())
        }) {
            form = form.child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(
                        "The default value is set as typed. Clearing it does not drop a default.",
                    ),
            );
        }
        form.into_any_element()
    }

    fn foreign_key_editor(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(index) = self.selected_foreign_key else {
            return div()
                .flex_1()
                .text_color(theme.text_muted)
                .child("Choose a foreign key, or add one.")
                .into_any_element();
        };
        let Some(key) = self.draft.foreign_keys.get(index) else {
            return div().into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap(px(SPACE_S))
            .child(form_row(
                LABEL_WIDTH,
                "Name",
                self.field(Field::ForeignKeyName, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "Columns",
                self.field(Field::ForeignKeyColumns, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "Target schema",
                self.field(Field::ForeignKeySchema, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "Target table",
                self.field(Field::ForeignKeyTable, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "Target columns",
                self.field(Field::ForeignKeyTargets, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "ON DELETE",
                self.referential_actions(index, true, key.on_delete, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "ON UPDATE",
                self.referential_actions(index, false, key.on_update, theme, cx),
                theme,
            ))
            .into_any_element()
    }

    fn referential_actions(
        &self,
        index: usize,
        on_delete: bool,
        current: ReferentialAction,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        div().flex().flex_wrap().gap(px(SPACE_XS)).children(
            [
                ReferentialAction::NoAction,
                ReferentialAction::Cascade,
                ReferentialAction::SetNull,
                ReferentialAction::Restrict,
            ]
            .map(|action| {
                let selector = format!(
                    "modify-table-fk-on-{}-{}",
                    if on_delete { "delete" } else { "update" },
                    action_slug(action)
                );
                let id = format!(
                    "modify-table-fk-{index}-{}-{}",
                    if on_delete { "delete" } else { "update" },
                    action_slug(action)
                );
                dialog_button(
                    id,
                    selector,
                    action_label(action),
                    action == current,
                    true,
                    theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_referential_action(index, on_delete, action, cx)
                }))
            }),
        )
    }

    fn index_editor(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(index) = self.selected_index else {
            return div()
                .flex_1()
                .text_color(theme.text_muted)
                .child("Choose an index, or add one.")
                .into_any_element();
        };
        let Some(key) = self.draft.indexes.get(index) else {
            return div().into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap(px(SPACE_S))
            .child(form_row(
                LABEL_WIDTH,
                "Name",
                self.field(Field::IndexName, theme, cx),
                theme,
            ))
            .child(form_row(
                LABEL_WIDTH,
                "Columns",
                self.field(Field::IndexColumns, theme, cx),
                theme,
            ))
            .child(
                checkbox_row(
                    ("modify-table-index-unique", index),
                    "Unique",
                    key.unique,
                    theme,
                )
                .debug_selector(|| "modify-table-index-unique".to_owned())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_unique(index, cx))),
            )
            .into_any_element()
    }

    /// The preview of the statements, or the reason the draft cannot become any. The area
    /// scrolls, so a long list of changes keeps its first statement in sight.
    fn sql_view(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (text, failed) = match &self.error {
            Some(error) => (error.clone(), true),
            None if self.sql.is_empty() => ("There are no changes yet.".to_owned(), false),
            None => (self.sql.join("\n"), false),
        };
        let color = if failed {
            theme.error
        } else if self.sql.is_empty() {
            theme.text_muted
        } else {
            theme.code
        };
        #[cfg(test)]
        let probe = bounds_probe("modify-table-sql-text", Some(text.clone().into()));
        #[cfg(not(test))]
        let probe = div().into_any_element();
        let area = scrollable(
            "modify-table-sql",
            &self.sql_scroll,
            div()
                .id("modify-table-sql-lines")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.sql_scroll)
                .font_family(MONO_FONT)
                .text_size(px(CODE_SIZE))
                .text_color(color)
                .child(text)
                .child(probe),
            theme,
            window,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("SQL Preview"),
            )
            .child(
                div()
                    .id("modify-table-sql")
                    .debug_selector(|| "modify-table-sql".to_owned())
                    .h(px(SQL_HEIGHT))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(theme.control_border)
                    .bg(theme.popup_bg)
                    .child(area),
            )
    }

    fn buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let enabled = self.error.is_none() && !self.sql.is_empty();
        let execute = dialog_button(
            "modify-table-execute",
            "modify-table-execute".to_owned(),
            if self.creating { "Create" } else { "Execute" },
            true,
            enabled,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.execute(window, cx)));
        let cancel = dialog_button(
            "modify-table-cancel",
            "modify-table-cancel".to_owned(),
            "Cancel",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        DialogButtons::new()
            .primary(execute)
            .other(cancel)
            .into_row()
    }
}

impl Render for ModifyTableDialog {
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

        let header = div()
            .flex()
            .items_center()
            .gap(px(SPACE_L))
            .child(div().flex_1().min_w(px(0.)).child(form_row(
                LABEL_WIDTH,
                "Table",
                self.field(Field::TableName, &theme, cx),
                &theme,
            )))
            .child(
                div()
                    .flex_none()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(format!("Schema: {}", self.draft.schema)),
            );
        let tabs = self.tab_row(&theme, cx);
        let content = match self.tab {
            Tab::Columns => self.columns_tab(&theme, window, cx),
            Tab::Keys => self.keys_tab(&theme, window, cx),
            Tab::ForeignKeys => self.foreign_keys_tab(&theme, window, cx),
            Tab::Indexes => self.indexes_tab(&theme, window, cx),
        };
        let sql = self.sql_view(&theme, window, cx);
        let buttons = self.buttons(&theme, cx);

        let shell = surface(&theme)
            .id("modify-table")
            .debug_selector(|| "modify-table".to_owned())
            .key_context("ModifyTable")
            .track_focus(&self.focus)
            .text_size(px(UI_SIZE))
            .text_color(theme.text)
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
            .child(sql)
            .child(buttons);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "modify-table",
                title: if self.creating {
                    format!("Create Table in {}", self.draft.schema).into()
                } else {
                    format!("Modify Table {}.{}", self.draft.schema, self.draft.name).into()
                },
                extra: None,
                place,
                min: (760., 560.),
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
impl ModifyTableDialog {
    /// The table the draft was built from, for the window tests.
    pub(crate) fn table_for_test(&self) -> &Table {
        &self.original
    }
}

/// The names of the rows of a foreign key or an index, split at the commas the user typed.
fn split_names(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

fn action_label(action: ReferentialAction) -> &'static str {
    match action {
        ReferentialAction::NoAction => "No action",
        ReferentialAction::Cascade => "Cascade",
        ReferentialAction::SetNull => "Set null",
        ReferentialAction::Restrict => "Restrict",
    }
}

fn action_slug(action: ReferentialAction) -> &'static str {
    match action {
        ReferentialAction::NoAction => "no-action",
        ReferentialAction::Cascade => "cascade",
        ReferentialAction::SetNull => "set-null",
        ReferentialAction::Restrict => "restrict",
    }
}

/// The command of the window: the table the tree has selected, or a notification that says
/// which table to select.
pub(crate) fn show_selected(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(panel) = cx
        .try_global::<ActiveDatabase>()
        .map(|panel| panel.0.clone())
    else {
        workspace.notify_warning("Modify Table", "The Database tool is not open.", cx);
        return;
    };
    let Some((source, table, dialect)) = panel.read(cx).selected_table() else {
        workspace.notify_warning("Modify Table", "Select a table in the Database tree.", cx);
        return;
    };
    ModifyTableDialog::show(source, table, dialect, workspace, window, cx);
}
