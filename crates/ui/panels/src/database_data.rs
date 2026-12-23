//! The data tab of the Database window: one page of a table, edited in place.
//!
//! The statements of a page and of the edits live in `database`; this view owns the
//! keyboard, the grid and the question of a close with unsaved edits. Every request goes
//! through [`DatabasePanel`], which owns the connection and polls the helper, so the
//! view never waits for a database on the thread that draws it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use database::{
    Column, ColumnProfile, DataModel, Dialect, ExportFormat, PageQuery, Plan, RowKind,
    SelectionStats, SortKey, SourceId, Table, TableKind, TableRef, Value, compute_column_stats,
    format_selection, identifying_columns, insert_literal, parse_paste, selection_stats, tsv,
};
use ui_kit::gpui::{
    DispatchPhase, ListHorizontalSizingBehavior, Modifiers, MouseMoveEvent, MouseUpEvent,
    ScrollStrategy, canvas, point,
};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_goto_row::{GoToRow, GoToRowModal};
use crate::database_panel::{
    DataCommand, DataEvent, DataRequest, DataTicket, DatabasePanel, small_button, where_condition,
};
use crate::database_stats::{ColumnStatsModal, StatsFilter};

/// The width of a cell of the data grid.
const CELL_WIDTH: f32 = 160.;
/// The narrowest and the widest a column of the grid can be made.
const COLUMN_MIN_WIDTH: f32 = 60.;
const COLUMN_MAX_WIDTH: f32 = 600.;
/// The width of the grab strip at the right edge of a column header.
const RESIZE_HANDLE_WIDTH: f32 = SPACE_M;
/// The share of the font size that an average character takes, for the width that fits a column.
const AUTO_FIT_CHAR_WIDTH: f32 = 0.62;
/// The height of a row of the data grid.
const DATA_ROW_HEIGHT: f32 = 24.;
/// The height of the field of the filter.
const FIELD_HEIGHT: f32 = 26.;
/// The width of the panel of the value editor.
const VALUE_EDITOR_WIDTH: f32 = 320.;
/// The value that a cell that the model does not hold counts as in a selection.
const NULL_VALUE: Value = Value::Null;
/// The group of a column header: its sort icon shows while the header is under the pointer.
const HEADER_GROUP: &str = "database-data-head";
/// What a table without a primary or unique key cannot do, in the hint above the grid.
const NO_KEY_HINT: &str = "The table has no key, so a row cannot be told apart";
/// How many edits the grid keeps for Undo and Redo.
const HISTORY_LIMIT: usize = 100;
/// How much memory the snapshots of Undo and Redo together may hold, in bytes. A single
/// snapshot larger than this limit is still kept, so that at least one step can be undone.
const HISTORY_BYTES_LIMIT: usize = 16 * 1024 * 1024;

/// A snapshot of the model before an edit, together with the weight that counts toward
/// [`HISTORY_BYTES_LIMIT`].
struct HistoryEntry {
    model: DataModel,
    bytes: usize,
}

/// A question that stands over the tab before it closes or before Submit takes the work of
/// the console with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Question {
    /// Submit, discard or keep editing before the tab or the window closes.
    Unsaved,
    /// The console of the source has work that waits for a commit, and Submit would take it
    /// with the changes of the table.
    Console {
        /// The source whose console waits, as the question names it.
        source: String,
        /// The tab closes itself once the transaction is committed.
        closing: bool,
        /// The console was in Manual before the submit and stays in it after.
        console_manual: bool,
    },
}

impl Question {
    fn text(&self) -> String {
        match self {
            Self::Unsaved => "Submit the changes of this table?".to_owned(),
            Self::Console { source, .. } => format!(
                "The console of {source} has an open transaction. \
                 Commit it with the table changes?"
            ),
        }
    }
}

/// The cell whose text is in an editor.
struct Editing {
    row: usize,
    column: usize,
    field: TextField,
}

/// The statements of Submit that are still to run.
struct Submit {
    steps: Vec<database::Statement>,
    next: usize,
    /// The tab closes itself once the transaction is committed.
    closing: bool,
    /// A statement failed and the transaction is rolling back.
    failed: bool,
    /// The console of the source was in Manual before the submit; it is left in it after
    /// the transaction ends, whatever its answer.
    console_manual: bool,
}

/// The part of the table that a press picks: one cell, a row from its number, or a column
/// from its header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Cells,
    Rows,
    Columns,
}

/// A rectangle of the grid with both of its ends included, and the gesture that drew it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    top: usize,
    bottom: usize,
    left: usize,
    right: usize,
    pick: Pick,
}

impl Span {
    /// The rectangle between two cells, whichever corner each one is.
    fn new(pick: Pick, from: (usize, usize), to: (usize, usize)) -> Self {
        Self {
            top: from.0.min(to.0),
            bottom: from.0.max(to.0),
            left: from.1.min(to.1),
            right: from.1.max(to.1),
            pick,
        }
    }

    fn contains(&self, row: usize, column: usize) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&column)
    }

    /// The rectangles that stay when one cell is taken out of this one. What stays is cells
    /// now: a column or a row with a hole in it is no longer a whole one.
    fn without(self, row: usize, column: usize) -> Vec<Span> {
        if !self.contains(row, column) {
            return vec![self];
        }
        let pick = Pick::Cells;
        let mut rest = Vec::new();
        if self.top < row {
            rest.push(Span {
                bottom: row - 1,
                pick,
                ..self
            });
        }
        if row < self.bottom {
            rest.push(Span {
                top: row + 1,
                pick,
                ..self
            });
        }
        if self.left < column {
            rest.push(Span {
                top: row,
                bottom: row,
                right: column - 1,
                pick,
                ..self
            });
        }
        if column < self.right {
            rest.push(Span {
                top: row,
                bottom: row,
                left: column + 1,
                pick,
                ..self
            });
        }
        rest
    }

    /// The rectangles that stay when a whole column is taken out of this one. Each part keeps
    /// the gesture of this rectangle, so the columns that stay are whole.
    fn without_column(self, column: usize) -> Vec<Span> {
        if !(self.left..=self.right).contains(&column) {
            return vec![self];
        }
        let mut rest = Vec::new();
        if self.left < column {
            rest.push(Span {
                right: column - 1,
                ..self
            });
        }
        if column < self.right {
            rest.push(Span {
                left: column + 1,
                ..self
            });
        }
        rest
    }

    /// The rectangles that stay when a whole row is taken out of this one, as `without_column`.
    fn without_row(self, row: usize) -> Vec<Span> {
        if !(self.top..=self.bottom).contains(&row) {
            return vec![self];
        }
        let mut rest = Vec::new();
        if self.top < row {
            rest.push(Span {
                bottom: row - 1,
                ..self
            });
        }
        if row < self.bottom {
            rest.push(Span {
                top: row + 1,
                ..self
            });
        }
        rest
    }
}

/// A drag that draws the rectangle `index` of the selection from `anchor` to the pointer.
#[derive(Clone, Copy, Debug)]
struct Drag {
    pick: Pick,
    anchor: (usize, usize),
    index: usize,
}

/// A drag of the right edge of a column header: the column, where the pointer started and
/// the width it had then.
#[derive(Clone, Copy, Debug)]
struct ColumnResize {
    column: usize,
    start_x: f32,
    width: f32,
}

/// What a copy takes from the grid: the cells of the bounding box of the selection, in the
/// order of the table.
struct Copied {
    columns: Vec<Column>,
    /// One row per row of the box; `None` is a cell that the selection does not take.
    rows: Vec<Vec<Option<Value>>>,
    /// The names of the columns go first: the selection is made of whole columns only.
    names: bool,
}

impl Copied {
    /// The grid as tab-separated text. A cell that the selection does not take is empty.
    fn tsv(&self) -> String {
        let mut lines: Vec<Vec<Value>> = Vec::new();
        if self.names {
            lines.push(
                self.columns
                    .iter()
                    .map(|column| Value::Text(column.name.clone()))
                    .collect(),
            );
        }
        lines.extend(
            self.rows
                .iter()
                .map(|row| filled(row, Value::Text(String::new()))),
        );
        tsv(&lines)
    }
}

/// The values of a row of a copy, with `empty` in the cells that the selection does not take.
fn filled(row: &[Option<Value>], empty: Value) -> Vec<Value> {
    row.iter()
        .map(|cell| cell.clone().unwrap_or_else(|| empty.clone()))
        .collect()
}

pub struct DatabaseDataView {
    workspace: WeakEntity<Workspace>,
    panel: WeakEntity<DatabasePanel>,
    focus: FocusHandle,
    /// The window of the tab, so that the view can close itself once its edits are gone.
    window: Option<WindowHandle<Workspace>>,
    /// The path of the tab in the workspace.
    path: PathBuf,
    source: SourceId,
    /// The database the table belongs to; `None` is the database of the source address.
    database: Option<String>,
    table: Table,
    dialect: Dialect,
    page_rows: usize,
    page: usize,
    /// The columns of the last page, as the driver named them.
    columns: Vec<Column>,
    /// The columns that tell a row apart, from the schema of the table.
    key: Vec<usize>,
    model: DataModel,
    /// The models before the edits, oldest first, and the ones Undo took back.
    undo_stack: VecDeque<HistoryEntry>,
    redo_stack: VecDeque<HistoryEntry>,
    /// The sum of the weights of the entries of each stack, in bytes.
    undo_bytes: usize,
    redo_bytes: usize,
    total: Option<u64>,
    filter: TextField,
    filter_active: bool,
    /// The condition the tab opens with, when a link to a row of another table opened it.
    pending_filter: Option<String>,
    /// The row of the page being read that Go to Row asked for, as an index within that page.
    pending_goto_row: Option<usize>,
    /// The column Go to Row keeps on the cell it selects, when the column is drawn.
    pending_goto_column: Option<usize>,
    /// The columns the rows are sorted by and their directions, in the order of the sort.
    sorts: Vec<(String, bool)>,
    /// The caret: the cell that the keys and the edits act on.
    selected: Option<(usize, usize)>,
    /// The cell that Shift extends the selection from.
    anchor: Option<(usize, usize)>,
    /// The rectangles of the selection. The last one is the one that Shift extends.
    rects: Vec<Span>,
    /// The drag that draws a rectangle of the selection, while the button is held.
    drag: Option<Drag>,
    /// Where the pointer was in the window during the drag, for the scroll at the edges.
    pointer: Option<Point<Pixels>>,
    editing: Option<Editing>,
    /// The serial of the next request and the one that is in flight.
    serial: u64,
    in_flight: Option<DataTicket>,
    /// The rows of the page that is being read.
    rows_buffer: Vec<Vec<Value>>,
    status: Option<String>,
    error: Option<String>,
    question: Option<Question>,
    submit: Option<Submit>,
    /// The commit is done and the page is read again once auto-commit is back on.
    reload_after_commit: bool,
    /// The grid is turned: the columns of the table are the rows of the grid, and the rows
    /// of the table are its columns.
    transpose: bool,
    /// The columns the grid hides, by their index in the columns of the result.
    hidden_columns: HashSet<usize>,
    /// The widths the user dragged or fitted, by their index in the columns of the result.
    /// A column that is not here keeps `CELL_WIDTH`; a hidden column keeps its width.
    column_widths: HashMap<usize, f32>,
    /// The drag of the right edge of a column header, while the button is held.
    column_resize: Option<ColumnResize>,
    /// The panel of the full value of the selected cell is open.
    value_editor_open: bool,
    /// The field of the value editor takes the keys.
    value_editor_active: bool,
    /// The cell whose text is in the value editor.
    value_editor_cell: Option<(usize, usize)>,
    value_editor_field: TextField,
    value_editor_scroll: ScrollHandle,
    scroll: UniformListScrollHandle,
}

impl DatabaseDataView {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn create(
        workspace: WeakEntity<Workspace>,
        panel: WeakEntity<DatabasePanel>,
        window: Option<WindowHandle<Workspace>>,
        path: PathBuf,
        source: SourceId,
        table: Table,
        dialect: Dialect,
        page_rows: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = identifying_columns(&table);
        Self {
            workspace,
            panel,
            focus: cx.focus_handle(),
            window,
            path,
            source,
            database: None,
            model: DataModel::with_key(table.columns.clone(), key.clone()),
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
            undo_bytes: 0,
            redo_bytes: 0,
            key,
            table,
            dialect,
            page_rows: page_rows.max(1),
            page: 0,
            columns: Vec::new(),
            total: None,
            filter: TextField::default(),
            filter_active: false,
            pending_filter: None,
            pending_goto_row: None,
            pending_goto_column: None,
            sorts: Vec::new(),
            selected: None,
            anchor: None,
            rects: Vec::new(),
            drag: None,
            pointer: None,
            editing: None,
            serial: 0,
            in_flight: None,
            rows_buffer: Vec::new(),
            status: None,
            error: None,
            question: None,
            submit: None,
            reload_after_commit: false,
            transpose: false,
            hidden_columns: HashSet::new(),
            column_widths: HashMap::new(),
            column_resize: None,
            value_editor_open: false,
            value_editor_active: false,
            value_editor_cell: None,
            value_editor_field: TextField::default(),
            value_editor_scroll: ScrollHandle::new(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Sets the database the table belongs to; `None` is the database of the source address.
    pub(crate) fn with_database(mut self, database: Option<String>) -> Self {
        self.database = database;
        self
    }

    /// Sets the condition the first page is read with, as the link to a row of another
    /// table writes it.
    pub(crate) fn with_filter(mut self, condition: Option<String>) -> Self {
        self.pending_filter = condition;
        self
    }

    /// Puts a condition into the filter field and reads the first page with it, as the
    /// link to a row of another table asks.
    pub(crate) fn apply_filter(&mut self, condition: String, cx: &mut Context<Self>) {
        self.filter_by_value(condition, cx);
    }

    /// The database the tab reads, for the window tests.
    #[cfg(test)]
    pub(crate) fn database_for_test(&self) -> Option<String> {
        self.database.clone()
    }

    /// Why the rows of this tab cannot be changed, when they cannot.
    pub fn read_only_reason(&self) -> Option<String> {
        if self.table.kind == TableKind::View {
            return Some(
                "A view has no rows of its own: its data is shown here and cannot be changed."
                    .to_owned(),
            );
        }
        if self.table.columns.is_empty() {
            return Some(
                "The driver did not describe the columns of this table, so its rows cannot be \
                 matched."
                    .to_owned(),
            );
        }
        None
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only_reason().is_some()
    }

    /// Starts reading the first page; the panel calls it after the tab is in place.
    pub(crate) fn start(&mut self, cx: &mut Context<Self>) {
        if let Some(condition) = self.pending_filter.take() {
            self.filter = TextField::from_text(condition);
        }
        self.load(cx);
    }

    /// The text of the filter field, for the window tests.
    #[cfg(test)]
    pub(crate) fn filter_for_test(&self) -> String {
        self.filter.text.clone()
    }

    /// The columns the grid draws, for the window tests.
    #[cfg(test)]
    pub(crate) fn visible_columns_for_test(&self) -> Vec<usize> {
        self.visible_columns()
    }

    /// The width of a column of the grid, for the window tests.
    #[cfg(test)]
    pub(crate) fn column_width_for_test(&self, column: usize) -> f32 {
        self.column_width(column)
    }

    /// The page the tab shows, for the window tests.
    #[cfg(test)]
    pub(crate) fn page_for_test(&self) -> usize {
        self.page
    }

    #[cfg(test)]
    pub(crate) fn total_for_test(&self) -> Option<u64> {
        self.total
    }

    /// The row of the next page that Go to Row waits for, for the window tests.
    #[cfg(test)]
    pub(crate) fn pending_goto_for_test(&self) -> Option<usize> {
        self.pending_goto_row
    }

    #[cfg(test)]
    pub(crate) fn question_for_test(&self) -> Option<Question> {
        self.question.clone()
    }

    #[cfg(test)]
    pub(crate) fn editing_for_test(&self) -> bool {
        self.editing.is_some()
    }

    /// The hint above the grid for a table whose rows cannot be told apart, for the window
    /// tests.
    #[cfg(test)]
    pub(crate) fn hint_for_test(&self) -> Option<&'static str> {
        (!self.model.has_key() && !self.model.columns().is_empty()).then_some(NO_KEY_HINT)
    }

    #[cfg(test)]
    pub(crate) fn error_for_test(&self) -> Option<String> {
        self.error.clone()
    }

    #[cfg(test)]
    pub(crate) fn status_for_test(&self) -> Option<String> {
        self.status.clone()
    }

    /// Leaves a transaction open with no request in flight: the state of a transaction whose
    /// answer never came.
    #[cfg(test)]
    pub(crate) fn stall_submit_for_test(&mut self) {
        self.in_flight = None;
        self.submit = Some(Submit {
            steps: Vec::new(),
            next: 0,
            closing: false,
            failed: false,
            console_manual: false,
        });
    }

    /// Hands the view an answer of `request`, as if the request had just been sent.
    #[cfg(test)]
    pub(crate) fn event_for_test(
        &mut self,
        request: DataRequest,
        event: DataEvent,
        cx: &mut Context<Self>,
    ) {
        self.serial = self.serial.wrapping_add(1).max(1);
        let ticket = DataTicket {
            serial: self.serial,
            request,
        };
        self.in_flight = Some(ticket);
        self.event(ticket, event, cx);
    }

    #[cfg(test)]
    pub(crate) fn row_error_for_test(&self, row: usize) -> Option<String> {
        self.model
            .row(row)
            .and_then(|row| row.error().map(str::to_owned))
    }

    #[cfg(test)]
    pub(crate) fn model_for_test(&self) -> &DataModel {
        &self.model
    }

    #[cfg(test)]
    pub(crate) fn selected_for_test(&self) -> Option<(usize, usize)> {
        self.selected
    }

    /// Whether the grid is turned, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn transposed_for_test(&self) -> bool {
        self.transpose
    }

    /// Whether the value editor is open, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn value_editor_open_for_test(&self) -> bool {
        self.value_editor_open
    }

    /// The text that the value editor holds, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn value_editor_text_for_test(&self) -> String {
        self.value_editor_field.text.clone()
    }

    /// The statistics that the line under the grid shows, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn selection_stats_for_test(&self) -> SelectionStats {
        self.selection_stats()
    }

    /// Whether Undo has a step to take back, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn can_undo_for_test(&self) -> bool {
        self.can_undo()
    }

    /// Whether Redo has a step to repeat, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn can_redo_for_test(&self) -> bool {
        self.can_redo()
    }

    /// How many steps Undo keeps, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn undo_len_for_test(&self) -> usize {
        self.undo_stack.len()
    }

    /// How many steps Redo keeps, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn redo_len_for_test(&self) -> usize {
        self.redo_stack.len()
    }

    /// The estimated bytes of the snapshots of Undo, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn undo_bytes_for_test(&self) -> usize {
        self.undo_bytes
    }

    /// The estimated bytes of the snapshots of Redo, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn redo_bytes_for_test(&self) -> usize {
        self.redo_bytes
    }

    /// The byte limit of the history, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn history_bytes_limit_for_test() -> usize {
        HISTORY_BYTES_LIMIT
    }

    /// The number that the row at `row` shows, for the window tests.
    #[cfg(test)]
    pub(crate) fn number_for_test(&self, row: usize) -> usize {
        self.row_number(row)
    }

    /// The first column the rows are sorted by and whether it ascends, for the window tests.
    #[cfg(test)]
    pub(crate) fn sort_for_test(&self) -> Option<(String, bool)> {
        self.sorts.first().cloned()
    }

    /// The columns the rows are sorted by, in order, for the window tests.
    #[cfg(test)]
    pub(crate) fn sorts_for_test(&self) -> Vec<(String, bool)> {
        self.sorts.clone()
    }

    /// The horizontal offset of the rows, for the window tests. It is negative once the
    /// rows are scrolled to the right.
    #[cfg(test)]
    pub(crate) fn scroll_x_for_test(&self) -> f32 {
        f32::from(self.scroll.0.borrow().base_handle.offset().x)
    }

    /// Sets the horizontal offset of the rows, for the window tests. The next frame clamps it
    /// to the width that the grid can scroll.
    #[cfg(test)]
    pub(crate) fn scroll_sideways_for_test(&self, x: f32) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(px(x), handle.offset().y));
    }

    /// The table the tab writes to.
    fn table_ref(&self) -> TableRef {
        TableRef::new(self.table.schema.clone(), self.table.name.clone())
    }

    fn page_query(&self) -> PageQuery {
        PageQuery {
            table: self.table_ref(),
            filter: self.filter.text.clone(),
            sorts: self
                .sorts
                .iter()
                .map(|(name, ascending)| SortKey::new(name.clone(), *ascending))
                .collect(),
            key: self
                .key
                .iter()
                .filter_map(|index| self.table.columns.get(*index))
                .map(|column| column.name.clone())
                .collect(),
            offset: self.page * self.page_rows,
            limit: self.page_rows,
        }
    }

    /// Reads the page that the buttons, the filter and the sort name.
    fn load(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        if self.model.is_dirty() {
            self.status =
                Some("Submit or revert the changes before reading other rows.".to_owned());
            cx.notify();
            return;
        }
        self.pending_goto_row = None;
        self.pending_goto_column = None;
        self.clear_history();
        let query = self.page_query();
        self.rows_buffer.clear();
        self.error = None;
        self.editing = None;
        self.selected = None;
        self.anchor = None;
        self.rects.clear();
        self.drag = None;
        self.status = Some("Reading…".to_owned());
        let sql = query.sql(self.dialect);
        self.send(DataRequest::Page, sql, cx);
    }

    fn send(&mut self, request: DataRequest, sql: String, cx: &mut Context<Self>) {
        self.serial = self.serial.wrapping_add(1).max(1);
        let ticket = DataTicket {
            serial: self.serial,
            request,
        };
        self.in_flight = Some(ticket);
        let Some(panel) = self.panel.upgrade() else {
            self.in_flight = None;
            self.status = Some("The Database window is closed.".to_owned());
            cx.notify();
            return;
        };
        let reader = cx.entity();
        let source = self.source.clone();
        let max_rows = Some(self.page_rows);
        match self.database.clone() {
            Some(database) => panel.update(cx, |panel, cx| {
                panel.data_query_in(source, Some(database), sql, max_rows, ticket, reader, cx)
            }),
            None => panel.update(cx, |panel, cx| {
                panel.data_query(source, sql, max_rows, ticket, reader, cx)
            }),
        };
    }

    fn send_command(&mut self, request: DataRequest, command: DataCommand, cx: &mut Context<Self>) {
        self.serial = self.serial.wrapping_add(1).max(1);
        let ticket = DataTicket {
            serial: self.serial,
            request,
        };
        self.in_flight = Some(ticket);
        let Some(panel) = self.panel.upgrade() else {
            // Nothing answers a command of a closed window: the transaction ends with it, and
            // the line says so instead of staying silent.
            self.in_flight = None;
            self.submit = None;
            self.status = Some("The Database window is closed.".to_owned());
            cx.notify();
            return;
        };
        let reader = cx.entity();
        let source = self.source.clone();
        match self.database.clone() {
            Some(database) => panel.update(cx, |panel, cx| {
                panel.data_command_in(source, Some(database), command, ticket, reader, cx)
            }),
            None => panel.update(cx, |panel, cx| {
                panel.data_command(source, command, ticket, reader, cx)
            }),
        };
    }

    /// An answer of the connection. Only the request that is in flight counts: a page
    /// that the user has moved away from is dropped.
    pub(crate) fn event(&mut self, ticket: DataTicket, event: DataEvent, cx: &mut Context<Self>) {
        if self.in_flight != Some(ticket) {
            return;
        }
        match event {
            DataEvent::Columns(columns) => {
                if matches!(ticket.request, DataRequest::Page) {
                    self.columns = columns.clone();
                    if self.model.columns().is_empty() {
                        self.model = DataModel::with_key(columns, self.key.clone());
                        self.clear_history();
                    }
                }
            }
            DataEvent::Rows(rows) => {
                self.rows_buffer.extend(rows);
            }
            DataEvent::Done {
                update_count,
                cancelled,
            } => {
                // A stopped statement or transaction command leaves the transaction without an
                // answer it can go on with: it takes the way of an error, which rolls back or
                // restores the console, and not the way of a page that was stopped.
                if cancelled
                    && matches!(
                        ticket.request,
                        DataRequest::Statement(_)
                            | DataRequest::AutoCommit
                            | DataRequest::Commit
                            | DataRequest::Rollback
                    )
                {
                    self.event(
                        ticket,
                        DataEvent::Error("The statement was cancelled.".to_owned()),
                        cx,
                    );
                    return;
                }
                self.in_flight = None;
                if cancelled {
                    self.pending_goto_row = None;
                    self.pending_goto_column = None;
                    self.status = Some("The statement was cancelled.".to_owned());
                    cx.notify();
                    return;
                }
                if let DataRequest::Statement(index) = ticket.request {
                    if self.statement_wrote_one_row(index) && update_count != Some(1) {
                        self.row_count_failed(index, update_count, cx);
                        return;
                    }
                    if let Some(count) = update_count {
                        self.status = Some(format!("{count} row(s) changed."));
                    }
                    self.advance_submit(cx);
                    return;
                }
                match ticket.request {
                    DataRequest::Page => self.page_read(cx),
                    DataRequest::Count => {
                        self.total = self
                            .rows_buffer
                            .first()
                            .and_then(|row| row.first())
                            .and_then(count_of);
                        self.status = None;
                        cx.notify();
                    }
                    DataRequest::AutoCommit => {
                        if self.submit.is_some() {
                            self.advance_submit(cx);
                        } else if self.reload_after_commit {
                            self.reload_after_commit = false;
                            self.load(cx);
                        }
                    }
                    DataRequest::Statement(_) => {}
                    DataRequest::Commit => self.committed(cx),
                    DataRequest::Rollback => self.rolled_back(cx),
                }
            }
            DataEvent::Error(message) => {
                self.in_flight = None;
                self.pending_goto_row = None;
                self.pending_goto_column = None;
                match ticket.request {
                    DataRequest::Statement(index) => self.failed_submit(index, message, cx),
                    DataRequest::Commit | DataRequest::Rollback => {
                        // The transaction is still open, or the driver could not end it: the
                        // console goes back to its own mode, so auto-commit does not stay off.
                        self.reload_after_commit = false;
                        self.status = None;
                        self.error = Some(message);
                        self.restore_console(cx);
                    }
                    DataRequest::AutoCommit => {
                        let restore = self.submit.is_some();
                        self.reload_after_commit = false;
                        self.status = None;
                        self.error = Some(message);
                        if restore {
                            self.restore_console(cx);
                        } else {
                            cx.notify();
                        }
                    }
                    _ => {
                        self.status = None;
                        self.error = Some(message);
                        cx.notify();
                    }
                }
            }
        }
    }

    /// The page arrived: the rows go into the model and the count of the table follows.
    fn page_read(&mut self, cx: &mut Context<Self>) {
        let rows = self.align_rows();
        self.model.set_rows(rows);
        self.clear_history();
        self.selected = None;
        self.rects.clear();
        self.error = None;
        let pending_column = self.pending_goto_column.take();
        if let Some(row) = self.pending_goto_row.take() {
            if row < self.model.row_count() {
                let visible = self.visible_columns();
                let column = pending_column
                    .filter(|column| visible.contains(column))
                    .or_else(|| visible.first().copied())
                    .unwrap_or(0);
                self.select_cell(row, column);
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            } else {
                let number = self.page * self.page_rows + row + 1;
                self.error = Some(format!("Row {number} is not in the loaded rows."));
            }
            cx.notify();
        }
        let query = self.page_query();
        self.send(DataRequest::Count, query.count_sql(self.dialect), cx);
    }

    /// Puts every value under the column of the schema with the same name. A name the
    /// result does not keep takes its place, so a renamed column still lines up.
    fn align_rows(&mut self) -> Vec<Vec<Value>> {
        let model_columns = self.model.columns();
        let rows = std::mem::take(&mut self.rows_buffer);
        if model_columns.is_empty() || self.columns.is_empty() {
            return rows;
        }
        rows.into_iter()
            .map(|row| {
                model_columns
                    .iter()
                    .enumerate()
                    .map(|(index, column)| {
                        let at = self
                            .columns
                            .iter()
                            .position(|found| found.name == column.name)
                            .or_else(|| {
                                self.columns
                                    .iter()
                                    .position(|found| found.name.eq_ignore_ascii_case(&column.name))
                            })
                            .unwrap_or(index);
                        row.get(at).cloned().unwrap_or(Value::Null)
                    })
                    .collect()
            })
            .collect()
    }

    fn submit(&mut self, closing: bool, cx: &mut Context<Self>) {
        if self.is_read_only() {
            self.status = self.read_only_reason();
            cx.notify();
            return;
        }
        // A cell that is still being edited takes the click as the end of its edit, so the
        // save would miss the text. The text is accepted first, as Enter accepts it.
        if self.editing.is_some() {
            self.accept_edit(cx);
            if self.editing.is_some() {
                self.status =
                    Some("The cell being edited is not saved; nothing was submitted.".to_owned());
                cx.notify();
                return;
            }
        }
        if self.submit.is_some() {
            self.submit_running(closing, cx);
            return;
        }
        let plan: Plan = self.model.plan(self.dialect, &self.table_ref());
        if let Some(error) = plan.error {
            self.error = Some(error);
            cx.notify();
            return;
        }
        if plan.statements.is_empty() {
            self.status = Some("There are no changes to submit.".to_owned());
            cx.notify();
            return;
        }
        let (open, console_manual, source) = self.console_state(cx);
        if open {
            self.question = Some(Question::Console {
                source,
                closing,
                console_manual,
            });
            cx.notify();
            return;
        }
        self.start_submit(closing, console_manual, cx);
    }

    /// A click while the transaction of this tab is open. A close that waits for it closes the
    /// tab once it commits. When an answer is awaited, the click says so; when none is, the
    /// answer was lost, and the transaction is rolled back so that the next click starts again.
    fn submit_running(&mut self, closing: bool, cx: &mut Context<Self>) {
        if let Some(submit) = &mut self.submit {
            submit.closing |= closing;
        }
        if self.in_flight.is_some() {
            self.status = Some("A transaction is running; wait for its answer.".to_owned());
            cx.notify();
            return;
        }
        self.error =
            Some("The transaction lost its answer and was rolled back; submit again.".to_owned());
        self.send_command(DataRequest::Rollback, DataCommand::Rollback, cx);
    }

    /// What the console of the source holds before the table writes: whether it has a
    /// transaction to commit with the table, the mode it is in, and its name.
    fn console_state(&self, cx: &App) -> (bool, bool, String) {
        let Some(panel) = self.panel.upgrade() else {
            return (false, false, self.source.to_string());
        };
        let panel = panel.read(cx);
        let (open, manual) = match self.database.as_deref() {
            Some(database) => (
                panel.has_open_transaction_in(&self.source, Some(database)),
                panel.console_manual_in(&self.source, Some(database)),
            ),
            None => (
                panel.has_open_transaction(&self.source),
                panel.console_manual(&self.source),
            ),
        };
        (open, manual, panel.source_title(&self.source))
    }

    /// Reads the plan and starts the transaction; the console is put back into
    /// `console_manual` once the transaction ends.
    fn start_submit(&mut self, closing: bool, console_manual: bool, cx: &mut Context<Self>) {
        let plan: Plan = self.model.plan(self.dialect, &self.table_ref());
        if let Some(error) = plan.error {
            self.error = Some(error);
            cx.notify();
            return;
        }
        if plan.statements.is_empty() {
            self.status = Some("There are no changes to submit.".to_owned());
            cx.notify();
            return;
        }
        self.error = None;
        self.status = Some(format!("Saving {} statement(s)…", plan.statements.len()));
        self.submit = Some(Submit {
            steps: plan.statements,
            next: 0,
            closing,
            failed: false,
            console_manual,
        });
        self.send_command(DataRequest::AutoCommit, DataCommand::AutoCommit(false), cx);
    }

    /// Whether the statement at `index` names one row, so the driver must report one.
    fn statement_wrote_one_row(&self, index: usize) -> bool {
        self.submit
            .as_ref()
            .and_then(|submit| submit.steps.get(index))
            .is_some_and(|statement| statement.one_row)
    }

    /// A statement of the transaction reported another number of rows than the one it named:
    /// the row went away, or the matching found several. The whole transaction rolls back,
    /// because a part of it is not what the user saw.
    fn row_count_failed(&mut self, index: usize, count: Option<u64>, cx: &mut Context<Self>) {
        let Some(submit) = &mut self.submit else {
            return;
        };
        let message = match count {
            Some(count) if count > 1 => format!("{count} rows matched; nothing was saved."),
            _ => "The row changed or was deleted; nothing was saved.".to_owned(),
        };
        submit.failed = true;
        if let Some(row) = submit.steps.get(index).and_then(|statement| statement.row) {
            self.model.set_error(row, Some(message.clone()));
        }
        self.status = None;
        self.error = Some(message);
        self.send_command(DataRequest::Rollback, DataCommand::Rollback, cx);
    }

    /// Auto-commit is off and the transaction is open: the next statement or the commit.
    fn advance_submit(&mut self, cx: &mut Context<Self>) {
        let Some(submit) = &mut self.submit else {
            return;
        };
        if submit.failed {
            self.send_command(DataRequest::Rollback, DataCommand::Rollback, cx);
            return;
        }
        let statement = submit.steps.get(submit.next).cloned();
        if let Some(statement) = statement {
            let index = submit.next;
            submit.next += 1;
            self.send(DataRequest::Statement(index), statement.sql, cx);
            return;
        }
        self.send_command(DataRequest::Commit, DataCommand::Commit, cx);
    }

    /// A statement of the transaction failed: the error goes to its row and the whole
    /// transaction rolls back, so the database keeps what it had.
    fn failed_submit(&mut self, index: usize, message: String, cx: &mut Context<Self>) {
        let Some(submit) = &mut self.submit else {
            self.error = Some(message);
            cx.notify();
            return;
        };
        submit.failed = true;
        if let Some(statement) = submit.steps.get(index)
            && let Some(row) = statement.row
        {
            self.model.set_error(row, Some(message.clone()));
        }
        // The line of "Saving…" would stay over the error otherwise.
        self.status = None;
        self.error = Some(message);
        self.send_command(DataRequest::Rollback, DataCommand::Rollback, cx);
    }

    fn committed(&mut self, cx: &mut Context<Self>) {
        let closing = self.submit.as_ref().is_some_and(|submit| submit.closing);
        self.status = Some("The changes are saved.".to_owned());
        // The rows are the table's now: the next page replaces them without a question.
        self.model.revert();
        self.clear_history();
        self.error = None;
        self.reload_after_commit = !closing;
        // The console goes back to the mode it had, rather than to auto-commit: a user who
        // worked in Manual stays there.
        self.restore_console(cx);
        if closing {
            self.close(cx);
        }
    }

    fn rolled_back(&mut self, cx: &mut Context<Self>) {
        self.reload_after_commit = false;
        if self.error.is_none() {
            self.status = Some("The changes are rolled back.".to_owned());
        }
        // The console goes back to its own mode, and the rows keep their edits: the user
        // can fix the row and submit again.
        self.restore_console(cx);
    }

    /// Ends the table transaction and puts the console into the mode it had before it: in
    /// Manual it stays without auto-commit, and otherwise auto-commit comes back on, even
    /// when the commit or the rollback failed.
    fn restore_console(&mut self, cx: &mut Context<Self>) {
        let Some(submit) = self.submit.take() else {
            cx.notify();
            return;
        };
        self.send_command(
            DataRequest::AutoCommit,
            DataCommand::AutoCommit(!submit.console_manual),
            cx,
        );
    }

    /// Asks whether the tab may close; the question stays over the tab until answered.
    pub(crate) fn ask_to_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.submit.is_some() {
            self.question = Some(Question::Unsaved);
            cx.notify();
            return false;
        }
        if !self.model.is_dirty() {
            return true;
        }
        self.question = Some(Question::Unsaved);
        cx.notify();
        false
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let (Some(window), path) = (self.window, self.path.clone()) else {
            return;
        };
        // The guard of the tab asks the view again, so the close waits for this update.
        cx.defer(move |cx| {
            let _ = window.update(cx, |workspace, window, cx| {
                workspace.close_tab_of(&path, window, cx);
            });
        });
    }

    /// Whether a transaction is running, which keeps the rows still until it answers.
    fn busy(&mut self, cx: &mut Context<Self>) -> bool {
        if self.submit.is_none() {
            return false;
        }
        self.status = Some("A transaction is running; wait for its answer.".to_owned());
        cx.notify();
        true
    }

    fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.undo_bytes = 0;
        self.redo_bytes = 0;
    }

    /// Drops the oldest undo snapshots until `incoming` fits in both the step and the byte
    /// limit. A stack that is empty takes the snapshot whatever its size, so one oversized
    /// step still leaves an Undo to take back.
    fn trim_undo(&mut self, incoming: usize) {
        while !self.undo_stack.is_empty()
            && (self.undo_stack.len() >= HISTORY_LIMIT
                || self.undo_bytes.saturating_add(incoming) > HISTORY_BYTES_LIMIT)
        {
            if let Some(old) = self.undo_stack.pop_front() {
                self.undo_bytes = self.undo_bytes.saturating_sub(old.bytes);
            }
        }
    }

    /// Drops the oldest redo snapshots until `incoming` fits in both limits.
    fn trim_redo(&mut self, incoming: usize) {
        while !self.redo_stack.is_empty()
            && (self.redo_stack.len() >= HISTORY_LIMIT
                || self.redo_bytes.saturating_add(incoming) > HISTORY_BYTES_LIMIT)
        {
            if let Some(old) = self.redo_stack.pop_front() {
                self.redo_bytes = self.redo_bytes.saturating_sub(old.bytes);
            }
        }
    }

    fn push_undo(&mut self, model: DataModel, bytes: usize) {
        self.trim_undo(bytes);
        self.undo_bytes = self.undo_bytes.saturating_add(bytes);
        self.undo_stack.push_back(HistoryEntry { model, bytes });
    }

    fn push_redo(&mut self, model: DataModel, bytes: usize) {
        self.trim_redo(bytes);
        self.redo_bytes = self.redo_bytes.saturating_add(bytes);
        self.redo_stack.push_back(HistoryEntry { model, bytes });
    }

    /// Keeps `before` as the step that Undo takes back when the edit changed the model. An
    /// edit that left the model as it was adds no step and keeps Redo.
    fn remember_change(&mut self, before: DataModel) {
        if self.model == before {
            return;
        }
        let bytes = before.approx_bytes();
        self.push_undo(before, bytes);
        self.redo_stack.clear();
        self.redo_bytes = 0;
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        if self.editing.is_some() || self.is_read_only() {
            return;
        }
        let Some(previous) = self.undo_stack.pop_back() else {
            return;
        };
        self.undo_bytes = self.undo_bytes.saturating_sub(previous.bytes);
        let current = std::mem::replace(&mut self.model, previous.model);
        let bytes = current.approx_bytes();
        self.push_redo(current, bytes);
        self.after_history_step("Undone.", cx);
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        if self.editing.is_some() || self.is_read_only() {
            return;
        }
        let Some(next) = self.redo_stack.pop_back() else {
            return;
        };
        self.redo_bytes = self.redo_bytes.saturating_sub(next.bytes);
        let current = std::mem::replace(&mut self.model, next.model);
        let bytes = current.approx_bytes();
        self.push_undo(current, bytes);
        self.after_history_step("Redone.", cx);
    }

    /// Brings the view back to the model that Undo or Redo restored: the selection stays
    /// on the cells the model still has, the error clears and the value editor follows.
    fn after_history_step(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.error = None;
        self.status = Some(message.to_owned());
        self.drag = None;
        self.clamp_selection();
        if self.value_editor_open {
            self.value_editor_cell = None;
            self.refresh_value_editor();
        }
        cx.notify();
    }

    fn clamp_selection(&mut self) {
        let rows = self.model.row_count();
        let columns = self.model.columns().len();
        if rows == 0 || columns == 0 {
            self.selected = None;
            self.anchor = None;
            self.rects.clear();
            self.drag = None;
            return;
        }
        let clamp = |(row, column): (usize, usize)| (row.min(rows - 1), column.min(columns - 1));
        self.selected = self.selected.map(clamp);
        self.anchor = self.anchor.map(clamp);
        for span in &mut self.rects {
            span.top = span.top.min(rows - 1);
            span.bottom = span.bottom.min(rows - 1);
            span.left = span.left.min(columns - 1);
            span.right = span.right.min(columns - 1);
        }
        if self.rects.is_empty()
            && let Some(cell) = self.selected
        {
            self.rects = vec![Span::new(Pick::Cells, cell, cell)];
        }
    }

    fn revert_all(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        let before = self.model.clone();
        self.model.revert();
        self.remember_change(before);
        self.clamp_selection();
        self.submit = None;
        self.error = None;
        self.status = Some("The changes are reverted.".to_owned());
        cx.notify();
    }

    fn set_null(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        let Some((row, column)) = self.selected else {
            return;
        };
        if self.is_read_only() || !self.model.is_editable_column(column) {
            self.status = Some("This cell cannot be changed.".to_owned());
            cx.notify();
            return;
        }
        let existing = self
            .model
            .row(row)
            .is_some_and(|found| found.kind() == RowKind::Existing);
        if existing && !self.model.has_key() {
            self.status = Some(NO_KEY_HINT.to_owned());
            cx.notify();
            return;
        }
        let before = self.model.clone();
        match self.model.set_null(row, column) {
            Ok(()) => {
                self.remember_change(before);
                self.error = None;
            }
            Err(text) => self.error = Some(text),
        }
        cx.notify();
    }

    /// Pastes the text of the clipboard as a block of cells from the selected cell down and to
    /// the right. A read-only table, a table without a key on its existing rows, a column that
    /// is binary and a block wider than the columns that are left keep the model as it was.
    /// The model applies the block to a copy, so a value that does not fit its column leaves
    /// every cell unchanged.
    fn paste(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        if self.is_read_only() {
            self.error = None;
            self.status = self.read_only_reason();
            cx.notify();
            return;
        }
        let Some((row, column)) = self.selected else {
            self.error = None;
            self.status = Some("Select a cell to paste into.".to_owned());
            cx.notify();
            return;
        };
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        if text.is_empty() {
            self.error = None;
            self.status = Some("The clipboard is empty.".to_owned());
            cx.notify();
            return;
        }
        let block = match parse_paste(&text) {
            Ok(block) => block,
            Err(message) => {
                self.error = Some(message);
                self.status = None;
                cx.notify();
                return;
            }
        };
        let width = block.iter().map(Vec::len).max().unwrap_or(0);
        if block.is_empty() || width == 0 {
            self.error = None;
            self.status = Some("The clipboard is empty.".to_owned());
            cx.notify();
            return;
        }
        let columns = self.model.columns().len();
        if column >= columns || column + width > columns {
            let left = columns.saturating_sub(column);
            self.error = Some(format!(
                "The pasted block is {width} column(s) wide, but only {left} column(s) are \
                 left from the selected cell."
            ));
            self.status = None;
            cx.notify();
            return;
        }
        if (column..column + width).any(|index| !self.model.is_editable_column(index)) {
            self.error = None;
            self.status =
                Some("The pasted block covers a binary column, which cannot take text.".to_owned());
            cx.notify();
            return;
        }
        let touches_existing = (0..block.len()).any(|offset| {
            self.model
                .row(row + offset)
                .is_some_and(|found| found.kind() != RowKind::New)
        });
        if touches_existing && !self.model.has_key() {
            self.error = None;
            self.status = Some(NO_KEY_HINT.to_owned());
            cx.notify();
            return;
        }
        match self.model.with_paste_cells(row, column, &block) {
            Ok(next) => {
                let before = std::mem::replace(&mut self.model, next);
                self.remember_change(before);
                let end = (row + block.len() - 1, column + width - 1);
                self.anchor = Some((row, column));
                self.selected = Some(end);
                self.rects = vec![Span::new(Pick::Cells, (row, column), end)];
                self.drag = None;
                self.error = None;
                self.status = Some(format!(
                    "Pasted {} row(s) × {width} column(s); Submit saves them.",
                    block.len()
                ));
                self.scroll.scroll_to_item(end.0, ScrollStrategy::Nearest);
                cx.notify();
            }
            Err(message) => {
                self.error = Some(message);
                self.status = None;
                cx.notify();
            }
        }
    }

    fn add_row(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        if self.is_read_only() {
            self.status = self.read_only_reason();
            cx.notify();
            return;
        }
        let before = self.model.clone();
        let row = self.model.add_row();
        self.remember_change(before);
        self.select_cell(row, 0);
        self.scroll.scroll_to_item(row, ScrollStrategy::Bottom);
        cx.notify();
    }

    /// Copies the selected rows below themselves. The key columns stay empty, so the
    /// database fills an auto-increment key and any other key is typed before Submit.
    fn clone_row(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        if self.is_read_only() {
            self.status = self.read_only_reason();
            cx.notify();
            return;
        }
        let rows = self.selected_rows();
        if rows.is_empty() {
            return;
        }
        let before = self.model.clone();
        let copies = self.model.clone_rows(&rows);
        let Some(&at) = copies.last() else {
            return;
        };
        self.remember_change(before);
        self.select_cell(at, 0);
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        self.error = None;
        self.status = Some(if rows.len() == 1 {
            "The row is copied; Submit saves it.".to_owned()
        } else {
            format!("Copied {} row(s); Submit saves them.", rows.len())
        });
        cx.notify();
    }

    /// The rows an edit of rows acts on: every row of the rectangles that pick rows, or
    /// the row of the caret when the selection holds cells or columns instead.
    fn selected_rows(&self) -> Vec<usize> {
        let total = self.model.row_count();
        if total == 0 {
            return Vec::new();
        }
        let picks_rows = self.rects.iter().any(|span| span.pick == Pick::Rows);
        if !picks_rows {
            return self
                .selected
                .map(|(row, _)| row)
                .filter(|&row| row < total)
                .into_iter()
                .collect();
        }
        let mut rows: Vec<usize> = self
            .rects
            .iter()
            .filter(|span| span.pick == Pick::Rows)
            .flat_map(|span| span.top.min(total - 1)..=span.bottom.min(total - 1))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// The condition of the selected cell for the filter field, when a cell is selected.
    fn selected_condition(&self) -> Option<String> {
        let (row, column) = self.selected?;
        let value = self.model.row(row)?.cell(column)?;
        let name = self.model.columns().get(column)?.name.as_str();
        Some(where_condition(self.dialect, name, value))
    }

    /// Puts a condition into the filter field and reads the first page with it.
    fn filter_by_value(&mut self, condition: String, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        self.filter = TextField::from_text(condition);
        self.filter_active = false;
        self.page = 0;
        self.load(cx);
    }

    /// Moves the caret to the cell of row `row` (1-based) in the first visible column, or
    /// keeps the visible column it was in. A row on another page reads that page first.
    pub(crate) fn go_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if row == 0 {
            self.status = None;
            self.error = Some("The row number starts at 1.".to_owned());
            cx.notify();
            return;
        }
        let index = row - 1;
        let target_page = index / self.page_rows;
        let page_index = index - target_page * self.page_rows;
        if target_page == self.page && page_index < self.model.row_count() {
            self.pending_goto_row = None;
            self.pending_goto_column = None;
            self.error = None;
            self.status = None;
            let column = self.goto_column();
            self.select_cell(page_index, column);
            self.scroll
                .scroll_to_item(page_index, ScrollStrategy::Nearest);
            cx.notify();
            return;
        }
        let Some(total) = self.total else {
            self.status = None;
            self.error = Some("The number of rows is not known yet.".to_owned());
            cx.notify();
            return;
        };
        if row as u64 > total {
            self.status = None;
            self.error = Some(format!("The table has only {total} row(s)."));
            cx.notify();
            return;
        }
        if self.busy(cx) {
            return;
        }
        if self.model.is_dirty() {
            self.status = None;
            self.error = Some("Submit or revert the changes before reading other rows.".to_owned());
            cx.notify();
            return;
        }
        let column = self.goto_column();
        self.page = target_page;
        self.load(cx);
        if self.in_flight.is_some() {
            self.pending_goto_row = Some(page_index);
            self.pending_goto_column = Some(column);
        }
        cx.notify();
    }

    /// The column that Go to Row keeps on the selected cell: the current one while it is
    /// drawn, and otherwise the first drawn column.
    fn goto_column(&self) -> usize {
        let visible = self.visible_columns();
        self.selected
            .map(|(_, column)| column)
            .filter(|column| visible.contains(column))
            .or_else(|| visible.first().copied())
            .unwrap_or(0)
    }

    /// Opens the Go to Row window over the workspace.
    fn show_goto_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let view = cx.entity();
        let on_go: GoToRow = Arc::new(move |row, _window, cx| {
            view.update(cx, |view, cx| view.go_to_row(row, cx));
        });
        let total = self.total;
        let loaded = self.model.row_count();
        workspace.update(cx, |workspace, cx| {
            GoToRowModal::show(total, loaded, on_go, workspace, window, cx);
        });
    }

    /// The columns the grid draws, in order. A turned grid draws every column.
    fn visible_columns(&self) -> Vec<usize> {
        if self.transpose {
            return (0..self.columns.len()).collect();
        }
        (0..self.columns.len())
            .filter(|column| !self.hidden_columns.contains(column))
            .collect()
    }

    /// The width of a column of the result: the one the user dragged or fitted, or the
    /// default width of a cell.
    fn column_width(&self, column: usize) -> f32 {
        self.column_widths
            .get(&column)
            .copied()
            .unwrap_or(CELL_WIDTH)
    }

    /// Sets the width of `column`, within the limits of a column.
    fn set_column_width(&mut self, column: usize, width: f32) {
        self.column_widths
            .insert(column, width.clamp(COLUMN_MIN_WIDTH, COLUMN_MAX_WIDTH));
    }

    /// The total width of the columns the grid draws, which is the width the rows scroll
    /// across.
    fn columns_width(&self) -> f32 {
        self.visible_columns()
            .into_iter()
            .map(|column| self.column_width(column))
            .sum()
    }

    /// The column the normal grid draws at the position `x` of its content, clamped to the
    /// last one, and the width of that column.
    fn column_at(&self, x: f32) -> (usize, f32) {
        let mut left = 0.;
        let mut last = None;
        for column in self.visible_columns() {
            let width = self.column_width(column);
            if x < left + width {
                return (column, width);
            }
            left += width;
            last = Some((column, width));
        }
        last.unwrap_or((0, CELL_WIDTH))
    }

    /// Starts dragging the right edge of the header of `column` from `position`.
    fn start_column_resize(
        &mut self,
        column: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.transpose || self.hidden_columns.contains(&column) {
            return;
        }
        self.end_drag();
        self.column_resize = Some(ColumnResize {
            column,
            start_x: f32::from(position.x),
            width: self.column_width(column),
        });
        cx.notify();
    }

    /// Moves the width of the column of the drag by the distance the pointer moved from
    /// where the drag started.
    fn drag_column_resize(&mut self, position: Point<Pixels>) {
        let Some(resize) = self.column_resize else {
            return;
        };
        let width = resize.width + (f32::from(position.x) - resize.start_x);
        self.set_column_width(resize.column, width);
    }

    /// Ends the drag of a column edge.
    fn end_column_resize(&mut self) {
        self.column_resize = None;
    }

    /// Fits the width of `column` to its header and the loaded values: the longest text
    /// of the header and the cells times the font size, plus their paddings, within the
    /// limits of a column.
    fn auto_fit_column(&mut self, column: usize, window: &Window, cx: &mut Context<Self>) {
        if self.transpose || self.hidden_columns.contains(&column) {
            return;
        }
        let Some(name) = self.columns.get(column).map(|found| found.name.clone()) else {
            return;
        };
        let style = window.text_style();
        let font_size = f32::from(style.font_size.to_pixels(window.rem_size()));
        let text_width = |text: &str| {
            let widest = text
                .lines()
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(0);
            widest as f32 * font_size * AUTO_FIT_CHAR_WIDTH
        };
        // The header holds its name and the sort icon, with the padding and the gap between
        // them, and the handle strip at the right edge.
        let mut needed = SPACE_S + SPACE_L + text_width(&name) + SPACE_S + ROW_HEIGHT;
        for row in 0..self.model.row_count() {
            if let Some(value) = self.model.row(row).and_then(|found| found.cell(column)) {
                needed = needed.max(SPACE_S * 2. + text_width(&value.text()));
            }
        }
        self.set_column_width(column, needed.round());
        cx.notify();
    }

    /// Hides a column of the grid. The last column that is drawn stays.
    fn hide_column(&mut self, column: usize, cx: &mut Context<Self>) {
        if column >= self.columns.len() || self.visible_columns().len() <= 1 {
            return;
        }
        if self.hidden_columns.insert(column) {
            self.after_columns_changed(cx);
        }
    }

    /// Draws a hidden column again.
    fn show_column(&mut self, column: usize, cx: &mut Context<Self>) {
        if self.hidden_columns.remove(&column) {
            cx.notify();
        }
    }

    /// Hides a drawn column or draws a hidden one, as the Columns menu asks.
    fn toggle_column(&mut self, column: usize, cx: &mut Context<Self>) {
        if self.hidden_columns.contains(&column) {
            self.show_column(column, cx);
        } else {
            self.hide_column(column, cx);
        }
    }

    /// Draws every column again.
    fn show_all_columns(&mut self, cx: &mut Context<Self>) {
        if !self.hidden_columns.is_empty() {
            self.hidden_columns.clear();
            cx.notify();
        }
    }

    /// Keeps the caret on a column that is still drawn once a column is hidden, and turns a
    /// selection that reached the hidden column into the caret cell.
    fn after_columns_changed(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_columns();
        if visible.is_empty() {
            self.hidden_columns.clear();
            cx.notify();
            return;
        }
        let last_row = self.model.row_count().saturating_sub(1);
        let selected_hidden = self
            .selected
            .is_some_and(|(_, column)| self.hidden_columns.contains(&column));
        let reaches_hidden = self.rects.iter().any(|span| {
            (span.left..=span.right).any(|column| self.hidden_columns.contains(&column))
        });
        if selected_hidden || reaches_hidden {
            let (row, column) = self.selected.unwrap_or((0, 0));
            let column = if self.hidden_columns.contains(&column) {
                visible
                    .iter()
                    .copied()
                    .find(|shown| *shown > column)
                    .unwrap_or(visible[0])
            } else {
                column
            };
            self.select_cell(row.min(last_row), column);
        }
        cx.notify();
    }

    /// Opens the Database tree on the table of this tab and puts the cursor on its row.
    fn reveal_in_tree(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.panel.upgrade() else {
            return;
        };
        let source = self.source.clone();
        let database = self.database.clone();
        let table = self.table.clone();
        panel.update(cx, |panel, cx| {
            panel.reveal_table(source, database, &table, cx)
        });
    }

    /// The table, the column and the value the selected cell points at, when the column is
    /// one half of a single-column foreign key. The row the key names is the one DataGrip
    /// opens on `Go to Referenced Row`.
    fn referenced_row_target(&self) -> Option<(String, String, Value)> {
        let (row, column) = self.selected?;
        let name = self.columns.get(column)?.name.clone();
        let key = self.table.foreign_keys.iter().find(|key| {
            key.columns.len() == 1
                && key.columns[0].eq_ignore_ascii_case(&name)
                && key.referenced_columns.len() == 1
        })?;
        let value = self.model.row(row)?.cell(column)?.clone();
        if matches!(value, Value::Null) {
            return None;
        }
        Some((
            key.referenced_table.clone(),
            key.referenced_columns[0].clone(),
            value,
        ))
    }

    /// Opens the row the selected cell points at: the table of the foreign key, filtered by
    /// the value of the cell, as DataGrip does on `Go to Referenced Row`.
    fn go_to_referenced_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((table, target_column, value)) = self.referenced_row_target() else {
            self.status = Some("The cell holds no reference to a row of another table.".to_owned());
            cx.notify();
            return;
        };
        let condition = where_condition(self.dialect, &target_column, &value);
        let source = self.source.clone();
        let database = self.database.clone();
        let schema = self.table.schema.clone();
        let Some(panel) = self.panel.upgrade() else {
            return;
        };
        panel.update(cx, |panel, cx| {
            panel.open_data_where(source, database, schema, table, condition, window, cx)
        });
    }

    /// The tables whose foreign key points at the selected cell, when the cell holds a value
    /// and the column is a key of its table.
    fn referencing_candidates(&self, cx: &App) -> Vec<database::ReferencingTable> {
        let Some((row, column)) = self.selected else {
            return Vec::new();
        };
        if self.transpose {
            return Vec::new();
        }
        let Some(name) = self.columns.get(column).map(|column| column.name.clone()) else {
            return Vec::new();
        };
        let Some(value) = self.model.row(row).and_then(|row| row.cell(column)) else {
            return Vec::new();
        };
        if matches!(value, Value::Null) {
            return Vec::new();
        }
        let Some(panel) = self.panel.upgrade() else {
            return Vec::new();
        };
        panel.read_with(cx, |panel, _| {
            panel.referencing_tables_for(
                &self.source,
                self.database.as_deref(),
                &self.table.name,
                &name,
            )
        })
    }

    /// Opens the rows that reference the selected cell: the only table that references it
    /// opens with the condition of its key in the filter field, and several tables ask which
    /// one in the Referencing Rows window, as DataGrip keeps `Find Referencing Rows`.
    fn find_referencing_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, column)) = self.selected else {
            return;
        };
        if self.transpose {
            return;
        }
        let Some(name) = self.columns.get(column).map(|column| column.name.clone()) else {
            return;
        };
        let Some(value) = self
            .model
            .row(row)
            .and_then(|row| row.cell(column))
            .cloned()
        else {
            return;
        };
        if matches!(value, Value::Null) {
            self.status = Some("A NULL value references no row.".to_owned());
            cx.notify();
            return;
        }
        let Some(panel) = self.panel.upgrade() else {
            return;
        };
        let source = self.source.clone();
        let database = self.database.clone();
        let table = self.table.name.clone();
        let candidates = panel.read_with(cx, |panel, _| {
            panel.referencing_tables_for(&source, database.as_deref(), &table, &name)
        });
        if candidates.is_empty() {
            self.status = Some(format!("No table references {table}.{name}."));
            cx.notify();
            return;
        }
        if candidates.len() == 1 {
            let candidate = candidates[0].clone();
            let condition = where_condition(self.dialect, &candidate.column, &value);
            panel.update(cx, |panel, cx| {
                panel.open_data_where(
                    source,
                    database,
                    candidate.schema,
                    candidate.table,
                    condition,
                    window,
                    cx,
                )
            });
            return;
        }
        panel.update(cx, |panel, cx| {
            panel.show_referencing_rows(source, database, candidates, value, cx)
        });
    }

    fn delete_row(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        if self.is_read_only() {
            self.status = self.read_only_reason();
            cx.notify();
            return;
        }
        let rows = self.selected_rows();
        if rows.is_empty() {
            return;
        }
        let existing = rows.iter().any(|&row| {
            self.model
                .row(row)
                .is_some_and(|found| found.kind() == RowKind::Existing)
        });
        if existing && !self.model.has_key() {
            self.status = Some(NO_KEY_HINT.to_owned());
            cx.notify();
            return;
        }
        let before = self.model.clone();
        self.model.delete_rows(&rows);
        self.remember_change(before);
        let left = self.model.row_count();
        let columns = self.model.columns().len();
        if left > 0 && columns > 0 {
            let row = rows[0].min(left - 1);
            let column = self
                .selected
                .map(|(_, column)| column)
                .unwrap_or(0)
                .min(columns - 1);
            self.selected = Some((row, column));
            self.anchor = self.selected;
            self.rects = vec![Span::new(Pick::Cells, (row, column), (row, column))];
        } else {
            self.selected = None;
            self.anchor = None;
            self.rects.clear();
        }
        self.drag = None;
        self.error = None;
        self.status = Some(format!("Deleted {} row(s); Submit saves them.", rows.len()));
        cx.notify();
    }

    fn begin_edit(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        // A double click inside the cell being edited selects a word of it: the editor stays.
        if self
            .editing
            .as_ref()
            .is_some_and(|editing| editing.row == row && editing.column == column)
        {
            return;
        }
        if self.busy(cx) {
            return;
        }
        if self.is_read_only() || !self.model.is_editable_column(column) {
            self.status = Some(if self.is_read_only() {
                self.read_only_reason().unwrap_or_default()
            } else {
                "A binary value has no text to edit.".to_owned()
            });
            cx.notify();
            return;
        }
        let existing = self
            .model
            .row(row)
            .is_some_and(|found| found.kind() == RowKind::Existing);
        if existing && !self.model.has_key() {
            self.status = Some(NO_KEY_HINT.to_owned());
            cx.notify();
            return;
        }
        let Some(found) = self.model.row(row) else {
            return;
        };
        let text = match found.cell(column) {
            Some(Value::Null) | None => String::new(),
            Some(value) => value.text(),
        };
        self.select_cell(row, column);
        self.editing = Some(Editing {
            row,
            column,
            field: TextField::from_text(text),
        });
        self.error = None;
        cx.notify();
    }

    fn accept_edit(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        let before = self.model.clone();
        match self
            .model
            .set_text(editing.row, editing.column, &editing.field.text)
        {
            Ok(()) => {
                self.remember_change(before);
                self.error = None;
                self.selected = Some((editing.row, editing.column));
            }
            Err(text) => {
                self.error = Some(text);
                self.editing = Some(editing);
            }
        }
        cx.notify();
    }

    fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        cx.notify();
    }

    /// Selects one cell: it is the caret, the anchor and the only rectangle.
    fn select_cell(&mut self, row: usize, column: usize) {
        self.selected = Some((row, column));
        self.anchor = Some((row, column));
        self.rects = vec![Span::new(Pick::Cells, (row, column), (row, column))];
        self.drag = None;
    }

    /// Selects every loaded row, as Ctrl+A and a click on the corner of the grid do. The
    /// selection is of rows, so a copy of it has no names of the columns.
    fn select_all(&mut self, cx: &mut Context<Self>) {
        let rows = self.model.row_count();
        let columns = self.model.columns().len();
        if rows == 0 || columns == 0 {
            return;
        }
        self.rects = vec![Span {
            top: 0,
            bottom: rows - 1,
            left: 0,
            right: columns - 1,
            pick: Pick::Rows,
        }];
        self.anchor = Some((0, 0));
        self.selected = Some(self.selected.unwrap_or((0, 0)));
        self.drag = None;
        cx.notify();
    }

    /// The cell that a press of `pick` names. A row keeps the column of the anchor, and a
    /// column keeps its row, so that the anchor still gives Shift an end to draw from.
    fn picked(&self, pick: Pick, row: usize, column: usize) -> (usize, usize) {
        let (anchor_row, anchor_column) = self.anchor.unwrap_or((0, 0));
        match pick {
            Pick::Cells => (row, column),
            Pick::Rows => (row, anchor_column),
            Pick::Columns => (anchor_row, column),
        }
    }

    /// The rectangle that `pick` draws from `from` to `to`. A row or a column reaches across
    /// the whole table, so only its own row or column decides it.
    fn span(&self, pick: Pick, from: (usize, usize), to: (usize, usize)) -> Span {
        let last_row = self.model.row_count().saturating_sub(1);
        let last_column = self.model.columns().len().saturating_sub(1);
        match pick {
            Pick::Cells => Span::new(pick, from, to),
            Pick::Rows => Span {
                top: from.0.min(to.0),
                bottom: from.0.max(to.0),
                left: 0,
                right: last_column,
                pick,
            },
            Pick::Columns => Span {
                top: 0,
                bottom: last_row,
                left: from.1.min(to.1),
                right: from.1.max(to.1),
                pick,
            },
        }
    }

    /// Whether the part of the table that `pick` names at `cell` is selected in full.
    fn taken(&self, pick: Pick, cell: (usize, usize)) -> bool {
        match pick {
            Pick::Cells => self.in_range(cell.0, cell.1),
            Pick::Rows => {
                (0..self.model.columns().len()).all(|column| self.in_range(cell.0, column))
            }
            Pick::Columns => (0..self.model.row_count()).all(|row| self.in_range(row, cell.1)),
        }
    }

    /// The cells that the part of the table that `pick` names at `cell` covers.
    fn cells_of(&self, pick: Pick, cell: (usize, usize)) -> Vec<(usize, usize)> {
        match pick {
            Pick::Cells => vec![cell],
            Pick::Rows => (0..self.model.columns().len())
                .map(|column| (cell.0, column))
                .collect(),
            Pick::Columns => (0..self.model.row_count())
                .map(|row| (row, cell.1))
                .collect(),
        }
    }

    /// Takes the part of the table that `pick` names at `cell` out of the selection. A whole
    /// column or row comes out of a rectangle of its own gesture as a whole, so the parts that
    /// stay keep the gesture; any other rectangle loses the cells of the part one by one.
    fn take_out(&mut self, pick: Pick, cell: (usize, usize)) {
        let cells = self.cells_of(pick, cell);
        let rects = std::mem::take(&mut self.rects);
        self.rects = rects
            .into_iter()
            .flat_map(|span| match pick {
                Pick::Columns if span.pick == Pick::Columns => span.without_column(cell.1),
                Pick::Rows if span.pick == Pick::Rows => span.without_row(cell.0),
                _ => cells.iter().fold(vec![span], |parts, &(row, column)| {
                    parts
                        .into_iter()
                        .flat_map(|part| part.without(row, column))
                        .collect()
                }),
            })
            .collect();
    }

    /// A press of the left button on the part of the table that `pick` names. A plain press
    /// selects it and starts a drag. Shift draws the rectangle from the anchor to it. Ctrl
    /// takes the part out of the selection when it is selected in full, and adds it as a
    /// rectangle of its own otherwise, with a drag that draws that rectangle.
    fn press(
        &mut self,
        pick: Pick,
        row: usize,
        column: usize,
        modifiers: &Modifiers,
        cx: &mut Context<Self>,
    ) {
        if self.model.row_count() == 0 || self.model.columns().is_empty() {
            return;
        }
        self.value_editor_active = false;
        let at = self.picked(pick, row, column);
        if modifiers.shift {
            let from = self.anchor.unwrap_or(at);
            self.rects = vec![self.span(pick, from, at)];
            self.drag = None;
        } else if modifiers.control || modifiers.platform {
            if self.taken(pick, at) {
                self.take_out(pick, at);
                self.drag = None;
            } else {
                self.rects.push(self.span(pick, at, at));
                self.drag = Some(Drag {
                    pick,
                    anchor: at,
                    index: self.rects.len() - 1,
                });
            }
            self.anchor = Some(at);
        } else {
            self.rects = vec![self.span(pick, at, at)];
            self.drag = Some(Drag {
                pick,
                anchor: at,
                index: 0,
            });
            self.anchor = Some(at);
        }
        self.selected = Some(at);
        cx.notify();
    }

    /// The pointer is over `cell` during a drag, and the rectangle of the drag follows it.
    /// `only` names the gesture of the element: a header extends a drag of columns only, and
    /// a row number a drag of rows only.
    fn drag_over(&mut self, cell: (usize, usize), only: Option<Pick>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else {
            return;
        };
        if only.is_some_and(|pick| pick != drag.pick) {
            return;
        }
        self.extend_drag(cell);
        cx.notify();
    }

    /// The rectangle of the drag reaches `cell`, and the caret follows it.
    fn extend_drag(&mut self, cell: (usize, usize)) {
        let Some(drag) = self.drag else {
            return;
        };
        let span = self.span(drag.pick, drag.anchor, cell);
        if let Some(slot) = self.rects.get_mut(drag.index) {
            *slot = span;
        }
        self.selected = Some(match drag.pick {
            Pick::Cells => cell,
            Pick::Rows => (cell.0, drag.anchor.1),
            Pick::Columns => (drag.anchor.0, cell.1),
        });
    }

    /// The pointer moved in the window during a drag. A drag ends once no button is held,
    /// and otherwise the pointer is kept for the scroll at the edges of the rows. A drag of a
    /// column edge takes the width from the pointer as well.
    fn drag_pointer(&mut self, position: Point<Pixels>, held: bool, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.drag.is_some() {
            if held {
                self.pointer = Some(position);
            } else {
                self.end_drag();
            }
            changed = true;
        }
        if self.column_resize.is_some() {
            if held {
                self.drag_column_resize(position);
            } else {
                self.end_column_resize();
            }
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// The drag ends with the release of the left button.
    fn end_drag(&mut self) {
        self.drag = None;
        self.pointer = None;
    }

    /// While a drag holds the pointer past an edge of the rows, the rows scroll and the drag
    /// reaches the row or the column at that edge. Each frame asks for the next one, until the
    /// pointer is back among the rows or the rows reach their end. A cell drag scrolls both
    /// ways, a row drag only up and down, and a column drag only sideways.
    fn edge_scroll(&mut self, window: &mut Window, gutter: f32) {
        let Some(drag) = self.drag else {
            return;
        };
        let Some(pointer) = self.pointer else {
            return;
        };
        let (rows, columns) = (self.model.row_count(), self.model.columns().len());
        if rows == 0 || columns == 0 {
            return;
        }
        let handle = self.scroll.0.borrow().base_handle.clone();
        let bounds = handle.bounds();
        let offset = handle.offset();
        let max = handle.max_offset();
        // The numbers keep the gutter, so the cells begin to its right.
        let (top, bottom) = (f32::from(bounds.top()), f32::from(bounds.bottom()));
        let (left, right) = (f32::from(bounds.left()) + gutter, f32::from(bounds.right()));
        let (pointer_x, pointer_y) = (f32::from(pointer.x), f32::from(pointer.y));
        let vertical = (drag.pick != Pick::Columns)
            .then(|| {
                edge_step(
                    f32::from(offset.y),
                    f32::from(max.y),
                    pointer_y,
                    top,
                    bottom,
                    DATA_ROW_HEIGHT,
                )
            })
            .flatten();
        let horizontal = (drag.pick != Pick::Rows)
            .then(|| {
                let content_x = if pointer_x < left {
                    -f32::from(offset.x)
                } else {
                    right - left - gutter - f32::from(offset.x)
                };
                let (_, unit) = self.column_at(content_x.max(0.));
                edge_step(
                    f32::from(offset.x),
                    f32::from(max.x),
                    pointer_x,
                    left,
                    right,
                    unit,
                )
            })
            .flatten();
        if vertical.is_none() && horizontal.is_none() {
            return;
        }
        let next_y = vertical.unwrap_or(f32::from(offset.y));
        let next_x = horizontal.unwrap_or(f32::from(offset.x));
        handle.set_offset(point(px(next_x), px(next_y)));
        window.request_animation_frame();

        // The drag reaches the first row under the top edge or the last row above the bottom,
        // and the first or the last column beside the left or the right edge.
        let (mut row, mut column) = self.selected.unwrap_or((0, 0));
        if vertical.is_some() {
            let first = (-next_y / DATA_ROW_HEIGHT).floor().max(0.) as usize;
            let last = ((bottom - top - next_y) / DATA_ROW_HEIGHT).ceil().max(1.) as usize - 1;
            row = if pointer_y < top { first } else { last };
            row = row.min(rows - 1);
        }
        if horizontal.is_some() {
            let content_x = if pointer_x < left {
                -next_x
            } else {
                (right - left - gutter - next_x).max(0.)
            };
            column = self.column_at(content_x.max(0.)).0.min(columns - 1);
        }
        self.extend_drag((row, column));
    }

    /// The selected cells as text. The rectangles are taken in one box, in the order of the
    /// table: a cell that no rectangle takes stays empty. The names of the columns come first
    /// when the rectangles are whole columns.
    fn copied(&self) -> Option<Copied> {
        let count = self.model.row_count();
        let width = self.model.columns().len();
        if self.rects.is_empty() || count == 0 || width == 0 {
            return None;
        }
        let top = self.rects.iter().map(|span| span.top).min()?;
        let bottom = self
            .rects
            .iter()
            .map(|span| span.bottom)
            .max()?
            .min(count - 1);
        let left = self.rects.iter().map(|span| span.left).min()?;
        let right = self
            .rects
            .iter()
            .map(|span| span.right)
            .max()?
            .min(width - 1);
        let columns = self.model.columns().get(left..=right)?.to_vec();
        let mut rows: Vec<Vec<Option<Value>>> = Vec::new();
        for row in top..=bottom {
            let Some(found) = self.model.row(row) else {
                continue;
            };
            rows.push(
                (left..=right)
                    .map(|column| {
                        self.in_range(row, column)
                            .then(|| found.cell(column).cloned().unwrap_or(Value::Null))
                    })
                    .collect(),
            );
        }
        // A whole column is a column rectangle that reaches the first and the last row.
        let names = self
            .rects
            .iter()
            .all(|span| span.pick == Pick::Columns && span.top == 0 && span.bottom + 1 == count);
        if rows.is_empty() {
            return None;
        }
        Some(Copied {
            columns,
            rows,
            names,
        })
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(copied) = self.copied() else {
            return;
        };
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(copied.tsv()));
    }

    fn copy_as_insert(&mut self, cx: &mut Context<Self>) {
        let Some(copied) = self.copied() else {
            return;
        };
        let table = self.table_ref();
        // Each row writes only the cells the selection takes: a row whose cells are a
        // different set of columns gets a statement of its own, and no column of it is
        // filled with a NULL that the user did not select.
        let text = copied
            .rows
            .iter()
            .filter_map(|row| {
                let mut columns = Vec::new();
                let mut values = Vec::new();
                for (column, cell) in copied.columns.iter().zip(row) {
                    if let Some(value) = cell {
                        columns.push(column.clone());
                        values.push(value.clone());
                    }
                }
                (!values.is_empty())
                    .then(|| insert_literal(self.dialect, &table, &columns, &values))
            })
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(text));
    }

    /// Copies the selection in `format`. The SQL statements keep only the cells that the
    /// selection takes, so a hole of it writes no column of its own.
    fn copy_as(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        if format == ExportFormat::SqlInsert {
            self.copy_as_insert(cx);
            return;
        }
        let Some(copied) = self.copied() else {
            return;
        };
        let rows: Vec<Vec<Value>> = copied
            .rows
            .iter()
            .map(|row| filled(row, Value::Text(String::new())))
            .collect();
        let text = format_selection(
            format,
            self.dialect,
            self.table_ref(),
            &copied.columns,
            &rows,
        );
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(text));
    }

    /// Opens the menu of the formats that Copy As writes.
    fn copy_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let view = cx.entity();
        let (csv, tsv, json, insert, markdown, html) = (
            view.clone(),
            view.clone(),
            view.clone(),
            view.clone(),
            view.clone(),
            view,
        );
        let entries = vec![
            MenuEntry::new(ExportFormat::Csv.title(), move |_, cx| {
                csv.update(cx, |view, cx| view.copy_as(ExportFormat::Csv, cx));
            }),
            MenuEntry::new(ExportFormat::Tsv.title(), move |_, cx| {
                tsv.update(cx, |view, cx| view.copy_as(ExportFormat::Tsv, cx));
            }),
            MenuEntry::new(ExportFormat::Json.title(), move |_, cx| {
                json.update(cx, |view, cx| view.copy_as(ExportFormat::Json, cx));
            }),
            MenuEntry::new("SQL Inserts", move |_, cx| {
                insert.update(cx, |view, cx| view.copy_as(ExportFormat::SqlInsert, cx));
            }),
            MenuEntry::new(ExportFormat::Markdown.title(), move |_, cx| {
                markdown.update(cx, |view, cx| view.copy_as(ExportFormat::Markdown, cx));
            }),
            MenuEntry::new(ExportFormat::Html.title(), move |_, cx| {
                html.update(cx, |view, cx| view.copy_as(ExportFormat::Html, cx));
            }),
        ];
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// Copies the full value of the selected cell, as the value editor shows it.
    fn copy_value(&mut self, cx: &mut Context<Self>) {
        let Some((row, column)) = self.selected else {
            return;
        };
        let Some(value) = self
            .model
            .row(row)
            .and_then(|found| found.cell(column))
            .cloned()
        else {
            return;
        };
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(value.text()));
    }

    /// The statistics of the cells that the rectangles take, for the line under the grid.
    fn selection_stats(&self) -> SelectionStats {
        let columns = self.model.columns().len();
        let mut values = Vec::new();
        for row in 0..self.model.row_count() {
            let Some(found) = self.model.row(row) else {
                continue;
            };
            for column in 0..columns {
                if self.in_range(row, column) {
                    values.push(found.cell(column).unwrap_or(&NULL_VALUE));
                }
            }
        }
        selection_stats(values)
    }

    /// The panel of the value editor is shown or hidden. Opening it puts the value of the
    /// selected cell into its field.
    fn toggle_value_editor(&mut self, cx: &mut Context<Self>) {
        self.value_editor_open = !self.value_editor_open;
        self.value_editor_active = false;
        self.value_editor_cell = None;
        self.refresh_value_editor();
        cx.notify();
    }

    /// Fills the field of the value editor with the full value of the selected cell when the
    /// selection moved to another cell.
    fn refresh_value_editor(&mut self) {
        if self.selected == self.value_editor_cell {
            return;
        }
        self.value_editor_cell = self.selected;
        let text = self
            .selected
            .and_then(|(row, column)| {
                self.model
                    .row(row)
                    .and_then(|found| found.cell(column))
                    .cloned()
            })
            .map(|value| match value {
                Value::Null => String::new(),
                other => other.text(),
            })
            .unwrap_or_default();
        self.value_editor_field = TextField::from_text(text);
    }

    /// Writes the text of the value editor into the selected cell. Submit saves it with the
    /// rest of the edits, as a cell of the grid does.
    fn apply_value_editor(&mut self, cx: &mut Context<Self>) {
        let Some((row, column)) = self.selected else {
            return;
        };
        if self.busy(cx) {
            return;
        }
        if self.is_read_only() || !self.model.is_editable_column(column) {
            self.status = Some(if self.is_read_only() {
                self.read_only_reason().unwrap_or_default()
            } else {
                "A binary value has no text to edit.".to_owned()
            });
            cx.notify();
            return;
        }
        let existing = self
            .model
            .row(row)
            .is_some_and(|found| found.kind() == RowKind::Existing);
        if existing && !self.model.has_key() {
            self.status = Some(NO_KEY_HINT.to_owned());
            cx.notify();
            return;
        }
        let before = self.model.clone();
        match self
            .model
            .set_text(row, column, &self.value_editor_field.text)
        {
            Ok(()) => {
                self.remember_change(before);
                self.error = None;
                self.status = Some("The value is in the cell; Submit saves it.".to_owned());
            }
            Err(text) => self.error = Some(text),
        }
        cx.notify();
    }

    fn move_selection(&mut self, row_delta: isize, column_delta: isize, extend: bool) {
        let rows = self.model.row_count();
        let columns = self.model.columns().len();
        if rows == 0 || columns == 0 {
            return;
        }
        let Some((row, column)) = self.selected else {
            self.select_cell(0, self.visible_columns().first().copied().unwrap_or(0));
            return;
        };
        let row = (row as isize + row_delta).clamp(0, rows as isize - 1) as usize;
        let column = if column_delta == 0 {
            column
        } else {
            let visible = self.visible_columns();
            if visible.is_empty() {
                column
            } else {
                let at = visible
                    .iter()
                    .position(|shown| *shown == column)
                    .unwrap_or(0);
                let next =
                    (at as isize + column_delta).clamp(0, visible.len() as isize - 1) as usize;
                visible[next]
            }
        };
        if !extend || self.anchor.is_none() {
            self.anchor = Some((row, column));
        }
        let from = self.anchor.unwrap_or((row, column));
        self.selected = Some((row, column));
        // A plain move leaves one cell; a move with Shift draws the rectangle from the anchor.
        self.rects = vec![Span::new(Pick::Cells, from, (row, column))];
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        let ctrl = stroke.modifiers.control || stroke.modifiers.platform;
        let alt = stroke.modifiers.alt;
        let shift = stroke.modifiers.shift;

        if let Some(editing) = &mut self.editing {
            match key {
                "escape" => self.cancel_edit(cx),
                "enter" => self.accept_edit(cx),
                "tab" => {
                    self.accept_edit(cx);
                    self.move_selection(0, if shift { -1 } else { 1 }, false);
                    cx.notify();
                }
                _ => {
                    if editing.field.key_tool_field(event, false, cx) {
                        cx.notify();
                    } else {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        if self.filter_active {
            match key {
                "escape" => {
                    self.filter_active = false;
                    cx.notify();
                }
                "enter" => {
                    self.filter_active = false;
                    if !self.model.is_dirty() {
                        self.page = 0;
                        self.load(cx);
                    }
                }
                _ => {
                    if self.filter.key_tool_field(event, false, cx) {
                        cx.notify();
                    } else {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        if self.value_editor_active {
            match (key, ctrl) {
                ("escape", _) => {
                    self.value_editor_active = false;
                    cx.notify();
                }
                ("enter", true) => {
                    self.apply_value_editor(cx);
                    self.value_editor_active = false;
                    cx.notify();
                }
                _ => {
                    // The field takes its own keys, Enter and a pasted text with their lines.
                    if self.value_editor_field.key_tool_field(event, true, cx) {
                        cx.notify();
                    } else {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        match (key, ctrl, alt) {
            ("escape", _, _) => {
                if self.question.take().is_none() {
                    self.editing = None;
                }
                cx.notify();
            }
            ("f5", _, _) | ("r", true, false) => self.load(cx),
            ("g", true, false) => self.show_goto_row(window, cx),
            ("enter", true, _) => self.submit(false, cx),
            ("insert", false, true) => self.add_row(cx),
            ("d", true, false) => self.clone_row(cx),
            ("delete", true, _) => self.delete_row(cx),
            ("n", true, true) => self.set_null(cx),
            ("c", true, _) => self.copy(cx),
            ("v", true, false) => self.paste(cx),
            ("z", true, false) => {
                if shift {
                    self.redo(cx);
                } else {
                    self.undo(cx);
                }
            }
            ("y", true, false) => self.redo(cx),
            ("a", true, false) => self.select_all(cx),
            ("enter", false, false) => {
                if let Some((row, column)) = self.selected {
                    self.begin_edit(row, column, cx);
                }
            }
            ("up", _, _) => {
                self.move_selection(-1, 0, shift);
                cx.notify();
            }
            ("down", _, _) => {
                self.move_selection(1, 0, shift);
                cx.notify();
            }
            ("left", _, _) => {
                self.move_selection(0, -1, shift);
                cx.notify();
            }
            ("right", _, _) => {
                self.move_selection(0, 1, shift);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn toolbar(&mut self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let scripted = cx.has_global::<ScriptSpots>();
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_S))
            .flex_none()
            .min_w_0()
            .overflow_hidden()
            .border_b_1()
            .border_color(theme.border);
        bar = bar.child(
            icon_button(
                "database-data-refresh",
                "general/refresh",
                "Refresh",
                Some("Ctrl+R".into()),
                theme,
            )
            .debug_selector(|| "database-data-refresh".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
        );
        bar = bar.child(
            icon_button(
                "database-data-reveal",
                "general/locate",
                "Select in Database Tree",
                None,
                theme,
            )
            .debug_selector(|| "database-data-reveal".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.reveal_in_tree(cx))),
        );
        bar = bar.child(
            icon_button(
                "database-data-goto-row",
                "general/search",
                "Go to Row…",
                Some(
                    keymap::shortcut_label(
                        if cfg!(target_os = "macos") {
                            "cmd-g"
                        } else {
                            "ctrl-g"
                        },
                        keymap::platform(),
                    )
                    .into(),
                ),
                theme,
            )
            .debug_selector(|| "database-data-goto-row".to_owned())
            .on_click(cx.listener(|this, _, window, cx| this.show_goto_row(window, cx))),
        );
        bar = bar.child(
            icon_button(
                "database-data-first",
                "general/firstPage",
                "First Page",
                None,
                theme,
            )
            .debug_selector(|| "database-data-first".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                this.page = 0;
                this.load(cx);
            })),
        );
        bar = bar.child(
            icon_button(
                "database-data-previous",
                "general/arrowLeft",
                "Previous Page",
                None,
                theme,
            )
            .debug_selector(|| "database-data-previous".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                this.page = this.page.saturating_sub(1);
                this.load(cx);
            })),
        );
        bar = bar.child(
            div()
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_muted)
                .child(format!("Page {}", self.page + 1)),
        );
        bar = bar.child(
            icon_button(
                "database-data-next",
                "general/chevronRight",
                "Next Page",
                None,
                theme,
            )
            .debug_selector(|| "database-data-next".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                this.page += 1;
                this.load(cx);
            })),
        );
        let last = self
            .total
            .map(|total| total.div_ceil(self.page_rows as u64));
        let last = last.unwrap_or(0).saturating_sub(1) as usize;
        bar = bar.child(
            icon_button(
                "database-data-last",
                "general/arrowRight",
                "Last Page",
                None,
                theme,
            )
            .debug_selector(|| "database-data-last".to_owned())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = last;
                this.load(cx);
            })),
        );
        bar = bar.child(div().w(px(SPACE_M)));
        // The placeholder is drawn beside the text of the field, so the caret and the
        // selection of the filter stay on screen, as in the other fields of the toolbox.
        let filter_empty = self.filter.text.is_empty();
        bar = bar.child(
            div()
                .flex()
                .items_center()
                .w(px(280.))
                .h(px(FIELD_HEIGHT))
                .px(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .border_1()
                .border_color(if self.filter_active {
                    theme.accent
                } else {
                    theme.control_border
                })
                .debug_selector(|| "database-data-filter".to_owned())
                .cursor_text()
                .children(text_field_children_named(
                    FieldMouse::new(cx, |this| Some(&mut this.filter)),
                    "database-data-filter-field",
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
                            .child("WHERE …"),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.filter_active = true;
                        this.value_editor_active = false;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                ),
        );
        bar = bar.child(
            icon_button(
                "database-data-transpose",
                "general/compare",
                "Transpose",
                None,
                theme,
            )
            .debug_selector(|| "data-transpose".to_owned())
            .when(self.transpose, |this| this.bg(theme.selection))
            .on_click(cx.listener(|this, _, _, cx| {
                this.transpose = !this.transpose;
                cx.notify();
            })),
        );
        bar = bar.child(
            icon_button(
                "database-data-value-editor",
                "general/editorOnly",
                "Value Editor",
                None,
                theme,
            )
            .debug_selector(|| "data-value-editor".to_owned())
            .when(self.value_editor_open, |this| this.bg(theme.selection))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_value_editor(cx))),
        );
        bar = bar.child(
            small_button("database-data-copy-as", "Copy As", theme)
                .debug_selector(|| "data-copy-as".to_owned())
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    this.copy_menu(event.position(), cx)
                })),
        );
        bar = bar.child(div().flex_1());
        if let Some(ticket) = self.in_flight.filter(|ticket| {
            matches!(
                ticket.request,
                DataRequest::Page | DataRequest::Count | DataRequest::Statement(_)
            )
        }) {
            let reading = matches!(ticket.request, DataRequest::Page | DataRequest::Count);
            bar = bar.child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(if reading { "Reading…" } else { "Saving…" }),
            );
            bar = bar.child(
                small_button("database-data-cancel", "Cancel", theme).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.cancel(ticket, cx);
                    },
                )),
            );
        }
        bar = bar.child(
            icon_button(
                "database-data-add",
                "general/add",
                "Add Row",
                Some(keymap::shortcut_label("alt-insert", keymap::platform()).into()),
                theme,
            )
            .debug_selector(|| "database-data-add".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.add_row(cx))),
        );
        bar = bar.child(
            icon_button(
                "database-data-clone-row",
                "general/copy",
                "Clone Row",
                Some(
                    keymap::shortcut_label(
                        if cfg!(target_os = "macos") {
                            "cmd-d"
                        } else {
                            "ctrl-d"
                        },
                        keymap::platform(),
                    )
                    .into(),
                ),
                theme,
            )
            .debug_selector(|| "database-data-clone-row".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.clone_row(cx))),
        );
        bar = bar.child(
            icon_button(
                "database-data-delete",
                "general/minus",
                "Delete Row",
                Some(
                    keymap::shortcut_label(
                        if cfg!(target_os = "macos") {
                            "cmd-delete"
                        } else {
                            "ctrl-delete"
                        },
                        keymap::platform(),
                    )
                    .into(),
                ),
                theme,
            )
            .debug_selector(|| "database-data-delete".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.delete_row(cx))),
        );
        let undo_shortcut = keymap::shortcut_label(
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
            keymap::platform(),
        );
        let redo_shortcut = if cfg!(target_os = "macos") {
            keymap::shortcut_label("cmd-shift-z", keymap::platform())
        } else {
            format!(
                "{}, {}",
                keymap::shortcut_label("ctrl-shift-z", keymap::platform()),
                keymap::shortcut_label("ctrl-y", keymap::platform())
            )
        };
        let can_undo = self.can_undo();
        let can_redo = self.can_redo();
        bar = bar.child(
            icon_button(
                "database-data-undo",
                "general/undo",
                "Undo",
                Some(undo_shortcut.into()),
                theme,
            )
            .debug_selector(|| "database-data-undo".to_owned())
            .when(!can_undo, |this| this.opacity(0.4))
            .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
        );
        bar = bar.child(
            icon_button(
                "database-data-redo",
                "general/redo",
                "Redo",
                Some(redo_shortcut.into()),
                theme,
            )
            .debug_selector(|| "database-data-redo".to_owned())
            .when(!can_redo, |this| this.opacity(0.4))
            .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
        );
        bar = bar.child(
            small_button("database-data-submit", "Submit", theme)
                .debug_selector(|| "database-data-submit".to_owned())
                .child(script_spot(scripted, "database-data-submit"))
                .on_click(cx.listener(|this, _, _, cx| this.submit(false, cx))),
        );
        bar = bar.child(
            icon_button(
                "database-data-revert",
                "general/rollback",
                "Revert",
                None,
                theme,
            )
            .debug_selector(|| "database-data-revert".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.revert_all(cx))),
        );
        bar.child(
            icon_button(
                "database-data-menu",
                "general/moreVertical",
                "More Actions",
                None,
                theme,
            )
            .on_click(
                cx.listener(|this, event: &ClickEvent, _, cx| this.menu(event.position(), cx)),
            ),
        )
        .into_any_element()
    }

    fn cancel(&mut self, ticket: DataTicket, cx: &mut Context<Self>) {
        let Some(panel) = self.panel.upgrade() else {
            return;
        };
        let source = self.source.clone();
        match self.database.clone() {
            Some(database) => panel.update(cx, |panel, cx| {
                panel.data_cancel_in(source, Some(database), ticket, cx)
            }),
            None => panel.update(cx, |panel, cx| panel.data_cancel(source, ticket, cx)),
        }
    }

    /// The menu of the grid and of a cell: the copy of the selected rows.
    fn menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let view = cx.entity();
        let paste = view.clone();
        let copy = view.clone();
        let csv = view.clone();
        let tsv = view.clone();
        let json = view.clone();
        let insert = view.clone();
        let markdown = view.clone();
        let html = view.clone();
        let null = view.clone();
        let clone = view.clone();
        let delete = view.clone();
        let delete_label = if self.selected_rows().len() > 1 {
            "Delete Rows"
        } else {
            "Delete Row"
        };
        let filter = view.clone();
        let go = view.clone();
        let referenced = self.referenced_row_target().is_some();
        let find_referencing = view.clone();
        let referencing = !self.referencing_candidates(cx).is_empty();
        let condition = (!self.transpose)
            .then(|| self.selected_condition())
            .flatten();
        let can_paste = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .is_some_and(|text| !text.is_empty());
        let mut entries = vec![
            MenuEntry::new("Copy", move |_, cx| {
                copy.update(cx, |view, cx| view.copy(cx));
            })
            .shortcut("Ctrl+C"),
            MenuEntry::new("Paste", move |_, cx| {
                paste.update(cx, |view, cx| view.paste(cx));
            })
            .shortcut("Ctrl+V")
            .enabled(can_paste),
            MenuEntry::new("Copy as INSERT", move |_, cx| {
                insert.update(cx, |view, cx| view.copy_as(ExportFormat::SqlInsert, cx));
            }),
            MenuEntry::new("Copy as CSV", move |_, cx| {
                csv.update(cx, |view, cx| view.copy_as(ExportFormat::Csv, cx));
            }),
            MenuEntry::new("Copy as TSV", move |_, cx| {
                tsv.update(cx, |view, cx| view.copy_as(ExportFormat::Tsv, cx));
            }),
            MenuEntry::new("Copy as JSON", move |_, cx| {
                json.update(cx, |view, cx| view.copy_as(ExportFormat::Json, cx));
            }),
            MenuEntry::new("Copy as Markdown", move |_, cx| {
                markdown.update(cx, |view, cx| view.copy_as(ExportFormat::Markdown, cx));
            }),
            MenuEntry::new("Copy as HTML", move |_, cx| {
                html.update(cx, |view, cx| view.copy_as(ExportFormat::Html, cx));
            }),
        ];
        let goto_row = view.clone();
        entries.push(MenuEntry::separator());
        entries.push(
            MenuEntry::new("Go to Row…", move |window, cx| {
                goto_row.update(cx, |view, cx| view.show_goto_row(window, cx));
            })
            .shortcut("Ctrl+G"),
        );
        if !self.is_read_only() {
            entries.push(MenuEntry::separator());
            entries.push(
                MenuEntry::new("Set NULL", move |_, cx| {
                    null.update(cx, |view, cx| view.set_null(cx));
                })
                .shortcut("Ctrl+Alt+N"),
            );
            if !self.transpose {
                entries.push(
                    MenuEntry::new("Clone Row", move |_, cx| {
                        clone.update(cx, |view, cx| view.clone_row(cx));
                    })
                    .shortcut("Ctrl+D"),
                );
            }
            entries.push(
                MenuEntry::new(delete_label, move |_, cx| {
                    delete.update(cx, |view, cx| view.delete_row(cx));
                })
                .shortcut("Ctrl+Delete"),
            );
        }
        if referenced {
            entries.push(MenuEntry::separator());
            entries.push(MenuEntry::new("Go to Referenced Row", move |window, cx| {
                go.update(cx, |view, cx| view.go_to_referenced_row(window, cx));
            }));
        }
        if referencing {
            entries.push(MenuEntry::new(
                "Find Referencing Rows",
                move |window, cx| {
                    find_referencing.update(cx, |view, cx| view.find_referencing_rows(window, cx));
                },
            ));
        }
        if let Some(condition) = condition {
            entries.push(
                MenuEntry::new("Filter by Value", move |_, cx| {
                    filter.update(cx, |view, cx| view.filter_by_value(condition.clone(), cx));
                })
                .shortcut("Ctrl+Shift+F"),
            );
        }
        if !self.transpose && !self.columns.is_empty() {
            let mut column_entries: Vec<MenuEntry> = Vec::new();
            for (index, column) in self.columns.iter().enumerate() {
                let toggle = view.clone();
                let mut entry = MenuEntry::new(column.name.clone(), move |_, cx| {
                    toggle.update(cx, |view, cx| view.toggle_column(index, cx));
                });
                if !self.hidden_columns.contains(&index) {
                    entry = entry.icon("general/check");
                }
                column_entries.push(entry);
            }
            if !self.hidden_columns.is_empty() {
                column_entries.push(MenuEntry::separator());
                let show_all = view.clone();
                column_entries.push(MenuEntry::new("Show All Columns", move |_, cx| {
                    show_all.update(cx, |view, cx| view.show_all_columns(cx));
                }));
            }
            entries.push(MenuEntry::separator());
            entries.push(MenuEntry::submenu("Columns", column_entries));
        }
        // The statistics of the column under the pointer, over the rows the page holds.
        if let Some(column) = self.selected.map(|(_, column)| column)
            && let Some(entry) = self.statistics_entry(column, cx)
        {
            entries.push(MenuEntry::separator());
            entries.push(entry);
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// The menu of a column header: the sort in either order and the statistics of the
    /// column over the rows of the page.
    fn header_menu(&mut self, column: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(name) = self.columns.get(column).map(|column| column.name.clone()) else {
            return;
        };
        let view = cx.entity();
        let (ascending, descending) = (view.clone(), view.clone());
        let (up_name, down_name) = (name.clone(), name.clone());
        let mut entries = vec![
            MenuEntry::new("Sort Ascending", move |_, cx| {
                ascending.update(cx, |view, cx| view.sort_by(up_name.clone(), true, cx));
            }),
            MenuEntry::new("Sort Descending", move |_, cx| {
                descending.update(cx, |view, cx| view.sort_by(down_name.clone(), false, cx));
            }),
        ];
        // The add entries only make sense when another column already leads the sort.
        if self.sorts.iter().any(|(sorted, _)| sorted != &name) {
            let add_ascending = view.clone();
            let add_up_name = name.clone();
            entries.push(MenuEntry::new("Add Sort Ascending", move |_, cx| {
                add_ascending.update(cx, |view, cx| {
                    view.add_sort_by(add_up_name.clone(), true, cx)
                });
            }));
            let add_descending = view.clone();
            let add_down_name = name.clone();
            entries.push(MenuEntry::new("Add Sort Descending", move |_, cx| {
                add_descending.update(cx, |view, cx| {
                    view.add_sort_by(add_down_name.clone(), false, cx)
                });
            }));
        }
        if !self.sorts.is_empty() {
            let clear = view.clone();
            entries.push(MenuEntry::new("Clear Sort", move |_, cx| {
                clear.update(cx, |view, cx| view.clear_sort(cx));
            }));
        }
        if let Some(entry) = self.statistics_entry(column, cx) {
            entries.push(MenuEntry::separator());
            entries.push(entry);
        }
        if !self.transpose && !self.columns.is_empty() {
            entries.push(MenuEntry::separator());
            if self.visible_columns().len() > 1 && !self.hidden_columns.contains(&column) {
                let hide = view.clone();
                entries.push(MenuEntry::new("Hide Column", move |_, cx| {
                    hide.update(cx, |view, cx| view.hide_column(column, cx));
                }));
            }
            if !self.hidden_columns.is_empty() {
                let show_all = view.clone();
                entries.push(MenuEntry::new("Show All Columns", move |_, cx| {
                    show_all.update(cx, |view, cx| view.show_all_columns(cx));
                }));
            }
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// The statistics of a column over the rows the page has loaded, in their order.
    fn column_profile(&self, column: usize) -> Option<ColumnProfile> {
        let found = self.model.columns().get(column)?.clone();
        let values: Vec<Value> = (0..self.model.row_count())
            .filter_map(|row| self.model.row(row)?.cell(column).cloned())
            .collect();
        let refs: Vec<&Value> = values.iter().collect();
        Some(compute_column_stats(&found, &refs))
    }

    /// The Column Statistics row of the menu of a cell or a header: the profile of the
    /// column over the page, and the filter a top value writes into the WHERE field so the
    /// page is read with it.
    fn statistics_entry(&self, column: usize, cx: &mut Context<Self>) -> Option<MenuEntry> {
        let profile = self.column_profile(column)?;
        let name = profile.column_name.clone();
        let dialect = self.dialect;
        let view = cx.entity();
        let workspace = self.workspace.clone();
        let on_filter: StatsFilter = Arc::new(move |text, is_null, _window, cx| {
            let quoted = dialect.quote_name(&name);
            let condition = if is_null {
                format!("{quoted} IS NULL")
            } else {
                format!("{quoted} = '{}'", text.replace('\'', "''"))
            };
            view.update(cx, |view, cx| view.filter_by_value(condition.clone(), cx));
        });
        Some(MenuEntry::new("Column Statistics…", move |window, cx| {
            let Some(workspace) = workspace.upgrade() else {
                return;
            };
            let on_filter = on_filter.clone();
            workspace.update(cx, |workspace, cx| {
                ColumnStatsModal::show(profile.clone(), Some(on_filter), workspace, window, cx)
            });
        }))
    }

    /// The sort icon of a column: ascending, then descending, then no sort of this column
    /// alone, and the rows are read again in that order. It drops every secondary key.
    fn cycle_sort(&mut self, column: &str, cx: &mut Context<Self>) {
        self.sorts = match self.sorts.as_slice() {
            [(sorted, true)] if sorted.as_str() == column => vec![(column.to_owned(), false)],
            [(sorted, false)] if sorted.as_str() == column => Vec::new(),
            _ => vec![(column.to_owned(), true)],
        };
        self.page = 0;
        self.load(cx);
    }

    /// Sorts the rows by `column` alone in the order asked for, from the menu of a header.
    fn sort_by(&mut self, column: String, ascending: bool, cx: &mut Context<Self>) {
        self.sorts = vec![(column, ascending)];
        self.page = 0;
        self.load(cx);
    }

    /// Adds `column` as the last sort key, or turns its direction over when it is already
    /// sorted, and reads the first page again.
    fn add_sort(&mut self, column: &str, cx: &mut Context<Self>) {
        if let Some(key) = self.sorts.iter_mut().find(|(sorted, _)| sorted == column) {
            key.1 = !key.1;
        } else {
            self.sorts.push((column.to_owned(), true));
        }
        self.page = 0;
        self.load(cx);
    }

    /// Adds `column` to the sort with the direction asked for, or sets that direction when
    /// the column is already sorted.
    fn add_sort_by(&mut self, column: String, ascending: bool, cx: &mut Context<Self>) {
        if let Some(key) = self.sorts.iter_mut().find(|(sorted, _)| sorted == &column) {
            key.1 = ascending;
        } else {
            self.sorts.push((column, ascending));
        }
        self.page = 0;
        self.load(cx);
    }

    /// Drops every sort key and reads the first page in the order of the table.
    fn clear_sort(&mut self, cx: &mut Context<Self>) {
        if self.sorts.is_empty() {
            return;
        }
        self.sorts.clear();
        self.page = 0;
        self.load(cx);
    }

    fn question_band(&mut self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(question) = self.question.clone() else {
            return div().into_any_element();
        };
        let answers = match question {
            Question::Unsaved => {
                let submit = small_button("database-data-question-submit", "Submit", theme)
                    .debug_selector(|| "database-data-question-submit".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.question = None;
                        this.submit(true, cx);
                    }));
                let discard = small_button("database-data-question-discard", "Discard", theme)
                    .debug_selector(|| "database-data-question-discard".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.question = None;
                        this.model.revert();
                        this.submit = None;
                        this.close(cx);
                    }));
                let cancel = small_button("database-data-question-cancel", "Cancel", theme)
                    .debug_selector(|| "database-data-question-cancel".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.question = None;
                        cx.notify();
                    }));
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .child(submit)
                    .child(discard)
                    .child(cancel)
            }
            Question::Console {
                closing,
                console_manual,
                ..
            } => {
                let commit = small_button("database-data-question-commit", "Commit", theme)
                    .debug_selector(|| "database-data-question-commit".to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.question = None;
                        this.start_submit(closing, console_manual, cx);
                    }));
                let cancel = small_button("database-data-question-cancel", "Cancel", theme)
                    .debug_selector(|| "database-data-question-cancel".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.question = None;
                        cx.notify();
                    }));
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .child(commit)
                    .child(cancel)
            }
        };
        div()
            .id("database-data-question")
            .debug_selector(|| "database-data-question".to_owned())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(SPACE_M))
            .px(px(DIALOG_PADDING))
            .py(px(SPACE_S))
            .flex_none()
            .bg(theme.hover)
            .child(div().child(question.text()))
            .child(answers)
            .into_any_element()
    }

    fn status_line(&self, theme: &Theme) -> AnyElement {
        let mut rows = div()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(SPACE_S))
            .py(px(SPACE_XS))
            .text_size(px(TEXT_SMALL));
        if let Some(reason) = self.read_only_reason() {
            rows = rows.child(
                div()
                    .debug_selector(|| "database-data-readonly".to_owned())
                    .text_color(theme.text_muted)
                    .child(reason),
            );
        } else if !self.model.has_key() && !self.model.columns().is_empty() {
            rows = rows.child(
                div()
                    .debug_selector(|| "database-data-nokey".to_owned())
                    .text_color(theme.text_muted)
                    .child(NO_KEY_HINT),
            );
        }
        if let Some(error) = &self.error {
            rows = rows.child(
                div()
                    .debug_selector(|| "database-data-error".to_owned())
                    .text_color(theme.stripe_error)
                    .child(error.clone()),
            );
        }
        if let Some(status) = &self.status {
            rows = rows.child(
                div()
                    .debug_selector(|| "database-data-status".to_owned())
                    .text_color(theme.text_muted)
                    .child(status.clone()),
            );
        }
        rows.into_any_element()
    }

    /// The line under the grid: how many rows the table holds and what the selection takes.
    fn stats_line(&self, theme: &Theme) -> AnyElement {
        let mut line = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .flex_none()
            .px(px(SPACE_S))
            .py(px(SPACE_XS))
            .border_t_1()
            .border_color(theme.border)
            .text_size(px(TEXT_SMALL))
            .text_color(theme.text_muted)
            .debug_selector(|| "database-data-stats".to_owned());
        if let Some(total) = self.total {
            line = line.child(
                div()
                    .debug_selector(|| "database-data-total".to_owned())
                    .child(format!("{total} rows")),
            );
        }
        let stats = self.selection_stats();
        if stats.count > 1 {
            line = line.child(
                div()
                    .debug_selector(|| "database-data-selection".to_owned())
                    .child(format!("{} cells", stats.count)),
            );
            if stats.numeric_count > 0 {
                line = line.child(
                    div()
                        .debug_selector(|| "database-data-selection-sum".to_owned())
                        .child(format!(
                            "· Sum: {} · Avg: {}",
                            stat_number(stats.sum),
                            stat_number(stats.avg)
                        )),
                );
            }
        }
        line.into_any_element()
    }

    /// The panel of the value editor: the name and the type of the selected column, how long
    /// its value is, the whole value in a field, and the buttons that copy or apply it.
    fn value_editor_panel(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.value_editor_open {
            return div().into_any_element();
        }
        self.refresh_value_editor();
        let selected = self.selected;
        let column = selected.and_then(|(_, column)| self.model.columns().get(column).cloned());
        let value = selected.and_then(|(row, column)| {
            self.model
                .row(row)
                .and_then(|found| found.cell(column))
                .cloned()
        });
        let editable = !self.is_read_only()
            && selected.is_some_and(|(_, column)| self.model.is_editable_column(column));
        let title = column
            .as_ref()
            .map(|column| column.name.clone())
            .unwrap_or_else(|| "No cell is selected".to_owned());
        let type_name = column
            .as_ref()
            .map(|column| column.type_name.clone())
            .filter(|type_name| !type_name.is_empty());
        let size = match &value {
            Some(Value::Null) => "NULL".to_owned(),
            Some(value) => format!("{} chars", value.text().chars().count()),
            None => String::new(),
        };
        let mut heading = div()
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .flex_none()
            .px(px(SPACE_M))
            .py(px(SPACE_S))
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when_some(type_name, |this, type_name| {
                        this.child(
                            div()
                                .flex_none()
                                .text_size(px(TEXT_SMALL))
                                .text_color(theme.text_muted)
                                .child(type_name),
                        )
                    }),
            );
        if !size.is_empty() {
            heading = heading.child(
                div()
                    .debug_selector(|| "database-data-value-meta".to_owned())
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(size),
            );
        }
        let mut actions = div().flex().items_center().gap(px(SPACE_S));
        if selected.is_some() {
            actions = actions.child(
                small_button("database-data-copy-value", "Copy Value", theme)
                    .debug_selector(|| "data-copy-value".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| this.copy_value(cx))),
            );
        }
        if editable {
            actions = actions.child(
                small_button("database-data-apply-value", "Apply", theme)
                    .debug_selector(|| "data-value-apply".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.apply_value_editor(cx);
                        this.value_editor_active = false;
                        cx.notify();
                    })),
            );
        }
        let contents = div()
            .id("database-data-value-content")
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .p(px(SPACE_M))
            .when(selected.is_some(), |this| {
                this.child(
                    div()
                        .id("database-data-value-field-box")
                        .debug_selector(|| "database-data-value-text".to_owned())
                        .relative()
                        .min_h(px(FIELD_HEIGHT))
                        .p(px(SPACE_S))
                        .rounded(px(CONTROL_RADIUS))
                        .border_1()
                        .border_color(if self.value_editor_active {
                            theme.accent
                        } else {
                            theme.control_border
                        })
                        .bg(theme.main_bg)
                        .cursor_text()
                        .children(text_field_lines_named(
                            FieldMouse::new(cx, |this| Some(&mut this.value_editor_field)),
                            "database-data-value-field",
                            &self.value_editor_field,
                            theme.text,
                            theme.text,
                            theme.selection,
                            theme.caret,
                            TEXT_SMALL,
                            self.value_editor_active && editable,
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.value_editor_active = true;
                                window.focus(&this.focus, cx);
                                cx.notify();
                            }),
                        ),
                )
            })
            .child(actions);
        div()
            .id("database-data-value-editor")
            .debug_selector(|| "database-data-value-editor".to_owned())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(VALUE_EDITOR_WIDTH))
            .h_full()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.editor_bg)
            .child(heading)
            .child(
                scrollable(
                    "database-data-value",
                    &self.value_editor_scroll,
                    div()
                        .id("database-data-value-scroll")
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&self.value_editor_scroll)
                        .child(contents),
                    theme,
                    window,
                    cx,
                )
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }

    /// The header of the grid: a corner that selects every row, then the names of the columns
    /// with their sort icons. The names move with the horizontal offset of the rows, and the
    /// corner stays where the numbers of the rows are.
    fn header(
        &mut self,
        theme: &Theme,
        gutter: f32,
        shift: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.transpose {
            return self.transposed_header(theme, shift);
        }
        let hover = theme.hover;
        let mut cells = div().relative().left(px(shift)).flex().h_full();
        for index in self.visible_columns() {
            let Some(column) = self.columns.get(index) else {
                continue;
            };
            let name = column.name.clone();
            let width = self.column_width(index);
            let key = self
                .sorts
                .iter()
                .position(|(sorted, _)| sorted == &name)
                .map(|position| (position, self.sorts[position].1));
            // The icon shows the current order; the tooltip names the order of the next click.
            let (icon_name, label) = match key {
                Some((_, true)) => ("general/arrowUp", "Sort Descending"),
                Some((_, false)) => ("general/arrowDown", "No Sorting"),
                None => ("general/chevronDown", "Sort Ascending"),
            };
            let picked = self.taken(Pick::Columns, (0, index));
            let sort_name = name.clone();
            // The icon is not occluding, so the header keeps the hover that shows it.
            let sort = div()
                .id(("database-data-sort", index))
                .debug_selector(move || format!("database-data-sort-{index}"))
                .flex_none()
                .min_w(px(ROW_HEIGHT))
                .h(px(ROW_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(CONTROL_RADIUS))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .when(key.is_none(), |this| {
                    this.invisible()
                        .group_hover(HEADER_GROUP, |style| style.visible())
                })
                .tooltip(move |_, cx| tooltip(label, None, cx))
                .tooltip_show_delay(TOOLTIP_CREATE_DELAY)
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if event.modifiers().shift {
                        this.add_sort(&sort_name, cx);
                    } else {
                        this.cycle_sort(&sort_name, cx);
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(SPACE_XS))
                        .child(icon_sized(icon_name, ICON, theme))
                        .when_some(
                            key.filter(|(position, _)| *position > 0),
                            |this, (position, _)| {
                                this.child(
                                    div()
                                        .text_size(px(TEXT_SMALL))
                                        .text_color(theme.text_muted)
                                        .child((position + 1).to_string()),
                                )
                            },
                        ),
                );
            // The name takes the presses of the header, so a press on the icon does not select
            // the column; the cell takes the moves of a drag across the header. Shift adds the
            // column to the sort, except while it extends a selection of columns that is
            // already drawn from the header.
            let title_name = name.clone();
            let title = div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(name)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        let extends_columns =
                            this.rects.iter().any(|span| span.pick == Pick::Columns);
                        if event.modifiers.shift && !extends_columns {
                            this.add_sort(&title_name, cx);
                        } else {
                            this.press(Pick::Columns, 0, index, &event.modifiers, cx);
                        }
                    }),
                );
            let resize = div()
                .id(("database-data-column-resize", index))
                .debug_selector(move || format!("database-data-column-resize-{index}"))
                .absolute()
                .top_0()
                .right_0()
                .h_full()
                .w(px(RESIZE_HANDLE_WIDTH))
                .occlude()
                .cursor_col_resize()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.start_column_resize(index, event.position, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.click_count() >= 2 {
                        this.auto_fit_column(index, window, cx);
                    }
                }));
            cells = cells.child(
                div()
                    .id(("database-data-head", index))
                    .debug_selector(move || format!("database-data-head-{index}"))
                    .group(HEADER_GROUP)
                    .relative()
                    .w(px(width))
                    .flex_none()
                    .h_full()
                    .pl(px(SPACE_S))
                    .pr(px(SPACE_L))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .overflow_hidden()
                    .border_r_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .when(picked, |this| this.bg(theme.selection))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        this.drag_over((0, index), Some(Pick::Columns), cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            if !this.taken(Pick::Columns, (0, index)) {
                                this.press(Pick::Columns, 0, index, &Modifiers::default(), cx);
                            }
                            this.drag = None;
                            this.header_menu(index, event.position, cx);
                        }),
                    )
                    .child(title)
                    .child(sort)
                    .child(resize),
            );
        }
        let corner = div()
            .id("database-data-corner")
            .debug_selector(|| "database-data-corner".to_owned())
            .flex_none()
            .w(px(gutter))
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.select_all(cx);
                }),
            );
        div()
            .flex()
            .flex_none()
            .h(px(CONTROL_HEIGHT))
            .bg(theme.tab_selected)
            .border_b_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(corner)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(cells),
            )
            .into_any_element()
    }

    /// The header of the turned grid: the names of the columns stand in the first column, so
    /// the header names the rows of the table, `Row 1`, `Row 2` and so on.
    fn transposed_header(&self, theme: &Theme, shift: f32) -> AnyElement {
        let mut cells = div().relative().left(px(shift)).flex().h_full();
        cells = cells.child(
            div()
                .id("database-data-transposed-corner")
                .debug_selector(|| "database-data-transposed-head-0".to_owned())
                .flex_none()
                .w(px(CELL_WIDTH))
                .h_full()
                .px(px(SPACE_S))
                .flex()
                .items_center()
                .border_r_1()
                .border_color(theme.border)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child("Column"),
        );
        for row in 0..self.model.row_count() {
            cells = cells.child(
                div()
                    .id(("database-data-transposed-head", row))
                    .debug_selector(move || format!("database-data-transposed-head-{}", row + 1))
                    .flex_none()
                    .w(px(CELL_WIDTH))
                    .h_full()
                    .px(px(SPACE_S))
                    .flex()
                    .items_center()
                    .border_r_1()
                    .border_color(theme.border)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(format!("Row {}", self.row_number(row))),
            );
        }
        div()
            .flex()
            .flex_none()
            .h(px(CONTROL_HEIGHT))
            .bg(theme.tab_selected)
            .border_b_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(cells),
            )
            .into_any_element()
    }

    /// The number that the row at `row` of the page shows: the rows of the earlier pages come
    /// first, so the first row of the second page is the one after the page size.
    fn row_number(&self, row: usize) -> usize {
        self.page * self.page_rows + row + 1
    }

    /// The width of the column of row numbers. The longest number that the page can show
    /// decides it, in the font of the data.
    fn gutter_width(&self, window: &Window) -> f32 {
        let longest = (self.page * self.page_rows + self.model.row_count()).max(1);
        let text = longest.to_string();
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let run = style.to_run(text.len());
        let line =
            window
                .text_system()
                .shape_line(text.into(), size, std::slice::from_ref(&run), None);
        f32::from(line.width()) + 2. * SPACE_S
    }

    /// The rows of the grid in `range`. Each row starts with its number, which stays in place
    /// when the grid scrolls sideways: the cells scroll in a clip beside the number.
    fn rows(
        &mut self,
        range: std::ops::Range<usize>,
        theme: &Theme,
        gutter: f32,
        shift: f32,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        if self.transpose {
            return self.transposed_rows(range, theme, shift, cx);
        }
        let columns = self.model.columns().len();
        let visible = self.visible_columns();
        let total_columns = self.columns.len().max(columns);
        let visible_width: f32 = visible
            .iter()
            .map(|&column| self.column_width(column))
            .sum();
        let mut rows = Vec::new();
        for index in range {
            let Some(row) = self.model.row(index) else {
                continue;
            };
            let kind = row.kind();
            let error = row.error().map(str::to_owned);
            let marked = self
                .rects
                .iter()
                .any(|span| (span.top..=span.bottom).contains(&index));
            let mut line = div()
                .id(("database-data-row", index))
                .debug_selector(move || format!("database-data-row-{index}"))
                .relative()
                .flex()
                .flex_none()
                .w(px(gutter + visible_width))
                .h(px(DATA_ROW_HEIGHT))
                .when(index % 2 == 1, |this| this.bg(theme.hover.opacity(0.3)))
                .when(kind == RowKind::New, |this| {
                    this.bg(theme.accent.opacity(0.12))
                })
                .when(kind == RowKind::Deleted, |this| {
                    this.bg(theme.stripe_error.opacity(0.12))
                });
            // The number is the first child: it is laid out in the gutter and moved back by the
            // offset of the rows, so that it stays where the grid starts.
            let number = self.row_number(index);
            line = line.child(
                div()
                    .id(("database-data-number", index))
                    .debug_selector(move || format!("database-data-number-{index}"))
                    .flex_none()
                    .relative()
                    .left(px(-shift))
                    .h_full()
                    .w(px(gutter))
                    .px(px(SPACE_S))
                    .flex()
                    .items_center()
                    .justify_end()
                    .border_r_1()
                    .border_color(theme.border)
                    .bg(if marked {
                        theme.selection
                    } else {
                        theme.editor_bg
                    })
                    .text_color(theme.text_muted)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.press(Pick::Rows, index, 0, &event.modifiers, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        this.drag_over((index, 0), Some(Pick::Rows), cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            if !this.taken(Pick::Rows, (index, 0)) {
                                this.press(Pick::Rows, index, 0, &Modifiers::default(), cx);
                            }
                            this.drag = None;
                            this.menu(event.position, cx);
                            cx.notify();
                        }),
                    )
                    .child(number.to_string()),
            );
            // The cells scroll in a clip beside the number, so they never pass under it.
            let mut cells_row = div()
                .relative()
                .left(px(shift))
                .flex()
                .flex_none()
                .h_full()
                .w(px(visible_width));
            for &column in &visible {
                let width = self.column_width(column);
                let value = row.cell(column).cloned();
                let edited = row.is_edited(column);
                let selected = self
                    .selected
                    .is_some_and(|(row, found)| row == index && found == column);
                let in_range = self.in_range(index, column);
                let editing = self
                    .editing
                    .as_ref()
                    .is_some_and(|editing| editing.row == index && editing.column == column);
                let text = match (&value, editing) {
                    (Some(value), false) => value.text(),
                    _ => String::new(),
                };
                let mut cell = div()
                    .id(("database-data-cell", index * total_columns + column))
                    .debug_selector(move || format!("database-data-cell-{index}-{column}"))
                    .relative()
                    .w(px(width))
                    .flex_none()
                    .h_full()
                    .px(px(SPACE_S))
                    .overflow_hidden()
                    .border_r_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .when(in_range, |this| this.bg(theme.selection))
                    .when(selected, |this| this.bg(theme.selection_hover))
                    .when(edited, |this| this.bg(theme.accent.opacity(0.2)))
                    .when(matches!(value, Some(Value::Null)), |this| {
                        this.text_color(theme.text_muted).italic()
                    })
                    .when(kind == RowKind::Deleted, |this| {
                        this.text_color(theme.text_muted)
                    })
                    .cursor_text()
                    .child(if editing {
                        let field = self
                            .editing
                            .as_ref()
                            .map(|editing| editing.field.clone())
                            .unwrap_or_default();
                        div()
                            .flex()
                            .items_center()
                            .size_full()
                            .children(text_field_children_named(
                                FieldMouse::new(cx, |this| {
                                    this.editing.as_mut().map(|editing| &mut editing.field)
                                }),
                                "database-data-cell-field",
                                &field,
                                theme.text,
                                theme.text,
                                theme.selection,
                                theme.caret,
                                TEXT_SMALL,
                                true,
                            ))
                            .into_any_element()
                    } else {
                        div().child(text).into_any_element()
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            // The cell being edited takes its own press and drag in its field.
                            if this.editing.as_ref().is_some_and(|editing| {
                                editing.row == index && editing.column == column
                            }) {
                                return;
                            }
                            this.press(Pick::Cells, index, column, &event.modifiers, cx);
                        }),
                    )
                    .on_mouse_move(
                        cx.listener(move |this, _, _, cx| {
                            this.drag_over((index, column), None, cx)
                        }),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if event.click_count() >= 2 {
                            this.begin_edit(index, column, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            if !this.in_range(index, column) {
                                this.press(Pick::Cells, index, column, &Modifiers::default(), cx);
                            }
                            // The menu acts on the cell under the pointer, and the rectangles stay.
                            this.selected = Some((index, column));
                            this.drag = None;
                            this.menu(event.position, cx);
                            cx.notify();
                        }),
                    );
                if error
                    .as_ref()
                    .is_some_and(|_| visible.first().copied() == Some(column))
                {
                    cell = cell.child(
                        div()
                            .id(("database-data-row-error", index))
                            .debug_selector(move || format!("database-data-row-error-{index}"))
                            .absolute()
                            .left(px(SPACE_S))
                            .top_0()
                            .h_full()
                            .px(px(SPACE_S))
                            .bg(theme.stripe_error)
                            .text_color(theme.over_accent)
                            .child(error.clone().unwrap_or_default()),
                    );
                }
                cells_row = cells_row.child(cell);
            }
            line = line.child(
                div()
                    .flex_none()
                    .relative()
                    .left(px(-shift))
                    .w(px(visible_width))
                    .h_full()
                    .overflow_hidden()
                    .child(cells_row),
            );
            rows.push(line);
        }
        rows
    }

    /// The rows of the turned grid: one row per column of the table, its name first and then
    /// the value of that column in every row of the page.
    fn transposed_rows(
        &mut self,
        range: std::ops::Range<usize>,
        theme: &Theme,
        shift: f32,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let rows = self.model.row_count();
        let width = CELL_WIDTH * (rows + 1) as f32;
        let mut lines = Vec::new();
        for column in range {
            let Some(found) = self.model.columns().get(column).cloned() else {
                continue;
            };
            let mut line = div()
                .id(("database-data-transposed-row", column))
                .debug_selector(move || format!("database-data-transposed-row-{column}"))
                .relative()
                .left(px(shift))
                .flex()
                .flex_none()
                .w(px(width))
                .h(px(DATA_ROW_HEIGHT))
                .when(column % 2 == 1, |this| this.bg(theme.hover.opacity(0.3)));
            line = line.child(
                div()
                    .id(("database-data-transposed-name", column))
                    .debug_selector(move || format!("database-data-transposed-name-{column}"))
                    .flex_none()
                    .h_full()
                    .w(px(CELL_WIDTH))
                    .px(px(SPACE_S))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .border_r_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.tab_selected)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(found.name.clone()),
            );
            for row in 0..rows {
                let value = self
                    .model
                    .row(row)
                    .and_then(|found| found.cell(column))
                    .cloned();
                let in_range = self.in_range(row, column);
                let selected = self.selected == Some((row, column));
                let cell = div()
                    .id(("database-data-transposed-cell", column * rows + row))
                    .debug_selector(move || format!("database-data-transposed-cell-{column}-{row}"))
                    .relative()
                    .w(px(CELL_WIDTH))
                    .flex_none()
                    .h_full()
                    .px(px(SPACE_S))
                    .overflow_hidden()
                    .border_r_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .when(in_range, |this| this.bg(theme.selection))
                    .when(selected, |this| this.bg(theme.selection_hover))
                    .when(matches!(value, Some(Value::Null)), |this| {
                        this.text_color(theme.text_muted).italic()
                    })
                    .cursor_text()
                    .child(match &value {
                        Some(value) => value.text(),
                        None => String::new(),
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.press(Pick::Cells, row, column, &Modifiers::default(), cx);
                            // The turned grid takes one cell at a time, so the press draws no drag.
                            this.drag = None;
                        }),
                    );
                line = line.child(cell);
            }
            lines.push(line);
        }
        lines
    }

    /// Whether the cell at `row` and `column` is inside one of the rectangles.
    fn in_range(&self, row: usize, column: usize) -> bool {
        self.rects.iter().any(|span| span.contains(row, column))
    }
}

impl Render for DatabaseDataView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        // The rows scroll first, so that the header and the numbers below read this frame's offset.
        // The turned grid has no numbers of its own: its first column is the names.
        let gutter = if self.transpose {
            0.
        } else {
            self.gutter_width(window)
        };
        self.edge_scroll(window, gutter);
        let shift = f32::from(self.scroll.0.borrow().base_handle.offset().x);
        let toolbar = self.toolbar(&theme, cx);
        let question = self.question_band(&theme, cx);
        let status = self.status_line(&theme);
        let header = self.header(&theme, gutter, shift, cx);
        let (count, width) = if self.transpose {
            (
                self.model.columns().len(),
                gutter + CELL_WIDTH * (self.model.row_count() + 1) as f32,
            )
        } else {
            (self.model.row_count(), gutter + self.columns_width())
        };
        let view = cx.entity();
        let grid = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(header)
            .when(count == 0, |this| {
                this.child(div().p(px(SPACE_M)).text_color(theme.text_muted).child(
                    if self.in_flight.is_some() {
                        "Reading the rows…"
                    } else {
                        "The table has no rows on this page."
                    },
                ))
            })
            .child(
                scrollable(
                    "database-data",
                    &self.scroll,
                    div().size_full().min_w(px(width)).child(
                        uniform_list(
                            "database-data-rows",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                this.rows(range, &theme, gutter, shift, cx)
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .with_horizontal_sizing_behavior(
                            ListHorizontalSizingBehavior::Unconstrained,
                        )
                        .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                        .debug_selector(|| "database-data-rows".to_owned())
                        .size_full(),
                    ),
                    &theme,
                    window,
                    cx,
                )
                .flex_1()
                .min_h_0(),
            );
        let value_editor = self.value_editor_panel(&theme, window, cx);
        let stats = self.stats_line(&theme);
        let body = div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(grid)
            .child(value_editor);
        div()
            .id("database-data-tab")
            .debug_selector(|| "database-data-tab".to_owned())
            .key_context("Database Data")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.key(event, window, cx)))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(theme.editor_bg)
            .child(toolbar)
            .child(question)
            .child(status)
            .child(body)
            .child(stats)
            // The window hears the pointer everywhere, so a drag ends on a release outside the
            // grid. The canvas draws nothing and takes no pointer.
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let moved = view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let held = event.pressed_button == Some(MouseButton::Left);
                                moved.update(cx, |this, cx| {
                                    this.drag_pointer(event.position, held, cx)
                                });
                            }
                        });
                        let released = view;
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture && event.button == MouseButton::Left
                            {
                                released.update(cx, |this, _| {
                                    this.end_drag();
                                    this.end_column_resize();
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

/// The offset of the rows along one axis after one frame of a drag that holds the pointer past
/// an edge of them. `start` and `end` are the edges of the rows on that axis, and `unit` is the
/// size of a row or a cell there. The offset moves by one unit or more, as many as the pointer
/// is past the edge (at most four), and it stops at the ends. Offsets are negative when the
/// rows are scrolled down or to the right, as GPUI keeps them, and `max` is the distance that
/// they can scroll. The result is `None` while the pointer is among the rows, or when they
/// cannot move that way.
fn edge_step(offset: f32, max: f32, pointer: f32, start: f32, end: f32, unit: f32) -> Option<f32> {
    let step = |distance: f32| (distance / unit).ceil().clamp(1., 4.) * unit;
    if pointer < start {
        let next = (offset + step(start - pointer)).min(0.);
        (next > offset).then_some(next)
    } else if pointer > end {
        let next = (offset - step(pointer - end)).max(-max);
        (next < offset).then_some(next)
    } else {
        None
    }
}

fn count_of(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(integer) if *integer >= 0 => Some(*integer as u64),
        Value::Decimal(text) => text.trim().parse::<u64>().ok(),
        Value::Real(real) if *real >= 0. => Some(*real as u64),
        _ => None,
    }
}

/// A number of the statistics line with up to six decimals and no trailing zeros.
fn stat_number(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let text = format!("{value:.6}");
    let trimmed = match text.split_once('.') {
        Some((whole, fraction)) => {
            let fraction = fraction.trim_end_matches('0');
            if fraction.is_empty() {
                whole.to_owned()
            } else {
                format!("{whole}.{fraction}")
            }
        }
        None => text,
    };
    if trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    // Explicit imports: a glob of the parent would bring the gpui `test` macro in place of `#[test]`.
    use super::{CELL_WIDTH, DATA_ROW_HEIGHT, Pick, Span, edge_step};

    #[test]
    fn a_cell_taken_out_of_a_rectangle_leaves_the_rest_of_it() {
        let span = Span::new(Pick::Cells, (0, 0), (2, 2));
        let rest = span.without(1, 1);
        assert_eq!(rest.len(), 4, "{rest:?}");
        assert!(rest.iter().all(|part| !part.contains(1, 1)));
        let kept = (0..=2)
            .flat_map(|row| (0..=2).map(move |column| (row, column)))
            .filter(|&(row, column)| rest.iter().any(|part| part.contains(row, column)))
            .count();
        assert_eq!(kept, 8, "every other cell stays selected");
        assert_eq!(
            span.without(5, 5),
            vec![span],
            "a cell outside stays as it is"
        );
    }

    #[test]
    fn the_grid_scrolls_at_an_edge_a_unit_at_a_time_and_stops_at_the_ends() {
        // The pointer is among the rows.
        assert_eq!(edge_step(-100., 500., 50., 0., 200., DATA_ROW_HEIGHT), None);
        // Above the top by 5 pixels: one row up.
        assert_eq!(
            edge_step(-100., 500., -5., 0., 200., DATA_ROW_HEIGHT),
            Some(-76.)
        );
        // Already at the top.
        assert_eq!(edge_step(0., 500., -5., 0., 200., DATA_ROW_HEIGHT), None);
        // Below the bottom by 50 pixels: three rows down.
        assert_eq!(
            edge_step(-100., 500., 250., 0., 200., DATA_ROW_HEIGHT),
            Some(-172.)
        );
        // At the bottom already.
        assert_eq!(
            edge_step(-500., 500., 250., 0., 200., DATA_ROW_HEIGHT),
            None
        );
        // Past the right edge by 200 pixels: two cells to the left.
        assert_eq!(
            edge_step(-100., 900., 1000., 0., 800., CELL_WIDTH),
            Some(-420.)
        );
    }
}
