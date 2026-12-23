//! The Database tool window: the sources of the project, their schema, the SQL console
//! of each source and the grid of its last result. A table or a view opens as a tab of
//! its own, where its rows are edited in place.
//!
//! The window itself knows no database product and no driver: it asks [`database::Support`]
//! for what the project has and starts a helper through it. The helper and its protocol
//! live in `services/database`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ::base::Cancel;
use database::{
    Column, Command, DataGripConsole, DataGripSource, Dialect, DownloadProgress, Driver,
    DriverKind, Event, ExecutionScope, ExecutionScopeKind, ExplainNode, ExplainPlan, ExportFormat,
    Exporter, HistoryEntry, HistoryStore, Index, Launch, MAX_RESULT_BYTES, MAX_RESULT_ROWS,
    ObjectEntry, ObjectKind, Param, PasswordStore, QuickDocTarget, ResultSet, Secret, Session,
    Source, SourceColor, SourceId, SourceSafety, SourceSafetyStore, SourceStore, Suggestion,
    Support, Table, TableKind, TableRef, Value, asked_parameters, bind_parameters,
};
use editor_view::{EditorView, ExtraTemplates, FileBar, RunFiles};
use lang_api::{
    MigrationHistory, MigrationHistoryRows, MigrationKind, MigrationModel, MigrationState,
    MigrationSupport, MigrationTool,
};
use tool_gateway::{
    DatabaseAnswer, DatabaseConnection, DatabaseDescription, DatabaseIntrospection, DatabaseObject,
    DatabaseObjectKind, DatabaseQuery, DatabaseRecentQuery, DatabaseRows, DatabaseSchema,
    DatabaseTestResult,
};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::{DATABASE_RESULTS_TOOL, DATABASE_TOOL, Settings, Stop, TabTitles, Workspace};

use crate::database_bookmarks::{BookmarkAction, OnBookmark, SavedQueriesModal};
use crate::database_chart::ChartModal;
use crate::database_chooser::{ChooseScope, StatementChooserModal};
use crate::database_compare::{CompareSide, ConsoleOpen, SchemaCompareDialog};
use crate::database_console_history::{ConsoleHistoryModal, OnConsoleRestore};
use crate::database_console_manage::{OnConsoleRename, RenameConsoleModal};
use crate::database_data::DatabaseDataView;
use crate::database_datagrip::DataGripImportModal;
use crate::database_datagrip_sources::DataGripSourcesModal;
use crate::database_diagram::DatabaseDiagramView;
use crate::database_generator::{DataGeneratorDialog, GeneratorAction};
use crate::database_go_to::{GoToObjectModal, OpenObject};
use crate::database_history::{HistoryAction, HistoryPick, QueryHistoryDialog};
use crate::database_import::{ImportAction, ImportDataDialog};
use crate::database_index::CreateIndexModal;
use crate::database_index_manage::{DropIndexModal, RenameIndexModal};
use crate::database_modify::ModifyTableDialog;
use crate::database_password;
use crate::database_quick_doc::QuickDocModal;
use crate::database_referencing::{OnReferencingPick, ReferencingRowsModal};
use crate::database_result_diff::ResultDiffModal;
use crate::database_routine::CreateRoutineModal;
use crate::database_sequence::CreateSequenceModal;
use crate::database_shortcuts::ShortcutsModal;
use crate::database_sources::{
    DataSourcesDialog, Opening, Snapshot, SourceChange, SourceEdit, probe_outcome,
};
use crate::database_stats::{ColumnStatsModal, StatsFilter};
use crate::database_tree::{self, Fold};
use crate::database_trigger::CreateTriggerModal;
use crate::database_view::CreateViewModal;
use crate::mcp_database::{DatabaseBridge, Job as DatabaseJob};

actions!(
    database_panel,
    [
        TreePrevious,
        TreeNext,
        TreeFirst,
        TreeLast,
        TreeExpand,
        TreeCollapse,
        TreeOpen,
        TreeConsole,
        TreeNewSource,
        TreeDelete,
        TreeRename,
        TreeQuickDoc,
        TreeRefresh,
        OpenQueryHistory,
    ]
);

/// The context of the keys of the window: the panel's element carries it.
const CONTEXT: &str = "Database";

/// The command that opens the Import DataGrip Consoles window from a notice or Find Action.
pub(crate) const DATAGRIP_IMPORT_COMMAND: &str = "database.import_datagrip";
/// The command that opens the Import DataGrip Data Sources window from Find Action.
pub(crate) const DATAGRIP_SOURCES_COMMAND: &str = "database.import_datagrip_sources";

macro_rules! database_keys {
    ($(($keys:literal, $action:ident, $idea:expr, $mac:expr)),* $(,)?) => {
        pub fn bind_keys(cx: &mut App) {
            bind_keys_for(cx, keymap::platform());
        }

        /// Binds the keys of one platform, so that a test reads the macOS table on every
        /// runner.
        fn bind_keys_for(cx: &mut App, platform: keymap::Platform) {
            $(
                let row = workspace::KeyRow {
                    keys: $keys,
                    mac: $mac,
                    action: concat!("database_panel::", stringify!($action)),
                    context: Some(CONTEXT),
                    idea: $idea,
                };
                for key in row.keys_for(platform) {
                    cx.bind_keys([KeyBinding::new(key, $action, Some(CONTEXT))]);
                }
            )*
        }

        /// The keys of the tree, for the keymap check.
        #[cfg(test)]
        pub(crate) const KEYS: &[workspace::KeyRow] = &[
            $(workspace::KeyRow {
                keys: $keys,
                mac: $mac,
                action: concat!("database_panel::", stringify!($action)),
                context: Some(CONTEXT),
                idea: $idea,
            }),*
        ];
    };
}

database_keys![
    ("up", TreePrevious, None, Some("up")),
    ("down", TreeNext, None, Some("down")),
    ("home", TreeFirst, None, Some("home")),
    ("end", TreeLast, None, Some("end")),
    ("right", TreeExpand, None, Some("right")),
    ("left", TreeCollapse, None, Some("left")),
    ("enter", TreeOpen, None, Some("enter")),
    ("ctrl-shift-f10", TreeConsole, Some("Console.Open"), None),
    ("alt-insert", TreeNewSource, Some("NewElement"), None),
    ("delete", TreeDelete, Some("$Delete"), None),
    ("shift-f6", TreeRename, Some("RenameElement"), None),
    ("ctrl-q", TreeQuickDoc, None, Some("f1")),
    ("f5", TreeRefresh, None, Some("f5")),
    ("ctrl-alt-h", OpenQueryHistory, None, Some("cmd-alt-h")),
];

/// A key of the tree, as the actions of the window name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TreeKey {
    Previous,
    Next,
    First,
    Last,
    Expand,
    Collapse,
    Open,
    Console,
    NewSource,
    Delete,
    Rename,
    QuickDoc,
    Refresh,
}

/// The row that a key moving the cursor goes to from the row at `index`: the next or the
/// previous row that is not a notice, or the first or the last one. Other keys stay.
fn tree_step(rows: &[database_tree::Entry], index: usize, key: TreeKey) -> Option<usize> {
    let selectable = |row: &database_tree::Entry| row.kind != database_tree::Kind::Notice;
    match key {
        TreeKey::Previous => rows[..index].iter().rposition(selectable),
        TreeKey::Next => (index + 1..rows.len()).find(|&next| selectable(&rows[next])),
        TreeKey::First => rows.iter().position(selectable),
        TreeKey::Last => rows.iter().rposition(selectable),
        _ => None,
    }
}

/// The first child of the row at `index`, when the row has one: the next row that is not a
/// notice, if it is deeper than the row.
fn tree_child(rows: &[database_tree::Entry], index: usize) -> Option<usize> {
    let child =
        (index + 1..rows.len()).find(|&next| rows[next].kind != database_tree::Kind::Notice)?;
    (rows[child].depth > rows[index].depth).then_some(child)
}

/// The parent of the row at `index`: the last row above it that is less deep.
fn tree_parent(rows: &[database_tree::Entry], index: usize) -> Option<usize> {
    let depth = rows[index].depth;
    rows[..index].iter().rposition(|row| row.depth < depth)
}

/// The panel of the window, for scripts and for tests.
pub struct ActiveDatabase(pub Entity<DatabasePanel>);

impl Global for ActiveDatabase {}

/// The state folder of the project, for the editor that asks whether a `.sql` file is a
/// console and may run it.
#[derive(Clone)]
pub struct DatabaseConsoleRoot(pub PathBuf);

impl Global for DatabaseConsoleRoot {}

/// The support the application gave before the window was built.
static SUPPORT: Mutex<Option<Arc<dyn Support>>> = Mutex::new(None);

/// The store of source passwords, put in place before the window is built. A window test
/// gives its own store, so no test writes the password of a user.
pub struct ActivePasswords(pub Arc<dyn PasswordStore>);

impl Global for ActivePasswords {}

/// Whether the machine has a store of passwords, as the window learned it in the
/// background. The reason of a missing store is the text the store gave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Secrets {
    #[default]
    Checking,
    Ready,
    Unavailable(String),
}

impl Secrets {
    fn ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    fn reason(&self) -> Option<&str> {
        match self {
            Self::Unavailable(reason) => Some(reason),
            _ => None,
        }
    }
}

/// The order of the write jobs of the password store. The background calls of one source
/// take the gate one at a time, and a job whose source already has a later job leaves the
/// entry to it: a password written by an add cannot come back after the remove that
/// followed it.
#[derive(Default)]
struct PasswordJobs {
    next: AtomicU64,
    /// The last job of each source.
    latest: Mutex<HashMap<SourceId, u64>>,
    /// One write of the store at a time.
    gate: Mutex<()>,
}

impl PasswordJobs {
    fn begin(&self, source: &SourceId) -> u64 {
        let serial = self.next.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if let Ok(mut latest) = self.latest.lock() {
            latest.insert(source.clone(), serial);
        }
        serial
    }

    fn is_latest(&self, source: &SourceId, serial: u64) -> bool {
        self.latest
            .lock()
            .ok()
            .and_then(|latest| latest.get(source).copied())
            == Some(serial)
    }
}

/// Puts the language side of the window in place. The application calls it before it opens
/// the project, so no file of the project or of the language is read here.
pub fn set_database_support(support: Arc<dyn Support>) {
    if let Ok(mut slot) = SUPPORT.lock() {
        *slot = Some(support);
    }
}

fn support() -> Option<Arc<dyn Support>> {
    SUPPORT.lock().ok().and_then(|slot| slot.clone())
}

/// The language side of the migrations, put in place before the window opens. It lives in
/// a global so that a window test gives its own project without touching another one.
pub struct ActiveMigrations(pub Option<Arc<dyn MigrationSupport>>);

impl Global for ActiveMigrations {}

/// The migrations support the application gave before the window was built.
static MIGRATIONS: Mutex<Option<Arc<dyn MigrationSupport>>> = Mutex::new(None);

/// Puts the language side of the migrations in place. The window copies it into
/// [`ActiveMigrations`] when it is built.
pub fn set_migration_support(support: Arc<dyn MigrationSupport>) {
    if let Ok(mut slot) = MIGRATIONS.lock() {
        *slot = Some(support);
    }
}

/// The migrations support the application gave, for the global of the window.
pub fn migration_support() -> Option<Arc<dyn MigrationSupport>> {
    MIGRATIONS.lock().ok().and_then(|slot| slot.clone())
}

/// How often the window reads the events of its helpers.
const POLL: Duration = Duration::from_millis(50);
/// How often the window reads the bytes of a driver download.
const DOWNLOAD_TICK: Duration = Duration::from_millis(100);
/// How often and how many times the drivers are read again when the window has none yet.
const DRIVER_TICK: Duration = Duration::from_millis(500);
const DRIVER_TRIES: usize = 60;
/// The width of a cell of the result grid.
const CELL_WIDTH: f32 = 160.;
/// The width of the tree.
/// The narrowest tree: the buttons of its toolbar fit, and the names of the upper levels
/// have this much room.
const TREE_MIN: f32 = 256.;
/// The narrowest console beside the tree.
const RIGHT_MIN: f32 = 360.;
/// The width of the divider between the tree and the console.
const TREE_SPLIT: f32 = 5.;
/// The width a row takes beside its name: the indent of a source, the chevron, the icon and
/// the gaps around them, and the mark of the connection of a source.
const TREE_ROW_CHROME: f32 = 2. * ROW_PADDING_X + 16. + SPACE_S + ICON + TREE_ICON_GAP + SPACE_S;
/// The height of a field of the form.
const FIELD_HEIGHT: f32 = 26.;
/// The icons of the two copy buttons of a result: one cell and its whole row. They differ,
/// so the two buttons are told apart at a glance.
const COPY_CELL_ICON: &str = "general/copy";
const COPY_ROW_ICON: &str = "general/editorAndPreview";

/// A statement the window sends, with the row limit that goes with it.
type SentQuery = (String, Option<usize>);

/// The command and the key of Explain Plan. The key is clear of the IDEA keymap: Ctrl+Shift+E
/// is Recent Locations there.
pub const EXPLAIN_PLAN: &str = "database.explain_plan";
pub const EXPLAIN_KEY: &str = "alt-shift-e";
/// Run SQL Script of the open `.sql` file, from Find Action and from the menu of the file.
pub const RUN_SQL_SCRIPT: &str = "database.run_script";

/// What the console asks before it runs a statement with placeholders: the value of each
/// name, with the last value of the console already in its field.
/// The state of a drag of the divider between the tree and the console.
#[derive(Clone, Copy, Debug)]
struct TreeDrag {
    /// The x of the pointer when the drag began.
    start: f32,
    /// The width of the tree when the drag began.
    value: f32,
}

/// What a source does once it has connected: the schema it reads, or the statements of a
/// console that a run started before the connection.
#[derive(Clone, Debug, PartialEq)]
enum AfterConnect {
    /// The connection needs nothing from the window: its schema is already read.
    None,
    Schema,
    Run {
        text: String,
        max_rows: Option<usize>,
        stop_on_error: bool,
        /// The read-only guard still applies: a run the user allowed clears it.
        guard: bool,
    },
}

#[derive(Clone)]
pub(crate) struct AskParameters {
    pub(crate) source: SourceId,
    /// The database the statement runs against; `None` is the one of the source address.
    pub(crate) database: Option<String>,
    pub(crate) sql: String,
    pub(crate) max_rows: Option<usize>,
    pub(crate) fields: Vec<AskField>,
    pub(crate) focused: usize,
}

/// One statement of the console that waits for its turn.
struct QueuedStatement {
    source: SourceId,
    /// The database the statement runs against; `None` is the one of the source address.
    database: Option<String>,
    sql: String,
    max_rows: Option<usize>,
    /// The values of the placeholders, once the user gave them; `None` asks first.
    params: Option<Vec<Param>>,
}

/// A read of a data tab that waits for the helper of its database to connect.
struct PendingDataQuery {
    source: SourceId,
    database: String,
    sql: String,
    max_rows: Option<usize>,
    ticket: DataTicket,
    reader: Entity<DatabaseDataView>,
}

#[derive(Clone)]
pub(crate) struct AskField {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) value: TextField,
}

/// One value a statement asks for and the field of the dialog.
impl AskParameters {
    fn answered(&self) -> HashMap<String, String> {
        self.fields
            .iter()
            .map(|field| (field.key.clone(), field.value.text.clone()))
            .collect()
    }
}

/// A transaction command the helper has not answered yet, and what waits for it.
struct TransactionCommand {
    source: SourceId,
    /// The database the command runs against; `None` is the one of the source address.
    database: Option<String>,
    kind: Transaction,
    after: Option<PendingAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transaction {
    AutoCommit(bool),
    Commit,
    Rollback,
}

/// What happens once the user decided the open transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PendingAction {
    CloseConsole(PathBuf),
    Disconnect(SourceId),
    RemoveSource(SourceId),
}

/// The question of a close or a disconnect with a transaction still open. It stands over
/// the console until the user commits, rolls back or cancels.
struct PendingQuestion {
    source: SourceId,
    /// The database of the transaction the question is about; `None` is the source itself.
    database: Option<String>,
    action: PendingAction,
}

/// The form behind the Export button of a result tab.
#[derive(Clone)]
pub(crate) struct ExportDialog {
    pub(crate) tab_id: u64,
    pub(crate) format: ExportFormat,
    /// The table of the INSERT statements. A result of one table fills it, and a result
    /// of no table leaves the field for the user.
    pub(crate) table: TextField,
    /// The result named its table, so the form does not ask for it.
    pub(crate) known_table: bool,
}

/// Where an export goes: a file the user picked, or the clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExportTarget {
    File(PathBuf),
    Clipboard,
}

/// An export in flight: the statement runs again without a row limit, and its rows become
/// the text of the format while they arrive.
struct ExportJob {
    tab_id: u64,
    source: SourceId,
    /// The database the statement runs against; `None` is the one of the source address.
    database: Option<String>,
    /// The id of the query that fills the text.
    id: u64,
    exporter: Exporter,
    target: ExportTarget,
}

/// A destructive action of the tree on a table or a view, waiting for the answer of the
/// user before any statement goes to the database.
#[derive(Clone)]
pub(crate) struct TableActionPrompt {
    pub(crate) source: SourceId,
    pub(crate) database: Option<String>,
    pub(crate) table: Table,
    pub(crate) action: TableAction,
}

/// The destructive actions of the menu of a table or a view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TableAction {
    Truncate,
    Drop,
}

/// A run that a read-only source held back: the statements wait for `Execute Anyway`, and
/// Cancel drops them. The verb is the keyword of the first statement that may change data.
#[derive(Clone, Debug)]
pub(crate) struct ReadOnlyAsk {
    pub(crate) source: SourceId,
    pub(crate) database: Option<String>,
    pub(crate) text: String,
    pub(crate) max_rows: Option<usize>,
    pub(crate) stop_on_error: bool,
    pub(crate) verb: &'static str,
}

/// What the Manage form of the tree does: a statement about a database, a schema or a
/// table that the user creates, renames or drops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ManageKind {
    CreateDatabase,
    RenameDatabase,
    DropDatabase,
    CreateSchema,
    RenameSchema,
    DropSchema,
    RenameTable(Table),
}

impl ManageKind {
    /// The heading of the form.
    pub(crate) fn title(&self) -> &'static str {
        match self {
            Self::CreateDatabase => "Create Database",
            Self::RenameDatabase => "Rename Database",
            Self::DropDatabase => "Drop Database",
            Self::CreateSchema => "Create Schema",
            Self::RenameSchema => "Rename Schema",
            Self::DropSchema => "Drop Schema",
            Self::RenameTable(table) if table.kind == TableKind::View => "Rename View",
            Self::RenameTable(_) => "Rename Table",
        }
    }

    /// The option of a drop, when the product has one: Force closes the active connections
    /// of a PostgreSQL database, Cascade takes the objects of a schema with it.
    pub(crate) fn option(&self, dialect: Dialect) -> Option<&'static str> {
        match self {
            Self::DropDatabase if dialect == Dialect::PostgreSql => {
                Some("Force (drop active connections)")
            }
            Self::DropSchema if drops_cascade(dialect) => Some("Cascade"),
            _ => None,
        }
    }
}

/// The form behind New, Rename and Drop of the tree: the name of the object, the option of
/// a drop, the statement the dialog would run and the buttons.
#[derive(Clone)]
pub(crate) struct ManageDialog {
    pub(crate) source: SourceId,
    pub(crate) kind: ManageKind,
    /// The database of the source the statement runs against: the database node the form
    /// was opened on. `None` is the database of the source address.
    pub(crate) database: Option<String>,
    /// The name the form began with: the old name of a rename, or the name of a drop.
    pub(crate) initial: String,
    /// The name the user typed: the new name of a create or a rename, or the name to drop.
    pub(crate) name: TextField,
    /// Force of Drop Database on PostgreSQL, Cascade of Drop Schema where the product has
    /// it.
    pub(crate) force: bool,
    /// The settings of a new PostgreSQL database.
    pub(crate) owner: TextField,
    pub(crate) encoding: TextField,
    pub(crate) template: TextField,
    /// The settings of a new MySQL or MariaDB database.
    pub(crate) charset: TextField,
    pub(crate) collation: TextField,
}

impl ManageDialog {
    /// The statement the form would run with its name and option, or the reason it cannot
    /// build one.
    pub(crate) fn statement(&self, dialect: Dialect) -> Result<String, String> {
        let name = self.name.text.as_str();
        match &self.kind {
            ManageKind::CreateDatabase => {
                let options = database::CreateDatabaseOptions {
                    owner: self.owner.text.clone(),
                    encoding: self.encoding.text.clone(),
                    template: self.template.text.clone(),
                    charset: self.charset.text.clone(),
                    collation: self.collation.text.clone(),
                };
                database::create_database_statement_with_options(dialect, name, &options)
            }
            ManageKind::RenameDatabase => {
                database::rename_database_statement(&self.initial, name, dialect)
            }
            ManageKind::DropDatabase => {
                database::drop_database_statement(name, self.force, dialect)
            }
            ManageKind::CreateSchema => database::create_schema_statement(name, dialect),
            ManageKind::RenameSchema => {
                database::rename_schema_statement(&self.initial, name, dialect)
            }
            ManageKind::DropSchema => database::drop_schema_statement(name, self.force, dialect),
            ManageKind::RenameTable(table) => {
                database::rename_table_statement(table, name, dialect)
            }
        }
    }
}

/// Whether a product drops the objects of a schema together with the schema.
fn drops_cascade(dialect: Dialect) -> bool {
    matches!(dialect, Dialect::PostgreSql | Dialect::H2 | Dialect::Oracle)
}

/// The database a source names in its address, when it names one: the path of a server
/// address or its `databaseName` property. A source of a file names none.
pub(crate) fn database_name_of_url(url: &str) -> Option<String> {
    let url = url.strip_prefix("jdbc:").unwrap_or(url);
    // `jdbc:sqlserver://host;databaseName=owners` and its neighbours name the database as
    // a property.
    for part in url.split(';').skip(1) {
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        if name.eq_ignore_ascii_case("databaseName") || name.eq_ignore_ascii_case("database") {
            let value = value.split('?').next().unwrap_or(value).trim();
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    // `jdbc:postgresql://host:5432/owners?user=x` names it after the host.
    let rest = url.split_once("://").map(|(_, rest)| rest)?;
    let path = rest.split('?').next().unwrap_or(rest);
    let name = path.split('/').nth(1)?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// One statement template of the SQL Scripts menu of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SqlTemplate {
    Select,
    Insert,
    Update,
    Delete,
}

impl SqlTemplate {
    fn statement(self, table: &Table, dialect: Dialect) -> String {
        match self {
            Self::Select => database::select_template(table, dialect),
            Self::Insert => database::insert_template(table, dialect),
            Self::Update => database::update_template(table, dialect),
            Self::Delete => database::delete_template(table, dialect),
        }
    }
}

/// What a data tab asked the connection for, so that the answer lands in the right place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DataRequest {
    Page,
    Count,
    AutoCommit,
    Statement(usize),
    Commit,
    Rollback,
}

/// One request of a data tab: its own serial and what it asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DataTicket {
    pub serial: u64,
    pub request: DataRequest,
}

/// An answer of the connection, as a data tab reads it.
#[derive(Clone, Debug)]
pub(crate) enum DataEvent {
    Columns(Vec<Column>),
    Rows(Vec<Vec<Value>>),
    Done {
        update_count: Option<u64>,
        cancelled: bool,
    },
    Error(String),
}

/// A transaction command of a data tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DataCommand {
    AutoCommit(bool),
    Commit,
    Rollback,
}

/// One answer of a connection that has no helper, for the window tests.
#[derive(Clone, Debug, Default)]
pub(crate) struct ScriptedReply {
    pub result: ResultSet,
    pub error: Option<String>,
}

/// What a scripted connection was asked, in order, for the window tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ScriptedCommand {
    Query {
        sql: String,
        max_rows: Option<usize>,
    },
    AutoCommit(bool),
    Commit,
    Rollback,
    Cancel,
}

/// A statement of the console and the values that went with it, for the window tests.
type ParamQuery = (String, Vec<Param>);

/// A connection of the window tests: no process, the answers are known in advance.
struct Scripted {
    source: SourceId,
    rows: ResultSet,
    error: Option<String>,
    closed: Arc<AtomicBool>,
    /// The statements the window would send.
    queries: Arc<Mutex<Vec<SentQuery>>>,
    /// The values sent with the statements of the console, in order.
    param_queries: Arc<Mutex<Vec<ParamQuery>>>,
    /// The answers of the data tab, one per request; an empty queue answers with `rows`.
    replies: VecDeque<ScriptedReply>,
    /// The answers of the console, one per statement; an empty queue answers with `rows`.
    console_replies: VecDeque<ResultSet>,
    /// The answers of a script, one per statement: an `Err` fails the statement.
    console_answers: VecDeque<std::result::Result<ResultSet, String>>,
    /// Every request of the window, with the transaction commands of a data tab.
    commands: Arc<Mutex<Vec<ScriptedCommand>>>,
    /// The statement runs until the window stops it, as a long query does.
    hangs: bool,
    /// The count the connection answers a count of a console result with.
    count: Option<u64>,
    /// The tables a reading of the schema answers, once a test gives them. Without them a
    /// reading changes nothing, as it did before.
    schema: Option<Vec<Table>>,
    /// The databases each reading of the schema answers with, for the window tests.
    schema_databases: VecDeque<Vec<String>>,
}

/// One statement of the console and the tab of its result, under the console.
pub(crate) struct ConsoleResult {
    /// The id of the tab; the query that fills it carries its own one.
    pub id: u64,
    pub statement: String,
    pub source: SourceId,
    /// The database the statement ran against; `None` is the one of the source address.
    pub database: Option<String>,
    pub result: Option<ResultSet>,
    pub error: Option<String>,
    /// When the statement was sent, so its tab shows how long it ran.
    pub started: Instant,
    pub elapsed: Option<Duration>,
    pub cancelled: bool,
    /// The row limit of the last run; `None` when the statement asked for every row.
    pub limit: Option<usize>,
    /// The tab shows less than the statement returned.
    pub truncated: bool,
    /// The rows of the whole statement, when the user asked for their count.
    pub total: Option<u64>,
    /// The count of the statement runs: its tab shows an indicator and Stop stops it.
    pub counting: bool,
    /// A count may be asked for this statement: it yields rows and does not write, so
    /// asking never runs a write twice.
    pub rows_countable: bool,
    /// The bytes of the rows read so far, so a wide result stops before the window holds
    /// too much of it.
    pub bytes: usize,
    /// The tab explains a statement: its answer becomes a plan instead of a grid.
    pub explain: bool,
    /// The plan of an explained statement, once its answer is read.
    pub plan: Option<ExplainPlan>,
    /// A pinned tab stays when the console runs again; the other tabs make way for the run.
    pub pinned: bool,
}

impl ConsoleResult {
    fn new(id: u64, statement: String, source: SourceId, limit: Option<usize>) -> Self {
        Self {
            id,
            statement,
            source,
            database: None,
            result: None,
            error: None,
            started: Instant::now(),
            elapsed: None,
            cancelled: false,
            limit,
            truncated: false,
            total: None,
            counting: false,
            rows_countable: false,
            bytes: 0,
            explain: false,
            plan: None,
            pinned: false,
        }
    }

    /// The tab of a statement of a given database, whose answer becomes a plan when
    /// `explain` is set.
    fn for_database(
        id: u64,
        statement: String,
        source: SourceId,
        database: Option<String>,
        limit: Option<usize>,
        explain: bool,
    ) -> Self {
        Self {
            database,
            explain,
            ..Self::new(id, statement, source, limit)
        }
    }

    /// Marks the result complete: a portion of a limited statement is truncated even when
    /// the driver does not say so, and the tab says whether the user may ask for its count.
    fn settle(&mut self, driver_truncated: bool, cancelled: bool) {
        self.cancelled |= cancelled;
        let limit = self.limit;
        let statement = self.statement.as_str();
        let Some(result) = &mut self.result else {
            self.truncated = false;
            self.rows_countable = false;
            return;
        };
        result.truncated |= driver_truncated || cancelled;
        // The driver cuts a limited statement without saying so: a portion is exactly the
        // limit, unless the statement changed rows.
        let portion = result.update_count.is_none()
            && !result.columns.is_empty()
            && limit.is_some_and(|limit| limit > 0 && result.rows.len() >= limit);
        self.truncated = result.truncated || portion;
        self.rows_countable =
            !cancelled && self.truncated && database::countable_statement(statement);
    }

    /// Whether the footer offers a count of the rows of the whole statement.
    pub(crate) fn countable(&self) -> bool {
        self.rows_countable
            && self.total.is_none()
            && !self.counting
            && !self.cancelled
            && self.error.is_none()
    }

    /// The name of the tab: the head of the statement, as a console tab names it.
    pub(crate) fn title(&self) -> String {
        let flat = self
            .statement
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let mut title: String = flat.chars().take(28).collect();
        if flat.chars().count() > 28 {
            title.push('…');
        }
        if title.is_empty() {
            return if self.explain {
                "Plan".to_owned()
            } else {
                "Statement".to_owned()
            };
        }
        if self.explain {
            format!("Plan: {title}")
        } else {
            title
        }
    }

    /// Whether the footer offers Export: the statement only reads, so running it again
    /// gives the same rows, and a plan has nothing to export.
    pub(crate) fn can_export(&self) -> bool {
        !self.explain
            && self.error.is_none()
            && !self.cancelled
            && self
                .result
                .as_ref()
                .is_some_and(|result| !result.columns.is_empty())
            && database::countable_statement(&self.statement)
    }

    fn running(&self) -> bool {
        self.elapsed.is_none() && self.error.is_none()
    }

    /// How many rows the tab read, or the count the driver changed.
    pub(crate) fn rows_text(&self) -> String {
        if self.running() {
            return "Running…".to_owned();
        }
        if self.error.is_some() {
            return "Failed".to_owned();
        }
        let Some(result) = &self.result else {
            return String::new();
        };
        if let Some(count) = result.update_count {
            return format!("{count} rows affected");
        }
        let rows = result.rows.len();
        let noun = if rows == 1 { "row" } else { "rows" };
        match self.total {
            Some(total) if total as usize > rows => {
                format!("{rows} {noun} of {}", group_digits(total))
            }
            _ if self.truncated => format!("{rows}+ {noun}"),
            _ => format!("{rows} {noun}"),
        }
    }

    /// The time and the rows of the tab, as the row under its grid shows them.
    pub(crate) fn summary(&self) -> String {
        let rows = self.rows_text();
        match self.elapsed {
            Some(elapsed) => format!("{} ms · {rows}", elapsed.as_millis()),
            None => rows,
        }
    }
}

/// The tables in the order of the tree: the schemas of the user first and the product
/// schemas after them, the tables of a schema together, and the tables of a schema by name.
/// The tree itself is built by `database_tree`, which keeps the same order; this copy serves
/// the window tests that read the order of the tables.
#[cfg(test)]
fn tree_order(mut tables: Vec<Table>) -> Vec<Table> {
    tables.sort_by_cached_key(|table| {
        (
            database::is_system_schema(&table.schema),
            table.schema.to_ascii_lowercase(),
            table.schema.clone(),
            table.name.to_ascii_lowercase(),
            table.name.clone(),
        )
    });
    tables
}

/// The statements of a source that wait for Commit or Rollback, as the console says them.
fn pending_text(pending: u32) -> String {
    match pending {
        0 => "No pending changes".to_owned(),
        1 => "1 pending statement".to_owned(),
        count => format!("{count} pending statements"),
    }
}

/// The steps of a plan as the rows of a tree: each one with how deep it is.
fn plan_rows(node: &ExplainNode, depth: usize, rows: &mut Vec<(usize, String)>) {
    rows.push((depth, node.label.clone()));
    for child in &node.children {
        plan_rows(child, depth + 1, rows);
    }
}

/// A number with a thin space between the groups of three, as the row count of a
/// result reads: `12 840`.
fn group_digits(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push('\u{a0}');
        }
        grouped.push(character);
    }
    grouped
}

/// The answer of a download: the version and the jar, or the reason it failed.
type DownloadAnswer = Result<(String, PathBuf), String>;

/// Where the file of a driver download goes: the source that waits for it, or the form of the
/// Data Sources window.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DownloadTarget {
    Source(SourceId),
    Form(DriverKind),
}

/// A driver download in flight. The window shows its bytes each tick and stops it on request;
/// the work itself is on a background thread and never waits for a frame.
struct DriverDownload {
    /// Where the file goes when the download ends.
    target: DownloadTarget,
    kind: DriverKind,
    /// What the button asked for; `None` is the newest stable version.
    version: Option<String>,
    progress: Arc<DownloadProgress>,
    cancel: Cancel,
    /// The version and the jar of a finished download, or the reason it failed.
    result: Arc<Mutex<Option<DownloadAnswer>>>,
}

/// The driver download of the Data Sources window, as the window reads it.
#[derive(Clone)]
pub(crate) struct FormDownload {
    /// A download of the window is in flight.
    pub running: bool,
    /// How far the download has come.
    pub text: Option<String>,
    /// The last answer of a download of the window: its serial, the product, and the file or
    /// the reason it failed.
    pub answer: Option<(u64, DriverKind, DownloadAnswer)>,
}

/// How long a Test Connection waits for the helper to answer.
const PROBE_LIMIT: Duration = Duration::from_secs(30);
/// The id of the one request a Test Connection sends.
const PROBE_ID: u64 = 1;

/// Starts the helper that `launch` names, asks it to connect, and reads its answer. The session
/// is dropped with the answer, which closes the helper.
fn probe_with_helper(
    launch: Result<Launch, String>,
    url: String,
    user: String,
    password: Secret,
) -> Result<String, String> {
    let session = Session::start(launch?).map_err(|error| error.to_string())?;
    session
        .send(Command::Connect {
            id: PROBE_ID,
            url,
            user,
            password,
            properties: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + PROBE_LIMIT;
    let events = std::iter::from_fn(|| {
        let left = deadline.checked_duration_since(Instant::now())?;
        session.events().recv_timeout(left).ok()
    });
    probe_outcome(events)
}

pub struct DatabasePanel {
    workspace: WeakEntity<Workspace>,
    state_dir: PathBuf,
    /// The DataGrip configuration folders the window checks for consoles and sources.
    datagrip_roots: Vec<PathBuf>,
    /// The DataGrip consoles that wait to be imported.
    datagrip_consoles: Vec<DataGripConsole>,
    /// The texts the consoles held on their runs, as Local History keeps them.
    console_revisions: database::ConsoleHistory,
    focus: FocusHandle,
    /// The language side of the window: its drivers, the drivers of the project and the
    /// download of a driver.
    support: Option<Arc<dyn Support>>,
    sources: Vec<Source>,
    suggestions: Vec<Suggestion>,
    drivers: Vec<Driver>,
    /// The drivers are read again while the window has none: see `watch_drivers`.
    drivers_watch: bool,
    /// The nodes of the tree that the user has folded, and the ones that the user has opened, as
    /// `database_tree` tells: a node has its state from the first one until the user changes it.
    folded: HashSet<Fold>,
    unfolded: HashSet<Fold>,
    /// Whether the system schemas are listed in the tree, the item of the options menu.
    show_system_schemas: bool,
    /// The filter of the tree and whether its field is open: a text the table names must contain.
    tree_filter: TextField,
    tree_filter_open: bool,
    /// The width of the tree that the user dragged, kept with the sources. `None` is the width
    /// of the longest names.
    tree_width: Option<f32>,
    /// The divider between the tree and the console while the user drags it.
    tree_drag: Option<TreeDrag>,
    /// What a source does once it has connected, by its id.
    after_connect: HashMap<SourceId, AfterConnect>,
    selected: Option<SourceId>,
    /// The row the keys of the tree move, by its path (see `database_tree::paths`). `None`
    /// until the user moves or clicks; the selected source stands for it then.
    tree_cursor: Option<Vec<String>>,
    /// Whether the tree scrolls to the cursor on the next frame.
    tree_reveal: bool,
    tables: HashMap<SourceId, Vec<Table>>,
    /// The sources whose main schema was read, so that opening their console does not read
    /// it again.
    schema_loaded: HashSet<SourceId>,
    /// The database chosen for each open console file.
    console_databases: HashMap<PathBuf, String>,
    /// The console the user switched to last for each source.
    active_consoles: HashMap<SourceId, PathBuf>,
    /// The schema the user picked for a database other than the one of the source address.
    database_schemas: HashMap<(SourceId, String), String>,
    /// What waits for a helper of a database other than the one of the source address to
    /// connect: the console statements that were sent before it.
    database_after_connect: HashMap<(SourceId, String), Vec<AfterConnect>>,
    /// The data tab requests that wait for their database to connect.
    pending_data_queries: Vec<PendingDataQuery>,
    /// The databases each server named, from its last `schema-done`.
    server_databases: HashMap<SourceId, Vec<String>>,
    /// The helper of a database other than the one of the source address, opened under its
    /// tree node.
    database_sessions: HashMap<(SourceId, String), Session>,
    /// The connect and schema commands of such a helper that it has not answered yet.
    database_connect_ids: HashMap<(SourceId, String), u64>,
    database_schema_ids: HashMap<(SourceId, String), u64>,
    /// The schema read through such a helper, by source and database.
    database_tables: HashMap<(SourceId, String), Vec<Table>>,
    /// The tables that a reading of the schema of another database has read so far. They
    /// replace `database_tables` when the reading ends, so the shown tables stay whole.
    database_schema_staged: HashMap<(SourceId, String), Vec<Table>>,
    database_loading: HashSet<(SourceId, String)>,
    database_errors: HashMap<(SourceId, String), String>,
    expanded: HashSet<(SourceId, String, String)>,
    errors: HashMap<SourceId, String>,
    schema_loading: HashSet<SourceId>,
    /// The id of the `Schema` command that is reading the schema of a source.
    schema_ids: HashMap<SourceId, u64>,
    /// The tabs of the statements of the console, oldest first.
    results: Vec<ConsoleResult>,
    /// The tab the grid shows.
    active_result: Option<u64>,
    /// The tab of each query in flight, by the id of the query.
    tabs_by_query: HashMap<u64, u64>,
    /// The tab of each count in flight, by the id of the count query.
    count_ids: HashMap<u64, u64>,
    /// The schema the console of a source resolves bare names against, chosen in its
    /// toolbar. A source without one uses the first schema of its tree.
    default_schemas: HashMap<SourceId, String>,
    /// The schema each connection opens to, as the driver names it.
    current_schemas: HashMap<SourceId, String>,
    /// The sources whose console changed their structure since their schema was read.
    schema_stale: HashSet<SourceId>,
    /// The sources whose console changed the databases of the server since the tree read
    /// them: their other databases are read again as well.
    databases_stale: HashSet<SourceId>,
    /// The tables that a reading of the schema has read so far, when the reading follows a
    /// statement that changed the structure. They replace the tree when the reading ends, so the
    /// tree and the highlight of the console keep the old tables until the new ones are whole.
    schema_staged: HashMap<SourceId, Vec<Table>>,
    /// The statements the user ran, newest first, for the history of the console.
    console_history: Vec<String>,
    /// The filter of the rows already loaded in the result: a text a row must contain. It
    /// never sends a statement: the rows of the result are filtered as they stand.
    result_filter: TextField,
    /// Whether the field of the filter of the result is open.
    result_filter_open: bool,
    /// The rows a console statement reads at a time, as the limit dropdown of the toolbar
    /// asks: `None` follows the settings, `Some(Some(rows))` reads that many rows, and
    /// `Some(None)` asks for every row without a limit.
    result_limit_override: Option<Option<usize>>,
    /// The grid of the active result is turned: its columns are the rows of the grid.
    result_transpose: bool,
    /// The columns of the active result that the grid does not draw, by their index.
    hidden_result_columns: HashSet<usize>,
    sort: Option<(usize, bool)>,
    selected_cell: Option<(usize, usize)>,
    /// The sources whose console is in Manual, by source and database: a statement waits for
    /// Commit or Rollback.
    manual: HashMap<(SourceId, Option<String>), bool>,
    /// The source the user picked for a `.sql` script of the project, by path.
    file_sources: HashMap<PathBuf, SourceId>,
    /// The editor of each open SQL file, for the row above it: the row shows the state of
    /// this window and follows it without waiting for the file to be typed in again.
    sql_views: HashMap<PathBuf, WeakEntity<EditorView>>,
    /// The tables of a source that wait for Commit or Rollback, by source and database. The
    /// database is the one of the address when it is `None`.
    pending: HashMap<(SourceId, Option<String>), u32>,
    /// The transaction commands the helper has not answered yet.
    transaction_ids: HashMap<u64, TransactionCommand>,
    /// The question of a close or a disconnect with a transaction still open.
    question: Option<PendingQuestion>,
    /// The values the console asks before running a statement with placeholders.
    pub(crate) params_ask: Option<AskParameters>,
    /// The last value of each name of a placeholder, per source.
    param_values: HashMap<(SourceId, String), String>,
    /// The form behind the Export button of a result tab.
    pub(crate) export_dialog: Option<ExportDialog>,
    /// The export in flight, if any.
    export: Option<ExportJob>,
    /// The Truncate or Drop of a table that waits for the answer of the user.
    pub(crate) table_action: Option<TableActionPrompt>,
    /// The run that a read-only source held back, and the statement that would change it.
    pub(crate) read_only_ask: Option<ReadOnlyAsk>,
    /// The Create, Rename or Drop form of a database, a schema or a table.
    pub(crate) manage: Option<ManageDialog>,
    /// The window of the tab: a console closes itself once its transaction is decided.
    window: Option<WindowHandle<Workspace>>,
    /// The dock that shows the results of the console, when the product gives them a dock
    /// of their own. `None` keeps the results beside the tree, as the IDE does.
    results_dock: Option<&'static str>,
    /// The quote of each connected driver, from its `connected` answer.
    quotes: HashMap<SourceId, String>,
    sessions: HashMap<SourceId, Session>,
    query_ids: HashMap<(SourceId, Option<String>), u64>,
    /// The connect commands the helper has not answered yet.
    connect_ids: HashMap<SourceId, u64>,
    /// The sources whose driver the helper could not load, so the window offers the
    /// download even when a jar is present.
    driver_failed: HashSet<SourceId>,
    /// The sources whose last connection attempt was refused, by the helper or by the window.
    /// The next attempt asks for the password in the dialog, and does not take the one the
    /// window or the store holds; a connection that works clears the mark.
    connect_refused: HashSet<SourceId>,
    queue: VecDeque<QueuedStatement>,
    /// Run SQL Script stops the queue at the first statement that fails.
    script_stop: bool,
    /// The first failure of a script stopped its queue.
    script_halt: bool,
    next_id: u64,
    passwords: HashMap<SourceId, Secret>,
    /// The store of the passwords of the sources, of the machine or of a window test.
    password_store: Arc<dyn PasswordStore>,
    /// The order of the write jobs of the store.
    password_jobs: Arc<PasswordJobs>,
    /// The jobs that add a statement to the history of the project, one at a time: a job
    /// reads the file after the one before it wrote, so no completed statement is lost.
    history_jobs: Arc<Mutex<()>>,
    /// What the window learned about the store when it was built.
    secrets: Secrets,
    status: Option<String>,
    /// How many answers the downloads of the Data Sources window gave, and the last one with
    /// the product it was for.
    form_serial: u64,
    form_answer: Option<(u64, DriverKind, DownloadAnswer)>,
    /// The answers a probe gives instead of a helper, for the window tests.
    probe_script: Option<Vec<Event>>,
    /// The download of a driver that is in flight, if any.
    driver_download: Option<DriverDownload>,
    /// The migration files of the project, the checks over them and the actions of their
    /// build plugin.
    migrations: MigrationModel,
    /// The migration node of the tree is open.
    migrations_open: bool,
    /// The history of the connected source was read, so the rows carry a state.
    history_read: bool,
    /// The statements that read the history tables and the rows they gave, one tool at a
    /// time.
    history_queue: VecDeque<MigrationHistory>,
    history_columns: Vec<String>,
    history_rows: Vec<Vec<String>>,
    history_collected: Vec<MigrationHistoryRows>,
    history_pending: Option<(SourceId, u64, MigrationTool)>,
    /// The Clean action waiting for the answer of the user.
    pub(crate) clean_pending: Option<lang_api::MigrationAction>,
    scripted: Option<Scripted>,
    /// The requests of the data tabs that the helper has not answered yet.
    data_pending: HashMap<(SourceId, u64), (Entity<DatabaseDataView>, DataTicket)>,
    /// Set while the task that reads the answers of the helpers runs: it runs only while
    /// at least one connection is alive.
    polling: bool,
    /// How many times the task read the answers, for the window tests.
    #[cfg(test)]
    poll_ticks: usize,
    /// The sources the window tried to connect, in order, for the window tests.
    #[cfg(test)]
    connect_log: Vec<SourceId>,
    /// Set when the window goes away, so the helpers do not outlive it.
    window_closed: Arc<AtomicBool>,
    /// The flag of a scripted connection, raised when the window goes away.
    scripted_closed: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    tree_scroll: ScrollHandle,
    result_scroll: ScrollHandle,
    /// The connections were read from the state folder; a tool may not write before.
    sources_loaded: bool,
    /// The bridge of the MCP database tools, taken in every poll.
    tool_database: Option<Arc<DatabaseBridge>>,
    /// The statements a tool asked for, by the id of their query, until the answer.
    tool_queries: HashMap<u64, DatabaseJob>,
    /// The job of a tool whose statement the console is about to take.
    pending_tool_job: Option<DatabaseJob>,
    /// The safety of the sources, the read-only flag and the color of a tag, kept in the
    /// state folder beside the sources.
    safety_store: SourceSafetyStore,
}

impl DatabasePanel {
    pub fn create(
        workspace: WeakEntity<Workspace>,
        state_dir: PathBuf,
        cx: &mut App,
    ) -> Entity<Self> {
        let panel = cx.new(|cx| {
            let password_store: Arc<dyn PasswordStore> = cx
                .try_global::<ActivePasswords>()
                .map(|active| active.0.clone())
                .unwrap_or_else(default_passwords);
            let mut panel = Self {
                workspace,
                state_dir: state_dir.clone(),
                datagrip_roots: Vec::new(),
                datagrip_consoles: Vec::new(),
                focus: cx.focus_handle(),
                support: support(),
                sources: Vec::new(),
                suggestions: Vec::new(),
                drivers: Vec::new(),
                drivers_watch: false,
                folded: HashSet::new(),
                unfolded: HashSet::new(),
                show_system_schemas: false,
                tree_filter: TextField::default(),
                tree_filter_open: false,
                selected: None,
                tree_cursor: None,
                tree_reveal: false,
                tables: HashMap::new(),
                schema_loaded: HashSet::new(),
                console_databases: HashMap::new(),
                active_consoles: HashMap::new(),
                database_schemas: HashMap::new(),
                database_after_connect: HashMap::new(),
                pending_data_queries: Vec::new(),
                server_databases: HashMap::new(),
                database_sessions: HashMap::new(),
                database_connect_ids: HashMap::new(),
                database_schema_ids: HashMap::new(),
                database_tables: HashMap::new(),
                database_schema_staged: HashMap::new(),
                database_loading: HashSet::new(),
                database_errors: HashMap::new(),
                expanded: HashSet::new(),
                errors: HashMap::new(),
                schema_loading: HashSet::new(),
                schema_ids: HashMap::new(),
                results: Vec::new(),
                active_result: None,
                tabs_by_query: HashMap::new(),
                count_ids: HashMap::new(),
                default_schemas: HashMap::new(),
                current_schemas: HashMap::new(),
                schema_stale: HashSet::new(),
                databases_stale: HashSet::new(),
                schema_staged: HashMap::new(),
                console_history: Vec::new(),
                result_filter: TextField::default(),
                result_filter_open: false,
                result_limit_override: None,
                result_transpose: false,
                hidden_result_columns: HashSet::new(),
                sort: None,
                selected_cell: None,
                manual: HashMap::new(),
                file_sources: HashMap::new(),
                sql_views: HashMap::new(),
                pending: HashMap::new(),
                transaction_ids: HashMap::new(),
                question: None,
                params_ask: None,
                param_values: HashMap::new(),
                export_dialog: None,
                export: None,
                table_action: None,
                read_only_ask: None,
                manage: None,
                window: None,
                results_dock: None,
                quotes: HashMap::new(),
                sessions: HashMap::new(),
                query_ids: HashMap::new(),
                connect_ids: HashMap::new(),
                driver_failed: HashSet::new(),
                connect_refused: HashSet::new(),
                queue: VecDeque::new(),
                script_stop: false,
                script_halt: false,
                next_id: 1,
                passwords: HashMap::new(),
                tree_width: None,
                tree_drag: None,
                after_connect: HashMap::new(),
                password_store,
                password_jobs: Arc::new(PasswordJobs::default()),
                history_jobs: Arc::new(Mutex::new(())),
                secrets: Secrets::Checking,
                status: None,
                form_serial: 0,
                form_answer: None,
                probe_script: None,
                driver_download: None,
                migrations: MigrationModel::default(),
                migrations_open: true,
                history_read: false,
                history_queue: VecDeque::new(),
                history_columns: Vec::new(),
                history_rows: Vec::new(),
                history_collected: Vec::new(),
                history_pending: None,
                clean_pending: None,
                scripted: None,
                data_pending: HashMap::new(),
                polling: false,
                #[cfg(test)]
                poll_ticks: 0,
                #[cfg(test)]
                connect_log: Vec::new(),
                window_closed: Arc::new(AtomicBool::new(false)),
                scripted_closed: Arc::new(Mutex::new(None)),
                tree_scroll: ScrollHandle::new(),
                result_scroll: ScrollHandle::new(),
                sources_loaded: false,
                tool_database: None,
                tool_queries: HashMap::new(),
                pending_tool_job: None,
                safety_store: SourceSafetyStore::load(&state_dir),
                console_revisions: database::ConsoleHistory::load(&state_dir),
            };
            panel.load_sources(cx);
            panel.load_migrations(cx);
            panel.refresh_catalog();
            panel.watch_drivers(cx);
            panel.check_passwords(cx);
            panel
        });
        panel.update(cx, |panel, cx| {
            let workspace = panel.workspace.clone();
            let closed = panel.window_closed.clone();
            let scripted = panel.scripted_closed.clone();
            // The panel is built while the window is being updated; the hook is added
            // after that update is over.
            cx.defer(move |cx| {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |workspace, _| {
                        workspace.on_close(move || {
                            closed.store(true, Ordering::Relaxed);
                            if let Some(flag) =
                                scripted.lock().ok().and_then(|flag| flag.as_ref().cloned())
                            {
                                flag.store(true, Ordering::Relaxed);
                            }
                        })
                    });
                }
            });
        });
        panel
    }

    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Sends the results of the console to a dock of their own, leaving the tree alone in
    /// the dock of the window. `None` keeps them beside the tree.
    pub(crate) fn set_results_dock(&mut self, dock: Option<&'static str>) {
        self.results_dock = dock;
    }

    /// The dock of the results, for the places that open them on a statement.
    pub(crate) fn results_dock(&self) -> Option<&'static str> {
        self.results_dock
    }

    /// The sources of the project, as the tree shows them.
    pub fn sources(&self) -> Vec<Source> {
        self.sources.clone()
    }

    /// The source the tree has selected, when one is.
    pub(crate) fn selected_source_id(&self) -> Option<SourceId> {
        self.selected.clone()
    }

    /// The source the Import DataGrip Consoles window prefers: the selected source, then
    /// the source of the active console, then the first source.
    pub(crate) fn preferred_import_source(&self, active_path: Option<&Path>) -> Option<SourceId> {
        let known = |id: &SourceId| self.sources.iter().any(|source| &source.id == id);
        self.selected_source_id()
            .filter(known)
            .or_else(|| {
                active_path
                    .and_then(|path| database::source_of_console(&self.state_dir, path))
                    .filter(known)
            })
            .or_else(|| self.sources.first().map(|source| source.id.clone()))
    }

    /// The DataGrip source ids that are matched to the sources of the project.
    pub(crate) fn datagrip_source_map(&self) -> BTreeMap<String, String> {
        database::datagrip::imported_sources(&self.state_dir)
    }

    /// The sources that the files of the project suggest.
    pub fn suggestions(&self) -> Vec<Suggestion> {
        self.suggestions.clone()
    }

    /// The drivers the project already has.
    pub fn drivers(&self) -> Vec<Driver> {
        self.drivers.clone()
    }

    /// The safety of a source: whether a statement that changes it is refused, and the color
    /// of its tag.
    pub(crate) fn safety_for(&self, id: &SourceId) -> SourceSafety {
        self.safety_store.get(id)
    }

    /// Sets the safety of a source and writes the store, so that the next session reads the
    /// flag and the color the user picked.
    pub(crate) fn set_safety(
        &mut self,
        id: SourceId,
        safety: SourceSafety,
        cx: &mut Context<Self>,
    ) {
        self.safety_store.set(id, safety);
        if let Err(error) = self.safety_store.save(&self.state_dir) {
            self.status = Some(format!(
                "The safety of the connections was not saved: {error}"
            ));
        }
        // The rows above the SQL files show the marks of their source.
        self.refresh_sql_bars(cx);
        cx.notify();
    }

    /// The tables and views of one source, as the tree shows them.
    pub fn tables(&self, source: &SourceId) -> Vec<Table> {
        self.tables.get(source).cloned().unwrap_or_default()
    }

    /// Connects the tools of the MCP server to this window: their statements run through
    /// the same console and the same drivers as the ones of the user.
    pub(crate) fn set_tool_database(
        &mut self,
        bridge: Arc<DatabaseBridge>,
        cx: &mut Context<Self>,
    ) {
        self.tool_database = Some(bridge);
        // The queue has to be read even while no connection is open, so a tool that
        // lists the connections gets an answer.
        let polling = cx.weak_entity();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if polling
                    .update(cx, |panel, cx| {
                        let _ = this;
                        panel.poll_tool_jobs(cx);
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }

    /// Takes the jobs the MCP tools left and answers the ones the cache can answer.
    fn poll_tool_jobs(&mut self, cx: &mut Context<Self>) {
        let Some(bridge) = self.tool_database.clone() else {
            return;
        };
        while let Some(job) = bridge.take_job() {
            self.take_database_job(job, cx);
        }
    }

    fn take_database_job(&mut self, job: DatabaseJob, cx: &mut Context<Self>) {
        let query = job.query.clone();
        match query {
            DatabaseQuery::ListConnections => job.answer(DatabaseAnswer::Connections(
                self.sources
                    .iter()
                    .map(|source| self.connection_of(source))
                    .collect(),
            )),
            DatabaseQuery::TestConnection { id } => {
                match self.test_connection(&SourceId::new(id)) {
                    Ok(result) => job.answer(DatabaseAnswer::Tested(result)),
                    Err(message) => job.fail(message),
                }
            }
            DatabaseQuery::CreateConnection {
                name,
                dbms,
                url,
                need_to_check,
            } => match self.create_connection(&name, &dbms, &url, need_to_check, cx) {
                Ok(answer) => job.answer(answer),
                Err(message) => job.fail(message),
            },
            DatabaseQuery::EditConnection {
                connection_id,
                dbms,
                url,
                need_to_check,
            } => {
                match self.edit_connection(&connection_id, dbms.as_deref(), &url, need_to_check, cx)
                {
                    Ok(answer) => job.answer(answer),
                    Err(message) => job.fail(message),
                }
            }
            DatabaseQuery::ListSchemas {
                connection_id,
                selected_only,
            } => {
                let source = SourceId::new(connection_id);
                let tables = self.tables(&source);
                let mut schemas: Vec<DatabaseSchema> = Vec::new();
                for table in &tables {
                    let name = table.schema.clone();
                    if name.is_empty() || schemas.iter().any(|known| known.name == name) {
                        continue;
                    }
                    schemas.push(DatabaseSchema {
                        name,
                        database: None,
                    });
                }
                if selected_only && let Some(selected) = self.default_schemas.get(&source) {
                    schemas.retain(|schema| &schema.name == selected);
                }
                job.answer(DatabaseAnswer::Schemas(schemas));
            }
            DatabaseQuery::Introspect {
                connection_id,
                database_name,
                schema_name,
            } => {
                let source = SourceId::new(connection_id);
                if !self.sources.iter().any(|known| known.id == source) {
                    return job.fail(format!("no connection has the id {source}"));
                }
                let status = if self.sessions.contains_key(&source) {
                    self.request_schema(source.clone(), cx);
                    "started"
                } else {
                    "failed"
                };
                job.answer(DatabaseAnswer::Introspected(DatabaseIntrospection {
                    connection_id: source.as_str().to_string(),
                    database_name,
                    schema_name,
                    status: status.to_string(),
                    tables: self.tables(&source).len(),
                    partial: false,
                }));
            }
            DatabaseQuery::ObjectKinds { connection_id } => {
                let source = SourceId::new(connection_id);
                let mut kinds: Vec<DatabaseObjectKind> = Vec::new();
                for table in self.tables(&source) {
                    let code = match table.kind {
                        database::TableKind::View => "VIEW",
                        database::TableKind::Table => "TABLE",
                    };
                    if !kinds.iter().any(|known| known.code == code) {
                        kinds.push(DatabaseObjectKind {
                            code: code.to_string(),
                            name: if code == "VIEW" { "Views" } else { "Tables" }.to_string(),
                        });
                    }
                }
                job.answer(DatabaseAnswer::Kinds(kinds));
            }
            DatabaseQuery::ListObjects {
                connection_id,
                schema_name,
                database_name,
                kind,
            } => {
                let source = SourceId::new(connection_id);
                let objects = self
                    .tables(&source)
                    .into_iter()
                    .filter(|table| {
                        schema_name
                            .as_deref()
                            .is_none_or(|schema| table.schema == schema)
                    })
                    .filter(|table| {
                        kind.as_deref().is_none_or(|kind| {
                            kind.eq_ignore_ascii_case(match table.kind {
                                database::TableKind::View => "VIEW",
                                database::TableKind::Table => "TABLE",
                            })
                        })
                    })
                    .map(|table| DatabaseObject {
                        name: table.name,
                        kind: match table.kind {
                            database::TableKind::View => "VIEW",
                            database::TableKind::Table => "TABLE",
                        }
                        .to_string(),
                        schema: (!table.schema.is_empty()).then_some(table.schema),
                        database: database_name.clone(),
                    })
                    .collect();
                job.answer(DatabaseAnswer::Objects(objects));
            }
            DatabaseQuery::Describe {
                connection_id,
                database_name,
                schema_name,
                kind: _,
                object_name,
            } => {
                let source = SourceId::new(connection_id);
                let Some(table) = self.tables(&source).into_iter().find(|table| {
                    table.name == object_name
                        && schema_name
                            .as_deref()
                            .is_none_or(|schema| table.schema == schema)
                }) else {
                    return job.fail(format!(
                        "the window has no object {object_name} of {source}"
                    ));
                };
                job.answer(DatabaseAnswer::Described(DatabaseDescription {
                    name: table.name.clone(),
                    kind: match table.kind {
                        database::TableKind::View => "VIEW",
                        database::TableKind::Table => "TABLE",
                    }
                    .to_string(),
                    schema: (!table.schema.is_empty()).then_some(table.schema),
                    database: database_name,
                    columns: table
                        .columns
                        .iter()
                        .map(|column| tool_gateway::DescriptionColumn {
                            name: column.name.clone(),
                            type_name: column.type_name.clone(),
                            nullable: column.nullable,
                            primary_key: column.primary_key,
                        })
                        .collect(),
                    indexes: table
                        .indexes
                        .iter()
                        .map(|index| tool_gateway::DescriptionIndex {
                            name: index.name.clone(),
                            unique: index.unique,
                            columns: index.columns.clone(),
                        })
                        .collect(),
                    foreign_keys: table
                        .foreign_keys
                        .iter()
                        .map(|key| tool_gateway::DescriptionKey {
                            name: key.name.clone(),
                            columns: key.columns.clone(),
                            referenced_table: key.referenced_table.clone(),
                            referenced_columns: key.referenced_columns.clone(),
                        })
                        .collect(),
                    partial: table.partial,
                }));
            }
            DatabaseQuery::Execute {
                connection_id,
                query_text,
            } => self.start_tool_statement(job, &connection_id, query_text, None, cx),
            DatabaseQuery::PreviewTable {
                connection_id,
                schema_name,
                database_name,
                table_name,
                max_row_count,
            } => {
                let source = SourceId::new(connection_id);
                let kind = self
                    .sources
                    .iter()
                    .find(|known| known.id == source)
                    .map(|known| known.kind)
                    .unwrap_or_default();
                let dialect = Dialect::of(kind);
                let table = TableRef::new(schema_name.unwrap_or_default(), table_name);
                let sql = format!("SELECT * FROM {}", table.qualified(dialect));
                let _ = database_name;
                self.start_tool_statement(job, source.as_str(), sql, Some(max_row_count), cx)
            }
            DatabaseQuery::RecentQueries { connection_id } => {
                let source = SourceId::new(connection_id);
                let mut queries: Vec<DatabaseRecentQuery> = Vec::new();
                if let Some(active) = self.query_ids.get(&(source.clone(), None))
                    && let Some(index) = self.tab_of(*active)
                    && let Some(tab) = self.results.get(index)
                {
                    queries.push(DatabaseRecentQuery {
                        sql: tab.statement.clone(),
                        state: "running".to_string(),
                        elapsed_ms: tab.started.elapsed().as_millis() as u64,
                        connection_id: source.as_str().to_string(),
                    });
                }
                for sql in &self.console_history {
                    queries.push(DatabaseRecentQuery {
                        sql: sql.clone(),
                        state: "finished".to_string(),
                        elapsed_ms: 0,
                        connection_id: source.as_str().to_string(),
                    });
                }
                job.answer(DatabaseAnswer::Recent(queries));
            }
            DatabaseQuery::Cancel { session_id } => {
                let source = SourceId::new(session_id);
                let cancelled = self
                    .query_ids
                    .get(&(source.clone(), None))
                    .and_then(|id| {
                        self.sessions
                            .get(&source)
                            .map(|session| session.send(Command::Cancel { id: *id }).is_ok())
                    })
                    .unwrap_or(false);
                job.answer(DatabaseAnswer::Cancelled(cancelled));
            }
        }
    }

    fn connection_of(&self, source: &Source) -> DatabaseConnection {
        let driver = self
            .drivers
            .iter()
            .find(|driver| driver.kind == source.kind)
            .map(|driver| driver.label.clone());
        DatabaseConnection {
            id: source.id.as_str().to_string(),
            name: source.name.clone(),
            dbms: source.kind.title().to_string(),
            driver,
            url: tool_gateway::hide_secrets(&source.url),
            notice: None,
        }
    }

    fn test_connection(&self, source: &SourceId) -> Result<DatabaseTestResult, String> {
        let Some(known) = self.sources.iter().find(|known| &known.id == source) else {
            return Err(format!("no connection has the id {source}"));
        };
        let driver = self
            .drivers
            .iter()
            .find(|driver| driver.kind == known.kind)
            .map(|driver| driver.label.clone())
            .or_else(|| {
                known
                    .driver_jar
                    .as_ref()
                    .map(|jar| jar.to_string_lossy().into_owned())
            });
        if self.sessions.contains_key(source) {
            return Ok(DatabaseTestResult {
                problem: false,
                dbms: known.kind.title().to_string(),
                version: self
                    .status
                    .clone()
                    .and_then(|status| status.strip_prefix("Connected to ").map(str::to_string)),
                driver,
                result: self
                    .status
                    .clone()
                    .unwrap_or_else(|| "Connected".to_string()),
            });
        }
        Err(format!(
            "{} is not connected in the Database window: open it there to test the driver \
             and the password",
            known.name
        ))
    }

    fn create_connection(
        &mut self,
        name: &str,
        dbms: &str,
        url: &str,
        need_to_check: bool,
        cx: &mut Context<Self>,
    ) -> Result<DatabaseAnswer, String> {
        let Some(kind) = driver_kind(dbms) else {
            return Err(format!("unknown DBMS {dbms}"));
        };
        if !self.sources_loaded {
            return Err("the connections of the window are still loading".to_string());
        }
        if url.trim().is_empty() {
            return Err("the address of a connection is required".to_string());
        }
        if let Some(reason) = database::running_parameter(url) {
            return Err(reason);
        }
        let name = if name.trim().is_empty() {
            source_name(url)
        } else {
            name.trim().to_string()
        };
        let id = self.unique_id(&name);
        let source = Source {
            id: id.clone(),
            name: name.clone(),
            kind,
            // The address a project file keeps carries no password.
            url: tool_gateway::without_password(url),
            user: String::new(),
            module: None,
            driver_jar: None,
        };
        self.sources.push(source.clone());
        self.selected = Some(id.clone());
        self.save_sources(cx);
        let check = need_to_check
            .then(|| self.test_connection(&id).ok())
            .flatten();
        cx.notify();
        Ok(DatabaseAnswer::Saved(self.connection_of(&source), check))
    }

    fn edit_connection(
        &mut self,
        connection_id: &str,
        dbms: Option<&str>,
        url: &str,
        need_to_check: bool,
        cx: &mut Context<Self>,
    ) -> Result<DatabaseAnswer, String> {
        let source = SourceId::new(connection_id);
        let kind = match dbms {
            Some(dbms) => Some(driver_kind(dbms).ok_or_else(|| format!("unknown DBMS {dbms}"))?),
            None => None,
        };
        if !self.sources_loaded {
            return Err("the connections of the window are still loading".to_string());
        }
        if url.trim().is_empty() {
            return Err("the address of a connection is required".to_string());
        }
        if let Some(reason) = database::running_parameter(url) {
            return Err(reason);
        }
        let Some(index) = self.sources.iter().position(|known| known.id == source) else {
            return Err(format!("no connection has the id {connection_id}"));
        };
        let known = self.sources[index].clone();
        let moved = database::points_elsewhere(&known.url, url)
            || kind.is_some_and(|kind| kind != known.kind);
        let stripped = tool_gateway::without_password(url);
        let changed = known.url != stripped || kind.is_some_and(|kind| kind != known.kind);
        if moved {
            // The password of the old address belongs to another machine: it is not sent to
            // the new one, and the user enters it again.
            self.passwords.remove(&source);
            if self.secrets.ready() {
                self.forget_password(&known, cx);
            }
        }
        self.sources[index].url = stripped;
        if let Some(kind) = kind {
            self.sources[index].kind = kind;
        }
        if changed {
            // The address of a live connection is gone: the helper reads a new one on
            // the next open, and the schema of the old address must not be shown.
            self.sessions.remove(&source);
            self.tables.remove(&source);
            self.errors.remove(&source);
            self.forget_databases(&source);
        }
        self.save_sources(cx);
        let saved = self.sources[index].clone();
        let check = need_to_check
            .then(|| self.test_connection(&source).ok())
            .flatten();
        let mut connection = self.connection_of(&saved);
        if moved {
            connection.notice = Some(format!(
                "{} points at another host, port or database, so the stored password was \
                 removed.",
                saved.name
            ));
        }
        cx.notify();
        Ok(DatabaseAnswer::Saved(connection, check))
    }

    /// Runs a statement for a tool on the console of its connection and keeps the job
    /// until the console has the result.
    fn start_tool_statement(
        &mut self,
        job: DatabaseJob,
        connection_id: &str,
        sql: String,
        max_rows: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let source = SourceId::new(connection_id);
        if !self.sources.iter().any(|known| known.id == source) {
            return job.fail(format!("no connection has the id {connection_id}"));
        }
        if sql.trim().is_empty() {
            return job.fail("the statement is empty");
        }
        if !self.sessions.contains_key(&source) && self.scripted.is_none() {
            return job.fail(format!(
                "{} is not connected in the Database window",
                source
            ));
        }
        // The statement makes its own id; the job waits for it there.
        self.pending_tool_job = Some(job);
        let _ = self.start_statement(source, None, sql, max_rows, Vec::new(), false, cx);
    }

    fn tool_rows(&self, index: usize) -> Option<DatabaseRows> {
        let tab = self.results.get(index)?;
        let result = tab.result.clone().unwrap_or_default();
        Some(DatabaseRows {
            columns: result
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect(),
            rows: result
                .rows
                .iter()
                .map(|row| row.iter().map(Value::text).collect())
                .collect(),
            update_count: result.update_count,
            truncated: result.truncated,
            elapsed_ms: tab
                .elapsed
                .map(|elapsed| elapsed.as_millis() as u64)
                .unwrap_or(0),
            error: tab.error.clone(),
        })
    }

    /// Answers a statement a tool asked for, by the tab the console finished.
    fn answer_tool_query(&mut self, query: u64) {
        let Some(job) = self.tool_queries.remove(&query) else {
            return;
        };
        let Some(index) = self.tab_of(query) else {
            return job.fail("the console has no tab for the statement");
        };
        match self.tool_rows(index) {
            Some(rows) => job.answer(DatabaseAnswer::Rows(rows)),
            None => job.fail("the statement left no result"),
        }
    }

    /// The last result of the console or of a double-clicked table: the tab the grid
    /// shows.
    pub fn result(&self) -> Option<ResultSet> {
        self.active().and_then(|tab| tab.result.as_ref()).cloned()
    }

    fn active(&self) -> Option<&ConsoleResult> {
        let id = self.active_result?;
        self.results.iter().find(|tab| tab.id == id)
    }

    fn active_mut(&mut self) -> Option<&mut ConsoleResult> {
        let id = self.active_result?;
        self.results.iter_mut().find(|tab| tab.id == id)
    }

    /// The tab of a query in flight.
    fn tab_of(&self, query: u64) -> Option<usize> {
        let tab = *self.tabs_by_query.get(&query)?;
        self.results.iter().position(|known| known.id == tab)
    }

    /// The error of the last statement, as the driver wrote it.
    pub fn last_error(&self) -> Option<String> {
        let source = self.selected.as_ref()?;
        self.errors.get(source).cloned()
    }

    /// The `.sql` file of the console of a source.
    pub fn console_path(&self, source: &SourceId) -> Option<PathBuf> {
        self.sources
            .iter()
            .any(|known| &known.id == source)
            .then(|| database::console_path(&self.state_dir, source))
    }

    /// Every console file of every source, open in a tab or not.
    pub(crate) fn console_files(&self) -> Vec<database::ConsoleFile> {
        database::list_all_consoles(&self.state_dir, &self.sources)
    }

    /// The source a `.sql` script runs against: the console of a source, or the source
    /// the user picked in the bar above a file of the project.
    pub(crate) fn source_of_script(&self, path: &Path) -> Option<SourceId> {
        database::source_of_console(&self.state_dir, path)
            .or_else(|| self.file_sources.get(path).cloned())
    }

    /// The source the user picked for a script of the project.
    #[cfg(test)]
    pub(crate) fn file_source(&self, path: &Path) -> Option<SourceId> {
        self.file_sources.get(path).cloned()
    }

    /// Runs `path` against `source` from now on: its completion, its checks and its
    /// script follow the schema of that source.
    fn select_sql_source(&mut self, path: PathBuf, source: SourceId, cx: &mut Context<Self>) {
        self.file_sources.insert(path.clone(), source.clone());
        if let Some(language) = crate::database_console::language_for(&self.state_dir, cx) {
            language.set_file_source(&path, source.clone());
        }
        self.sync_schema(&source, cx);
        if let Some(view) = self.workspace.upgrade().and_then(|workspace| {
            workspace
                .read(cx)
                .view_of(&path)
                .and_then(|view| view.downcast::<EditorView>().ok())
        }) {
            view.update(cx, |view, cx| view.attach_support(cx));
        }
        self.refresh_sql_bars(cx);
        cx.notify();
    }

    /// The sources of the window as a menu: the choice of the source a `.sql` script of
    /// the project runs against.
    fn show_sql_source_menu(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.sources.is_empty() {
            self.status = Some("No data sources. Press + to add one.".to_owned());
            cx.notify();
            return;
        }
        let current = self.file_sources.get(&path).cloned();
        let panel = cx.weak_entity();
        let entries: Vec<MenuEntry> = self
            .sources
            .iter()
            .map(|source| {
                let panel = panel.clone();
                let target = path.clone();
                let chosen = source.id.clone();
                let picked = current.as_ref() == Some(&source.id);
                let entry = MenuEntry::new(source.name.clone(), move |_window, cx| {
                    let chosen = chosen.clone();
                    let target = target.clone();
                    let _ = panel.update(cx, |panel, cx| {
                        panel.select_sql_source(target, chosen, cx);
                    });
                });
                if picked {
                    entry.icon("general/check")
                } else {
                    entry
                }
            })
            .collect();
        let position = window.mouse_position();
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            });
        }
    }

    /// The migrations of the project, as the tree shows them.
    pub fn migrations(&self) -> &MigrationModel {
        &self.migrations
    }

    /// Whether the migration node of the tree is open.
    pub fn migrations_open(&self) -> bool {
        self.migrations_open
    }

    /// The rows of a history table, as a scripted connection would answer, for the window
    /// tests.
    #[cfg(test)]
    pub(crate) fn migration_history_for_test(
        &mut self,
        rows: Vec<MigrationHistoryRows>,
        cx: &mut Context<Self>,
    ) {
        self.apply_history(rows, cx);
    }

    /// Reads the migration files in the background, so the window shows them as soon as
    /// the language knows the project.
    fn load_migrations(&mut self, cx: &mut Context<Self>) {
        let Some(support) = cx
            .try_global::<ActiveMigrations>()
            .and_then(|active| active.0.clone())
        else {
            return;
        };
        let job = cx
            .background_executor()
            .spawn(async move { support.model() });
        cx.spawn(async move |this, cx| {
            let model = job.await;
            this.update(cx, |this, cx| {
                this.migrations = model;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Sends the statements that read the history tables of the migrations, one tool at a
    /// time, once a connection is up.
    fn request_history(&mut self, source: SourceId, cx: &mut Context<Self>) {
        if self.history_pending.is_some() || !self.history_queue.is_empty() {
            return;
        }
        if !self.sessions.contains_key(&source) || self.migrations.histories.is_empty() {
            return;
        }
        if self.scripted.is_some() {
            return;
        }
        self.history_read = false;
        self.history_collected.clear();
        self.history_queue
            .extend(self.migrations.histories.iter().cloned());
        self.send_next_history(source, cx);
    }

    fn send_next_history(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let Some(history) = self.history_queue.pop_front() else {
            let collected = std::mem::take(&mut self.history_collected);
            self.apply_history(collected, cx);
            return;
        };
        let id = self.next();
        let Some(session) = self.sessions.get(&source) else {
            return;
        };
        self.history_columns.clear();
        self.history_rows.clear();
        if session
            .send(Command::Query {
                id,
                sql: history.sql,
                timeout: None,
                max_rows: None,
                params: Vec::new(),
            })
            .is_ok()
        {
            self.history_pending = Some((source, id, history.tool));
        }
        cx.notify();
    }

    /// Asks the language to match the rows of the history tables against the files, in the
    /// background, and shows the result.
    fn apply_history(&mut self, rows: Vec<MigrationHistoryRows>, cx: &mut Context<Self>) {
        if rows.is_empty() {
            return;
        }
        let Some(support) = cx
            .try_global::<ActiveMigrations>()
            .and_then(|active| active.0.clone())
        else {
            return;
        };
        let job = cx
            .background_executor()
            .spawn(async move { support.with_history(&rows) });
        cx.spawn(async move |this, cx| {
            let model = job.await;
            this.update(cx, |this, cx| {
                this.migrations = model;
                this.history_read = true;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The rows of the history table the helper answered: the id of the statement tells
    /// them from the statements of the console.
    fn history_event(&mut self, source: &SourceId, event: Event, cx: &mut Context<Self>) -> bool {
        let Some((pending_source, id, tool)) = self.history_pending.clone() else {
            return false;
        };
        if &pending_source != source {
            return false;
        }
        match event {
            Event::Columns {
                id: event_id,
                columns,
            } if event_id == id => {
                self.history_columns = columns.into_iter().map(|column| column.name).collect();
                true
            }
            Event::Rows { id: event_id, rows } if event_id == id => {
                for row in rows {
                    self.history_rows
                        .push(row.iter().map(history_text).collect());
                }
                true
            }
            Event::Done { id: event_id, .. } if event_id == id => {
                self.history_pending = None;
                self.history_collected.push(MigrationHistoryRows {
                    tool,
                    columns: std::mem::take(&mut self.history_columns),
                    rows: std::mem::take(&mut self.history_rows),
                });
                self.send_next_history(source.clone(), cx);
                true
            }
            Event::Error {
                id: event_id,
                message,
                ..
            } if event_id == id => {
                self.history_pending = None;
                self.history_queue.clear();
                self.status = Some(format!(
                    "The history of {} is not read: {message}",
                    tool.name()
                ));
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// Runs an action of the migration plugin of the project through the Run window.
    fn run_migration_action(
        &mut self,
        action: &lang_api::MigrationAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(runs) = cx
            .try_global::<crate::script::ActiveRunPanel>()
            .map(|panel| panel.0.clone())
        else {
            return;
        };
        if action.unavailable.is_some() {
            return;
        }
        if let Some(goal) = &action.goal {
            runs.update(cx, |runs, cx| runs.run_goal(goal, cx));
        } else if let Some(task) = &action.task {
            runs.update(cx, |runs, cx| runs.run_task(task, cx));
        } else {
            return;
        }
        let workspace = self.workspace.clone();
        workspace
            .update(cx, |workspace, cx| {
                workspace.show_tool(workspace::RUN_TOOL, window, cx)
            })
            .ok();
    }

    /// Opens a migration file or the file an include names.
    fn open_migration(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| workspace.open_file(path, window, cx));
    }

    /// A source with a scripted connection, for the window tests: the tables it answers,
    /// the rows of its first result, its error and the flag its close raises.
    #[cfg(test)]
    pub(crate) fn connect_for_test(
        &mut self,
        source: Source,
        tables: Vec<Table>,
        rows: ResultSet,
        error: Option<String>,
        closed: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) {
        let id = source.id.clone();
        self.sources = vec![source];
        self.selected = Some(id.clone());
        self.tables.insert(id.clone(), tables);
        let _ = database::ensure_console(&self.state_dir, &id);
        if let Ok(mut flag) = self.scripted_closed.lock() {
            *flag = Some(closed.clone());
        }
        self.scripted = Some(Scripted {
            source: id.clone(),
            rows,
            error,
            closed,
            queries: Arc::new(Mutex::new(Vec::new())),
            param_queries: Arc::new(Mutex::new(Vec::new())),
            replies: VecDeque::new(),
            console_replies: VecDeque::new(),
            console_answers: VecDeque::new(),
            commands: Arc::new(Mutex::new(Vec::new())),
            hangs: false,
            count: None,
            schema: None,
            schema_databases: VecDeque::new(),
        });
        self.sync_schema(&id, cx);
        cx.notify();
    }

    /// The count a scripted connection answers with, for the window tests of Count rows.
    #[cfg(test)]
    pub(crate) fn scripted_count_for_test(&mut self, count: u64) {
        if let Some(scripted) = &mut self.scripted {
            scripted.count = Some(count);
        }
    }

    /// A scripted connection whose statement runs until the window stops it, for the
    /// window tests of the Stop button.
    #[cfg(test)]
    pub(crate) fn scripted_hangs_for_test(&mut self, hangs: bool) {
        if let Some(scripted) = &mut self.scripted {
            scripted.hangs = hangs;
        }
    }

    /// The answers a scripted connection gives the console, one per statement.
    #[cfg(test)]
    pub(crate) fn scripted_console_replies_for_test(&mut self, replies: Vec<ResultSet>) {
        if let Some(scripted) = &mut self.scripted {
            scripted.console_replies = replies.into();
        }
    }

    /// The answers a scripted connection gives the console, one per statement.
    #[cfg(test)]
    pub(crate) fn scripted_console_answers_for_test(
        &mut self,
        answers: Vec<std::result::Result<ResultSet, String>>,
    ) {
        if let Some(scripted) = &mut self.scripted {
            scripted.console_answers = answers.into();
        }
    }

    /// The values the window sent with the statements of its console, in order.
    #[cfg(test)]
    pub(crate) fn parameter_queries_for_test(&self) -> Vec<(String, Vec<Param>)> {
        self.scripted
            .as_ref()
            .and_then(|scripted| scripted.param_queries.lock().ok().map(|sent| sent.clone()))
            .unwrap_or_default()
    }

    /// The names of the placeholders the console asks for.
    #[cfg(test)]
    pub(crate) fn asked_parameters_for_test(&self) -> Vec<String> {
        self.params_ask
            .as_ref()
            .map(|ask| ask.fields.iter().map(|field| field.key.clone()).collect())
            .unwrap_or_default()
    }

    /// Whether the console asks Commit, Rollback or Cancel before it goes on.
    #[cfg(test)]
    pub(crate) fn transaction_question_for_test(&self) -> Option<String> {
        self.question
            .as_ref()
            .map(|question| question.source.to_string())
    }

    /// Whether a Truncate or Drop of the tree waits for the answer of the user.
    #[cfg(test)]
    pub(crate) fn table_action_pending_for_test(&self) -> bool {
        self.table_action.is_some()
    }

    /// Whether the Create, Rename or Drop form is open, for the window tests.
    #[cfg(test)]
    pub(crate) fn manage_pending_for_test(&self) -> bool {
        self.manage.is_some()
    }

    /// The statement the Manage form would run, for the window tests.
    #[cfg(test)]
    pub(crate) fn manage_preview_for_test(&self) -> Option<String> {
        let dialog = self.manage.as_ref()?;
        dialog.statement(self.dialect_of(&dialog.source)).ok()
    }

    /// The database the Manage form targets, for the window tests.
    #[cfg(all(test, windows))]
    pub(crate) fn manage_database_for_test(&self) -> Option<String> {
        self.manage
            .as_ref()
            .and_then(|dialog| dialog.database.clone())
    }

    /// The plans of the result tabs, for the window tests of Explain Plan.
    #[cfg(test)]
    pub(crate) fn plans_for_test(&self) -> Vec<(String, Option<ExplainPlan>)> {
        self.results
            .iter()
            .filter(|tab| tab.explain)
            .map(|tab| (tab.statement.clone(), tab.plan.clone()))
            .collect()
    }

    /// Whether the Export form of a result tab is open, and its format.
    #[cfg(test)]
    pub(crate) fn export_dialog_for_test(&self) -> Option<ExportFormat> {
        self.export_dialog.as_ref().map(|dialog| dialog.format)
    }

    /// The tabs of the statements of the console, for the window tests.
    #[cfg(test)]
    pub(crate) fn results_for_test(&self) -> Vec<(String, String, Option<String>)> {
        self.results
            .iter()
            .map(|tab| (tab.title(), tab.summary(), tab.error.clone()))
            .collect()
    }

    /// The statements the console remembers, for the window tests.
    #[cfg(test)]
    pub(crate) fn console_history_for_test(&self) -> Vec<String> {
        self.console_history.clone()
    }

    /// Whether a statement of the selected source still runs, for the window tests.
    #[cfg(test)]
    pub(crate) fn running_for_test(&self) -> bool {
        !self.query_ids.is_empty()
    }

    /// Whether the console of a source is in Manual, for the window tests.
    #[cfg(test)]
    pub(crate) fn manual_for_test(&self, source: &SourceId) -> bool {
        !self.auto_commit_in(source, None)
    }

    /// The folder of the state of the Database window, for the window tests.
    #[cfg(test)]
    pub(crate) fn state_dir_for_test(&self) -> PathBuf {
        self.state_dir.clone()
    }

    /// The language side of the window, for the window tests: the application puts one
    /// in place before the window is built, a test after that.
    #[cfg(test)]
    pub(crate) fn set_support_for_test(&mut self, support: Arc<dyn Support>) {
        self.support = Some(support);
    }

    /// The message of the driver notice of the selected source, for the window tests.
    #[cfg(test)]
    pub(crate) fn driver_message_for_test(&self) -> Option<String> {
        let source = self.selected_source()?;
        (self.driver_missing(source) || self.driver_failed.contains(&source.id))
            .then(|| driver_message(source))
    }

    /// Whether the store of passwords of the test is ready, for the window tests.
    #[cfg(test)]
    pub(crate) fn password_storage_ready_for_test(&self) -> bool {
        self.secrets.ready()
    }

    /// The reason the store of passwords is off, for the window tests.
    #[cfg(test)]
    pub(crate) fn password_storage_reason_for_test(&self) -> Option<String> {
        self.secrets.reason().map(str::to_owned)
    }

    /// Whether the window holds the password of a source in memory, for the window
    /// tests: a password read from the store is in place before a connection starts.
    #[cfg(test)]
    pub(crate) fn has_cached_password_for_test(&self, source: &SourceId) -> bool {
        self.passwords.contains_key(source)
    }

    /// The password the window holds in memory, for the window tests.
    #[cfg(test)]
    pub(crate) fn cached_password_for_test(&self, source: &SourceId) -> Option<String> {
        self.passwords
            .get(source)
            .map(|password| password.expose().to_owned())
    }

    /// The source the window has selected, for the window tests of the tree.
    #[cfg(test)]
    pub(crate) fn selected_source_for_test(&self) -> Option<SourceId> {
        self.selected.clone()
    }

    /// The status line of the window, for the window tests.
    #[cfg(test)]
    pub(crate) fn status_for_test(&self) -> Option<String> {
        self.status.clone()
    }

    /// The DataGrip consoles that wait to be imported, for the window tests.
    #[cfg(test)]
    pub(crate) fn datagrip_consoles_for_test(&self) -> Vec<DataGripConsole> {
        self.datagrip_consoles.clone()
    }

    /// Whether the source has an open helper session, for the window tests.
    #[cfg(test)]
    pub(crate) fn is_connected_for_test(&self, source: &SourceId) -> bool {
        self.sessions.contains_key(source)
    }

    /// Selects a cell of the result, as a click on it does, for the window tests.
    #[cfg(test)]
    pub(crate) fn select_cell_for_test(&mut self, row: usize, column: usize) {
        self.selected_cell = Some((row, column));
    }

    /// The columns of the active result the grid draws, for the window tests.
    #[cfg(test)]
    pub(crate) fn visible_result_columns_for_test(&self) -> Vec<usize> {
        self.visible_result_columns()
    }

    /// The cell of the result that is selected, for the window tests.
    #[cfg(test)]
    pub(crate) fn selected_cell_for_test(&self) -> Option<(usize, usize)> {
        self.selected_cell
    }

    /// The tables a source has read, as the tree lists them, without a connection: the tree
    /// lists them even when the source does not connect.
    #[cfg(test)]
    pub(crate) fn tables_for_test(
        &mut self,
        source: SourceId,
        tables: Vec<Table>,
        cx: &mut Context<Self>,
    ) {
        self.tables.insert(source, tables);
        cx.notify();
    }

    /// The sources and the selected one, without a connection, for the window tests.
    #[cfg(test)]
    pub(crate) fn sources_for_test(&mut self, sources: Vec<Source>, cx: &mut Context<Self>) {
        self.selected = sources.first().map(|source| source.id.clone());
        self.sources = sources;
        cx.notify();
    }

    /// Sets or clears the selected source, for the window tests.
    #[cfg(test)]
    pub(crate) fn select_source_for_test(
        &mut self,
        source: Option<SourceId>,
        cx: &mut Context<Self>,
    ) {
        self.selected = source;
        cx.notify();
    }

    /// The answers of a scripted connection, as the helper sends them, for the window
    /// tests.
    #[cfg(test)]
    pub(crate) fn connected_for_test(
        &mut self,
        source: SourceId,
        product: &str,
        quote: &str,
        cx: &mut Context<Self>,
    ) {
        self.event(
            source,
            Event::Connected {
                id: 0,
                product: product.to_owned(),
                auto_commit: true,
                quote: quote.to_owned(),
            },
            cx,
        );
    }

    /// The statements a scripted connection was asked to run, with their row limit.
    #[cfg(test)]
    pub(crate) fn queries_for_test(&self) -> Vec<SentQuery> {
        self.scripted
            .as_ref()
            .and_then(|scripted| scripted.queries.lock().ok().map(|queries| queries.clone()))
            .unwrap_or_default()
    }

    /// The answers the scripted connection gives to the data tab, in order.
    #[cfg(test)]
    pub(crate) fn scripted_replies_for_test(&mut self, replies: Vec<ScriptedReply>) {
        if let Some(scripted) = &mut self.scripted {
            scripted.replies = replies.into();
        }
    }

    /// The schema a source shows by default, for the window tests.
    #[cfg(test)]
    pub(crate) fn default_schema_for_test(&self, source: &SourceId) -> Option<String> {
        self.default_schema_in(source, None)
    }

    /// The schemas of the tree of a source, each with its tables in the order the tree shows
    /// them, for the window tests. A schema that the tree shows twice comes out twice.
    #[cfg(test)]
    pub(crate) fn tree_for_test(&self, source: &SourceId) -> Vec<(String, Vec<String>)> {
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for table in tree_order(self.tables.get(source).cloned().unwrap_or_default()) {
            match groups.last_mut() {
                Some((schema, names)) if *schema == table.schema => names.push(table.name),
                _ => groups.push((table.schema, vec![table.name])),
            }
        }
        groups
    }

    /// The row the tree cursor stands on, for the window tests.
    #[cfg(test)]
    pub(crate) fn tree_cursor_for_test(&self) -> Option<Vec<String>> {
        self.tree_cursor.clone()
    }

    /// The tables a scripted connection answers a reading of its schema with, for the window
    /// tests.
    #[cfg(test)]
    pub(crate) fn scripted_schema_for_test(&mut self, tables: Vec<Table>) {
        if let Some(scripted) = &mut self.scripted {
            scripted.schema = Some(tables);
        }
    }

    /// The databases each reading of the schema of a scripted connection answers with, for
    /// the window tests.
    #[cfg(test)]
    pub(crate) fn scripted_schema_databases_for_test(&mut self, answers: Vec<Vec<String>>) {
        if let Some(scripted) = &mut self.scripted {
            scripted.schema_databases = answers.into();
        }
    }

    /// Hands an answer of the helper of a source to the panel, as the helper sends it, for the
    /// window tests.
    #[cfg(test)]
    pub(crate) fn answer_for_test(
        &mut self,
        source: SourceId,
        event: Event,
        cx: &mut Context<Self>,
    ) {
        self.event(source, event, cx);
    }

    /// Starts a background reading of the schema of a source that keeps the shown tables
    /// until the answer arrives, as the window asks it, for the window tests.
    #[cfg(test)]
    pub(crate) fn begin_schema_refresh_for_test(
        &mut self,
        source: &SourceId,
        cx: &mut Context<Self>,
    ) {
        self.schema_staged.insert(source.clone(), Vec::new());
        self.schema_loading.insert(source.clone());
        cx.notify();
    }

    /// Starts a reading of the schema of a source with the id its `Schema` command would
    /// have, as `request_schema` sends it, for the window tests.
    #[cfg(test)]
    pub(crate) fn begin_schema_request_for_test(
        &mut self,
        source: &SourceId,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next();
        self.schema_staged.remove(source);
        self.schema_ids.insert(source.clone(), id);
        self.schema_loading.insert(source.clone());
        self.schema_staged.insert(source.clone(), Vec::new());
        cx.notify();
        id
    }

    /// Whether the schema of a source is being read now, for the window tests.
    #[cfg(test)]
    pub(crate) fn schema_loading_for_test(&self, source: &SourceId) -> bool {
        self.schema_loading.contains(source)
    }

    /// Starts an attempt to connect a source that the helper answers with `id`, and a reading
    /// of its schema that waits for the attempt, as the window asks it, for the window tests.
    #[cfg(test)]
    pub(crate) fn attempt_for_test(&mut self, source: &SourceId) -> u64 {
        let id = self.next();
        self.connect_ids.insert(source.clone(), id);
        self.schema_loading.insert(source.clone());
        id
    }

    /// Every request the scripted connection got, with the transaction commands.
    #[cfg(test)]
    pub(crate) fn scripted_commands_for_test(&self) -> Vec<ScriptedCommand> {
        self.scripted
            .as_ref()
            .and_then(|scripted| {
                scripted
                    .commands
                    .lock()
                    .ok()
                    .map(|commands| commands.clone())
            })
            .unwrap_or_default()
    }

    /// The data tab of a table, when it is open.
    #[cfg(test)]
    pub(crate) fn data_view_for_test(
        &self,
        source: &SourceId,
        table: &Table,
        cx: &App,
    ) -> Option<Entity<DatabaseDataView>> {
        self.data_view_for_database_for_test(source, None, table, cx)
    }

    /// The data tab of a table of a database, when it is open.
    #[cfg(test)]
    pub(crate) fn data_view_for_database_for_test(
        &self,
        source: &SourceId,
        database: Option<&str>,
        table: &Table,
        cx: &App,
    ) -> Option<Entity<DatabaseDataView>> {
        let workspace = self.workspace.upgrade()?;
        let path = data_path_in(workspace.read(cx).root(), source, database, table);
        workspace
            .read(cx)
            .view_of(&path)?
            .downcast::<DatabaseDataView>()
            .ok()
    }

    /// The databases the toolbar of a source offers, for the window tests.
    #[cfg(test)]
    pub(crate) fn available_databases_for_test(&self, source: &SourceId) -> Vec<String> {
        self.available_databases(source)
    }

    /// The database a console file runs against, for the window tests.
    #[cfg(test)]
    pub(crate) fn console_database_for_test(&self, path: &Path) -> Option<String> {
        self.console_database_of(path)
    }

    /// The database of the active result tab, for the window tests.
    #[cfg(test)]
    pub(crate) fn active_result_database_for_test(&self) -> Option<String> {
        self.active().and_then(|tab| tab.database.clone())
    }

    /// The row of the footer of the active result that names its source, database and
    /// schema, for the window tests.
    #[cfg(test)]
    pub(crate) fn result_target_for_test(&self) -> Option<String> {
        let tab = self.active()?;
        let title = self.source_title(&tab.source);
        let database = tab
            .database
            .clone()
            .or_else(|| {
                let database = self.database_of(&tab.source);
                (!database.is_empty()).then_some(database)
            })
            .unwrap_or_else(|| "default".to_owned());
        let schema = self
            .default_schema_in(&tab.source, tab.database.as_deref())
            .unwrap_or_else(|| "default".to_owned());
        Some(format!("{title} / {database} · {schema}"))
    }

    /// Puts tables under a database node, for the window tests of the data tabs.
    #[cfg(test)]
    pub(crate) fn database_tables_for_test(
        &mut self,
        source: SourceId,
        database: &str,
        tables: Vec<Table>,
        cx: &mut Context<Self>,
    ) {
        self.database_tables
            .insert((source, database.to_owned()), tables);
        cx.notify();
    }

    /// The application puts the sources, the drivers and the suggestions in place.
    fn refresh_catalog(&mut self) {
        if self.support.is_none() {
            self.support = support();
        }
        let Some(support) = self.support.as_ref() else {
            return;
        };
        self.drivers = support.drivers();
        self.suggestions = support.suggestions();
    }

    /// Reads the drivers again for a while when the window has none yet. The model of the
    /// project arrives after the window opens, so the drivers of the dependencies are not
    /// there at first: without this the window says that the driver is missing until the
    /// user presses Refresh.
    fn watch_drivers(&mut self, cx: &mut Context<Self>) {
        if self.drivers_watch || !self.drivers.is_empty() {
            return;
        }
        self.drivers_watch = true;
        cx.spawn(async move |this, cx| {
            for _ in 0..DRIVER_TRIES {
                cx.background_executor().timer(DRIVER_TICK).await;
                let Ok(found) = this.update(cx, |this, cx| {
                    this.refresh_catalog();
                    if !this.drivers.is_empty() {
                        this.drivers_watch = false;
                        cx.notify();
                    }
                    !this.drivers.is_empty()
                }) else {
                    return;
                };
                if found {
                    return;
                }
            }
            let _ = this.update(cx, |this, _| this.drivers_watch = false);
        })
        .detach();
    }

    /// The package of a driver the language layer can download, when it has one.
    fn package_of(&self, kind: DriverKind) -> Option<database::DriverPackage> {
        self.support
            .as_ref()?
            .packages()
            .into_iter()
            .find(|package| package.kind == kind)
    }

    fn load_sources(&mut self, cx: &mut Context<Self>) {
        let directory = self.state_dir.clone();
        let job = cx
            .background_executor()
            .spawn(async move { SourceStore::load(&directory) });
        cx.spawn(async move |this, cx| {
            let store = job.await;
            this.update(cx, |this, cx| {
                // A window test hands its source to a scripted connection before the file
                // of the project arrives; the file then has nothing to say about it.
                this.tree_width = this.tree_width.or(store.tree_width);
                if this.scripted.is_none() {
                    this.sources = store.sources;
                }
                if this.selected.is_none() {
                    this.selected = this.sources.first().map(|source| source.id.clone());
                }
                this.sources_loaded = true;
                this.start_datagrip_sources_check(cx);
                if this.scripted.is_none() {
                    // The schema caches can be large; reading them in the background lets
                    // the sources show at once.
                    let directory = this.state_dir.clone();
                    let sources = this.sources.clone();
                    let job = cx
                        .background_executor()
                        .spawn(async move { database::load_schema_caches(&directory, &sources) });
                    cx.spawn(async move |this, cx| {
                        let caches = job.await;
                        let _ = this.update(cx, |this, cx| {
                            if this.scripted.is_some() {
                                return;
                            }
                            for (id, cache) in caches {
                                let current = this
                                    .sources
                                    .iter()
                                    .find(|known| known.id == id)
                                    .is_some_and(|known| {
                                        known.url == cache.url && known.kind == cache.kind
                                    });
                                if current {
                                    this.apply_schema_cache(&id, cache, cx);
                                }
                            }
                        });
                    })
                    .detach();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Puts a cached schema into the tree without marking it read: the list shows at once,
    /// and the source reads it again in the background when it is opened or connected.
    fn apply_schema_cache(
        &mut self,
        source: &SourceId,
        cache: database::SourceSchemaCache,
        cx: &mut Context<Self>,
    ) {
        if self.scripted.is_some() || !self.sources.iter().any(|known| &known.id == source) {
            return;
        }
        if self.tables.get(source).is_none_or(Vec::is_empty) {
            self.tables.insert(source.clone(), cache.tables);
        }
        if !cache.databases.is_empty() && !self.server_databases.contains_key(source) {
            self.server_databases
                .insert(source.clone(), cache.databases);
        }
        if let Some(schema) = cache.current_schema
            && !self.current_schemas.contains_key(source)
        {
            self.current_schemas.insert(source.clone(), schema);
        }
        for (database, tables) in cache.database_tables {
            let key = (source.clone(), database);
            if self.database_tables.get(&key).is_none_or(Vec::is_empty) {
                self.database_tables.insert(key, tables);
            }
        }
        self.sync_schema(source, cx);
        cx.notify();
    }

    /// The schema of a source as the cache keeps it on disk, or `None` when the source is gone.
    fn schema_cache_snapshot(&self, source: &SourceId) -> Option<database::SourceSchemaCache> {
        let known = self.sources.iter().find(|known| &known.id == source)?;
        Some(database::SourceSchemaCache {
            url: known.url.clone(),
            kind: known.kind,
            tables: self.tables.get(source).cloned().unwrap_or_default(),
            databases: self
                .server_databases
                .get(source)
                .cloned()
                .unwrap_or_default(),
            current_schema: self.current_schemas.get(source).cloned(),
            database_tables: self
                .database_tables
                .iter()
                .filter(|((known, _), _)| known == source)
                .map(|((_, database), tables)| (database.clone(), tables.clone()))
                .collect(),
        })
    }

    /// Writes the schema of a source to the state folder in the background.
    fn save_schema_cache(&self, source: &SourceId, cx: &mut Context<Self>) {
        let Some(known) = self
            .sources
            .iter()
            .find(|known| &known.id == source)
            .cloned()
        else {
            return;
        };
        let Some(cache) = self.schema_cache_snapshot(source) else {
            return;
        };
        let directory = self.state_dir.clone();
        let job = cx.background_executor().spawn(async move {
            let _ = database::save_schema_cache(&directory, &known, &cache);
        });
        cx.spawn(async move |_, _| {
            let _ = job.await;
        })
        .detach();
    }

    fn save_sources(&self, cx: &mut Context<Self>) {
        let directory = self.state_dir.clone();
        let store = SourceStore {
            sources: self.sources.clone(),
            tree_width: self.tree_width,
        };
        let job = cx
            .background_executor()
            .spawn(async move { store.save(&directory) });
        cx.spawn(async move |_, _| {
            let _ = job.await;
        })
        .detach();
    }

    /// Copies the connections of the project to the clipboard as a JSON bundle that another
    /// project, or another machine, reads with Import Data Sources.
    fn export_sources(&mut self, cx: &mut Context<Self>) {
        match database::export_sources_json(&self.sources) {
            Ok(json) => {
                cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(json));
                self.status = Some(format!(
                    "{} data source(s) copied as JSON.",
                    self.sources.len()
                ));
            }
            Err(reason) => self.status = Some(reason),
        }
        cx.notify();
    }

    /// Asks for the JSON bundles to import with the system dialog.
    fn prompt_import_sources(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import Data Sources".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            this.update(cx, |panel, cx| panel.import_sources_files(paths, cx))
                .ok();
        })
        .detach();
    }

    /// Adds the connections of the JSON files to the project: a connection the project
    /// already has stays as it is, and every other one is added under a free name and id.
    /// A file that cannot be read leaves the sources alone and is named in the status.
    pub(crate) fn import_sources_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut added = 0usize;
        let mut skipped = 0usize;
        let mut failed: Vec<String> = Vec::new();
        for path in paths {
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => {
                    failed.push(format!("{}: {error}", path.display()));
                    continue;
                }
            };
            match database::parse_sources_json(&text) {
                Ok(sources) => {
                    let report = database::merge_imported_sources(&mut self.sources, sources);
                    added += report.added;
                    skipped += report.skipped_existing;
                }
                Err(reason) => failed.push(format!("{}: {reason}", path.display())),
            }
        }
        if added > 0 {
            if self.selected.is_none()
                && let Some(first) = self.sources.first()
            {
                self.selected = Some(first.id.clone());
            }
            self.save_sources(cx);
        }
        let mut message =
            format!("Imported {added} data source(s); {skipped} already in the project.");
        if !failed.is_empty() {
            message.push_str(&format!(" Failed: {}.", failed.join("; ")));
        }
        self.status = Some(message.clone());
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                workspace.notify_user("Import Data Sources", message.clone(), cx)
            });
        }
        cx.notify();
    }

    /// Reads the DataGrip consoles that wait to be imported, saves the list and offers the
    /// Import window in a notice when at least one console has queries. Also checks the
    /// DataGrip data sources when the project sources have loaded.
    #[allow(dead_code)]
    pub(crate) fn check_datagrip_consoles(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let consoles = database::datagrip::pending_consoles(&roots, &self.state_dir);
        self.datagrip_roots = roots.clone();
        self.set_datagrip_consoles(consoles, cx);
        self.check_datagrip_sources(&roots, cx);
    }

    /// Checks the DataGrip data sources against the current sources of the project,
    /// records the mappings of the ones the project already has and offers the Import
    /// window in a notice when at least one source is pending.
    fn check_datagrip_sources(&mut self, roots: &[PathBuf], cx: &mut Context<Self>) {
        let _ = database::datagrip::map_existing_sources(roots, &self.state_dir, &self.sources);
        let pending = database::datagrip::pending_sources(roots, &self.state_dir, &self.sources);
        self.set_datagrip_sources(pending.len(), cx);
    }

    /// Runs [`Self::check_datagrip_sources`] away from the thread of the window, so a slow
    /// disk never holds the window. Before the project sources load, the check waits until
    /// they arrive.
    fn start_datagrip_sources_check(&mut self, cx: &mut Context<Self>) {
        if !self.sources_loaded || self.scripted.is_some() || self.datagrip_roots.is_empty() {
            return;
        }
        let roots = self.datagrip_roots.clone();
        let expected_roots = roots.clone();
        let state_dir = self.state_dir.clone();
        let existing = self.sources.clone();
        let job = cx.background_executor().spawn(async move {
            let _ = database::datagrip::map_existing_sources(&roots, &state_dir, &existing);
            database::datagrip::pending_sources(&roots, &state_dir, &existing).len()
        });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |panel, cx| {
                if panel.datagrip_roots == expected_roots && panel.scripted.is_none() {
                    panel.set_datagrip_sources(found, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Runs [`Self::check_datagrip_consoles`] away from the thread of the window, so a slow
    /// disk never holds the window. The data sources are checked once the project sources
    /// have loaded, so a notice never counts them before they arrive.
    pub(crate) fn start_datagrip_check(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.datagrip_roots = roots.clone();
        let state_dir = self.state_dir.clone();
        let existing =
            (self.sources_loaded && self.scripted.is_none()).then(|| self.sources.clone());
        let job = cx.background_executor().spawn(async move {
            let consoles = database::datagrip::pending_consoles(&roots, &state_dir);
            let sources = existing.map(|existing| {
                let _ = database::datagrip::map_existing_sources(&roots, &state_dir, &existing);
                database::datagrip::pending_sources(&roots, &state_dir, &existing).len()
            });
            (consoles, sources)
        });
        cx.spawn(async move |this, cx| {
            let (consoles, sources) = job.await;
            this.update(cx, |panel, cx| {
                panel.set_datagrip_consoles(consoles, cx);
                if let Some(found) = sources
                    && panel.scripted.is_none()
                {
                    panel.set_datagrip_sources(found, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn set_datagrip_consoles(&mut self, consoles: Vec<DataGripConsole>, cx: &mut Context<Self>) {
        let found = consoles.len();
        self.datagrip_consoles = consoles;
        if found > 0
            && let Some(workspace) = self.workspace.upgrade()
        {
            workspace.update(cx, |workspace, cx| {
                workspace.notify_user_with_command(
                    "DataGrip consoles",
                    format!("Found {found} DataGrip console(s) with queries."),
                    "Import…",
                    DATAGRIP_IMPORT_COMMAND,
                    cx,
                );
            });
        }
        cx.notify();
    }

    /// Shows the notice that found DataGrip data sources wait to be imported, when there
    /// are any.
    fn set_datagrip_sources(&mut self, found: usize, cx: &mut Context<Self>) {
        if found > 0
            && let Some(workspace) = self.workspace.upgrade()
        {
            workspace.update(cx, |workspace, cx| {
                workspace.notify_user_with_command(
                    "DataGrip data sources",
                    format!("Found {found} DataGrip data source(s) to import."),
                    "Import…",
                    DATAGRIP_SOURCES_COMMAND,
                    cx,
                );
            });
        }
        cx.notify();
    }

    /// Opens the Import DataGrip Consoles window with every console that DataGrip has and
    /// marks the pending and already imported ones.
    pub(crate) fn show_datagrip_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = window.window_handle().downcast::<Workspace>() {
            self.window = Some(handle);
        }
        let (consoles, pending_ids) = if self.datagrip_roots.is_empty() {
            let consoles = self.datagrip_consoles.clone();
            let pending = consoles.iter().map(|console| console.id.clone()).collect();
            (consoles, pending)
        } else {
            let consoles = database::datagrip::discover_consoles(&self.datagrip_roots);
            let pending =
                database::datagrip::pending_consoles(&self.datagrip_roots, &self.state_dir);
            self.datagrip_consoles = pending.clone();
            let pending_ids = pending.into_iter().map(|console| console.id).collect();
            (consoles, pending_ids)
        };
        let imported_ids = database::datagrip::imported_ids(&self.state_dir);
        self.show_modal_later(cx, move |panel, workspace, window, cx| {
            DataGripImportModal::show(
                panel,
                consoles,
                pending_ids,
                imported_ids,
                workspace,
                window,
                cx,
            )
        });
        cx.notify();
    }

    /// Opens the Import DataGrip Data Sources window with the connections of DataGrip
    /// that the project does not have yet, or sets the status when there are none.
    pub(crate) fn show_datagrip_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = window.window_handle().downcast::<Workspace>() {
            self.window = Some(handle);
        }
        let _ = database::datagrip::map_existing_sources(
            &self.datagrip_roots,
            &self.state_dir,
            &self.sources,
        );
        let sources = database::datagrip::pending_sources(
            &self.datagrip_roots,
            &self.state_dir,
            &self.sources,
        );
        if sources.is_empty() {
            self.status = Some("No new DataGrip data sources were found.".to_owned());
            cx.notify();
            return;
        }
        self.show_modal_later(cx, move |panel, workspace, window, cx| {
            DataGripSourcesModal::show(panel, sources, workspace, window, cx)
        });
        cx.notify();
    }

    /// Adds the chosen DataGrip data sources to the project, remembers the mapping of
    /// their DataGrip ids to the project sources and saves the sources. A source that
    /// matches an existing one by product and address is not added twice; its mapping
    /// points at the existing source. Returns how many sources were added.
    pub(crate) fn import_datagrip_sources(
        &mut self,
        chosen: Vec<DataGripSource>,
        cx: &mut Context<Self>,
    ) -> usize {
        let _ = database::datagrip::map_existing_sources(
            &self.datagrip_roots,
            &self.state_dir,
            &self.sources,
        );
        let mut added = 0usize;
        let mut mappings: Vec<(String, SourceId)> = Vec::new();
        for source in chosen {
            let existing = self
                .sources
                .iter()
                .find(|known| known.kind == source.kind && known.url.trim() == source.url.trim())
                .map(|known| known.id.clone());
            let id = if let Some(existing) = existing {
                existing
            } else {
                let id = self.unique_id(&source.name);
                self.sources.push(Source {
                    id: id.clone(),
                    name: source.name,
                    kind: source.kind,
                    url: source.url,
                    user: source.user,
                    module: None,
                    driver_jar: None,
                });
                added += 1;
                id
            };
            mappings.push((source.id, id));
        }
        let record = database::datagrip::record_imported_sources(&self.state_dir, &mappings);
        if added > 0 {
            if self.selected.is_none() {
                self.selected = self.sources.first().map(|source| source.id.clone());
            }
            self.save_sources(cx);
        }
        let message = format!("Imported {added} DataGrip data source(s).");
        self.status = Some(match record {
            Ok(()) => message,
            Err(error) => format!("{message} The mapping is not saved: {error}"),
        });
        cx.notify();
        added
    }

    /// Writes the chosen consoles as new consoles of the target source, sets the status
    /// and tells the user. Returns the written console files on success.
    pub(crate) fn import_datagrip_consoles(
        &mut self,
        consoles: Vec<DataGripConsole>,
        source: SourceId,
        cx: &mut Context<Self>,
    ) -> Option<Vec<PathBuf>> {
        match database::datagrip::import_consoles(&self.state_dir, &source, &consoles) {
            Ok(paths) => {
                let ids: HashSet<&str> =
                    consoles.iter().map(|console| console.id.as_str()).collect();
                self.datagrip_consoles
                    .retain(|console| !ids.contains(console.id.as_str()));
                let name = self.source_title(&source);
                let message = format!("Imported {} DataGrip console(s) into {name}.", paths.len());
                self.status = Some(message.clone());
                if let Some(workspace) = self.workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| {
                        workspace.notify_user("DataGrip Consoles", message.clone(), cx)
                    });
                }
                cx.notify();
                Some(paths)
            }
            Err(error) => {
                let message = format!("The DataGrip consoles are not imported: {error}");
                self.status = Some(message.clone());
                if let Some(workspace) = self.workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| {
                        workspace.notify_error("DataGrip Consoles", message.clone(), cx)
                    });
                }
                cx.notify();
                None
            }
        }
    }

    /// Asks the store of the machine whether it can keep passwords, in the background:
    /// the answer turns the Save password flag of the form on or gives the reason it is
    /// off.
    fn check_passwords(&mut self, cx: &mut Context<Self>) {
        let store = self.password_store.clone();
        let job = cx
            .background_executor()
            .spawn(async move { store.available() });
        cx.spawn(async move |this, cx| {
            let answer = job.await;
            this.update(cx, |this, cx| {
                this.secrets = match answer {
                    Ok(()) => Secrets::Ready,
                    Err(reason) => Secrets::Unavailable(reason),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Writes the password of a source to the store of the system, in the background.
    fn remember_password(&self, source: &Source, password: Secret, cx: &mut Context<Self>) {
        let serial = self.password_jobs.begin(&source.id);
        let jobs = self.password_jobs.clone();
        let id = source.id.clone();
        let service = database::service_of(&source.id);
        let account = source.user.clone();
        let store = self.password_store.clone();
        let job = cx.background_executor().spawn(async move {
            let _gate = jobs.gate.lock().unwrap_or_else(|error| error.into_inner());
            if !jobs.is_latest(&id, serial) {
                return Ok(());
            }
            store.store(&service, &account, &password)
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = job.await {
                this.update(cx, |this, cx| {
                    this.status = Some(format!("The password is not saved: {error}"));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Removes the password of a source from the store of the system, in the background.
    fn forget_password(&self, source: &Source, cx: &mut Context<Self>) {
        let serial = self.password_jobs.begin(&source.id);
        let jobs = self.password_jobs.clone();
        let id = source.id.clone();
        let service = database::service_of(&source.id);
        let account = source.user.clone();
        let store = self.password_store.clone();
        let job = cx.background_executor().spawn(async move {
            let _gate = jobs.gate.lock().unwrap_or_else(|error| error.into_inner());
            if !jobs.is_latest(&id, serial) {
                return Ok(());
            }
            store.delete(&service, &account)
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = job.await {
                this.update(cx, |this, cx| {
                    this.status = Some(format!("The password is not removed: {error}"));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Starts the task that reads the answers of the helpers, when a connection needs it.
    fn ensure_poll(&mut self, cx: &mut Context<Self>) {
        if self.polling {
            return;
        }
        self.polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let more = this.update(cx, |this, cx| {
                    #[cfg(test)]
                    {
                        this.poll_ticks += 1;
                    }
                    this.poll(cx);
                    // Nothing to read: the task ends and the next connection starts it.
                    let more = !this.sessions.is_empty() || !this.database_sessions.is_empty();
                    if !more {
                        this.polling = false;
                    }
                    more
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// How many times the task that reads the answers has run, for the window tests.
    #[cfg(test)]
    pub(crate) fn poll_ticks_for_test(&self) -> usize {
        self.poll_ticks
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.window_closed.load(Ordering::Relaxed) {
            self.sessions.clear();
            self.database_sessions.clear();
            self.connect_ids.clear();
            self.database_connect_ids.clear();
            self.database_schema_ids.clear();
            self.schema_ids.clear();
            self.query_ids.clear();
            self.passwords.clear();
            self.after_connect.clear();
        }
        let mut received = Vec::new();
        let mut gone = Vec::new();
        for (source, session) in &self.sessions {
            loop {
                match session.events().try_recv() {
                    Ok(event) => received.push((source.clone(), event)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        gone.push(source.clone());
                        break;
                    }
                }
            }
        }
        let mut received_databases = Vec::new();
        let mut gone_databases = Vec::new();
        for (key, session) in &self.database_sessions {
            loop {
                match session.events().try_recv() {
                    Ok(event) => received_databases.push((key.clone(), event)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        gone_databases.push(key.clone());
                        break;
                    }
                }
            }
        }
        for (source, event) in received {
            self.event(source, event, cx);
        }
        for (key, event) in received_databases {
            self.database_event(key, event, cx);
        }
        for key in gone_databases {
            if self.database_sessions.remove(&key).is_some() {
                self.database_loading.remove(&key);
                self.database_schema_staged.remove(&key);
                self.database_connect_ids.remove(&key);
                self.database_schema_ids.remove(&key);
                self.database_errors
                    .insert(key, "The connection to the database is closed.".into());
                cx.notify();
            }
        }
        for source in gone {
            if self.sessions.remove(&source).is_some() {
                // A helper that went away before it answered the connect command refused the
                // attempt, so the next one asks for the password again.
                if self.connect_ids.remove(&source).is_some() {
                    self.connect_refused.insert(source.clone());
                }
                self.schema_ids.remove(&source);
                self.schema_loading.remove(&source);
                self.schema_staged.remove(&source);
                self.errors.insert(
                    source.clone(),
                    "The connection to the helper is closed.".into(),
                );
                // A statement of a tool cannot finish without its helper.
                let waiting: Vec<u64> = self.tool_queries.keys().copied().collect();
                for query in waiting {
                    if let Some(job) = self.tool_queries.remove(&query) {
                        job.fail(format!("the connection to {source} is closed"));
                    }
                }
                cx.notify();
            }
        }
    }

    fn event(&mut self, source: SourceId, event: Event, cx: &mut Context<Self>) {
        self.handle_event(source, event, cx);
        self.refresh_sql_bars(cx);
    }

    fn handle_event(&mut self, source: SourceId, event: Event, cx: &mut Context<Self>) {
        self.handle_session_event(&source, None, event, cx);
    }

    /// One answer of a helper: the connection of the source itself, or one of its other
    /// databases. The tab, the transaction and the count that asked for it are found by the
    /// target database the answer belongs to.
    fn handle_session_event(
        &mut self,
        source: &SourceId,
        database: Option<&str>,
        event: Event,
        cx: &mut Context<Self>,
    ) {
        let target = self.target_key(source, database);
        let source = source.clone();
        let database = target.1.clone();
        if database.is_none() && self.history_event(&source, event.clone(), cx) {
            return;
        }
        if self.data_event_in(&source, database.as_deref(), event.clone(), cx) {
            return;
        }
        if self.export_event_in(&source, database.as_deref(), &event, cx) {
            return;
        }
        if self.count_event(&event, cx) {
            return;
        }
        if self.transaction_event_in(&source, database.as_deref(), &event, cx) {
            return;
        }
        match event {
            Event::Ready { .. } => {}
            Event::Connected {
                id: _,
                product,
                auto_commit,
                quote,
            } => {
                self.connect_ids.remove(&source);
                self.driver_failed.remove(&source);
                self.connect_refused.remove(&source);
                // A connection starts in the mode the driver reports; a source opened in
                // Manual keeps it across a reconnect.
                self.manual.entry(target.clone()).or_insert(!auto_commit);
                self.pending.remove(&target);
                self.quotes.insert(source.clone(), quote);
                self.status = Some(format!("Connected to {product}"));
                self.request_history(source.clone(), cx);
                self.request_schema(source, cx);
            }
            Event::Columns { id, columns } => {
                if let Some(index) = self.tab_of(id) {
                    let tab = &mut self.results[index];
                    tab.result = Some(ResultSet {
                        columns,
                        rows: Vec::new(),
                        update_count: None,
                        truncated: false,
                    });
                    tab.bytes = 0;
                    tab.error = None;
                    tab.elapsed = None;
                    if self.active_result != Some(tab.id) {
                        self.active_result = Some(tab.id);
                        self.selected_cell = None;
                    }
                    self.hidden_result_columns.clear();
                    cx.notify();
                }
            }
            Event::Rows { id, rows } => {
                self.add_rows(&source, database.as_deref(), id, rows, cx);
            }
            Event::Done {
                id,
                update_count,
                truncated,
                cancelled,
                elapsed,
            } => {
                if let Some(index) = self.tab_of(id) {
                    {
                        let tab = &mut self.results[index];
                        tab.elapsed = Some(tab.started.elapsed().max(elapsed));
                        if let Some(count) = update_count {
                            match &mut tab.result {
                                Some(result) => result.update_count = Some(count),
                                None => {
                                    tab.result = Some(ResultSet {
                                        update_count: Some(count),
                                        ..ResultSet::default()
                                    })
                                }
                            }
                        }
                        tab.total = None;
                        tab.counting = false;
                        tab.settle(truncated, cancelled);
                    }
                    self.finish_statement(index, &source, database.as_deref(), cx);
                    self.tabs_by_query.remove(&id);
                    if self.query_ids.get(&target) == Some(&id) {
                        self.query_ids.remove(&target);
                    }
                    if cancelled && self.script_stop {
                        self.script_halt = true;
                    }
                    cx.notify();
                    self.run_next(cx);
                }
            }
            Event::Error {
                id,
                message,
                cancelled,
                ..
            } => {
                if database.is_none() && self.connect_ids.get(&source) == Some(&id) {
                    // The helper answered the connect command: the driver or the database
                    // refused it. The text of the driver is the reason the user needs.
                    self.connect_ids.remove(&source);
                    // The next attempt asks for the password again.
                    self.connect_refused.insert(source.clone());
                    // The connection is refused, so no schema is read under the source: the
                    // reading that waited for it stops, and the error stands in its place.
                    self.schema_loading.remove(&source);
                    self.schema_staged.remove(&source);
                    self.schema_ids.remove(&source);
                    self.errors
                        .insert(source.clone(), format!("The connection failed: {message}"));
                    if driver_refused(&message) {
                        self.driver_failed.insert(source.clone());
                    }
                    // The helper has no connection of its own; the next attempt starts a
                    // fresh one, with the driver the user may download in between.
                    self.sessions.remove(&source);
                    self.forget_databases(&source);
                    cx.notify();
                    return;
                }
                // A reading of the schema that failed leaves the old or cached tables on
                // screen and says why it is not read instead of staying "Reading the schema…".
                if database.is_none() && self.schema_ids.get(&source) == Some(&id) {
                    self.schema_ids.remove(&source);
                    self.schema_loading.remove(&source);
                    self.schema_staged.remove(&source);
                    self.errors
                        .insert(source.clone(), format!("The schema is not read: {message}"));
                    cx.notify();
                    return;
                }
                if let Some(index) = self.tab_of(id) {
                    let text = if cancelled {
                        "The statement was cancelled.".to_owned()
                    } else {
                        message
                    };
                    let tab = &mut self.results[index];
                    tab.elapsed = Some(tab.started.elapsed());
                    tab.cancelled = cancelled;
                    tab.error = Some(text.clone());
                    tab.result = None;
                    let history_statement = tab.statement.clone();
                    let history_elapsed = tab.elapsed.map(|elapsed| elapsed.as_millis() as u64);
                    let history_explain = tab.explain;
                    // A statement a tool asked for is answered with the error the driver
                    // gave, before the tab loses its place.
                    self.answer_tool_query(id);
                    self.tabs_by_query.remove(&id);
                    if self.query_ids.get(&target) == Some(&id) {
                        self.query_ids.remove(&target);
                    }
                    self.errors.insert(source.clone(), text.clone());
                    if !history_explain {
                        self.record_history(
                            &source,
                            database.as_deref(),
                            history_statement,
                            history_elapsed,
                            None,
                            None,
                            Some(text),
                            cx,
                        );
                    }
                    if self.script_stop {
                        self.script_halt = true;
                    }
                    cx.notify();
                    self.run_next(cx);
                }
            }
            Event::Schema { id, schema, .. } => {
                if self
                    .schema_ids
                    .get(&source)
                    .is_some_and(|current| *current != id)
                {
                    // A batch of an older reading does not mix into the one read now.
                    return;
                }
                let tables = match self.schema_staged.get_mut(&source) {
                    Some(staged) => staged,
                    None => self.tables.entry(source.clone()).or_default(),
                };
                for table in schema.tables {
                    if !tables
                        .iter()
                        .any(|known| known.schema == table.schema && known.name == table.name)
                    {
                        tables.push(table);
                    }
                }
                cx.notify();
            }
            Event::SchemaDone {
                id,
                truncated,
                partial,
                current_schema,
                databases,
            } => {
                if let Some(current) = self.schema_ids.get(&source) {
                    if *current != id {
                        // The answer of an older reading does not replace the one read now.
                        return;
                    }
                    self.schema_ids.remove(&source);
                }
                self.schema_loading.remove(&source);
                self.schema_loaded.insert(source.clone());
                if let Some(staged) = self.schema_staged.remove(&source) {
                    self.tables.insert(source.clone(), staged);
                }
                // The server names the databases the user may connect to; a helper that
                // cannot read them sends none, and the tree keeps the schemas of the source.
                if databases.is_empty() {
                    self.server_databases.remove(&source);
                } else {
                    self.server_databases.insert(source.clone(), databases);
                }
                match current_schema {
                    Some(schema) => {
                        self.current_schemas.insert(source.clone(), schema);
                    }
                    None => {
                        self.current_schemas.remove(&source);
                    }
                }
                self.sync_schema(&source, cx);
                self.save_schema_cache(&source, cx);
                if truncated || partial {
                    self.status = Some(if truncated {
                        "The schema is longer than the window reads.".to_owned()
                    } else {
                        "The driver could not describe every index or key.".to_owned()
                    });
                }
                cx.notify();
            }
            Event::Exited { .. } => {
                // A helper that never answered leaves its reason on the error stream; a
                // generic "the helper ended" hides the driver class or the server the
                // user has to fix.
                let reason = self
                    .sessions
                    .get(&source)
                    .and_then(|session| database::explain_output(&session.output_tail()));
                self.sessions.remove(&source);
                // A helper that has ended answers no schema either.
                self.schema_loading.remove(&source);
                self.schema_staged.remove(&source);
                self.schema_ids.remove(&source);
                self.forget_databases(&source);
                // A helper that ends before it answers the connect command refused the attempt.
                if self.connect_ids.remove(&source).is_some() {
                    self.connect_refused.insert(source.clone());
                }
                self.errors.insert(
                    source,
                    reason.unwrap_or_else(|| {
                        "The helper has ended; connect the source again.".into()
                    }),
                );
                cx.notify();
            }
        }
    }

    fn add_rows(
        &mut self,
        source: &SourceId,
        database: Option<&str>,
        id: u64,
        rows: Vec<Vec<Value>>,
        cx: &mut Context<Self>,
    ) {
        let target = self.target_key(source, database);
        let Some(index) = self.tab_of(id) else {
            return;
        };
        let tab = &mut self.results[index];
        let Some(result) = &mut tab.result else {
            return;
        };
        let mut truncated = result.truncated;
        for row in rows {
            if result.rows.len() >= MAX_RESULT_ROWS || tab.bytes >= MAX_RESULT_BYTES {
                truncated = true;
                break;
            }
            tab.bytes += row.iter().map(value_bytes).sum::<usize>();
            result.rows.push(row);
        }
        result.truncated |= truncated;
        if truncated {
            if let Some(session) = self.session_for(source, database) {
                let _ = session.send(Command::Cancel { id });
            }
            self.query_ids.remove(&target);
            self.status = Some(format!(
                "The result is longer than {} rows; only its beginning is shown.",
                MAX_RESULT_ROWS
            ));
        } else if let Some(session) = self.session_for(source, database) {
            let _ = session.send(Command::Fetch { id });
        }
        cx.notify();
    }

    /// Counts the rows of a limited statement when the user asks for it, as DataGrip
    /// counts on a click: the statement itself ran once, and its count runs here with the
    /// indicator and Stop of the console.
    fn count_rows(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.results.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        if !tab.countable() {
            return;
        }
        let source = tab.source.clone();
        let database = tab.database.clone();
        let Some(sql) = count_statement(&tab.statement) else {
            return;
        };
        // One statement per source and database runs at a time, and the tab of its answer
        // is one.
        if self
            .query_ids
            .contains_key(&self.target_key(&source, database.as_deref()))
        {
            return;
        }
        let scripted = self.scripted.as_ref().map(|scripted| {
            (
                scripted.source.clone(),
                scripted.hangs,
                scripted.count,
                scripted.queries.clone(),
            )
        });
        if let Some((known, hangs, count, queries)) = scripted {
            if known != source {
                return;
            }
            if let Ok(mut queries) = queries.lock() {
                queries.push((sql.clone(), None));
            }
            if hangs {
                let id = self.next();
                let key = self.target_key(&source, database.as_deref());
                self.count_ids.insert(id, tab_id);
                self.query_ids.insert(key, id);
                self.mark_counting(tab_id, true, cx);
                self.refresh_sql_bars(cx);
                return;
            }
            // A scripted connection knows its answer: the window test reads the count.
            if let Some(count) = count
                && let Some(tab) = self.results.iter_mut().find(|tab| tab.id == tab_id)
            {
                tab.total = Some(count);
            }
            cx.notify();
            return;
        }
        let id = self.next();
        let Some(session) = self.session_for(&source, database.as_deref()) else {
            return;
        };
        if session
            .send(Command::Query {
                id,
                sql,
                timeout: None,
                max_rows: None,
                params: Vec::new(),
            })
            .is_ok()
        {
            let key = self.target_key(&source, database.as_deref());
            self.count_ids.insert(id, tab_id);
            self.query_ids.insert(key, id);
            self.mark_counting(tab_id, true, cx);
        }
    }

    /// Shows or clears the indicator of a count in flight on the tab that asked.
    fn mark_counting(&mut self, tab_id: u64, counting: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.results.iter_mut().find(|tab| tab.id == tab_id) {
            tab.counting = counting;
        }
        cx.notify();
    }

    /// The answer of a count query: the first cell is the number of rows.
    fn count_event(&mut self, event: &Event, cx: &mut Context<Self>) -> bool {
        let id = match event {
            Event::Columns { id, .. }
            | Event::Rows { id, .. }
            | Event::Done { id, .. }
            | Event::Error { id, .. } => *id,
            _ => return false,
        };
        let Some(tab_id) = self.count_ids.get(&id).copied() else {
            return false;
        };
        match event {
            Event::Rows { rows, .. } => {
                let count = rows.first().and_then(|row| row.first()).and_then(count_of);
                if let Some(count) = count
                    && let Some(tab) = self.results.iter_mut().find(|tab| tab.id == tab_id)
                {
                    tab.total = Some(count);
                    tab.counting = false;
                    cx.notify();
                }
            }
            Event::Done { .. } | Event::Error { .. } => {
                self.count_ids.remove(&id);
                self.query_ids.retain(|_, active| *active != id);
                self.mark_counting(tab_id, false, cx);
            }
            _ => {}
        }
        true
    }

    /// Normalizes the database a statement names: the database of the source address and an
    /// unnamed one both become `None`, so one target has one key.
    fn database_target(&self, source: &SourceId, database: Option<&str>) -> Option<String> {
        let database = database.filter(|name| !name.trim().is_empty())?;
        (!self.is_default_database(source, Some(database))).then(|| database.to_owned())
    }

    /// Whether a database is the one of the source address, so its statements go to the
    /// connection of the source itself.
    fn is_default_database(&self, source: &SourceId, database: Option<&str>) -> bool {
        let Some(database) = database.filter(|name| !name.trim().is_empty()) else {
            return true;
        };
        let current = self.database_of(source);
        !current.is_empty() && current.eq_ignore_ascii_case(database.trim())
    }

    /// The connection a statement of a database runs against.
    fn session_for(&self, source: &SourceId, database: Option<&str>) -> Option<&Session> {
        match self.database_target(source, database) {
            None => self.sessions.get(source),
            Some(database) => self.database_sessions.get(&(source.clone(), database)),
        }
    }

    /// The key a query, a transaction and its pending changes are kept under.
    fn target_key(&self, source: &SourceId, database: Option<&str>) -> (SourceId, Option<String>) {
        (source.clone(), self.database_target(source, database))
    }

    /// Whether the main schema of a source is read or being read, so opening its console
    /// does not read it again.
    fn schema_is_loaded(&self, source: &SourceId) -> bool {
        self.schema_loaded.contains(source)
            || self
                .tables
                .get(source)
                .is_some_and(|tables| !tables.is_empty())
            || self.schema_loading.contains(source)
    }

    /// The databases of a source that the toolbar offers: the one of the address and the ones
    /// the server named, without duplicates.
    fn available_databases(&self, source: &SourceId) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let current = self.database_of(source);
        if !current.trim().is_empty() {
            names.push(current);
        }
        for name in self.server_databases.get(source).into_iter().flatten() {
            if !name.trim().is_empty()
                && !names
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(name.trim()))
            {
                names.push(name.clone());
            }
        }
        names
    }

    /// The database a console runs against when the user has not picked one: the database of
    /// the address, or the first one the server named.
    fn default_database_for(&self, source: &SourceId) -> String {
        let current = self.database_of(source);
        if !current.is_empty() {
            return current;
        }
        self.server_databases
            .get(source)
            .and_then(|databases| databases.first())
            .cloned()
            .unwrap_or_default()
    }

    /// The database recorded for a console file, when it names one.
    fn console_database_of(&self, path: &Path) -> Option<String> {
        self.console_databases
            .get(path)
            .cloned()
            .filter(|database| !database.trim().is_empty())
    }

    /// The database of the console of a source the user worked in last, when one was picked
    /// there.
    fn console_database_for_source(&self, source: &SourceId) -> Option<String> {
        let active = self
            .active_consoles
            .get(source)
            .and_then(|path| self.console_database_of(path));
        active.or_else(|| {
            let path = database::console_path(&self.state_dir, source);
            self.console_database_of(&path)
        })
    }

    /// The database the tree selection names, so that a console opens on the branch the user
    /// works in.
    fn selected_database_for(&self, source: &SourceId) -> Option<String> {
        let rows = database_tree::entries(&self.tree_input());
        let paths = database_tree::paths(&rows);
        let index = self.tree_cursor_index(&rows, &paths)?;
        for id in paths[index].iter().rev() {
            let Some(entry) = rows.iter().find(|entry| &entry.id == id) else {
                continue;
            };
            match &entry.action {
                database_tree::Action::Database {
                    source: known,
                    database,
                } if known == source => return Some(database.clone()),
                database_tree::Action::Table {
                    source: known,
                    database: Some(database),
                    ..
                } if known == source => return Some(database.clone()),
                _ => {}
            }
        }
        None
    }

    /// Hands the loaded schema of a source to the language of its console, so a keystroke
    /// completes and checks against it without asking the database.
    fn sync_schema(&self, source: &SourceId, cx: &App) {
        let path = database::console_path(&self.state_dir, source);
        self.sync_completion_for_console(&path, source, cx);
    }

    /// Hands the schema of the database a console runs against to its language.
    fn sync_completion_for_console(&self, path: &Path, source: &SourceId, cx: &App) {
        let Some(language) = crate::database_console::language_for(&self.state_dir, cx) else {
            return;
        };
        let Some(known) = self.sources.iter().find(|known| &known.id == source) else {
            return;
        };
        let database = self.console_database_of(path);
        let target = self.database_target(source, database.as_deref());
        let tables = match &target {
            None => self.tables.get(source).cloned().unwrap_or_default(),
            Some(database) => self
                .database_tables
                .get(&(source.clone(), database.clone()))
                .cloned()
                .unwrap_or_default(),
        };
        let default = self.default_schema_in(source, target.as_deref());
        language.set_source(source.clone(), tables, Dialect::of(known.kind), default);
    }

    /// The schemas of the loaded tree of a source, as the toolbar offers them.
    fn schemas_of(&self, source: &SourceId) -> Vec<String> {
        self.schemas_in(source, None)
    }

    /// The schemas of a database of a source, or of the source itself, as the toolbar offers
    /// them.
    fn schemas_in(&self, source: &SourceId, database: Option<&str>) -> Vec<String> {
        let target = self.database_target(source, database);
        let tables = match &target {
            None => self.tables.get(source),
            Some(database) => self
                .database_tables
                .get(&(source.clone(), database.clone())),
        };
        let mut schemas: Vec<String> = Vec::new();
        for table in tables.into_iter().flatten() {
            if !table.schema.is_empty()
                && !schemas
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(&table.schema))
            {
                schemas.push(table.schema.clone());
            }
        }
        // The schema the connection opens to is listed even when no table of it is loaded yet.
        if target.is_none()
            && let Some(current) = self.current_schemas.get(source)
            && !current.is_empty()
            && !schemas
                .iter()
                .any(|known| known.eq_ignore_ascii_case(current))
        {
            schemas.push(current.clone());
        }
        schemas.sort_by_key(|name| (database::is_system_schema(name), name.to_ascii_lowercase()));
        schemas
    }

    /// The default schema of a database of a source, or of the source itself.
    fn default_schema_in(&self, source: &SourceId, database: Option<&str>) -> Option<String> {
        if let Some(database) = self.database_target(source, database) {
            if let Some(chosen) = self
                .database_schemas
                .get(&(source.clone(), database.clone()))
            {
                return Some(chosen.clone());
            }
            return self
                .schemas_in(source, Some(&database))
                .into_iter()
                .find(|name| !database::is_system_schema(name));
        }
        if let Some(chosen) = self.default_schemas.get(source) {
            return Some(chosen.clone());
        }
        let schemas = self.schemas_of(source);
        let current = self.current_schemas.get(source).map(String::as_str);
        match self.sources.iter().find(|known| &known.id == source) {
            Some(known) => {
                database::default_schema(Dialect::of(known.kind), &known.url, &schemas, current)
            }
            None => current
                .filter(|name| !database::is_system_schema(name))
                .map(str::to_owned)
                .or_else(|| {
                    schemas
                        .into_iter()
                        .find(|name| !database::is_system_schema(name))
                }),
        }
    }

    /// Records a statement the user ran, newest first, for the history of the console.
    fn remember_statement(&mut self, sql: &str) {
        let sql = sql.trim();
        if sql.is_empty() {
            return;
        }
        if self
            .console_history
            .first()
            .is_some_and(|known| known == sql)
        {
            return;
        }
        self.console_history.insert(0, sql.to_owned());
        self.console_history.truncate(50);
    }

    /// Writes a finished statement to the history of the project, so the Query History
    /// window finds it after a restart. The file is read and written off the frame: a slow
    /// disk holds neither the statement nor the window.
    #[allow(clippy::too_many_arguments)]
    fn record_history(
        &mut self,
        source: &SourceId,
        database: Option<&str>,
        sql: String,
        elapsed_ms: Option<u64>,
        rows: Option<usize>,
        update_count: Option<u64>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let state_dir = self.state_dir.clone();
        let source_name = self
            .sources
            .iter()
            .find(|known| &known.id == source)
            .map(|known| known.name.clone())
            .unwrap_or_else(|| source.as_str().to_owned());
        let source_id = source.clone();
        let database = database.map(str::to_owned);
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or_default();
        let lock = self.history_jobs.clone();
        let job = cx.background_executor().spawn(async move {
            let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
            let mut store = HistoryStore::load(&state_dir);
            store.record(HistoryEntry {
                id: 0,
                timestamp_ms,
                source_id,
                source_name,
                database,
                sql,
                elapsed_ms,
                rows,
                update_count,
                error,
                starred: false,
            });
            store.save(&state_dir)
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = job.await {
                this.update(cx, |this, cx| {
                    this.status = Some(format!("The query history is not saved: {error}"));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Reads the schema of a source again, or connects it first when it is not connected.
    /// The toolbar, the menu of a source and F5 share it.
    fn refresh_source_schema(&mut self, source: Option<SourceId>, cx: &mut Context<Self>) {
        self.refresh_catalog();
        if let Some(source) = source {
            if self.sessions.contains_key(&source) {
                // A connected source is read again, and its answer carries the
                // databases of the server as well as its schema.
                self.request_schema(source, cx);
            } else {
                self.connect_then(source, AfterConnect::Schema, cx);
            }
        }
        cx.notify();
    }

    fn request_schema(&mut self, source: SourceId, cx: &mut Context<Self>) {
        // A scripted connection answers with the tables and the databases its test gives it,
        // if any.
        let scripted = self
            .scripted
            .as_mut()
            .filter(|scripted| scripted.source == source)
            .map(|scripted| {
                (
                    scripted.schema.clone(),
                    scripted.schema_databases.pop_front(),
                )
            });
        if let Some((tables, databases)) = scripted {
            self.schema_loaded.insert(source.clone());
            let mut fresh = false;
            if let Some(tables) = tables {
                self.tables.insert(source.clone(), tables);
                self.sync_schema(&source, cx);
                fresh = true;
            }
            if let Some(databases) = databases {
                if databases.is_empty() {
                    self.server_databases.remove(&source);
                } else {
                    self.server_databases.insert(source.clone(), databases);
                }
                fresh = true;
            }
            if fresh {
                self.save_schema_cache(&source, cx);
            }
            cx.notify();
            return;
        }
        if !self.sessions.contains_key(&source) {
            return;
        }
        // A reading that is asked for now replaces whatever a reading after a change has read.
        self.schema_staged.remove(&source);
        let id = self.next();
        if let Some(session) = self.sessions.get(&source)
            && session.send(Command::Schema { id }).is_ok()
        {
            self.schema_loading.insert(source.clone());
            self.schema_ids.insert(source.clone(), id);
            // The reading fills its own buffer: the tree keeps the old or cached tables
            // until the new schema is whole.
            self.schema_staged.insert(source.clone(), Vec::new());
            self.sync_schema(&source, cx);
        }
        cx.notify();
    }

    /// A line of a helper that reads a database other than the one of the source address.
    fn database_event(&mut self, key: (SourceId, String), event: Event, cx: &mut Context<Self>) {
        let (source, database) = key.clone();
        match event {
            Event::Connected {
                id,
                product,
                auto_commit,
                ..
            } => {
                if self.database_connect_ids.get(&key) == Some(&id) {
                    self.database_connect_ids.remove(&key);
                }
                self.manual
                    .entry((source.clone(), Some(database.clone())))
                    .or_insert(!auto_commit);
                self.status = Some(format!("Connected to {product}"));
                // What waited for this database runs now that its helper is in place.
                if let Some(waiting) = self.database_after_connect.remove(&key) {
                    for then in waiting {
                        self.perform_then_in(source.clone(), Some(database.as_str()), then, cx);
                    }
                }
                let waiting: Vec<PendingDataQuery> = {
                    let mut kept = Vec::new();
                    let mut ready = Vec::new();
                    for query in self.pending_data_queries.drain(..) {
                        if query.source == source && query.database == database {
                            ready.push(query);
                        } else {
                            kept.push(query);
                        }
                    }
                    self.pending_data_queries = kept;
                    ready
                };
                for query in waiting {
                    self.data_query_in(
                        query.source,
                        Some(query.database),
                        query.sql,
                        query.max_rows,
                        query.ticket,
                        query.reader,
                        cx,
                    );
                }
                cx.notify();
            }
            Event::Schema { schema, .. } => {
                let tables = match self.database_schema_staged.get_mut(&key) {
                    Some(staged) => staged,
                    None => self.database_tables.entry(key.clone()).or_default(),
                };
                for table in schema.tables {
                    if !tables
                        .iter()
                        .any(|known| known.schema == table.schema && known.name == table.name)
                    {
                        tables.push(table);
                    }
                }
                cx.notify();
            }
            Event::SchemaDone { databases, .. } => {
                self.database_loading.remove(&key);
                self.database_schema_ids.remove(&key);
                if let Some(staged) = self.database_schema_staged.remove(&key) {
                    self.database_tables.insert(key.clone(), staged);
                }
                // The list of the databases of the server is the same through any of its
                // databases: a reading of one of them refreshes it as well.
                if databases.is_empty() {
                    self.server_databases.remove(&source);
                } else {
                    self.server_databases.insert(source.clone(), databases);
                }
                self.sync_schema(&source, cx);
                self.save_schema_cache(&source, cx);
                self.refresh_sql_bars(cx);
                cx.notify();
            }
            Event::Error { ref message, .. } => {
                let connecting = self.database_connect_ids.remove(&key).is_some()
                    || self.database_schema_ids.remove(&key).is_some()
                    || self.database_loading.contains(&key);
                if connecting {
                    self.database_loading.remove(&key);
                    self.database_schema_staged.remove(&key);
                    self.database_sessions.remove(&key);
                    self.database_errors.insert(key.clone(), message.clone());
                    // The statements and the reads that waited for the connection cannot
                    // run: their tabs learn why.
                    self.database_after_connect.remove(&key);
                    let waiting: Vec<PendingDataQuery> = {
                        let mut kept = Vec::new();
                        let mut failed = Vec::new();
                        for query in self.pending_data_queries.drain(..) {
                            if query.source == source && query.database == database {
                                failed.push(query);
                            } else {
                                kept.push(query);
                            }
                        }
                        self.pending_data_queries = kept;
                        failed
                    };
                    for query in waiting {
                        self.answer_error(
                            query.reader,
                            query.ticket,
                            format!("The database {database} is not connected: {message}"),
                            cx,
                        );
                    }
                    cx.notify();
                    return;
                }
                self.handle_session_event(&source, Some(database.as_str()), event, cx);
            }
            Event::Exited { .. } => {
                let reason = self
                    .database_sessions
                    .get(&key)
                    .and_then(|session| database::explain_output(&session.output_tail()))
                    .unwrap_or_else(|| "The helper of the database has ended.".into());
                self.database_sessions.remove(&key);
                self.database_loading.remove(&key);
                self.database_schema_staged.remove(&key);
                self.database_connect_ids.remove(&key);
                self.database_schema_ids.remove(&key);
                self.database_errors.insert(key.clone(), reason);
                self.database_after_connect.remove(&key);
                cx.notify();
            }
            event => self.handle_session_event(&source, Some(database.as_str()), event, cx),
        }
    }

    /// Opens a helper to a database of the server and reads its schema under its tree node.
    /// The password, the user and the driver are the ones of the source.
    fn connect_database_for_tree(
        &mut self,
        source: SourceId,
        database: String,
        cx: &mut Context<Self>,
    ) {
        let key = (source.clone(), database.clone());
        if self.database_sessions.contains_key(&key) || self.database_loading.contains(&key) {
            return;
        }
        // A scripted connection answers the window tests without a helper: a database it has
        // not read shows no tables.
        if self.scripted.is_some() {
            self.database_tables.entry(key).or_default();
            cx.notify();
            return;
        }
        let Some(known) = self
            .sources
            .iter()
            .find(|known| known.id == source)
            .cloned()
        else {
            return;
        };
        if self.after_connect.contains_key(&source) && !self.sessions.contains_key(&source) {
            // The source is still connecting: its password and its driver are not in place.
            self.database_errors
                .insert(key, "The source is not connected yet.".into());
            cx.notify();
            return;
        }
        let Some(password) = self
            .passwords
            .get(&source)
            .cloned()
            .or_else(|| known.user.trim().is_empty().then(|| Secret::new("")))
        else {
            self.database_errors.insert(
                key,
                "Connect the source again to read its other databases.".into(),
            );
            cx.notify();
            return;
        };
        if self.driver_missing(&known) {
            self.database_errors
                .insert(key, "The driver of the source is missing.".into());
            cx.notify();
            return;
        }
        let jars = self.jars_of(&known);
        let Some(support) = self.support.clone().or_else(support) else {
            self.database_errors.insert(
                key,
                "The language support of the Database window is not ready.".into(),
            );
            cx.notify();
            return;
        };
        let url = database::url_for_database(known.kind, &known.url, &database);
        let user = known.user.clone();
        let connect_id = self.next();
        let schema_id = self.next();
        self.database_connect_ids.insert(key.clone(), connect_id);
        self.database_schema_ids.insert(key.clone(), schema_id);
        self.database_loading.insert(key.clone());
        self.database_schema_staged.insert(key.clone(), Vec::new());
        self.database_errors.remove(&key);
        let job = cx.background_executor().spawn(async move {
            let launch = support.helper(&jars)?;
            let session = Session::start(launch).map_err(|error| error.to_string())?;
            session
                .send(Command::Connect {
                    id: connect_id,
                    url,
                    user,
                    password,
                    properties: Vec::new(),
                })
                .map_err(|error| error.to_string())?;
            session
                .send(Command::Schema { id: schema_id })
                .map_err(|error| error.to_string())?;
            Ok::<Session, String>(session)
        });
        let callback_key = key.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(session) => {
                        this.database_sessions.insert(callback_key, session);
                        this.ensure_poll(cx);
                    }
                    Err(error) => {
                        this.database_loading.remove(&callback_key);
                        this.database_schema_staged.remove(&callback_key);
                        this.database_connect_ids.remove(&callback_key);
                        this.database_schema_ids.remove(&callback_key);
                        this.database_errors.insert(callback_key, error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn next(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    #[cfg(test)]
    fn selected_source(&self) -> Option<&Source> {
        let selected = self.selected.as_ref()?;
        self.sources.iter().find(|source| &source.id == selected)
    }

    fn select(&mut self, source: SourceId, cx: &mut Context<Self>) {
        self.selected = Some(source.clone());
        self.sort = None;
        self.selected_cell = None;
        if self.sessions.contains_key(&source)
            && !self.schema_loaded.contains(&source)
            && !self.schema_loading.contains(&source)
            && !self.schema_staged.contains_key(&source)
        {
            self.request_schema(source, cx);
        }
        cx.notify();
    }

    fn jars_of(&self, source: &Source) -> Vec<PathBuf> {
        // A jar the source names serves while it is on the disk. A jar that is gone, such as one
        // that another project named, gives way to the drivers of this project.
        if let Some(jar) = source.driver_jar.as_ref().filter(|jar| jar.is_file()) {
            return vec![jar.clone()];
        }
        let matching: Vec<&Driver> = self
            .drivers
            .iter()
            .filter(|driver| driver.kind == source.kind)
            .collect();
        let chosen: Vec<&Driver> = matching
            .iter()
            .copied()
            .filter(|driver| {
                source
                    .module
                    .as_ref()
                    .is_none_or(|module| driver.module.as_ref() == Some(module))
            })
            .collect();
        let chosen = if chosen.is_empty() { matching } else { chosen };
        chosen
            .into_iter()
            .flat_map(|driver| driver.jars.iter().cloned())
            .collect()
    }

    /// Whether the source has no driver the helper could load: no jar at all, or a jar
    /// that is no longer on the disk. The window then offers the download before it
    /// starts a helper that cannot connect.
    fn driver_missing(&self, source: &Source) -> bool {
        let jars = self.jars_of(source);
        jars.is_empty() || jars.iter().any(|jar| !jar.is_file())
    }

    fn connect_source(&mut self, source: Source, password: Secret, cx: &mut Context<Self>) {
        if self.sessions.contains_key(&source.id) || self.scripted.is_some() {
            return;
        }
        if self.connect_ids.contains_key(&source.id) {
            // The attempt in flight answers for this one too.
            self.status = Some("Connecting…".into());
            cx.notify();
            return;
        }
        #[cfg(test)]
        self.connect_log.push(source.id.clone());
        if let Some(reason) = database::running_parameter(&source.url) {
            // An address that runs code on connect is refused even when an older state file
            // kept it: the helper never sees it.
            self.after_connect.remove(&source.id);
            self.errors.insert(source.id.clone(), reason);
            cx.notify();
            return;
        }
        if self.driver_missing(&source) {
            // The notice of the source names the product and offers the download; a helper
            // started without a driver could only fail. What the user asked for waits: the
            // download connects the source and then does it.
            self.show_attempt_of(&source.id, cx);
            return;
        }
        let jars = self.jars_of(&source);
        let Some(support) = self.support.clone().or_else(support) else {
            self.after_connect.remove(&source.id);
            self.errors.insert(
                source.id.clone(),
                "The language support of the Database window is not ready.".into(),
            );
            cx.notify();
            return;
        };
        let id = self.next();
        self.connect_ids.insert(source.id.clone(), id);
        self.status = Some("Connecting…".into());
        let requested = source.clone();
        let job = cx.background_executor().spawn(async move {
            let launch = support.helper(&jars)?;
            let session = Session::start(launch).map_err(|error| error.to_string())?;
            session
                .send(Command::Connect {
                    id,
                    url: requested.url,
                    user: requested.user,
                    password,
                    properties: Vec::new(),
                })
                .map_err(|error| error.to_string())?;
            Ok::<Session, String>(session)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                this.status = None;
                match result {
                    Ok(session) => {
                        this.sessions.insert(source.id.clone(), session);
                        this.errors.remove(&source.id);
                        // A connected source shows its tree.
                        this.unfolded.insert(Fold::Source(source.id.clone()));
                        this.ensure_poll(cx);
                        if let Some(then) = this.after_connect.remove(&source.id) {
                            this.perform_then(source.id.clone(), then, cx);
                        }
                    }
                    Err(error) => {
                        this.connect_ids.remove(&source.id);
                        this.after_connect.remove(&source.id);
                        // The next attempt asks for the password again.
                        this.connect_refused.insert(source.id.clone());
                        this.errors.insert(source.id.clone(), error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Downloads the driver of the source, or of the form, in the background. The window shows
    /// its bytes each tick and stops it on request; the work itself is on a background thread
    /// and never waits for a frame.
    fn start_download(
        &mut self,
        target: DownloadTarget,
        version: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.driver_download.is_some() {
            return;
        }
        let kind = match &target {
            DownloadTarget::Source(source) => self
                .sources
                .iter()
                .find(|known| &known.id == source)
                .map(|source| source.kind),
            DownloadTarget::Form(kind) => Some(*kind),
        };
        let Some(kind) = kind else {
            return;
        };
        let Some(support) = self.support.clone().or_else(support) else {
            self.status = Some("The language support of the Database window is not ready.".into());
            cx.notify();
            return;
        };
        if self.package_of(kind).is_none() {
            self.status = Some(format!("No {} driver can be downloaded.", kind.title()));
            cx.notify();
            return;
        }
        let progress = Arc::new(DownloadProgress::new());
        let cancel = Cancel::new();
        let done = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let requested = version.clone();
        let job_progress = progress.clone();
        let job_cancel = cancel.clone();
        let job_done = done.clone();
        let job_result = result.clone();
        let watch_done = done.clone();
        self.driver_download = Some(DriverDownload {
            target,
            kind,
            version,
            progress,
            cancel,
            result,
        });
        // The cancel token stops the transfer; the task is detached because the window
        // watches the flag rather than the task.
        cx.background_executor()
            .spawn(async move {
                let answer = support
                    .download(kind, requested.as_deref(), &job_progress, &job_cancel)
                    .map(|jar| {
                        let version = requested
                            .or_else(|| {
                                jar.parent()
                                    .and_then(|parent| parent.file_name())
                                    .and_then(|name| name.to_str())
                                    .map(str::to_owned)
                            })
                            .unwrap_or_default();
                        (version, jar)
                    });
                if let Ok(mut slot) = job_result.lock() {
                    *slot = Some(answer);
                }
                job_done.store(true, Ordering::Release);
            })
            .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(DOWNLOAD_TICK).await;
                let finished = watch_done.load(Ordering::Acquire);
                let keep = this.update(cx, |this, cx| {
                    if finished {
                        this.finish_download(cx);
                    } else {
                        cx.notify();
                    }
                    this.driver_download.is_some()
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Puts the answer of a finished download in its source, or keeps it for the Data Sources
    /// window that asked for the driver of its form.
    fn finish_download(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.driver_download.take() else {
            return;
        };
        let answer = run
            .result
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .unwrap_or_else(|| Err("The download ended without a file.".to_owned()));
        match run.target {
            DownloadTarget::Source(id) => match answer {
                Ok((_, jar)) => {
                    if let Some(source) = self.sources.iter_mut().find(|source| source.id == id) {
                        source.driver_jar = Some(jar);
                    }
                    self.errors.remove(&id);
                    self.driver_failed.remove(&id);
                    self.save_sources(cx);
                    // A source that waited for its driver goes on to the helper as soon as the
                    // file is in place.
                    let password = self
                        .passwords
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| Secret::new(""));
                    if let Some(source) =
                        self.sources.iter().find(|source| source.id == id).cloned()
                    {
                        self.connect_source(source, password, cx);
                    }
                    self.status = Some("The driver is downloaded.".to_owned());
                }
                Err(error) => {
                    // Without the driver nothing waits for the connection any more.
                    self.after_connect.remove(&id);
                    self.errors.insert(id, error.clone());
                    self.status = Some(error);
                }
            },
            DownloadTarget::Form(kind) => {
                self.status = Some(match &answer {
                    Ok(_) => "The driver is downloaded.".to_owned(),
                    Err(error) => error.clone(),
                });
                self.form_serial += 1;
                self.form_answer = Some((self.form_serial, kind, answer));
            }
        }
        cx.notify();
    }

    pub(crate) fn cancel_download(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = &self.driver_download {
            run.cancel.cancel();
            self.status = Some("Stopping the download…".into());
            cx.notify();
        }
    }

    /// The driver download of the Data Sources window and the last answer it had, as the
    /// window reads them.
    pub(crate) fn form_download(&self) -> FormDownload {
        let run = self
            .driver_download
            .as_ref()
            .filter(|run| matches!(run.target, DownloadTarget::Form(_)));
        FormDownload {
            running: run.is_some(),
            text: run.map(download_text),
            answer: self.form_answer.clone(),
        }
    }

    /// Starts the download of the driver of `kind` for the Data Sources window.
    pub(crate) fn start_form_download(
        &mut self,
        kind: DriverKind,
        version: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.start_download(DownloadTarget::Form(kind), version, cx);
    }

    /// Disconnects a source as its toolbar button does: an open transaction asks first.
    fn disconnect_source(&mut self, source: SourceId, cx: &mut Context<Self>) {
        if self.pending_count_all(&source) > 0 {
            self.question = Some(PendingQuestion {
                source: source.clone(),
                database: None,
                action: PendingAction::Disconnect(source),
            });
            cx.notify();
            return;
        }
        self.disconnect(source, cx);
    }

    /// Removes a source as its menu does: an open transaction asks first, because the
    /// connection goes away and the database rolls it back.
    fn remove_source_asked(&mut self, source: SourceId, cx: &mut Context<Self>) {
        if self.pending_count_all(&source) > 0 {
            self.question = Some(PendingQuestion {
                source: source.clone(),
                database: None,
                action: PendingAction::RemoveSource(source),
            });
            cx.notify();
            return;
        }
        self.remove_source(source, cx);
    }

    /// The statements of a source and of its other databases that wait for Commit or
    /// Rollback.
    fn pending_count_all(&self, source: &SourceId) -> u32 {
        self.pending
            .iter()
            .filter(|((known, _), _)| known == source)
            .map(|(_, pending)| *pending)
            .sum()
    }

    fn disconnect(&mut self, source: SourceId, cx: &mut Context<Self>) {
        self.forget_databases(&source);
        self.sessions.remove(&source);
        self.query_ids.retain(|(known, _), _| known != &source);
        self.connect_ids.remove(&source);
        self.quotes.remove(&source);
        self.schema_loading.remove(&source);
        self.schema_staged.remove(&source);
        self.schema_ids.remove(&source);
        // The connection is gone, so its transaction is over: the database rolled it
        // back when the helper ended.
        self.pending.retain(|(known, _), _| known != &source);
        self.manual.retain(|(known, _), _| known != &source);
        self.transaction_ids
            .retain(|_, command| command.source != source);
        if self.export.as_ref().is_some_and(|job| job.source == source) {
            self.export = None;
        }
        self.history_queue.clear();
        self.history_pending = None;
        self.history_collected.clear();
        self.history_read = false;
        // A statement of the closed connection will not answer: its tab says so.
        for tab in &mut self.results {
            if tab.source == source && tab.running() {
                tab.elapsed = Some(tab.started.elapsed());
                tab.error = Some("The connection is closed.".to_owned());
            }
        }
        self.tabs_by_query.clear();
        self.count_ids.clear();
        if let Some(language) = crate::database_console::language_for(&self.state_dir, cx) {
            language.clear_source(&source);
        }
        cx.notify();
    }

    /// Adds a copy of a source under a name of its own and saves it with the others. The copy
    /// keeps the product, the address, the user and the driver of the original; no password
    /// is copied, so the first connection asks for it.
    fn duplicate_source(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let Some(original) = self
            .sources
            .iter()
            .find(|known| known.id == source)
            .cloned()
        else {
            return;
        };
        let name = format!("{} (copy)", original.name);
        let base = format!("{}-copy", original.id.as_str());
        let mut id = SourceId::new(base.clone());
        let mut serial = 2;
        while self.sources.iter().any(|known| known.id == id) {
            id = SourceId::new(format!("{base}-{serial}"));
            serial += 1;
        }
        self.sources.push(Source {
            id: id.clone(),
            name,
            ..original
        });
        self.selected = Some(id);
        self.save_sources(cx);
        cx.notify();
    }

    /// Removes a source from the project and its password from the store of the system.
    /// The console file stays where it is: it holds the statements of the user, which
    /// removing a connection does not throw away.
    pub(crate) fn remove_source(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let Some(index) = self.sources.iter().position(|known| known.id == source) else {
            return;
        };
        let removed = self.sources.remove(index);
        self.disconnect(source.clone(), cx);
        self.tables.remove(&source);
        self.schema_ids.remove(&source);
        self.errors.remove(&source);
        self.driver_failed.remove(&source);
        self.connect_refused.remove(&source);
        self.expanded.retain(|(known, _, _)| known != &source);
        self.passwords.remove(&source);
        database::forget_schema_cache(&self.state_dir, &source);
        // The safety of a removed connection goes with it, so a source added under the same
        // id later starts without the flag and the color of the old one.
        self.safety_store.remove(&source);
        if let Err(error) = self.safety_store.save(&self.state_dir) {
            self.status = Some(format!(
                "The safety of the connections was not saved: {error}"
            ));
        }
        if self.selected.as_ref() == Some(&source) {
            self.selected = self
                .sources
                .get(index.min(self.sources.len().saturating_sub(1)))
                .map(|next| next.id.clone());
        }
        self.save_sources(cx);
        if self.secrets.ready() {
            self.forget_password(&removed, cx);
        }
        cx.notify();
    }

    /// Drops what the window learned about the other databases of a source: their helpers,
    /// their schemas and the list the server named.
    fn forget_databases(&mut self, source: &SourceId) {
        self.server_databases.remove(source);
        self.schema_loaded.remove(source);
        self.schema_ids.remove(source);
        self.database_sessions
            .retain(|(known, _), _| known != source);
        self.database_connect_ids
            .retain(|(known, _), _| known != source);
        self.database_schema_ids
            .retain(|(known, _), _| known != source);
        self.database_tables.retain(|(known, _), _| known != source);
        self.database_schema_staged
            .retain(|(known, _), _| known != source);
        self.database_errors.retain(|(known, _), _| known != source);
        self.database_loading.retain(|(known, _)| known != source);
        self.database_schemas
            .retain(|(known, _), _| known != source);
        self.database_after_connect
            .retain(|(known, _), _| known != source);
        self.pending_data_queries
            .retain(|query| &query.source != source);
    }

    fn run_sql(
        &mut self,
        source: SourceId,
        text: String,
        max_rows: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.run_sql_in(source, None, text, max_rows, cx);
    }

    /// Runs a statement against a database of the source; `None` is the database of the
    /// address.
    fn run_sql_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        text: String,
        max_rows: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.start_queue_in(source, database.as_deref(), text, max_rows, false, cx);
    }

    /// Run SQL Script against a database of the source.
    fn run_script_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let stop = cx
            .try_global::<Settings>()
            .is_none_or(|settings| settings.sql_script_stop_on_error);
        let rows = self.effective_console_rows(cx);
        self.start_queue_in(source, database.as_deref(), text, rows, stop, cx);
    }

    /// Queues the statements of `text` against a database of the source and runs the first
    /// one. A database whose helper is not open connects first; the statement waits for it.
    fn start_queue_in(
        &mut self,
        source: SourceId,
        database: Option<&str>,
        text: String,
        max_rows: Option<usize>,
        stop_on_error: bool,
        cx: &mut Context<Self>,
    ) {
        self.start_queue(source, database, text, max_rows, stop_on_error, true, cx);
    }

    /// Queues the statements of `text` against a database of the source and runs the first
    /// one, unless the source is read-only and a statement would change it: then the window
    /// asks first and sends nothing. `guard` is cleared once the user allowed the run, so
    /// the statements do not ask again on the way to a connection that is not open yet.
    #[allow(clippy::too_many_arguments)]
    fn start_queue(
        &mut self,
        source: SourceId,
        database: Option<&str>,
        text: String,
        max_rows: Option<usize>,
        stop_on_error: bool,
        guard: bool,
        cx: &mut Context<Self>,
    ) {
        let database = self.database_target(&source, database);
        let scripted_source = self
            .scripted
            .as_ref()
            .is_some_and(|scripted| scripted.source == source);
        if self.scripted.is_some() && !scripted_source {
            return;
        }
        if guard && let Some(verb) = self.read_only_verb(&source, &text) {
            self.ask_read_only(source, database, text, max_rows, stop_on_error, verb, cx);
            return;
        }
        if self.scripted.is_none() {
            if let Some(session) = self.session_for(&source, database.as_deref()) {
                let key = self.target_key(&source, database.as_deref());
                if let Some(active) = self.query_ids.get(&key).copied() {
                    let _ = session.send(Command::Cancel { id: active });
                }
            } else if let Some(database) = database.clone() {
                // The helper of the database opens in the background; the statements run
                // once it is in place, and the tree of the source is not read again.
                self.connect_database_then(
                    source,
                    database,
                    AfterConnect::Run {
                        text,
                        max_rows,
                        stop_on_error,
                        guard,
                    },
                    cx,
                );
                return;
            } else {
                // A console of a source that is not connected connects it, and then runs.
                self.connect_then(
                    source,
                    AfterConnect::Run {
                        text,
                        max_rows,
                        stop_on_error,
                        guard,
                    },
                    cx,
                );
                return;
            }
        }
        let statements = database::split_statements(&text);
        if statements.is_empty() {
            return;
        }
        // A run replaces the result tabs of the runs before it, except the pinned tabs and the
        // statements that still run or count.
        self.results
            .retain(|tab| tab.source != source || tab.pinned || tab.running() || tab.counting);
        let kept = &self.results;
        self.tabs_by_query
            .retain(|_, tab| kept.iter().any(|known| known.id == *tab));
        self.active_result = self.results.last().map(|tab| tab.id);
        self.hidden_result_columns.clear();
        self.queue.clear();
        self.script_stop = stop_on_error;
        self.script_halt = false;
        for statement in statements {
            self.queue.push_back(QueuedStatement {
                source: source.clone(),
                database: database.clone(),
                sql: statement,
                max_rows,
                params: None,
            });
        }
        self.run_next(cx);
        self.refresh_sql_bars(cx);
    }

    /// Reads the schema again of every source whose console changed its structure, once the
    /// console has run its queue, so the tree and the highlight of the console know the table.
    fn reload_stale_schemas(&mut self, cx: &mut Context<Self>) {
        let changed_databases: Vec<SourceId> = self.databases_stale.drain().collect();
        for source in &changed_databases {
            // A database was created, dropped or renamed: the schemas read through the helper
            // of each other database are out of date.
            self.forget_databases(source);
        }
        let mut stale: Vec<SourceId> = self.schema_stale.drain().collect();
        for source in changed_databases {
            if !stale.contains(&source) {
                stale.push(source);
            }
        }
        for source in stale {
            self.reread_schema(source, cx);
        }
    }

    /// Reads the schema of a source again after its console changed the structure. The tables
    /// of the tree stay until the reading is whole, so the console does not mark every table
    /// as unknown while the helper answers.
    fn reread_schema(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let scripted = self
            .scripted
            .as_ref()
            .is_some_and(|scripted| scripted.source == source);
        if scripted || !self.sessions.contains_key(&source) {
            self.request_schema(source, cx);
            return;
        }
        let id = self.next();
        if let Some(session) = self.sessions.get(&source)
            && session.send(Command::Schema { id }).is_ok()
        {
            self.schema_loading.insert(source.clone());
            self.schema_ids.insert(source.clone(), id);
            self.schema_staged.insert(source, Vec::new());
        }
        cx.notify();
    }

    /// Runs the next statement of the queue. A statement with placeholders is not sent
    /// until the user gave their values: the dialog opens and the queue waits.
    fn run_next(&mut self, cx: &mut Context<Self>) {
        loop {
            if self.script_halt {
                self.queue.clear();
                self.script_halt = false;
                self.script_stop = false;
                self.reload_stale_schemas(cx);
                cx.notify();
                return;
            }
            let Some(mut queued) = self.queue.pop_front() else {
                self.script_stop = false;
                self.reload_stale_schemas(cx);
                return;
            };
            if self.scripted.is_none()
                && self
                    .session_for(&queued.source, queued.database.as_deref())
                    .is_none()
            {
                continue;
            }
            if queued.params.is_none() {
                let asked = asked_parameters(&queued.sql);
                if !asked.is_empty() {
                    self.ask_parameters(queued, asked, cx);
                    return;
                }
                queued.params = Some(self.remembered_params(&queued.source, &queued.sql));
            }
            let params = queued.params.unwrap_or_default();
            if !self.start_statement(
                queued.source,
                queued.database,
                queued.sql,
                queued.max_rows,
                params,
                false,
                cx,
            ) {
                return;
            }
        }
    }

    /// Sets up the tab of one statement and sends it to the helper. The answer is `false`
    /// when the statement runs and the console waits for it.
    #[allow(clippy::too_many_arguments)]
    fn start_statement(
        &mut self,
        source: SourceId,
        database: Option<String>,
        sql: String,
        max_rows: Option<usize>,
        params: Vec<Param>,
        explain: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let database = self.database_target(&source, database.as_deref());
        let id = self.next();
        if let Some(job) = self.pending_tool_job.take() {
            self.tool_queries.insert(id, job);
        }
        let tab = ConsoleResult::for_database(
            id,
            sql.clone(),
            source.clone(),
            database.clone(),
            max_rows,
            explain,
        );
        let tab_id = tab.id;
        self.results.push(tab);
        self.active_result = Some(tab_id);
        self.selected_cell = None;
        self.hidden_result_columns.clear();
        self.sort = None;
        self.errors.remove(&source);
        if !explain {
            self.remember_statement(&sql);
        }
        self.tabs_by_query.insert(id, tab_id);
        let key = self.target_key(&source, database.as_deref());
        if self.scripted.is_some() {
            let rows = {
                let Some(scripted) = self.scripted.as_mut() else {
                    return true;
                };
                if let Ok(mut queries) = scripted.queries.lock() {
                    queries.push((sql.clone(), max_rows));
                }
                if let Ok(mut sent) = scripted.param_queries.lock() {
                    sent.push((sql.clone(), params.clone()));
                }
                if scripted.hangs {
                    self.query_ids.insert(key.clone(), id);
                    cx.notify();
                    return false;
                }
                let answer = scripted.console_answers.pop_front();
                let error = scripted.error.clone();
                let reply = scripted.console_replies.pop_front();
                match answer {
                    Some(answer) => answer,
                    None => match (error, reply) {
                        (Some(error), _) => Err(error),
                        (None, reply) => Ok(reply.unwrap_or_else(|| scripted.rows.clone())),
                    },
                }
            };
            let index = self.results.len() - 1;
            let tab = &mut self.results[index];
            tab.elapsed = Some(tab.started.elapsed());
            match rows {
                Err(error) => {
                    tab.error = Some(error.clone());
                    self.errors.insert(source.clone(), error);
                    if self.script_stop {
                        self.script_halt = true;
                    }
                }
                Ok(result) => {
                    tab.result = Some(result);
                    tab.bytes = 0;
                    tab.settle(false, false);
                }
            }
            self.finish_statement(index, &source, database.as_deref(), cx);
            self.tabs_by_query.remove(&id);
            return true;
        }
        let Some(session) = self.session_for(&source, database.as_deref()) else {
            self.tabs_by_query.remove(&id);
            return true;
        };
        if session
            .send(Command::Query {
                id,
                sql,
                timeout: None,
                max_rows,
                params,
            })
            .is_ok()
        {
            self.query_ids.insert(key, id);
            cx.notify();
            return false;
        }
        self.tabs_by_query.remove(&id);
        true
    }

    /// The last thing a statement does with its tab: a plan becomes a tree, and a change
    /// of a source in Manual has to be committed or rolled back.
    fn finish_statement(
        &mut self,
        index: usize,
        source: &SourceId,
        database: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.results.get(index) else {
            return;
        };
        let explain = tab.explain;
        let changed = tab
            .result
            .as_ref()
            .and_then(|result| result.update_count)
            .is_some();
        // A statement that changes the structure makes the tree stale: the schema is read
        // again once the console has run its queue.
        if tab.error.is_none() && database::changes_structure(&tab.statement) {
            self.schema_stale.insert(source.clone());
        }
        // A database that was created, dropped, renamed or altered changes the list under
        // the source: the tree reads it and the schemas of the other databases again.
        if tab.error.is_none() && database::changes_databases(&tab.statement) {
            self.databases_stale.insert(source.clone());
        }
        if explain {
            self.build_plan(index);
        }
        if changed && !self.auto_commit_in(source, database) {
            *self
                .pending
                .entry(self.target_key(source, database))
                .or_insert(0) += 1;
        }
        // A statement a tool asked for is answered by the tab the console finished.
        let tab_id = self.results.get(index).map(|tab| tab.id);
        if let Some(query) = tab_id.and_then(|tab_id| {
            self.tabs_by_query
                .iter()
                .find(|(_, tab)| **tab == tab_id)
                .map(|(query, _)| *query)
        }) {
            self.answer_tool_query(query);
        }
        // The statement is complete, whether it returned rows or an error: the Query
        // History window may show it after the window is gone.
        if !explain && let Some(tab) = self.results.get(index) {
            let history = (
                tab.statement.clone(),
                tab.elapsed.map(|elapsed| elapsed.as_millis() as u64),
                tab.result
                    .as_ref()
                    .filter(|result| !result.columns.is_empty())
                    .map(|result| result.rows.len()),
                tab.result.as_ref().and_then(|result| result.update_count),
                tab.error.clone(),
            );
            self.record_history(
                source, database, history.0, history.1, history.2, history.3, history.4, cx,
            );
        }
        cx.notify();
    }

    /// Turns the rows of an explained statement into the plan of its tab.
    fn build_plan(&mut self, index: usize) {
        let Some(tab) = self.results.get(index) else {
            return;
        };
        if !tab.explain {
            return;
        }
        let dialect = self.dialect_of(&tab.source);
        let (columns, rows) = match &tab.result {
            Some(result) => (result.columns.clone(), result.rows.clone()),
            None => (Vec::new(), Vec::new()),
        };
        let plan: ExplainPlan = database::plan_of(dialect, &columns, &rows);
        if let Some(tab) = self.results.get_mut(index) {
            tab.plan = Some(plan);
        }
    }

    /// The dialect of the kind of a source.
    pub(crate) fn dialect_of(&self, source: &SourceId) -> Dialect {
        self.sources
            .iter()
            .find(|known| &known.id == source)
            .map(|known| Dialect::of(known.kind))
            .unwrap_or_default()
    }

    /// Opens a modal window once this update of the panel is over, so the window reads the
    /// state the panel just wrote.
    fn show_modal_later<F>(&self, cx: &mut Context<Self>, show: F)
    where
        F: FnOnce(Entity<Self>, &mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    {
        let Some(handle) = self.window else {
            return;
        };
        let panel = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |workspace, window, cx| {
                show(panel, workspace, window, cx);
            });
        });
    }

    /// The values the console remembers for the placeholders of a source.
    fn remembered_values(&self, source: &SourceId) -> HashMap<String, String> {
        self.param_values
            .iter()
            .filter(|((known, _), _)| known == source)
            .map(|((_, key), value)| (key.clone(), value.clone()))
            .collect()
    }

    /// The remembered values as the driver binds them, for a statement that is sent
    /// without a question: Explain Plan of a statement with placeholders.
    fn remembered_params(&self, source: &SourceId, sql: &str) -> Vec<Param> {
        bind_parameters(sql, &self.remembered_values(source))
    }

    /// Asks for the values of a statement before it runs, with the last values in place.
    fn ask_parameters(
        &mut self,
        queued: QueuedStatement,
        asked: Vec<database::Parameter>,
        cx: &mut Context<Self>,
    ) {
        let remembered = self.remembered_values(&queued.source);
        let fields = asked
            .into_iter()
            .map(|parameter| AskField {
                value: TextField::from_text(
                    remembered.get(&parameter.key).cloned().unwrap_or_default(),
                ),
                label: parameter.label,
                key: parameter.key,
            })
            .collect();
        self.params_ask = Some(AskParameters {
            source: queued.source,
            database: queued.database,
            sql: queued.sql,
            max_rows: queued.max_rows,
            fields,
            focused: 0,
        });
        // The values open in a modal window of their own, centered over the window.
        self.show_modal_later(cx, |panel, workspace, window, cx| {
            crate::database_modals::ParametersModal::show(panel, workspace, window, cx)
        });
        cx.notify();
    }

    /// Runs the statement that waited for its values, or drops the run when the user
    /// cancelled.
    pub(crate) fn answer_parameters(&mut self, run: bool, cx: &mut Context<Self>) {
        let Some(ask) = self.params_ask.take() else {
            return;
        };
        if !run {
            self.queue.clear();
            cx.notify();
            return;
        }
        let values = ask.answered();
        for (key, value) in &values {
            self.param_values
                .insert((ask.source.clone(), key.clone()), value.clone());
        }
        // The statement is answered: it joins the queue with its values, so it does not
        // ask again on the way to the helper.
        let params = bind_parameters(&ask.sql, &values);
        self.queue.push_front(QueuedStatement {
            source: ask.source,
            database: ask.database,
            sql: ask.sql,
            max_rows: ask.max_rows,
            params: Some(params),
        });
        self.run_next(cx);
    }

    /// Explains the statement of a console: its plan opens as a tab of the console.
    pub(crate) fn explain(&mut self, source: SourceId, statement: String, cx: &mut Context<Self>) {
        self.explain_in(source, None, statement, false, cx);
    }

    /// Runs the statement of a console and opens its plan with the real time, rows and
    /// buffers of every step, as `Explain Analyze` does in DataGrip.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn explain_analyze(
        &mut self,
        source: SourceId,
        statement: String,
        cx: &mut Context<Self>,
    ) {
        self.explain_in(source, None, statement, true, cx);
    }

    /// Explains the statement of a console against a database of the source; `analyze` runs
    /// the statement and reads what every step really did.
    pub(crate) fn explain_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        statement: String,
        analyze: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(sql) = database::split_statements(&statement).into_iter().next() else {
            return;
        };
        if self.scripted.is_none() && self.session_for(&source, database.as_deref()).is_none() {
            self.errors.insert(
                source.clone(),
                "Connect the source before explaining its console.".into(),
            );
            cx.notify();
            return;
        }
        let params = self.remembered_params(&source, &sql);
        let dialect = self.dialect_of(&source);
        let query = if analyze {
            database::explain_analyze_statement(dialect, &sql)
        } else {
            database::explain_statement(dialect, &sql)
        };
        self.start_statement(source, database, query, None, params, true, cx);
    }

    /// Opens the Export form of a result tab. The statement is not run again here: an
    /// export is a command of the user, and a statement that writes has no export.
    fn open_export(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.results.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        if !tab.can_export() {
            return;
        }
        let table = database::single_table(&tab.statement);
        self.export_dialog = Some(ExportDialog {
            tab_id,
            format: ExportFormat::Csv,
            table: TextField::from_text(
                table
                    .as_ref()
                    .map(|table| table.name.clone())
                    .unwrap_or_default(),
            ),
            known_table: table.is_some(),
        });
        // The form opens as a modal window centered over the window.
        self.show_modal_later(cx, |panel, workspace, window, cx| {
            crate::database_modals::ExportModal::show(panel, workspace, window, cx)
        });
        cx.notify();
    }

    /// Opens the Chart window of a result tab over the rows the tab holds. A result without
    /// a number has no chart.
    fn open_chart(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.results.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let Some(result) = tab.result.as_ref() else {
            return;
        };
        let columns = result.columns.clone();
        let rows = result.rows.clone();
        if database::numeric_columns(&columns, &rows).is_empty() {
            return;
        }
        self.show_modal_later(cx, move |_panel, workspace, window, cx| {
            ChartModal::show(columns, rows, workspace, window, cx)
        });
    }

    /// Starts the export the form asked for: the statement runs again in full, and the
    /// rows become the text of the format while they arrive. A form that cannot start
    /// stays open and the answer says why.
    pub(crate) fn start_export(&mut self, target: ExportTarget, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.export_dialog.take() else {
            return false;
        };
        let Some(tab) = self.results.iter().find(|tab| tab.id == dialog.tab_id) else {
            return false;
        };
        let source = tab.source.clone();
        let database = self.database_target(&source, tab.database.as_deref());
        let statement = tab.statement.clone();
        let table = if dialog.known_table {
            database::single_table(&statement).unwrap_or_default()
        } else {
            TableRef::new("", dialog.table.text.trim())
        };
        if dialog.format == ExportFormat::SqlInsert && table.name.is_empty() {
            self.status = Some("Name the table of the INSERT statements.".to_owned());
            self.export_dialog = Some(dialog);
            cx.notify();
            return false;
        }
        if self.scripted.is_none() && self.session_for(&source, database.as_deref()).is_none() {
            self.status = Some("Connect the source before exporting its result.".to_owned());
            cx.notify();
            return true;
        }
        if self
            .query_ids
            .contains_key(&self.target_key(&source, database.as_deref()))
        {
            self.status = Some("A statement of this source still runs.".to_owned());
            cx.notify();
            return true;
        }
        let mut exporter = Exporter::new(dialog.format, self.dialect_of(&source), table);
        if let Some(scripted) = self.scripted.as_mut() {
            if scripted.source != source {
                return true;
            }
            if let Ok(mut queries) = scripted.queries.lock() {
                queries.push((statement.clone(), None));
            }
            let answer = scripted
                .console_replies
                .pop_front()
                .unwrap_or_else(|| scripted.rows.clone());
            exporter.start(&answer.columns);
            for row in &answer.rows {
                exporter.push(row);
            }
            self.finish_export(exporter, target, cx);
            return true;
        }
        let id = self.next();
        let params = self.remembered_params(&source, &statement);
        let Some(session) = self.session_for(&source, database.as_deref()) else {
            return true;
        };
        let sent = session
            .send(Command::Query {
                id,
                sql: statement,
                timeout: None,
                max_rows: None,
                params,
            })
            .is_ok();
        if sent {
            self.export = Some(ExportJob {
                tab_id: dialog.tab_id,
                source: source.clone(),
                database: database.clone(),
                id,
                exporter,
                target,
            });
            self.query_ids
                .insert(self.target_key(&source, database.as_deref()), id);
            cx.notify();
        }
        true
    }

    /// Writes the text of a finished export to its file or its clipboard.
    fn finish_export(&mut self, exporter: Exporter, target: ExportTarget, cx: &mut Context<Self>) {
        let rows = exporter.rows();
        let text = exporter.finish();
        match target {
            ExportTarget::Clipboard => {
                cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(text));
                self.status = Some(format!("{rows} rows copied."));
                cx.notify();
            }
            ExportTarget::File(path) => {
                let job = cx
                    .background_executor()
                    .spawn(async move { std::fs::write(&path, text) });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    this.update(cx, |this, cx| {
                        this.status = Some(match &result {
                            Ok(()) => format!("{rows} rows exported."),
                            Err(error) => format!("The export failed: {error}"),
                        });
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// The answers of an export of a database.
    fn export_event_in(
        &mut self,
        source: &SourceId,
        database: Option<&str>,
        event: &Event,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = match event {
            Event::Columns { id, .. }
            | Event::Rows { id, .. }
            | Event::Done { id, .. }
            | Event::Error { id, .. } => *id,
            _ => return false,
        };
        let target = self.target_key(source, database);
        let Some(job) = self.export.as_ref().filter(|job| job.id == id) else {
            return false;
        };
        if &job.source != source || job.database != target.1 {
            return false;
        }
        match event {
            Event::Columns { columns, .. } => {
                if let Some(job) = &mut self.export {
                    job.exporter.start(columns);
                }
                cx.notify();
            }
            Event::Rows { rows, .. } => {
                if let Some(job) = &mut self.export {
                    for row in rows {
                        job.exporter.push(row);
                    }
                }
                if let Some(session) = self.session_for(source, database) {
                    // A full batch waits for a fetch, as it does for a console result.
                    let _ = session.send(Command::Fetch { id });
                }
                cx.notify();
            }
            Event::Done {
                cancelled: true, ..
            } => {
                let rows = self.export.take().map_or(0, |job| job.exporter.rows());
                self.query_ids.remove(&target);
                self.status = Some(format!("The export was stopped after {rows} rows."));
                cx.notify();
            }
            Event::Done { .. } => {
                let Some(job) = self.export.take() else {
                    return true;
                };
                self.query_ids.remove(&target);
                self.finish_export(job.exporter, job.target, cx);
            }
            Event::Error {
                message, cancelled, ..
            } => {
                self.export = None;
                self.query_ids.remove(&target);
                self.status = Some(if *cancelled {
                    "The export was stopped.".to_owned()
                } else {
                    format!("The export failed: {message}")
                });
                cx.notify();
            }
            _ => {}
        }
        true
    }

    /// The tab an export was made for: the form and the progress name it.
    pub(crate) fn export_title(&self, tab_id: u64) -> Option<String> {
        self.results
            .iter()
            .find(|tab| tab.id == tab_id)
            .map(ConsoleResult::title)
    }

    /// Runs the statement or the selection of the open console of a source, as its
    /// toolbar Execute button does.
    fn execute_console(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let Some(path) = self.console_path(&source) else {
            return;
        };
        self.execute_file(source, path, cx);
    }

    /// Runs every statement of the open console of a source, as its toolbar Run Script
    /// button does: no Choose Statement to Execute window, with the setting about the
    /// first failure.
    fn run_console_script(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let Some(path) = self.console_path(&source) else {
            return;
        };
        let view = self.console_view(&path, cx);
        if let Some(view) = &view {
            view.update(cx, |view, cx| view.close_completion_list(cx));
        }
        let Some(text) = view
            .as_ref()
            .and_then(|view| view.read(cx).text())
            .or_else(|| std::fs::read_to_string(&path).ok())
        else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        self.record_console_history(&path, &text);
        let database = self.console_database_of(&path);
        self.run_script_in(source, database, text, cx);
    }

    /// Runs the statement under the caret or the selection of a `.sql` file: the console
    /// of a source or a script of the project, which the row above the text runs. A caret
    /// that offers more than one part of the text opens the Choose Statement to Execute
    /// window first, as Ctrl+Enter does in DataGrip.
    fn execute_file(&mut self, source: SourceId, path: PathBuf, cx: &mut Context<Self>) {
        let view = self.workspace.upgrade().and_then(|workspace| {
            workspace
                .read(cx)
                .view_of(&path)
                .and_then(|view| view.downcast::<EditorView>().ok())
        });
        self.execute_file_in(source, path, view, cx);
    }

    /// Runs the parts of a SQL file whose editor the caller holds already, so a run from
    /// the editor itself never reads the window it is being updated inside.
    fn execute_file_in(
        &mut self,
        source: SourceId,
        path: PathBuf,
        view: Option<Entity<EditorView>>,
        cx: &mut Context<Self>,
    ) {
        // A run closes the completion list of the console, which would stay over the result.
        if let Some(view) = &view {
            view.update(cx, |view, cx| view.close_completion_list(cx));
        }
        // The text the run is about to take joins the local history of the console, as
        // DataGrip keeps the text of a console before Execute.
        if let Some(text) = view
            .as_ref()
            .and_then(|view| view.read(cx).text())
            .or_else(|| std::fs::read_to_string(&path).ok())
        {
            self.record_console_history(&path, &text);
        }
        let database = self.console_database_of(&path);
        let ask = cx
            .try_global::<Settings>()
            .is_none_or(|settings| settings.sql_execute_choose);
        match sql_execution(&path, view.as_ref(), cx) {
            SqlExecution::Empty => {}
            SqlExecution::Run(text) => {
                let rows = self.effective_console_rows(cx);
                self.run_sql_in(source, database, text, rows, cx);
            }
            // A window that is gone cannot ask, and the setting can turn the question off:
            // the statement at the caret runs, else the first part the caret offers.
            SqlExecution::Choose(candidates, _) if self.window.is_none() || !ask => {
                let Some(scope) = candidates
                    .iter()
                    .find(|scope| scope.kind == ExecutionScopeKind::Statement)
                    .or_else(|| candidates.first())
                    .map(|scope| scope.sql.clone())
                else {
                    return;
                };
                let rows = self.effective_console_rows(cx);
                self.run_sql_in(source, database, scope, rows, cx);
            }
            SqlExecution::Choose(candidates, text) => {
                let panel = cx.entity();
                let choose: ChooseScope = Arc::new(move |scope, _window, cx| {
                    panel.update(cx, |panel, cx| {
                        let rows = panel.effective_console_rows(cx);
                        panel.run_sql_in(source.clone(), database.clone(), scope.sql, rows, cx);
                    });
                });
                self.show_modal_later(cx, move |_panel, workspace, window, cx| {
                    StatementChooserModal::show(candidates, text, choose, workspace, window, cx);
                });
            }
        }
    }

    /// Repaints the rows above the open SQL files: they show the mode, the schema and the
    /// statement in flight of the very state this window changes.
    fn refresh_sql_bars(&mut self, cx: &mut App) {
        self.sql_views.retain(|_, view| {
            let Some(view) = view.upgrade() else {
                return false;
            };
            view.update(cx, |_, cx| cx.notify());
            true
        });
    }

    /// The rows a console statement reads at a time.
    fn console_rows(&self, cx: &App) -> usize {
        cx.try_global::<Settings>()
            .map_or(workspace::DEFAULT_SQL_RESULT_ROWS, |settings| {
                settings.sql_result_rows
            }) as usize
    }

    /// The rows a console statement reads at a time, with the limit the dropdown of the
    /// toolbar picked: `None` asks the driver for every row, without a `LIMIT`.
    fn effective_console_rows(&self, cx: &App) -> Option<usize> {
        match self.result_limit_override {
            Some(limit) => limit,
            None => Some(self.console_rows(cx)),
        }
    }

    /// The label of the limit dropdown: the rows it reads now, or `All` without a limit.
    fn result_limit_label(&self, cx: &App) -> String {
        match self.result_limit_override {
            Some(Some(rows)) => format!("Limit: {}", group_digits(rows as u64)),
            Some(None) => "Limit: All".to_owned(),
            None => format!("Limit: {}", group_digits(self.console_rows(cx) as u64)),
        }
    }

    /// The rows the limit dropdown offers, with the one the console reads now marked.
    fn show_result_limit_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let current = self.effective_console_rows(cx);
        let mut entries: Vec<MenuEntry> = Vec::new();
        for rows in RESULT_LIMITS {
            let panel = cx.entity();
            let mut entry = MenuEntry::new(
                format!("{} rows", group_digits(rows as u64)),
                move |_, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.result_limit_override = Some(Some(rows));
                        cx.notify();
                    });
                },
            );
            if current == Some(rows) {
                entry = entry.icon("general/check");
            }
            entries.push(entry);
        }
        let all_panel = cx.entity();
        let mut all = MenuEntry::new("All rows (no limit)", move |_, cx| {
            all_panel.update(cx, |panel, cx| {
                panel.result_limit_override = Some(None);
                cx.notify();
            });
        });
        if current.is_none() {
            all = all.icon("general/check");
        }
        entries.push(all);
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// Stops the statement of the selected source: the helper calls `cancel` on it and
    /// answers the tab, while the window keeps drawing.
    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.selected.clone() else {
            return;
        };
        let database = self.console_database_for_source(&source);
        self.stop_source_in(source, database.as_deref(), cx);
    }

    /// Stops the statement of a database of `source`.
    fn stop_source_in(&mut self, source: SourceId, database: Option<&str>, cx: &mut Context<Self>) {
        let target = self.target_key(&source, database);
        let Some(id) = self.query_ids.get(&target).copied() else {
            return;
        };
        if let Some(scripted) = &self.scripted {
            if let Ok(mut commands) = scripted.commands.lock() {
                commands.push(ScriptedCommand::Cancel);
            }
            self.finish_cancelled(&source, database, id, cx);
            self.refresh_sql_bars(cx);
            return;
        }
        if let Some(session) = self.session_for(&source, database) {
            let _ = session.send(Command::Cancel { id });
        }
        self.status = Some("Stopping the statement…".to_owned());
        cx.notify();
        self.refresh_sql_bars(cx);
    }

    /// The answer of a stopped statement that has no helper, as a scripted connection.
    fn finish_cancelled(
        &mut self,
        source: &SourceId,
        database: Option<&str>,
        id: u64,
        cx: &mut Context<Self>,
    ) {
        let target = self.target_key(source, database);
        // An export has no tab of its own: what it read so far stays unwritten.
        if self.export.as_ref().is_some_and(|job| job.id == id) {
            let rows = self.export.take().map_or(0, |job| job.exporter.rows());
            self.query_ids.remove(&target);
            self.status = Some(format!("The export was stopped after {rows} rows."));
            cx.notify();
            return;
        }
        // A count has no tab of its own: the tab that asked shows its indicator again.
        if let Some(tab_id) = self.count_ids.remove(&id) {
            self.query_ids.retain(|_, active| *active != id);
            self.status = Some("The count was stopped.".to_owned());
            self.mark_counting(tab_id, false, cx);
            self.run_next(cx);
            return;
        }
        let Some(index) = self.tab_of(id) else {
            return;
        };
        let tab = &mut self.results[index];
        tab.elapsed = Some(tab.started.elapsed());
        tab.cancelled = true;
        tab.error = Some("The statement was cancelled.".to_owned());
        tab.result = None;
        self.tabs_by_query.remove(&id);
        if self.query_ids.get(&target) == Some(&id) {
            self.query_ids.remove(&target);
        }
        self.errors
            .insert(source.clone(), "The statement was cancelled.".to_owned());
        cx.notify();
        self.run_next(cx);
    }

    /// Runs the statement of a result tab again with a larger limit: the tab then shows
    /// more of it in place.
    fn load_more(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.results.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let source = tab.source.clone();
        let database = tab.database.clone();
        let statement = tab.statement.clone();
        let shown = tab.result.as_ref().map_or(0, |result| result.rows.len());
        // Load More adds a page of the limit dropdown; `All` reads the whole answer again.
        let limit = self
            .effective_console_rows(cx)
            .map(|step| shown.max(step) + step);
        if self.scripted.is_some() {
            // The scripted answer never grows; the tab still shows how many rows it read.
            return;
        }
        let params = self.remembered_params(&source, &statement);
        let id = self.next();
        if let Some(index) = self.results.iter().position(|tab| tab.id == tab_id) {
            let tab = &mut self.results[index];
            tab.limit = limit;
            tab.elapsed = None;
            tab.error = None;
            tab.total = None;
            tab.truncated = false;
            tab.bytes = 0;
            tab.started = Instant::now();
            let result = tab.result.take().unwrap_or_default();
            tab.result = Some(ResultSet {
                columns: result.columns,
                rows: Vec::new(),
                update_count: None,
                truncated: false,
            });
        }
        let sent = self
            .session_for(&source, database.as_deref())
            .is_some_and(|session| {
                session
                    .send(Command::Query {
                        id,
                        sql: statement,
                        timeout: None,
                        max_rows: limit,
                        params,
                    })
                    .is_ok()
            });
        if sent {
            self.tabs_by_query.insert(id, tab_id);
            self.query_ids
                .insert(self.target_key(&source, database.as_deref()), id);
            self.active_result = Some(tab_id);
            self.selected_cell = None;
            self.hidden_result_columns.clear();
            cx.notify();
        }
    }

    /// How many tabs of the console hold a result to compare.
    fn results_with_rows(&self) -> usize {
        self.results
            .iter()
            .filter(|tab| tab.result.is_some())
            .count()
    }

    /// Opens the compare of the active result and the second one in the list, as Compare
    /// Results… of the console toolbar does.
    fn compare_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs: Vec<(u64, String, ResultSet)> = self
            .results
            .iter()
            .filter_map(|tab| {
                let result = tab.result.as_ref()?;
                Some((tab.id, tab.title(), result.clone()))
            })
            .collect();
        if tabs.len() < 2 {
            return;
        }
        let left = self
            .active_result
            .and_then(|active| tabs.iter().position(|(id, _, _)| *id == active))
            .unwrap_or(0);
        let right = (0..tabs.len()).find(|index| *index != left).unwrap_or(1);
        let snapshots: Vec<(String, ResultSet)> = tabs
            .into_iter()
            .map(|(_, title, result)| (title, result))
            .collect();
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            ResultDiffModal::show(snapshots, left, right, workspace, window, cx)
        });
    }

    /// Copies the whole result of a tab in the format the cell menu asks for. The table of an
    /// `INSERT` is the one the statement names, or a placeholder.
    fn copy_result_as(&mut self, tab_id: u64, format: ExportFormat, cx: &mut Context<Self>) {
        let Some(tab) = self.results.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let Some(result) = tab.result.as_ref() else {
            return;
        };
        let dialect = self.dialect_of(&tab.source);
        let table =
            database::single_table(&tab.statement).unwrap_or_else(|| TableRef::new("", "result"));
        let text =
            database::format_selection(format, dialect, table, &result.columns, &result.rows);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status = Some(format!("The result is copied as {}.", format.title()));
        cx.notify();
    }

    /// Opens the tab of a table or a view: its rows, edited in place.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn open_data(
        &mut self,
        source: SourceId,
        table: Table,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_data_in(source, None, table, window, cx);
    }

    /// The tables of the schema of a source that hold a foreign key to a column of a table,
    /// as `Find Referencing Rows` lists them.
    pub(crate) fn referencing_tables_for(
        &self,
        source: &SourceId,
        database: Option<&str>,
        table: &str,
        column: &str,
    ) -> Vec<database::ReferencingTable> {
        let from_database = database.and_then(|database| {
            self.database_tables
                .get(&(source.clone(), database.to_owned()))
        });
        let tables: Vec<Table> = from_database
            .into_iter()
            .chain(self.tables.get(source))
            .flatten()
            .cloned()
            .collect();
        database::referencing_tables(&tables, table, column)
    }

    /// Opens the Referencing Rows window for a cell that points at several tables, or the
    /// only table that references it.
    pub(crate) fn show_referencing_rows(
        &mut self,
        source: SourceId,
        database: Option<String>,
        candidates: Vec<database::ReferencingTable>,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        let dialect = self.dialect_of(&source);
        let conditions: Vec<String> = candidates
            .iter()
            .map(|candidate| where_condition(dialect, &candidate.column, &value))
            .collect();
        let choices = candidates.clone();
        let panel = cx.entity().downgrade();
        let on_pick: OnReferencingPick = Arc::new(move |index, window, cx| {
            let Some(candidate) = choices.get(index).cloned() else {
                return;
            };
            let Some(condition) = conditions.get(index).cloned() else {
                return;
            };
            let _ = panel.update(cx, |panel, cx| {
                panel.open_data_where(
                    source.clone(),
                    database.clone(),
                    candidate.schema,
                    candidate.table,
                    condition,
                    window,
                    cx,
                )
            });
        });
        self.show_modal_later(cx, move |_panel, workspace, window, cx| {
            ReferencingRowsModal::show(candidates, on_pick, workspace, window, cx)
        });
    }

    /// Opens the tab of a table of a database of the source; `None` is the database of the
    /// address.
    pub(crate) fn open_data_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_data_tab(source, database, table, None, window, cx);
    }

    /// Opens the tab of the table a cell of another table points at, with the condition of
    /// the foreign key in its filter field, as DataGrip does on `Go to Referenced Row`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_data_where(
        &mut self,
        source: SourceId,
        database: Option<String>,
        schema: String,
        name: String,
        condition: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let table = self
            .table_named(&source, database.as_deref(), &schema, &name)
            .unwrap_or_else(|| Table {
                schema,
                name,
                ..Table::default()
            });
        self.open_data_tab(source, database, table, Some(condition), window, cx);
    }

    /// Opens the tab of a table, with a condition in its filter field when a link to a row
    /// opened it.
    fn open_data_tab(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        filter: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let database = self.database_target(&source, database.as_deref());
        let Some(kind) = self
            .sources
            .iter()
            .find(|known| known.id == source)
            .map(|known| known.kind)
        else {
            self.errors
                .insert(source, "The source of the table is gone.".into());
            cx.notify();
            return;
        };
        let rows = cx
            .try_global::<Settings>()
            .map_or(workspace::DEFAULT_DATABASE_PAGE_ROWS, |settings| {
                settings.database_page_rows
            }) as usize;
        let file = data_path_in(
            workspace.read(cx).root(),
            &source,
            database.as_deref(),
            &table,
        );
        let existing = workspace
            .read(cx)
            .view_of(&file)
            .and_then(|view| view.downcast::<DatabaseDataView>().ok());
        let mut guard = None;
        let view = match existing {
            Some(view) => {
                if let Some(condition) = filter {
                    view.update(cx, |view, cx| view.apply_filter(condition, cx));
                }
                view
            }
            None => {
                let panel = cx.entity().downgrade();
                let weak = self.workspace.clone();
                let handle = window.window_handle().downcast::<Workspace>();
                let tab_database = database.clone();
                let tab_filter = filter;
                let view = cx.new(|cx| {
                    DatabaseDataView::create(
                        weak,
                        panel,
                        handle,
                        file.clone(),
                        source.clone(),
                        table.clone(),
                        Dialect::of(kind),
                        rows,
                        cx,
                    )
                    .with_database(tab_database)
                    .with_filter(tab_filter)
                });
                guard = Some(view.downgrade());
                let started = view.clone();
                cx.defer(move |cx| {
                    started.update(cx, |view, cx| view.start(cx));
                });
                view
            }
        };
        let title = table.name.clone();
        let focus = view.read(cx).focus();
        // The status path names the source, the database, the schema and the table, as
        // IntelliJ IDEA does.
        let source_name = self
            .sources
            .iter()
            .find(|known| known.id == source)
            .map_or_else(|| source.as_str().to_owned(), |known| known.name.clone());
        let labels: Vec<String> = [
            source_name,
            database.unwrap_or_default(),
            table.schema.clone(),
            table.name.clone(),
        ]
        .into_iter()
        .filter(|label| !label.is_empty())
        .collect();
        workspace.update(cx, |workspace, cx| {
            workspace.open_view_tab(
                file.clone(),
                title,
                "toolwindows/database",
                view.into(),
                focus,
                window,
                cx,
            );
            workspace.set_tab_path_labels(&file, labels);
            // The tab is in place now, so the guard finds it: a close with unsaved edits
            // asks the view instead of dropping them.
            if let Some(weak_view) = guard {
                workspace.set_tab_can_close(
                    &file,
                    std::rc::Rc::new(move |cx| {
                        weak_view
                            .update(cx, |view, cx| view.ask_to_close(cx))
                            .unwrap_or(true)
                    }),
                );
            }
        });
    }

    /// The tables and views of every loaded database of every source, with their schemas and
    /// columns, as the Go to Database Object window lists them. The tree is not filtered
    /// here: an object of a folded branch is found too.
    pub(crate) fn object_entries(&self) -> Vec<ObjectEntry> {
        let mut entries = Vec::new();
        for (source, database, tables) in database_tree::table_groups(&self.tree_input()) {
            let name = self.source_title(&source);
            entries.extend(database::collect_object_entries(
                &source,
                &name,
                database.as_deref(),
                &tables,
            ));
        }
        entries
    }

    /// Opens the Go to Database Object window over the objects the tree loaded.
    fn go_to_object(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.object_entries();
        if entries.is_empty() {
            self.status = Some("The tree has no objects yet: connect a source first.".to_owned());
            cx.notify();
            return;
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let panel = cx.entity();
        let on_open: OpenObject = Arc::new(move |entry, reveal, window, cx| {
            panel.update(cx, |panel, cx| {
                if reveal {
                    panel.reveal_object(&entry, cx);
                } else {
                    panel.open_object(&entry, window, cx);
                }
            });
        });
        workspace.update(cx, |workspace, cx| {
            GoToObjectModal::show(entries, on_open, workspace, window, cx);
        });
    }

    /// Opens the data of the table or the view an object entry names, in the database it
    /// hovers under. A database or a schema of its own has no rows to show.
    fn open_object(&mut self, entry: &ObjectEntry, window: &mut Window, cx: &mut Context<Self>) {
        if entry.table.is_empty() {
            self.status = Some(format!("{} has no rows to open.", entry.name));
            cx.notify();
            return;
        }
        let Some(table) = self.table_named(
            &entry.source_id,
            entry.database.as_deref(),
            &entry.schema,
            &entry.table,
        ) else {
            self.status = Some(format!("{} is not loaded in the tree.", entry.table));
            cx.notify();
            return;
        };
        self.open_data_in(
            entry.source_id.clone(),
            entry.database.clone(),
            table,
            window,
            cx,
        );
    }

    /// Opens the object chosen in Search Everywhere: a table, view or column opens the data
    /// of its table, and a database or schema unfolds and selects its row in the tree.
    pub(crate) fn open_search_object(
        &mut self,
        entry: &ObjectEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if entry.table.is_empty() {
            self.reveal_object(entry, cx);
        } else {
            self.open_object(entry, window, cx);
        }
    }

    /// Opens the table or view named at the caret of a SQL file, or the documentation of the
    /// column it names. The names of the loaded tables of the source are searched without
    /// regard to case: `schema.table` first, then `table.column` and a plain column name.
    /// A name that matches nothing is reported as a warning.
    pub(crate) fn open_object_at_caret(
        &mut self,
        source: SourceId,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (text, offset) = match self.console_view(path, cx) {
            Some(view) => {
                let (line, column) = view.read(cx).caret();
                let Some(text) = view.read(cx).text() else {
                    self.warn_go_to_object("The file is not read.", cx);
                    return;
                };
                let offset = database::byte_offset_at(&text, line, column);
                (text, offset)
            }
            None => match std::fs::read_to_string(path) {
                Ok(text) => (text, 0),
                Err(_) => {
                    self.warn_go_to_object("The SQL file is not open.", cx);
                    return;
                }
            },
        };
        let Some(identifier) = database::identifier_at(&text, offset) else {
            self.warn_go_to_object("Place the caret on a table, view or column name.", cx);
            return;
        };
        let current_database = self.console_database_of(path);
        let target_database = self.database_target(&source, current_database.as_deref());
        let current_schema = self.default_schema_in(&source, current_database.as_deref());
        let mut scopes: Vec<(Option<String>, Vec<Table>)> = Vec::new();
        let mut seen: Vec<Option<String>> = Vec::new();
        if let Some(database) = &target_database {
            scopes.push((
                Some(database.clone()),
                self.database_tables
                    .get(&(source.clone(), database.clone()))
                    .cloned()
                    .unwrap_or_default(),
            ));
            seen.push(Some(database.clone()));
        } else {
            scopes.push((None, self.tables.get(&source).cloned().unwrap_or_default()));
            seen.push(None);
        }
        for (group_source, database, tables) in database_tree::table_groups(&self.tree_input()) {
            if group_source != source {
                continue;
            }
            let normalized = self.database_target(&source, database.as_deref());
            if seen.contains(&normalized) {
                continue;
            }
            seen.push(normalized.clone());
            scopes.push((normalized, tables));
        }
        for (_, tables) in &mut scopes {
            tables.sort_by_cached_key(|table| {
                (
                    current_schema
                        .as_ref()
                        .is_some_and(|schema| !table.schema.eq_ignore_ascii_case(schema)),
                    database::is_system_schema(&table.schema),
                    table.schema.to_ascii_lowercase(),
                    table.schema.clone(),
                    table.kind == TableKind::View,
                    table.name.to_ascii_lowercase(),
                    table.name.clone(),
                )
            });
        }
        enum Target {
            Table(Option<String>, Table),
            Column(Option<String>, Table, usize),
            Missing,
        }
        let find_table = |schema: Option<&str>, name: &str| -> Option<(Option<String>, Table)> {
            for (database, tables) in &scopes {
                for table in tables {
                    let schema_matches =
                        schema.is_none_or(|schema| table.schema.eq_ignore_ascii_case(schema));
                    if schema_matches && table.name.eq_ignore_ascii_case(name) {
                        return Some((database.clone(), table.clone()));
                    }
                }
            }
            None
        };
        let find_column = |schema: Option<&str>,
                           table: Option<&str>,
                           column: &str|
         -> Option<(Option<String>, Table, usize)> {
            for (database, tables) in &scopes {
                for candidate in tables {
                    if schema.is_some_and(|schema| !candidate.schema.eq_ignore_ascii_case(schema)) {
                        continue;
                    }
                    if table.is_some_and(|table| !candidate.name.eq_ignore_ascii_case(table)) {
                        continue;
                    }
                    if let Some(index) = candidate
                        .columns
                        .iter()
                        .position(|known| known.name.eq_ignore_ascii_case(column))
                    {
                        return Some((database.clone(), candidate.clone(), index));
                    }
                }
            }
            None
        };
        let parts: Vec<&str> = identifier.split('.').collect();
        let target = match parts.as_slice() {
            [name] => {
                if let Some((database, table)) = find_table(None, name) {
                    Target::Table(database, table)
                } else if let Some((database, table, column_index)) = find_column(None, None, name)
                {
                    Target::Column(database, table, column_index)
                } else {
                    Target::Missing
                }
            }
            [first, second] => {
                if let Some((database, table)) = find_table(Some(first), second) {
                    Target::Table(database, table)
                } else if let Some((database, table, column_index)) =
                    find_column(None, Some(first), second)
                {
                    Target::Column(database, table, column_index)
                } else {
                    Target::Missing
                }
            }
            _ => {
                let len = parts.len();
                let mut found = if let Some((database, table, column_index)) =
                    find_column(Some(parts[len - 3]), Some(parts[len - 2]), parts[len - 1])
                {
                    Target::Column(database, table, column_index)
                } else if let Some((database, table)) =
                    find_table(Some(parts[len - 2]), parts[len - 1])
                {
                    Target::Table(database, table)
                } else {
                    Target::Missing
                };
                if matches!(found, Target::Missing)
                    && let Some((database, table)) = find_table(None, parts[len - 1])
                {
                    found = Target::Table(database, table);
                }
                found
            }
        };
        match target {
            Target::Table(database, table) => {
                self.open_data_in(source, database, table, window, cx);
            }
            Target::Column(database, table, column_index) => {
                let source_name = self.source_title(&source);
                let dialect = self.dialect_of(&source);
                self.show_quick_doc(
                    QuickDocTarget::Column {
                        source_name,
                        database,
                        table,
                        column_index,
                        dialect,
                    },
                    window,
                    cx,
                );
            }
            Target::Missing => self.warn_go_to_object(
                &format!("No loaded table, view or column matches \"{identifier}\"."),
                cx,
            ),
        }
    }

    /// Reports why Go to Object opened nothing, in the balloon of the workspace.
    fn warn_go_to_object(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let text = text.to_owned();
        workspace.update(cx, |workspace, cx| {
            workspace.notify_warning("Go to Object", text, cx);
        });
    }

    /// Opens the branches of the tree that hold an object entry and puts the cursor on it,
    /// so Reveal in Tree shows the row.
    fn reveal_object(&mut self, entry: &ObjectEntry, cx: &mut Context<Self>) {
        let source = entry.source_id.clone();
        self.unfolded.insert(Fold::Source(source.clone()));
        if let Some(database) = entry.database.as_ref().filter(|name| !name.is_empty()) {
            self.unfolded.insert(Fold::Database {
                source: source.clone(),
                database: database.clone(),
            });
        }
        if !entry.schema.is_empty() {
            self.unfolded.insert(Fold::Schema {
                source: source.clone(),
                schema: entry.schema.clone(),
            });
        }
        if !entry.table.is_empty() {
            let group = if entry.kind == ObjectKind::View {
                "views"
            } else {
                "tables"
            };
            self.unfolded.insert(Fold::Group {
                source: source.clone(),
                schema: entry.schema.clone(),
                group,
            });
            self.expanded
                .insert((source.clone(), entry.schema.clone(), entry.table.clone()));
            if entry.kind == ObjectKind::Column {
                self.unfolded.insert(Fold::Part {
                    source: source.clone(),
                    schema: entry.schema.clone(),
                    table: entry.table.clone(),
                    part: "columns",
                });
            }
        }
        let rows = database_tree::entries(&self.tree_input());
        let paths = database_tree::paths(&rows);
        let found = rows.iter().enumerate().find_map(|(index, row)| {
            let matches = match (&row.action, entry.kind) {
                (
                    database_tree::Action::Table {
                        source: known,
                        database,
                        table,
                    },
                    ObjectKind::Table | ObjectKind::View | ObjectKind::Column,
                ) => {
                    known == &entry.source_id
                        && table.name == entry.table
                        && database.as_deref() == entry.database.as_deref()
                }
                (
                    database_tree::Action::Database {
                        source: known,
                        database,
                    },
                    ObjectKind::Database,
                ) => known == &entry.source_id && database == &entry.name,
                (
                    database_tree::Action::Fold(Fold::Schema {
                        source: known,
                        schema,
                    }),
                    ObjectKind::Schema,
                ) => known == &entry.source_id && schema == &entry.name,
                _ => false,
            };
            matches.then(|| paths[index].clone())
        });
        self.selected_cell = None;
        match found {
            Some(path) => {
                self.tree_cursor = Some(path);
                // The cursor moved to a row that may be out of sight: the tree scrolls to it
                // on the next frame.
                self.tree_reveal = true;
            }
            None => {
                self.status = Some(format!("{} is not in the tree yet.", entry.name));
            }
        }
        cx.notify();
    }

    /// The table the tree holds for a schema of a database of a source.
    fn table_named(
        &self,
        source: &SourceId,
        database: Option<&str>,
        schema: &str,
        name: &str,
    ) -> Option<Table> {
        let from_database = database.and_then(|database| {
            self.database_tables
                .get(&(source.clone(), database.to_owned()))
        });
        from_database
            .into_iter()
            .chain(self.tables.get(source))
            .flatten()
            .find(|table| table.name == name && table.schema == schema)
            .cloned()
    }

    /// The menu of a source in the tree: its console, its databases and schemas, its copy,
    /// or its removal with its password.
    fn source_menu(&mut self, source: Source, position: Point<Pixels>, cx: &mut Context<Self>) {
        let panel = cx.entity();
        let new_database = panel.clone();
        let new_database_source = source.id.clone();
        let new_schema = panel.clone();
        let new_schema_source = source.id.clone();
        let rename_database = panel.clone();
        let rename_database_source = source.id.clone();
        let drop_database = panel.clone();
        let drop_database_source = source.id.clone();
        let properties = panel.clone();
        let properties_source = source.id.clone();
        let datagrip = panel.clone();
        let datagrip_source = source.id.clone();
        let datagrip_sources = panel.clone();
        let duplicate = panel.clone();
        let duplicate_source = source.id.clone();
        let connect = panel.clone();
        let connect_source = source.id.clone();
        let disconnect = panel.clone();
        let disconnect_source = source.id.clone();
        let refresh = panel.clone();
        let refresh_source = source.id.clone();
        let copy_name = source.name.clone();
        let copy_url = source.url.clone();
        let connected = self.sessions.contains_key(&source.id);
        let import_export = self.workspace.clone();
        let dump_workspace = import_export.clone();
        let restore_workspace = import_export;
        let dump_source = source.id.clone();
        let restore_source = source.id.clone();
        let remove = panel;
        let remove_source = source.id.clone();
        // Properties keeps the second row of the menu, as the tests and the users know it;
        // the consoles of the source follow it.
        let mut console_entries = self.console_menu_entries(&source.id, None, cx);
        let mut entries = Vec::new();
        if !console_entries.is_empty() {
            entries.push(console_entries.remove(0));
        }
        entries.extend([
            MenuEntry::new("Properties", move |_, cx| {
                properties.update(cx, |panel, cx| {
                    panel.open_data_sources(Opening::Edit(properties_source.clone()), cx)
                });
            }),
            MenuEntry::new("Import DataGrip Consoles…", move |window, cx| {
                datagrip.update(cx, |panel, cx| {
                    panel.selected = Some(datagrip_source.clone());
                    panel.show_datagrip_import(window, cx);
                });
            }),
            MenuEntry::new("Import DataGrip Data Sources…", move |window, cx| {
                datagrip_sources.update(cx, |panel, cx| {
                    panel.show_datagrip_sources(window, cx);
                });
            }),
            MenuEntry::separator(),
        ]);
        entries.extend(console_entries);
        entries.push(MenuEntry::separator());
        if connected {
            entries.push(MenuEntry::new("Disconnect", move |_, cx| {
                disconnect.update(cx, |panel, cx| {
                    panel.disconnect_source(disconnect_source.clone(), cx)
                });
            }));
        } else {
            entries.push(MenuEntry::new("Connect", move |_, cx| {
                connect.update(cx, |panel, cx| {
                    panel.connect_then(connect_source.clone(), AfterConnect::Schema, cx)
                });
            }));
        }
        entries.extend([
            MenuEntry::new("Refresh Schema", move |_, cx| {
                refresh.update(cx, |panel, cx| {
                    panel.refresh_source_schema(Some(refresh_source.clone()), cx)
                });
            }),
            MenuEntry::new("Copy Name", move |_, cx| {
                cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(copy_name.clone()));
            }),
            MenuEntry::new("Copy URL", move |_, cx| {
                cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(copy_url.clone()));
            }),
            MenuEntry::separator(),
        ]);
        entries.extend([
            MenuEntry::new("Remove", move |_, cx| {
                remove.update(cx, |panel, cx| {
                    panel.remove_source_asked(remove_source.clone(), cx)
                });
            }),
            MenuEntry::separator(),
            MenuEntry::submenu(
                "New",
                vec![
                    MenuEntry::new("Database…", move |_, cx| {
                        new_database.update(cx, |panel, cx| {
                            panel.open_manage(
                                new_database_source.clone(),
                                ManageKind::CreateDatabase,
                                String::new(),
                                None,
                                cx,
                            )
                        });
                    }),
                    MenuEntry::new("Schema…", move |_, cx| {
                        new_schema.update(cx, |panel, cx| {
                            panel.open_manage(
                                new_schema_source.clone(),
                                ManageKind::CreateSchema,
                                String::new(),
                                None,
                                cx,
                            )
                        });
                    }),
                ],
            ),
            MenuEntry::submenu(
                "Manage Database",
                vec![
                    MenuEntry::new("Rename Database…", move |_, cx| {
                        rename_database.update(cx, |panel, cx| {
                            let database = panel.database_of(&rename_database_source);
                            panel.open_manage(
                                rename_database_source.clone(),
                                ManageKind::RenameDatabase,
                                database,
                                None,
                                cx,
                            )
                        });
                    }),
                    MenuEntry::new("Drop Database…", move |_, cx| {
                        drop_database.update(cx, |panel, cx| {
                            let database = panel.database_of(&drop_database_source);
                            panel.open_manage(
                                drop_database_source.clone(),
                                ManageKind::DropDatabase,
                                database,
                                None,
                                cx,
                            )
                        });
                    }),
                ],
            ),
            MenuEntry::submenu(
                "Import/Export",
                vec![
                    MenuEntry::new("Dump / Backup Database…", move |window, cx| {
                        if let Some(workspace) = dump_workspace.upgrade() {
                            workspace.update(cx, |workspace, cx| {
                                crate::database_backup::show_dump_for(
                                    workspace,
                                    Some(dump_source.clone()),
                                    window,
                                    cx,
                                );
                            });
                        }
                    }),
                    MenuEntry::new("Restore Database from Backup…", move |window, cx| {
                        if let Some(workspace) = restore_workspace.upgrade() {
                            workspace.update(cx, |workspace, cx| {
                                crate::database_backup::show_restore_for(
                                    workspace,
                                    Some(restore_source.clone()),
                                    window,
                                    cx,
                                );
                            });
                        }
                    }),
                ],
            ),
            MenuEntry::new("Duplicate Data Source", move |_, cx| {
                duplicate.update(cx, |panel, cx| {
                    panel.duplicate_source(duplicate_source.clone(), cx)
                });
            }),
        ]);
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// The menu of a table or a view in the tree: its data, the console of its source, its
    /// SQL scripts and the actions that change or remove it.
    fn table_menu(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity();
        let data = panel.clone();
        let source_of_data = source.clone();
        let database_of_data = database.clone();
        let table_of_data = table.clone();
        let scripts = sql_scripts_menu(
            panel.clone(),
            source.clone(),
            database.clone(),
            table.clone(),
        );
        let mut entries = vec![
            MenuEntry::new("Open Data", move |window, cx| {
                data.update(cx, |panel, cx| {
                    panel.open_data_in(
                        source_of_data.clone(),
                        database_of_data.clone(),
                        table_of_data.clone(),
                        window,
                        cx,
                    )
                });
            })
            .shortcut("Enter"),
        ];
        entries.extend(self.console_menu_entries(&source, database.clone(), cx));
        entries.push(scripts);
        entries.push(MenuEntry::separator());
        let quick_workspace = self.workspace.upgrade();
        let quick_target = QuickDocTarget::Table {
            source_name: self
                .sources
                .iter()
                .find(|known| known.id == source)
                .map_or_else(|| source.as_str().to_owned(), |known| known.name.clone()),
            database: database.clone(),
            table: table.clone(),
            dialect: self.dialect_of(&source),
        };
        if table.kind == TableKind::View {
            entries.push(rename_table_entry(
                panel.clone(),
                source.clone(),
                database.clone(),
                table.clone(),
            ));
            let drop = panel.clone();
            let drop_source = source.clone();
            let drop_database = database.clone();
            let drop_table = table.clone();
            entries.push(MenuEntry::new("Drop View…", move |_, cx| {
                drop.update(cx, |panel, cx| {
                    panel.ask_table_action(
                        drop_source.clone(),
                        drop_database.clone(),
                        drop_table.clone(),
                        TableAction::Drop,
                        cx,
                    )
                });
            }));
        } else {
            entries.push(rename_table_entry(
                panel.clone(),
                source.clone(),
                database.clone(),
                table.clone(),
            ));
            let truncate = panel.clone();
            let truncate_source = source.clone();
            let truncate_database = database.clone();
            let truncate_table = table.clone();
            entries.push(MenuEntry::new("Truncate Table…", move |_, cx| {
                truncate.update(cx, |panel, cx| {
                    panel.ask_table_action(
                        truncate_source.clone(),
                        truncate_database.clone(),
                        truncate_table.clone(),
                        TableAction::Truncate,
                        cx,
                    )
                });
            }));
            // The dialog of the structure of the table. It is the last row, so the rows the
            // menu already had keep their places.
            let modify = self.workspace.upgrade();
            let modify_source = source.clone();
            let modify_table = table.clone();
            let modify_dialect = self.dialect_of(&source);
            let drop = panel.clone();
            let drop_source = source.clone();
            let drop_database = database.clone();
            let drop_table = table.clone();
            entries.push(MenuEntry::new("Drop Table…", move |_, cx| {
                drop.update(cx, |panel, cx| {
                    panel.ask_table_action(
                        drop_source.clone(),
                        drop_database.clone(),
                        drop_table.clone(),
                        TableAction::Drop,
                        cx,
                    )
                });
            }));
            entries.push(MenuEntry::new("Modify Table…", move |window, cx| {
                if let Some(workspace) = modify.clone() {
                    workspace.update(cx, |workspace, cx| {
                        ModifyTableDialog::show(
                            modify_source.clone(),
                            modify_table.clone(),
                            modify_dialect,
                            workspace,
                            window,
                            cx,
                        )
                    });
                }
            }));
            let new_index = panel.clone();
            let index_source = source.clone();
            let index_table = table.clone();
            let index_dialect = self.dialect_of(&source);
            entries.push(MenuEntry::new("New Index…", move |_window, cx| {
                new_index.update(cx, |panel, cx| {
                    let source = index_source.clone();
                    let table = index_table.clone();
                    panel.show_modal_later(cx, move |_panel, workspace, window, cx| {
                        CreateIndexModal::show(
                            source,
                            table.clone(),
                            index_dialect,
                            workspace,
                            window,
                            cx,
                        );
                    });
                });
            }));
            let new_trigger = panel.clone();
            let trigger_source = source.clone();
            let trigger_table = table.clone();
            let trigger_dialect = self.dialect_of(&source);
            entries.push(
                MenuEntry::new("New Trigger…", move |_window, cx| {
                    new_trigger.update(cx, |panel, cx| {
                        let source = trigger_source.clone();
                        let table = trigger_table.clone();
                        panel.show_modal_later(cx, move |_panel, workspace, window, cx| {
                            CreateTriggerModal::show(
                                source,
                                table.clone(),
                                trigger_dialect,
                                workspace,
                                window,
                                cx,
                            );
                        });
                    });
                })
                .icon("general/add"),
            );
        }
        entries.push(
            MenuEntry::new("Quick Documentation", move |window, cx| {
                if let Some(workspace) = quick_workspace.clone() {
                    workspace.update(cx, |workspace, cx| {
                        QuickDocModal::show(quick_target.clone(), workspace, window, cx)
                    });
                }
            })
            .shortcut("Ctrl+Q"),
        );
        // The rows below are new, so the ones the menu already had keep their places.
        entries.push(MenuEntry::separator());
        let table_diagram = cx.entity();
        let table_diagram_source = source.clone();
        let table_diagram_database = database.clone();
        let table_diagram_table = table.clone();
        let schema_diagram = cx.entity();
        let schema_diagram_source = source.clone();
        let schema_diagram_database = database.clone();
        let schema_diagram_schema = table.schema.clone();
        entries.push(MenuEntry::submenu(
            "Diagrams",
            vec![
                MenuEntry::new("Show Table Diagram (Related)", move |window, cx| {
                    table_diagram.update(cx, |panel, cx| {
                        panel.show_table_diagram(
                            table_diagram_source.clone(),
                            table_diagram_database.clone(),
                            table_diagram_table.clone(),
                            true,
                            window,
                            cx,
                        )
                    });
                }),
                MenuEntry::new("Show Schema Diagram (All Tables)", move |window, cx| {
                    schema_diagram.update(cx, |panel, cx| {
                        panel.show_schema_diagram(
                            schema_diagram_source.clone(),
                            schema_diagram_database.clone(),
                            Some(schema_diagram_schema.clone()),
                            window,
                            cx,
                        )
                    });
                }),
            ],
        ));
        if table.kind != TableKind::View {
            let import = cx.entity();
            let import_source = source.clone();
            let import_database = database.clone();
            let import_table = table.clone();
            entries.push(MenuEntry::new(
                "Import Data from File…",
                move |window, cx| {
                    import.update(cx, |panel, cx| {
                        panel.open_import(
                            import_source.clone(),
                            import_database.clone(),
                            import_table.clone(),
                            window,
                            cx,
                        )
                    });
                },
            ));
        }
        let compare = cx.entity();
        let compare_source = source.clone();
        let compare_database = database.clone();
        entries.push(MenuEntry::new("Compare Structure…", move |window, cx| {
            compare.update(cx, |panel, cx| {
                panel.open_compare(compare_source.clone(), compare_database.clone(), window, cx)
            });
        }));
        // The generator writes rows into the table it was opened on: `Generate & Insert`
        // sends the batches to the database of the table, and `Open in Console` puts them
        // in the console of its source.
        let generate_workspace = self.workspace.upgrade();
        let generate_source = source.clone();
        let generate_database = database.clone();
        let generate_table = table.clone();
        let generate_dialect = self.dialect_of(&source);
        let generate_name = self.source_title(&source);
        let generate_panel = cx.entity();
        if !matches!(table.kind, TableKind::View) {
            entries.push(MenuEntry::new(
                "Generate Test Data…",
                move |window, cx| {
                    let Some(workspace) = generate_workspace.clone() else {
                        return;
                    };
                    let (panel, source, database) = (
                        generate_panel.clone(),
                        generate_source.clone(),
                        generate_database.clone(),
                    );
                    let on_run: GeneratorAction =
                        Arc::new(move |statements, to_console, window, cx| {
                            let text = statements.join("\n");
                            panel.update(cx, |panel, cx| {
                                if to_console {
                                    panel.insert_statements_in_console(
                                        source.clone(),
                                        database.clone(),
                                        &text,
                                        window,
                                        cx,
                                    );
                                } else {
                                    panel.run_sql_in(
                                        source.clone(),
                                        database.clone(),
                                        text.clone(),
                                        None,
                                        cx,
                                    );
                                }
                            });
                        });
                    workspace.update(cx, |workspace, cx| {
                        DataGeneratorDialog::show(
                            generate_name.clone(),
                            generate_database.clone(),
                            generate_table.clone(),
                            generate_dialect,
                            on_run,
                            workspace,
                            window,
                            cx,
                        );
                    });
                },
            ));
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// Opens the ER diagram of a table with its neighbours, or of a schema or a database.
    #[allow(clippy::too_many_arguments)]
    fn show_diagram(
        &mut self,
        source: SourceId,
        database: Option<String>,
        schema: Option<String>,
        focus: Option<Table>,
        neighbors_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let database = self.database_target(&source, database.as_deref());
        let mut tables = self.diagram_tables(&source, database.as_deref(), schema.as_deref());
        if let Some(table) = &focus
            && !tables
                .iter()
                .any(|known| known.schema == table.schema && known.name == table.name)
        {
            tables.push(table.clone());
        }
        if tables.is_empty() {
            return;
        }
        let title = self.diagram_title(
            &source,
            database.as_deref(),
            schema.as_deref(),
            focus.as_ref(),
        );
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        DatabaseDiagramView::open_for_workspace(
            &workspace,
            title,
            tables,
            focus,
            neighbors_only,
            window,
            cx,
        );
    }

    /// The tables the diagram of a database or one of its schemas is built from.
    fn diagram_tables(
        &self,
        source: &SourceId,
        database: Option<&str>,
        schema: Option<&str>,
    ) -> Vec<Table> {
        let mut tables = match database {
            Some(database) => self
                .database_tables
                .get(&(source.clone(), database.to_owned()))
                .cloned()
                .unwrap_or_default(),
            None => self.tables.get(source).cloned().unwrap_or_default(),
        };
        if let Some(schema) = schema {
            tables.retain(|table| table.schema.eq_ignore_ascii_case(schema));
        }
        tables
    }

    /// The title of a diagram: the table it is about, or the source, database and schema.
    fn diagram_title(
        &self,
        source: &SourceId,
        database: Option<&str>,
        schema: Option<&str>,
        focus: Option<&Table>,
    ) -> String {
        if let Some(table) = focus {
            return if table.schema.is_empty() {
                table.name.clone()
            } else {
                format!("{}.{}", table.schema, table.name)
            };
        }
        let mut title = self.source_title(source);
        if let Some(database) = database {
            title.push_str(" / ");
            title.push_str(database);
        }
        if let Some(schema) = schema {
            title.push_str(" / ");
            title.push_str(schema);
        }
        title
    }

    /// Opens the diagram of one table with the tables it references and the ones that
    /// reference it.
    fn show_table_diagram(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        related: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = related.then_some(table);
        self.show_diagram(source, database, None, focus, related, window, cx);
    }

    /// Opens the diagram of every table of a schema, or of a database when no schema is
    /// named.
    fn show_schema_diagram(
        &mut self,
        source: SourceId,
        database: Option<String>,
        schema: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_diagram(source, database, schema, None, false, window, cx);
    }

    /// Opens the Import Data dialog for a table; its callback runs the statements the dialog
    /// builds against the same source and database.
    fn open_import(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source_name = self.source_title(&source);
        let dialect = self.dialect_of(&source);
        let panel = cx.entity().downgrade();
        let run_source = source.clone();
        let run_database = database.clone();
        let on_run: ImportAction = Arc::new(move |statements, _, cx| {
            if let Some(panel) = panel.upgrade() {
                panel.update(cx, |panel, cx| {
                    panel.run_import(run_source.clone(), run_database.clone(), statements, cx)
                });
            }
        });
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            ImportDataDialog::show(
                source_name,
                database,
                table,
                dialect,
                on_run,
                workspace,
                window,
                cx,
            )
        });
    }

    /// Runs the statements of the Import Data dialog as one script of the source.
    pub(crate) fn run_import(
        &mut self,
        source: SourceId,
        database: Option<String>,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let text = statements.join("\n");
        if text.is_empty() {
            return;
        }
        self.start_queue_in(source, database.as_deref(), text, None, true, cx);
    }

    /// Opens the Schema Compare dialog with the loaded tables of every source and database,
    /// preselecting the side the user came from.
    fn open_compare(
        &mut self,
        source: SourceId,
        database: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let database = self.database_target(&source, database.as_deref());
        let sides = self.compare_sides();
        if sides.is_empty() {
            return;
        }
        let left = self.compare_side_index(&sides, &source, database.as_deref());
        let right = if sides.len() > 1 {
            (left + 1) % sides.len()
        } else {
            left
        };
        let panel = cx.entity().downgrade();
        let console_source = source.clone();
        let console_database = database.clone();
        let on_open_console: ConsoleOpen = Arc::new(move |sql, window, cx| {
            if let Some(panel) = panel.upgrade() {
                panel.update(cx, |panel, cx| {
                    panel.new_console_tab(
                        console_source.clone(),
                        console_database.clone(),
                        Some(sql),
                        window,
                        cx,
                    )
                });
            }
        });
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            SchemaCompareDialog::show(sides, left, right, on_open_console, workspace, window, cx)
        });
    }

    /// The loaded tables of every source and database, one side of the compare each.
    fn compare_sides(&self) -> Vec<CompareSide> {
        let mut sides = Vec::new();
        for source in &self.sources {
            let tables = self.tables.get(&source.id).cloned().unwrap_or_default();
            if !tables.is_empty() {
                sides.push(CompareSide {
                    id: source.id.as_str().to_owned(),
                    label: source.name.clone(),
                    dialect: self.dialect_of(&source.id),
                    tables,
                });
            }
            let mut databases: Vec<String> = self
                .database_tables
                .iter()
                .filter(|((known, _), tables)| known == &source.id && !tables.is_empty())
                .map(|((_, database), _)| database.clone())
                .collect();
            databases.sort();
            for database in databases {
                let tables = self
                    .database_tables
                    .get(&(source.id.clone(), database.clone()))
                    .cloned()
                    .unwrap_or_default();
                sides.push(CompareSide {
                    id: format!("{}:{}", source.id.as_str(), database),
                    label: format!("{} / {}", source.name, database),
                    dialect: self.dialect_of(&source.id),
                    tables,
                });
            }
        }
        sides
    }

    /// The index of the side of a source and database.
    fn compare_side_index(
        &self,
        sides: &[CompareSide],
        source: &SourceId,
        database: Option<&str>,
    ) -> usize {
        let id = match database {
            Some(database) => format!("{}:{}", source.as_str(), database),
            None => source.as_str().to_owned(),
        };
        sides.iter().position(|side| side.id == id).unwrap_or(0)
    }

    /// Sends a statement of a data tab and answers it through the tab.
    pub(crate) fn data_query(
        &mut self,
        source: SourceId,
        sql: String,
        max_rows: Option<usize>,
        ticket: DataTicket,
        reader: Entity<DatabaseDataView>,
        cx: &mut Context<Self>,
    ) {
        self.data_query_in(source, None, sql, max_rows, ticket, reader, cx);
    }

    /// Sends a statement of a data tab of a database; `None` is the database of the address.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn data_query_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        sql: String,
        max_rows: Option<usize>,
        ticket: DataTicket,
        reader: Entity<DatabaseDataView>,
        cx: &mut Context<Self>,
    ) {
        let database = self.database_target(&source, database.as_deref());
        let scripted = if let Some(scripted) = &mut self.scripted {
            if scripted.source != source {
                return;
            }
            if let Ok(mut queries) = scripted.queries.lock() {
                queries.push((sql.clone(), max_rows));
            }
            if let Ok(mut commands) = scripted.commands.lock() {
                commands.push(ScriptedCommand::Query {
                    sql: sql.clone(),
                    max_rows,
                });
            }
            Some(
                scripted
                    .replies
                    .pop_front()
                    .unwrap_or_else(|| ScriptedReply {
                        result: scripted.rows.clone(),
                        error: scripted.error.clone(),
                    }),
            )
        } else {
            None
        };
        if let Some(reply) = scripted {
            self.answer_scripted(reader, ticket, reply, cx);
            return;
        }
        let Some(database) = database.clone() else {
            let id = self.next();
            let Some(session) = self.sessions.get(&source) else {
                self.answer_error(
                    reader,
                    ticket,
                    "Connect the source before reading its data.".to_owned(),
                    cx,
                );
                return;
            };
            let command = Command::Query {
                id,
                sql,
                timeout: None,
                max_rows,
                params: Vec::new(),
            };
            if let Err(error) = session.send(command) {
                self.answer_error(reader, ticket, error.to_string(), cx);
                return;
            }
            self.data_pending.insert((source, id), (reader, ticket));
            cx.notify();
            return;
        };
        let id = self.next();
        let Some(session) = self
            .database_sessions
            .get(&(source.clone(), database.clone()))
        else {
            // The helper of the database opens in the background; the page is read once it
            // is in place, without reading the tree of the source again.
            self.pending_data_queries.push(PendingDataQuery {
                source: source.clone(),
                database: database.clone(),
                sql,
                max_rows,
                ticket,
                reader,
            });
            self.connect_database_for_tree(source, database, cx);
            return;
        };
        let command = Command::Query {
            id,
            sql,
            timeout: None,
            max_rows,
            params: Vec::new(),
        };
        if let Err(error) = session.send(command) {
            self.answer_error(reader, ticket, error.to_string(), cx);
            return;
        }
        self.data_pending.insert((source, id), (reader, ticket));
        cx.notify();
    }

    /// Sends a transaction command of a data tab: auto-commit, commit or rollback.
    pub(crate) fn data_command(
        &mut self,
        source: SourceId,
        command: DataCommand,
        ticket: DataTicket,
        reader: Entity<DatabaseDataView>,
        cx: &mut Context<Self>,
    ) {
        self.data_command_in(source, None, command, ticket, reader, cx);
    }

    /// Sends a transaction command of a data tab of a database.
    pub(crate) fn data_command_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        command: DataCommand,
        ticket: DataTicket,
        reader: Entity<DatabaseDataView>,
        cx: &mut Context<Self>,
    ) {
        let database = self.database_target(&source, database.as_deref());
        let key = self.target_key(&source, database.as_deref());
        match command {
            // The data tab and the console share the one connection of a source: its
            // transaction commands end the pending changes of both. Turning auto-commit on
            // ends the transaction the driver holds; turning it off keeps what waits.
            DataCommand::AutoCommit(on) => {
                self.manual.insert(key.clone(), !on);
                if on {
                    self.pending.remove(&key);
                }
            }
            DataCommand::Commit | DataCommand::Rollback => {
                self.pending.remove(&key);
            }
        }
        if let Some(scripted) = &self.scripted {
            if scripted.source != source {
                return;
            }
            if let Ok(mut commands) = scripted.commands.lock() {
                commands.push(match command {
                    DataCommand::AutoCommit(on) => ScriptedCommand::AutoCommit(on),
                    DataCommand::Commit => ScriptedCommand::Commit,
                    DataCommand::Rollback => ScriptedCommand::Rollback,
                });
            }
            cx.defer(move |cx| {
                reader.update(cx, |view, cx| {
                    view.event(
                        ticket,
                        DataEvent::Done {
                            update_count: None,
                            cancelled: false,
                        },
                        cx,
                    )
                });
            });
            return;
        }
        let id = self.next();
        let Some(session) = self.session_for(&source, database.as_deref()) else {
            self.answer_error(reader, ticket, "The connection is closed.".to_owned(), cx);
            return;
        };
        let command = match command {
            DataCommand::AutoCommit(on) => Command::AutoCommit { id, on },
            DataCommand::Commit => Command::Commit { id },
            DataCommand::Rollback => Command::Rollback { id },
        };
        if let Err(error) = session.send(command) {
            self.answer_error(reader, ticket, error.to_string(), cx);
            return;
        }
        self.data_pending.insert((source, id), (reader, ticket));
        cx.notify();
    }

    /// Asks the helper to stop the statement of a data tab.
    pub(crate) fn data_cancel(
        &mut self,
        source: SourceId,
        ticket: DataTicket,
        cx: &mut Context<Self>,
    ) {
        self.data_cancel_in(source, None, ticket, cx);
    }

    /// Asks the helper of a database to stop the statement of a data tab.
    pub(crate) fn data_cancel_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        ticket: DataTicket,
        cx: &mut Context<Self>,
    ) {
        if let Some(scripted) = &self.scripted {
            // A scripted answer arrives on the next turn of the window: nothing to stop,
            // but the test still sees that the tab asked.
            if let Ok(mut commands) = scripted.commands.lock() {
                commands.push(ScriptedCommand::Cancel);
            }
            return;
        }
        let found = self
            .data_pending
            .iter()
            .find(|((known, _), (_, waiting))| known == &source && *waiting == ticket)
            .map(|((_, id), _)| *id);
        if let (Some(id), Some(session)) = (found, self.session_for(&source, database.as_deref())) {
            let _ = session.send(Command::Cancel { id });
        }
        cx.notify();
    }

    /// The answers of a scripted connection, as the helper sends them.
    fn answer_scripted(
        &mut self,
        reader: Entity<DatabaseDataView>,
        ticket: DataTicket,
        reply: ScriptedReply,
        cx: &mut Context<Self>,
    ) {
        let columns = reply.result.columns.clone();
        let rows = reply.result.rows.clone();
        let update_count = reply.result.update_count;
        cx.defer(move |cx| {
            if !columns.is_empty() {
                let columns = columns.clone();
                reader.update(cx, |view, cx| {
                    view.event(ticket, DataEvent::Columns(columns), cx)
                });
            }
            if !rows.is_empty() {
                let rows = rows.clone();
                reader.update(cx, |view, cx| view.event(ticket, DataEvent::Rows(rows), cx));
            }
            let event = match reply.error {
                Some(message) => DataEvent::Error(message),
                None => DataEvent::Done {
                    update_count,
                    cancelled: false,
                },
            };
            reader.update(cx, |view, cx| view.event(ticket, event, cx));
        });
    }

    fn answer_error(
        &mut self,
        reader: Entity<DatabaseDataView>,
        ticket: DataTicket,
        message: String,
        cx: &mut Context<Self>,
    ) {
        cx.defer(move |cx| {
            reader.update(cx, |view, cx| {
                view.event(ticket, DataEvent::Error(message), cx)
            });
        });
    }

    /// The answer of the helper of a database that belongs to a data tab.
    fn data_event_in(
        &mut self,
        source: &SourceId,
        database: Option<&str>,
        event: Event,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = match &event {
            Event::Columns { id, .. }
            | Event::Rows { id, .. }
            | Event::Done { id, .. }
            | Event::Error { id, .. } => *id,
            _ => return false,
        };
        let Some((reader, ticket)) = self.data_pending.remove(&(source.clone(), id)) else {
            return false;
        };
        let terminal = matches!(event, Event::Done { .. } | Event::Error { .. });
        let batches = matches!(event, Event::Rows { .. });
        let event = match event {
            Event::Columns { columns, .. } => DataEvent::Columns(columns),
            Event::Rows { rows, .. } => DataEvent::Rows(rows),
            Event::Done {
                update_count,
                cancelled,
                ..
            } => DataEvent::Done {
                update_count,
                cancelled,
            },
            Event::Error {
                message, cancelled, ..
            } => DataEvent::Error(if cancelled {
                "The statement was cancelled.".to_owned()
            } else {
                message
            }),
            _ => return false,
        };
        if !terminal {
            self.data_pending
                .insert((source.clone(), id), (reader.clone(), ticket));
        }
        if batches && let Some(session) = self.session_for(source, database) {
            // A full batch waits for a fetch, as it does for the console.
            let _ = session.send(Command::Fetch { id });
        }
        cx.defer(move |cx| {
            reader.update(cx, |view, cx| view.event(ticket, event, cx));
        });
        true
    }

    fn toggle_table(&mut self, source: SourceId, table: (String, String), cx: &mut Context<Self>) {
        let key = (source, table.0, table.1);
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        cx.notify();
    }

    /// The tabs of the consoles of `source` that the window has open.
    fn open_console_tabs(&self, source: &SourceId, cx: &App) -> Vec<PathBuf> {
        self.open_tab_paths(cx)
            .into_iter()
            .filter(|path| {
                database::source_of_console(&self.state_dir, path).as_ref() == Some(source)
            })
            .collect()
    }

    /// The paths of every open tab of the window.
    fn open_tab_paths(&self, cx: &App) -> Vec<PathBuf> {
        self.workspace
            .upgrade()
            .map(|workspace| {
                workspace
                    .read(cx)
                    .open_tabs()
                    .into_iter()
                    .flatten()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether a console of `source` is open in a tab already.
    fn has_open_console(&self, source: &SourceId, cx: &App) -> bool {
        !self.open_console_tabs(source, cx).is_empty()
    }

    /// The button of the toolbar: opens a console of the source, or a new one when a console
    /// of that source is open already.
    fn open_or_create_console(
        &mut self,
        source: SourceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_or_create_console_in(source, None, window, cx);
    }

    /// The console of a source, or a new one when one is open already, on the database the
    /// caller names or the one the tree selected.
    fn open_or_create_console_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_open_console(&source, cx) {
            self.new_console_tab(source, database, None, window, cx);
        } else {
            if let Some(database) = database.filter(|name| !name.trim().is_empty()) {
                let path = database::console_path(&self.state_dir, &source);
                self.console_databases.insert(path, database);
            }
            self.open_console(source, window, cx);
        }
    }

    fn open_console(&mut self, source: SourceId, window: &mut Window, cx: &mut Context<Self>) {
        let path = database::console_path(&self.state_dir, &source);
        let chosen = if self.console_databases.contains_key(&path) {
            None
        } else {
            let chosen = self
                .selected_database_for(&source)
                .unwrap_or_else(|| self.default_database_for(&source));
            (!chosen.trim().is_empty()).then_some(chosen)
        };
        self.prepare_console(&source, &path, chosen, cx);
        let directory = self.state_dir.clone();
        let console = source.clone();
        let job = cx
            .background_executor()
            .spawn(async move { database::ensure_console(&directory, &console) });
        let Some(handle) = window.window_handle().downcast::<Workspace>() else {
            return;
        };
        self.window = Some(handle);
        let guard = cx.entity().downgrade();
        let guard_source = source.clone();
        cx.spawn(async move |_, cx| {
            let Ok(path) = job.await else {
                return;
            };
            let guard_path = path.clone();
            let guard_file = guard_path.clone();
            handle
                .update(cx, |workspace, window, cx| {
                    workspace.open_file(path, window, cx);
                    // A close with a transaction still open asks before it drops it.
                    workspace.set_tab_can_close(
                        &guard_path,
                        Rc::new(move |cx| {
                            guard
                                .update(cx, |panel, cx| {
                                    panel.ask_console_close(
                                        guard_source.clone(),
                                        guard_file.clone(),
                                        cx,
                                    )
                                })
                                .unwrap_or(true)
                        }),
                    );
                })
                .ok();
        })
        .detach();
    }

    /// Creates a console file under the next number and opens it in a tab. The schema the
    /// window already holds is handed to the console; nothing is read again. `initial` is
    /// the text the new file starts with, as the Query History window writes its SQL.
    fn new_console_tab(
        &mut self,
        source: SourceId,
        database: Option<String>,
        initial: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = database
            .filter(|name| !name.trim().is_empty())
            .or_else(|| self.selected_database_for(&source))
            .or_else(|| {
                self.active_consoles
                    .get(&source)
                    .and_then(|path| self.console_database_of(path))
            })
            .unwrap_or_else(|| self.default_database_for(&source));
        let directory = self.state_dir.clone();
        let console = source.clone();
        let job = cx.background_executor().spawn(async move {
            let path = database::new_console(&directory, &console)?;
            if let Some(initial) = initial {
                std::fs::write(&path, statement_addition("", &initial))?;
            }
            Ok::<_, std::io::Error>(path)
        });
        let Some(handle) = window.window_handle().downcast::<Workspace>() else {
            return;
        };
        self.window = Some(handle);
        let guard = cx.entity().downgrade();
        let guard_source = source.clone();
        cx.spawn(async move |this, cx| {
            let Ok(path) = job.await else {
                return;
            };
            this.update(cx, |panel, cx| {
                panel.prepare_console(&guard_source, &path, Some(chosen), cx);
            })
            .ok();
            let guard_path = path.clone();
            let guard_file = path.clone();
            handle
                .update(cx, |workspace, window, cx| {
                    workspace.open_file(path, window, cx);
                    workspace.set_tab_can_close(
                        &guard_path,
                        Rc::new(move |cx| {
                            guard
                                .update(cx, |panel, cx| {
                                    panel.ask_console_close(
                                        guard_source.clone(),
                                        guard_file.clone(),
                                        cx,
                                    )
                                })
                                .unwrap_or(true)
                        }),
                    );
                })
                .ok();
        })
        .detach();
    }

    /// Opens a console file that exists already in the SQL Consoles list as a tab of the
    /// window.
    pub(crate) fn open_console_from_list(
        &mut self,
        source: SourceId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_console_tab(source, path, window, cx);
    }

    /// Opens a new console of the selected source, or of the first source, from the SQL
    /// Consoles list.
    pub(crate) fn new_console_from_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self
            .selected_source_id()
            .filter(|id| self.sources.iter().any(|source| &source.id == id))
            .or_else(|| self.sources.first().map(|source| source.id.clone()));
        let Some(source) = source else {
            self.status = Some("Add a data source first.".into());
            cx.notify();
            return;
        };
        self.new_console_tab(source, None, None, window, cx);
    }

    /// Opens the Rename Console window for a console of the SQL Consoles list.
    pub(crate) fn rename_console_from_list(
        &mut self,
        source: SourceId,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.show_rename_console(source, path, cx);
    }

    /// Duplicates a console of the SQL Consoles list and opens the copy in a tab.
    pub(crate) fn duplicate_console_from_list(
        &mut self,
        source: SourceId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.duplicate_console(source, path, window, cx);
    }

    /// Deletes a console of the SQL Consoles list.
    pub(crate) fn delete_console_from_list(
        &mut self,
        source: SourceId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_console(source, path, window, cx);
    }

    /// Opens the Local History window of a console of the SQL Consoles list.
    pub(crate) fn console_history_from_list(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.show_console_history(path, cx);
    }

    /// Opens the console files of an import in tabs of the window.
    pub(crate) fn open_imported_consoles(
        &mut self,
        source: &SourceId,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            self.open_console_tab(source.clone(), path.clone(), window, cx);
        }
    }

    /// Opens a console file that exists already and records it as the console of its source.
    fn open_console_tab(
        &mut self,
        source: SourceId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prepare_console(&source, &path, None, cx);
        let Some(handle) = window.window_handle().downcast::<Workspace>() else {
            return;
        };
        self.window = Some(handle);
        let guard = cx.entity().downgrade();
        let guard_source = source.clone();
        let guard_path = path.clone();
        let guard_file = path.clone();
        let open = path.clone();
        // The menu runs inside the update of this window, so the tab opens after it ends.
        cx.defer(move |cx| {
            handle
                .update(cx, |workspace, window, cx| {
                    workspace.open_file(open, window, cx);
                    workspace.set_tab_can_close(
                        &guard_path,
                        Rc::new(move |cx| {
                            guard
                                .update(cx, |panel, cx| {
                                    panel.ask_console_close(
                                        guard_source.clone(),
                                        guard_file.clone(),
                                        cx,
                                    )
                                })
                                .unwrap_or(true)
                        }),
                    );
                })
                .ok();
        });
    }

    /// Prepares a console file: the database it runs on, the console of its source, and the
    /// connection its statements need. A loaded schema is handed over, not read again.
    fn prepare_console(
        &mut self,
        source: &SourceId,
        path: &Path,
        database: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(database) = database.filter(|name| !name.trim().is_empty()) {
            self.console_databases.insert(path.to_path_buf(), database);
        }
        self.active_consoles
            .insert(source.clone(), path.to_path_buf());
        let database = self.console_database_of(path);
        if self.scripted.is_some() {
            // A scripted connection answers without a helper; it only hands its tables to
            // the console.
            self.sync_completion_for_console(path, source, cx);
        } else if self.is_default_database(source, database.as_deref()) {
            if self.sessions.contains_key(source) {
                // The tree and the console keep the schema they already have. Only the
                // completion follows the tables that are loaded.
                if self.schema_is_loaded(source) {
                    self.sync_completion_for_console(path, source, cx);
                } else {
                    self.request_schema(source.clone(), cx);
                }
            } else {
                // A connection that never read the schema reads it; a source whose schema
                // is loaded connects without reading it again.
                let then = if self.schema_loaded.contains(source) {
                    AfterConnect::None
                } else {
                    AfterConnect::Schema
                };
                self.connect_then(source.clone(), then, cx);
            }
        } else if let Some(database) = database {
            // The helper of the chosen database opens in the background; the tree of the
            // source keeps its tables.
            self.connect_database_for_tree(source.clone(), database, cx);
        }
        self.refresh_sql_bars(cx);
        cx.notify();
    }

    /// The menu of every console of every source: the source, the name of the console and
    /// the database it runs on, with a mark on the consoles a tab already shows.
    fn show_consoles_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let files = database::list_all_consoles(&self.state_dir, &self.sources);
        let open = self.open_tab_paths(cx);
        let panel = cx.weak_entity();
        let mut entries: Vec<MenuEntry> = Vec::new();
        for file in files {
            let source_name = self.source_title(&file.source);
            let database = self.console_database_of(&file.path);
            let is_open = open.iter().any(|path| path == &file.path);
            let open_panel = panel.clone();
            let entry_source = file.source.clone();
            let entry_path = file.path.clone();
            let label = format!("{source_name} · {}", file.name);
            let mut entry = MenuEntry::new(label, move |window, cx| {
                let _ = open_panel.update(cx, |panel, cx| {
                    panel.open_console_tab(entry_source.clone(), entry_path.clone(), window, cx)
                });
            });
            if let Some(database) = database {
                entry = entry.detail(database);
            }
            if is_open {
                entry = entry.icon("general/check");
            }
            entries.push(entry);
        }
        if entries.is_empty() {
            entries.push(MenuEntry::disabled("No query consoles yet"));
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// The menu of the consoles of one source, as the row above a console offers them.
    fn show_console_switch_menu(
        &mut self,
        path: PathBuf,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = database::source_of_console(&self.state_dir, &path) else {
            return;
        };
        let files = database::list_consoles(&self.state_dir, &source);
        let count = files.len();
        let open = self.open_tab_paths(cx);
        let panel = cx.weak_entity();
        let mut entries: Vec<MenuEntry> = Vec::new();
        for file in files {
            let database = self.console_database_of(&file.path);
            let is_current = file.path == path;
            let is_open = open.iter().any(|known| known == &file.path);
            let switch_panel = panel.clone();
            let switch_source = source.clone();
            let switch_path = file.path.clone();
            let mut entry = MenuEntry::new(file.name.clone(), move |window, cx| {
                let _ = switch_panel.update(cx, |panel, cx| {
                    panel.open_console_tab(switch_source.clone(), switch_path.clone(), window, cx)
                });
            });
            if let Some(database) = database {
                entry = entry.detail(database);
            }
            if is_current || is_open {
                entry = entry.icon("general/check");
            }
            entries.push(entry);
        }
        entries.push(MenuEntry::separator());
        let new_panel = panel.clone();
        let new_source = source.clone();
        entries.push(MenuEntry::new("+ New Console", move |window, cx| {
            let _ = new_panel.update(cx, |panel, cx| {
                panel.new_console_tab(new_source.clone(), None, None, window, cx)
            });
        }));
        // The console the user is in: its file is renamed, copied or deleted, as DataGrip
        // keeps these actions at the end of the switcher.
        entries.push(MenuEntry::separator());
        let history_panel = panel.clone();
        let history_path = path.clone();
        entries.push(MenuEntry::new("Local History…", move |_, cx| {
            let _ = history_panel.update(cx, |panel, cx| {
                panel.show_console_history(history_path.clone(), cx)
            });
        }));
        let rename_panel = panel.clone();
        let rename_source = source.clone();
        let rename_path = path.clone();
        entries.push(MenuEntry::new("Rename Console…", move |_, cx| {
            let _ = rename_panel.update(cx, |panel, cx| {
                panel.show_rename_console(rename_source.clone(), rename_path.clone(), cx)
            });
        }));
        let duplicate_panel = panel.clone();
        let duplicate_source = source.clone();
        let duplicate_path = path.clone();
        entries.push(MenuEntry::new("Duplicate Console", move |window, cx| {
            let _ = duplicate_panel.update(cx, |panel, cx| {
                panel.duplicate_console(
                    duplicate_source.clone(),
                    duplicate_path.clone(),
                    window,
                    cx,
                )
            });
        }));
        // The last console of a source stays: a source always has one.
        if count > 1 {
            let delete_panel = panel.clone();
            let delete_source = source.clone();
            let delete_path = path.clone();
            entries.push(MenuEntry::new("Delete Console", move |window, cx| {
                let _ = delete_panel.update(cx, |panel, cx| {
                    panel.delete_console(delete_source.clone(), delete_path.clone(), window, cx)
                });
            }));
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// Writes the text of the open console at `path` back to its file, before the file
    /// moves or goes, so that closing its tab writes nothing to the old name again.
    fn save_console_text(&self, path: &Path, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(view) = self.console_view(path, cx) else {
            return Ok(());
        };
        match view.update(cx, |view, cx| view.save_blocking(cx)) {
            Some(error) => Err(format!("The console is not saved: {error}")),
            None => Ok(()),
        }
    }

    /// The editor of an open console file, when the window has its tab.
    fn console_view(&self, path: &Path, cx: &App) -> Option<Entity<EditorView>> {
        self.workspace.upgrade().and_then(|workspace| {
            workspace
                .read(cx)
                .view_of(path)
                .and_then(|view| view.downcast::<EditorView>().ok())
        })
    }

    /// The reason a console cannot move or go now: a transaction of its database still waits
    /// for Commit or Rollback.
    fn console_busy(&self, source: &SourceId, path: &Path) -> Option<String> {
        let database = self.console_database_of(path);
        let target = self.database_target(source, database.as_deref());
        (self.pending_count_in(source, target.as_deref()) > 0)
            .then(|| "The console has a transaction to commit or roll back first.".to_owned())
    }

    /// Opens the Rename Console window over the console at `path`, as the menu of the
    /// consoles offers it.
    fn show_rename_console(&mut self, source: SourceId, path: PathBuf, cx: &mut Context<Self>) {
        let title = console_name(&path);
        let panel = cx.weak_entity();
        let on_rename: OnConsoleRename = Arc::new(move |name, _window, cx| {
            panel
                .update(cx, |panel, cx| {
                    panel.rename_console_to(&source, &path, &name, cx)
                })
                .unwrap_or_else(|_| Err("The Database window is gone.".to_owned()))
        });
        self.show_modal_later(cx, move |_panel, workspace, window, cx| {
            RenameConsoleModal::show(title, on_rename, workspace, window, cx);
        });
    }

    /// Renames the console at `old` to `new_name` without the `.sql` and moves its tab to
    /// the new file.
    fn rename_console_to(
        &mut self,
        source: &SourceId,
        old: &Path,
        new_name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(reason) = self.console_busy(source, old) {
            return Err(reason);
        }
        self.save_console_text(old, cx)?;
        let new_path = database::rename_console_file(&self.state_dir, source, old, new_name)
            .map_err(|error| error.to_string())?;
        // The same name keeps the file and its tab where they are.
        if new_path == old {
            return Ok(());
        }
        if let Some(database) = self.console_databases.remove(old) {
            self.console_databases.insert(new_path.clone(), database);
        }
        if self
            .active_consoles
            .get(source)
            .is_some_and(|path| path == old)
        {
            self.active_consoles
                .insert(source.clone(), new_path.clone());
        }
        // The bar of the new tab registers itself once the tab is drawn.
        self.sql_views.remove(old);
        if let Some(handle) = self.window {
            let closing = old.to_path_buf();
            let opening = new_path.clone();
            cx.defer(move |cx| {
                handle
                    .update(cx, |workspace, window, cx| {
                        workspace.close_tab_of(&closing, window, cx);
                        workspace.open_file(opening, window, cx);
                    })
                    .ok();
            });
        }
        self.status = Some(format!(
            "The console of {} is renamed to {}.",
            self.source_title(source),
            console_name(&new_path)
        ));
        self.refresh_sql_bars(cx);
        cx.notify();
        Ok(())
    }

    /// Copies the console at `path` under the next free name, keeps its database and opens
    /// the copy in a tab.
    fn duplicate_console(
        &mut self,
        source: SourceId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.save_console_text(&path, cx) {
            self.status = Some(error);
            cx.notify();
            return;
        }
        let copy = match database::duplicate_console_file(&self.state_dir, &source, &path) {
            Ok(copy) => copy,
            Err(error) => {
                self.status = Some(format!("The console is not duplicated: {error}"));
                cx.notify();
                return;
            }
        };
        if let Some(database) = self.console_database_of(&path) {
            self.console_databases.insert(copy.clone(), database);
        }
        self.status = Some(format!(
            "The console is duplicated as {}.",
            console_name(&copy)
        ));
        self.open_console_tab(source, copy, window, cx);
        cx.notify();
    }

    /// Deletes the console at `path` and opens the console the source keeps, which is the
    /// first one left.
    fn delete_console(
        &mut self,
        source: SourceId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = self.console_busy(&source, &path) {
            self.status = Some(reason);
            cx.notify();
            return;
        }
        if let Err(error) = self.save_console_text(&path, cx) {
            self.status = Some(error);
            cx.notify();
            return;
        }
        if let Err(error) = database::delete_console_file(&self.state_dir, &source, &path) {
            self.status = Some(format!("The console is not deleted: {error}"));
            cx.notify();
            return;
        }
        self.console_databases.remove(&path);
        self.sql_views.remove(&path);
        if let Some(handle) = self.window {
            let closing = path.clone();
            cx.defer(move |cx| {
                handle
                    .update(cx, |workspace, window, cx| {
                        workspace.close_tab_of(&closing, window, cx)
                    })
                    .ok();
            });
        }
        match database::list_consoles(&self.state_dir, &source).first() {
            Some(next) => {
                let next_path = next.path.clone();
                self.active_consoles
                    .insert(source.clone(), next_path.clone());
                self.open_console_tab(source, next_path, window, cx);
            }
            None => {
                self.active_consoles.remove(&source);
            }
        }
        self.status = Some("The console is deleted.".to_owned());
        self.refresh_sql_bars(cx);
        cx.notify();
    }

    /// The console entries of the context menu of a source or a table: the console of the
    /// source, a new console, and the consoles that exist already.
    fn console_menu_entries(
        &self,
        source: &SourceId,
        database: Option<String>,
        cx: &Context<Self>,
    ) -> Vec<MenuEntry> {
        let panel = cx.weak_entity();
        let open_panel = panel.clone();
        let open_source = source.clone();
        let open_database = database.clone();
        let new_panel = panel.clone();
        let new_source = source.clone();
        let new_database = database;
        let mut entries = vec![
            MenuEntry::new("Open Console", move |window, cx| {
                let _ = open_panel.update(cx, |panel, cx| {
                    panel.open_or_create_console_in(
                        open_source.clone(),
                        open_database.clone(),
                        window,
                        cx,
                    )
                });
            }),
            MenuEntry::new("New Query Console", move |window, cx| {
                let _ = new_panel.update(cx, |panel, cx| {
                    panel.new_console_tab(
                        new_source.clone(),
                        new_database.clone(),
                        None,
                        window,
                        cx,
                    )
                });
            }),
        ];
        let files = database::list_consoles(&self.state_dir, source);
        if !files.is_empty() {
            entries.push(MenuEntry::separator());
            for file in files {
                let entry_panel = panel.clone();
                let entry_source = source.clone();
                let entry_path = file.path.clone();
                entries.push(MenuEntry::new(file.name.clone(), move |window, cx| {
                    let _ = entry_panel.update(cx, |panel, cx| {
                        panel.open_console_tab(entry_source.clone(), entry_path.clone(), window, cx)
                    });
                }));
            }
        }
        entries
    }

    /// Puts the DDL of a table into the console of its source, opening the console when it
    /// has no tab yet.
    fn generate_ddl_to_console(
        &mut self,
        source: SourceId,
        table: Table,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ddl = database::table_ddl(&table, self.dialect_of(&source));
        self.insert_in_console(&source, &ddl, window, cx);
    }

    /// Puts a SELECT that joins a table with the tables linked to it by foreign keys into
    /// the console of its source. A table without links tells the workspace why.
    fn generate_join_to_console(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut tables = self.diagram_tables(&source, database.as_deref(), Some(&table.schema));
        if !tables.iter().any(|known| {
            known.schema.eq_ignore_ascii_case(&table.schema)
                && known.name.eq_ignore_ascii_case(&table.name)
        }) {
            tables.push(table.clone());
        }
        match database::join_statement(&table, &tables, self.dialect_of(&source)) {
            Ok(sql) => {
                self.insert_statements_in_console(source, database, &sql, window, cx);
            }
            Err(error) => {
                if let Some(workspace) = self.workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| {
                        workspace.notify_error("Generate JOIN Query", error, cx);
                    });
                }
            }
        }
    }

    /// Copies the DDL of a table, as the menu row says.
    fn copy_ddl(&mut self, source: SourceId, table: Table, cx: &mut Context<Self>) {
        let ddl = database::table_ddl(&table, self.dialect_of(&source));
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(ddl));
        self.status = Some(format!("The DDL of {} is copied.", table.name));
        cx.notify();
    }

    /// Puts one statement template of a table into the console of its source and leaves the
    /// caret in the editor.
    fn insert_template(
        &mut self,
        source: SourceId,
        table: Table,
        template: SqlTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sql = template.statement(&table, self.dialect_of(&source));
        self.insert_in_console(&source, &sql, window, cx);
    }

    /// Opens the list of SQL snippets over the SQL file at `position`. A snippet is expanded
    /// with the dialect of the source and the table the tree selects, and lands at the caret
    /// of the file.
    fn show_snippets_menu(
        &mut self,
        source: SourceId,
        path: PathBuf,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let dialect = self.dialect_of(&source);
        let table = self
            .selected_table()
            .and_then(|(selected, table, _)| (selected == source).then_some(table));
        let entries: Vec<MenuEntry> = database::builtin_snippets()
            .iter()
            .map(|snippet| {
                let text = database::expand_snippet(snippet, dialect, table.as_ref());
                let target = path.clone();
                let panel = cx.entity();
                MenuEntry::new(
                    format!("{} — {}", snippet.abbr, snippet.title),
                    move |window, cx| {
                        panel.update(cx, |panel, cx| {
                            panel.insert_snippet_at_caret(&target, &text, window, cx)
                        });
                    },
                )
            })
            .collect();
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// Puts the text of a snippet into the SQL file at the caret, as one edit of its undo.
    fn insert_snippet_at_caret(
        &mut self,
        path: &Path,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.console_view(path, cx) else {
            return;
        };
        view.update(cx, |view, cx| {
            let caret = view.caret().0;
            view.replace_text(caret..caret, text, cx);
        });
        window.focus(&view.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Opens the Saved Queries window over a SQL file: the selection or the whole text of
    /// its editor waits there for a name, and the dialect of the source stays with the
    /// query. A query of the library lands at the caret or runs against the source.
    pub(crate) fn open_saved_queries(
        &mut self,
        source: SourceId,
        path: PathBuf,
        view: WeakEntity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialect = self.dialect_name(&source);
        let draft = view.upgrade().and_then(|view| {
            let selection = view.read(cx).selected_text();
            selection.or_else(|| view.read(cx).text())
        });
        let state_dir = self.state_dir.clone();
        let panel = cx.entity();
        let target = path.clone();
        let query_source = source.clone();
        let on_action: OnBookmark = Arc::new(move |action, window, cx| {
            panel.update(cx, |panel, cx| match action {
                BookmarkAction::Insert(sql) => {
                    panel.insert_snippet_at_caret(&target, &sql, window, cx)
                }
                BookmarkAction::Execute(sql) => {
                    let database = panel.console_database_of(&target);
                    let rows = panel.effective_console_rows(cx);
                    panel.run_sql_in(query_source.clone(), database, sql, rows, cx);
                }
            });
        });
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            SavedQueriesModal::show(
                state_dir,
                draft,
                Some(dialect),
                on_action,
                workspace,
                window,
                cx,
            )
        });
    }

    /// The dialect of a source as the Saved Queries library keeps it with a query.
    fn dialect_name(&self, source: &SourceId) -> String {
        match self.dialect_of(source) {
            Dialect::H2 => "H2",
            Dialect::PostgreSql => "PostgreSql",
            Dialect::MySql => "MySql",
            Dialect::MariaDb => "MariaDb",
            Dialect::Sqlite => "Sqlite",
            Dialect::Oracle => "Oracle",
            Dialect::SqlServer => "SqlServer",
        }
        .to_owned()
    }

    /// Adds generated statements to the console of a source and shows it, recording the
    /// database they were generated for so the bar over the console names it.
    fn insert_statements_in_console(
        &mut self,
        source: SourceId,
        database: Option<String>,
        sql: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(database) = database.filter(|name| !name.trim().is_empty()) {
            let path = database::console_path(&self.state_dir, &source);
            self.console_databases.insert(path, database);
        }
        self.insert_in_console(&source, sql, window, cx);
        self.refresh_sql_bars(cx);
    }

    /// Adds a statement to the console file of a source and shows the console. An open tab
    /// takes the statement as one edit, so its unsaved text stays and undo takes the
    /// statement back; a closed console takes it on disk and opens on it.
    fn insert_in_console(
        &mut self,
        source: &SourceId,
        sql: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.console_path(source) else {
            return;
        };
        let open = self.workspace.upgrade().and_then(|workspace| {
            workspace
                .read(cx)
                .view_of(&path)
                .and_then(|view| view.downcast::<EditorView>().ok())
        });
        if let Some(view) = &open {
            let inserted = view.update(cx, |view, cx| {
                let Some(text) = view.text() else {
                    return false;
                };
                let addition = statement_addition(&text, sql);
                view.replace_text(text.len()..text.len(), &addition, cx);
                true
            });
            if inserted {
                window.focus(&view.read(cx).focus_handle(cx), cx);
                self.status = Some(format!(
                    "The statement is added to the console of {}.",
                    self.source_title(source)
                ));
                cx.notify();
                return;
            }
        }
        if let Err(error) = append_to_console_file(&path, sql) {
            self.status = Some(format!("The console cannot be written: {error}"));
            cx.notify();
            return;
        }
        if let Some(view) = &open {
            // A tab that was still loading reads the file again, with the statement.
            view.update(cx, |view, cx| view.reload_from_disk(cx));
            window.focus(&view.read(cx).focus_handle(cx), cx);
        } else {
            // The workspace opens the tab in its own task: a click of the menu is inside the
            // update of this panel, and a tab that opened here would read it again.
            let handle = self
                .window
                .or_else(|| window.window_handle().downcast::<Workspace>());
            cx.defer(move |cx| {
                let Some(handle) = handle else {
                    return;
                };
                let _ = handle.update(cx, |workspace, window, cx| {
                    workspace.open_file(path.clone(), window, cx)
                });
            });
        }
        self.status = Some(format!(
            "The statement is added to the console of {}.",
            self.source_title(source)
        ));
        cx.notify();
    }

    /// The keyword of the first statement of `text` that would change a read-only source, or
    /// `None` when the source may be changed or its statements only read.
    fn read_only_verb(&self, source: &SourceId, text: &str) -> Option<&'static str> {
        if !self.safety_for(source).read_only {
            return None;
        }
        database::split_statements(text)
            .iter()
            .find_map(|statement| database::is_mutating_statement(statement))
    }

    /// Holds a run of a read-only source back and opens the question: nothing goes to the
    /// database before the user allows it.
    #[allow(clippy::too_many_arguments)]
    fn ask_read_only(
        &mut self,
        source: SourceId,
        database: Option<String>,
        text: String,
        max_rows: Option<usize>,
        stop_on_error: bool,
        verb: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.read_only_ask = Some(ReadOnlyAsk {
            source,
            database,
            text,
            max_rows,
            stop_on_error,
            verb,
        });
        self.show_modal_later(cx, |panel, workspace, window, cx| {
            ConfirmReadOnlyModal::show(panel, workspace, window, cx)
        });
        cx.notify();
    }

    /// Runs the statements of a read-only source once the user allowed them.
    pub(crate) fn confirm_read_only(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.read_only_ask.take() else {
            return;
        };
        self.start_queue(
            ask.source,
            ask.database.as_deref(),
            ask.text,
            ask.max_rows,
            ask.stop_on_error,
            false,
            cx,
        );
        cx.notify();
    }

    /// Drops the run of a read-only source: nothing goes to the database.
    pub(crate) fn cancel_read_only(&mut self, cx: &mut Context<Self>) {
        if self.read_only_ask.take().is_some() {
            // A run replaces the queue of the one before it, as its allowed run would.
            self.queue.clear();
            cx.notify();
        }
    }

    /// Asks whether a destructive action of the tree goes ahead. Nothing is sent before the
    /// answer: a click of the menu must not lose the rows of a table.
    fn ask_table_action(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        action: TableAction,
        cx: &mut Context<Self>,
    ) {
        self.table_action = Some(TableActionPrompt {
            source,
            database,
            table,
            action,
        });
        self.show_modal_later(cx, |panel, workspace, window, cx| {
            crate::database_modals::TableActionModal::show(panel, workspace, window, cx)
        });
        cx.notify();
    }

    /// Runs Truncate or Drop once the user confirmed the question, and reads the schema
    /// again once the statement is done.
    pub(crate) fn confirm_table_action(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.table_action.take() else {
            return;
        };
        let dialect = self.dialect_of(&prompt.source);
        let sql = match prompt.action {
            TableAction::Truncate => database::truncate_statement(&prompt.table, dialect),
            TableAction::Drop => database::drop_statement(&prompt.table, dialect),
        };
        // Truncate leaves the shape of the table alone, so its own statement does not mark
        // the schema stale; Drop does, and the two go the same way here.
        self.schema_stale.insert(prompt.source.clone());
        let title = table_title(&prompt.table);
        self.run_sql_in(prompt.source, prompt.database, sql, None, cx);
        self.status = Some(match prompt.action {
            TableAction::Truncate => format!("{title} is truncated."),
            TableAction::Drop => format!("{title} is dropped."),
        });
        cx.notify();
    }

    /// Opens the form of a new, renamed or dropped database, schema or table. The form
    /// shows its statement before anything goes to the database.
    fn open_manage(
        &mut self,
        source: SourceId,
        kind: ManageKind,
        initial: String,
        database: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut name = TextField::from_text(initial.clone());
        // A rename offers the old name selected, so typing replaces it, as the rename of the
        // IDE does.
        name.select_all();
        self.manage = Some(ManageDialog {
            source,
            kind,
            database,
            initial,
            name,
            force: false,
            owner: TextField::default(),
            encoding: TextField::default(),
            template: TextField::default(),
            charset: TextField::default(),
            collation: TextField::default(),
        });
        self.show_modal_later(cx, |panel, workspace, window, cx| {
            crate::database_modals::ManageModal::show(panel, workspace, window, cx)
        });
        cx.notify();
    }

    /// Closes the form and sends nothing.
    pub(crate) fn cancel_manage(&mut self, cx: &mut Context<Self>) {
        if self.manage.take().is_some() {
            cx.notify();
        }
    }

    /// Runs the statement of the form once the user confirmed it, and reads the schema of
    /// the source again once the statement is done.
    pub(crate) fn confirm_manage(&mut self, cx: &mut Context<Self>) {
        let Some((source, kind, database, statement)) = self.manage.as_ref().map(|dialog| {
            (
                dialog.source.clone(),
                dialog.kind.clone(),
                dialog.database.clone(),
                dialog.statement(self.dialect_of(&dialog.source)),
            )
        }) else {
            return;
        };
        let sql = match statement {
            Ok(sql) => sql,
            // A name that the statement cannot carry keeps the form open, so the user can
            // correct it.
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        let title = kind.title();
        // A statement about a database is built for the connection of the source: the
        // statement itself names the database. A schema or a table runs in the database of
        // the node the form was opened on.
        let database = if matches!(
            kind,
            ManageKind::CreateDatabase | ManageKind::RenameDatabase | ManageKind::DropDatabase
        ) {
            None
        } else {
            database
        };
        self.manage = None;
        self.schema_stale.insert(source.clone());
        self.run_sql_in(source.clone(), database, sql, None, cx);
        self.status = Some(format!(
            "{title} is sent to {}.",
            self.source_title(&source)
        ));
        cx.notify();
    }

    /// The name of the source the Clean question talks about: the selected one, or the
    /// project when the tree has none.
    pub(crate) fn clean_source_name(&self) -> String {
        self.selected
            .as_ref()
            .and_then(|selected| self.sources.iter().find(|known| &known.id == selected))
            .map_or_else(
                || "the database of the project".to_owned(),
                |source| source.name.clone(),
            )
    }

    /// Runs the Clean action once the user confirmed the question.
    pub(crate) fn confirm_clean(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.clean_pending.take() else {
            return;
        };
        self.run_migration_action(&action, window, cx);
        cx.notify();
    }

    /// The database a source names in its address, or an empty text when the address names
    /// none and the user types the name in the form.
    fn database_of(&self, source: &SourceId) -> String {
        self.sources
            .iter()
            .find(|known| &known.id == source)
            .and_then(|known| database_name_of_url(&known.url))
            .unwrap_or_default()
    }

    /// Opens the Rename form of the row the keys are on: a database, a schema or a table.
    fn rename_of_row(&mut self, action: &database_tree::Action, cx: &mut Context<Self>) {
        match action {
            database_tree::Action::Database { source, database } => {
                self.open_manage(
                    source.clone(),
                    ManageKind::RenameDatabase,
                    database.clone(),
                    None,
                    cx,
                );
            }
            database_tree::Action::Fold(database_tree::Fold::Schema { source, schema })
                if !schema.is_empty() =>
            {
                self.open_manage(
                    source.clone(),
                    ManageKind::RenameSchema,
                    schema.clone(),
                    None,
                    cx,
                );
            }
            database_tree::Action::Table {
                source,
                database,
                table,
            } => {
                self.open_manage(
                    source.clone(),
                    ManageKind::RenameTable(table.clone()),
                    table.name.clone(),
                    database.clone(),
                    cx,
                );
            }
            _ => {}
        }
    }

    /// Deletes the row the keys are on, each kind of node as its menu takes it: a source asks
    /// to be removed, a database, a schema, a table or a view opens its form or confirmation,
    /// and an index opens the Drop Index window.
    fn delete_of_row(
        &mut self,
        rows: &[database_tree::Entry],
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = rows.get(index) else {
            return;
        };
        match &row.action {
            database_tree::Action::Source(source) => self.remove_source_asked(source.clone(), cx),
            database_tree::Action::Database { source, database } => self.open_manage(
                source.clone(),
                ManageKind::DropDatabase,
                database.clone(),
                None,
                cx,
            ),
            database_tree::Action::Fold(database_tree::Fold::Schema { source, schema })
                if !schema.is_empty() =>
            {
                let database = database_before_row(rows, index, source);
                self.open_manage(
                    source.clone(),
                    ManageKind::DropSchema,
                    schema.clone(),
                    database,
                    cx,
                );
            }
            database_tree::Action::Table {
                source,
                database,
                table,
            } => {
                self.ask_table_action(
                    source.clone(),
                    database.clone(),
                    table.clone(),
                    TableAction::Drop,
                    cx,
                );
            }
            database_tree::Action::None if row.kind == database_tree::Kind::Index => {
                if let Some((source, database, table, index)) =
                    self.index_target_for_row(rows, index)
                {
                    self.open_drop_index(source, database, table, index, cx);
                }
            }
            _ => {}
        }
    }

    /// Opens the Drop Index window of an index row, as the Drop Index item of its menu does.
    fn open_drop_index(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        index: Index,
        cx: &mut Context<Self>,
    ) {
        let dialect = self.dialect_of(&source);
        self.show_modal_later(cx, move |_panel, workspace, window, cx| {
            DropIndexModal::show(
                source, database, table, index, dialect, workspace, window, cx,
            );
        });
    }

    /// Whether the console of a database runs its statements at once.
    fn auto_commit_in(&self, source: &SourceId, database: Option<&str>) -> bool {
        let key = self.target_key(source, database);
        !self.manual.get(&key).copied().unwrap_or(false)
    }

    /// The statements of a source that wait for Commit or Rollback.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn pending_count(&self, source: &SourceId) -> u32 {
        self.pending_count_in(source, None)
    }

    /// The statements of a database that wait for Commit or Rollback.
    pub(crate) fn pending_count_in(&self, source: &SourceId, database: Option<&str>) -> u32 {
        self.pending
            .get(&self.target_key(source, database))
            .copied()
            .unwrap_or(0)
    }

    /// Whether the console of a source holds a transaction that waits for Commit or
    /// Rollback. A data tab asks before Submit, because one connection carries both.
    pub(crate) fn has_open_transaction(&self, source: &SourceId) -> bool {
        self.has_open_transaction_in(source, None)
    }

    /// Whether a console of a database holds a transaction that waits for Commit or Rollback.
    pub(crate) fn has_open_transaction_in(
        &self,
        source: &SourceId,
        database: Option<&str>,
    ) -> bool {
        self.pending_count_in(source, database) > 0
    }

    /// Whether the console of a source runs its statements only on Commit.
    pub(crate) fn console_manual(&self, source: &SourceId) -> bool {
        self.console_manual_in(source, None)
    }

    /// Whether the console of a database runs its statements only on Commit.
    pub(crate) fn console_manual_in(&self, source: &SourceId, database: Option<&str>) -> bool {
        !self.auto_commit_in(source, database)
    }

    /// The name of a source as the windows show it, or its id for one that is gone.
    pub(crate) fn source_title(&self, source: &SourceId) -> String {
        self.sources
            .iter()
            .find(|known| &known.id == source)
            .map(|known| known.name.clone())
            .unwrap_or_else(|| source.to_string())
    }

    /// Switches the console of a database between Auto-commit and Manual.
    fn set_auto_commit_in(
        &mut self,
        source: SourceId,
        database: Option<&str>,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        if self.auto_commit_in(&source, database) == on {
            return;
        }
        let key = self.target_key(&source, database);
        self.manual.insert(key.clone(), !on);
        if on {
            self.pending.remove(&key);
        }
        self.refresh_sql_bars(cx);
        if let Some(scripted) = &self.scripted {
            if scripted.source != source {
                return;
            }
            if let Ok(mut commands) = scripted.commands.lock() {
                commands.push(ScriptedCommand::AutoCommit(on));
            }
            cx.notify();
            return;
        }
        let id = self.next();
        let Some(session) = self.session_for(&source, database) else {
            cx.notify();
            return;
        };
        if session.send(Command::AutoCommit { id, on }).is_ok() {
            self.transaction_ids.insert(
                id,
                TransactionCommand {
                    source,
                    database: key.1,
                    kind: Transaction::AutoCommit(on),
                    after: None,
                },
            );
        }
        cx.notify();
    }

    /// Commits or rolls back the transaction of a database, then does `after`.
    fn decide_transaction_in(
        &mut self,
        source: SourceId,
        database: Option<&str>,
        rollback: bool,
        after: Option<PendingAction>,
        cx: &mut Context<Self>,
    ) {
        let key = self.target_key(&source, database);
        if let Some(scripted) = &self.scripted {
            if scripted.source != source {
                return;
            }
            if let Ok(mut commands) = scripted.commands.lock() {
                commands.push(if rollback {
                    ScriptedCommand::Rollback
                } else {
                    ScriptedCommand::Commit
                });
            }
            self.pending.remove(&key);
            if let Some(action) = after {
                self.perform(action, cx);
            }
            self.refresh_sql_bars(cx);
            cx.notify();
            return;
        }
        let id = self.next();
        let Some(session) = self.session_for(&source, database) else {
            return;
        };
        let command = if rollback {
            Command::Rollback { id }
        } else {
            Command::Commit { id }
        };
        if session.send(command).is_err() {
            self.status = Some("The connection is closed.".to_owned());
            cx.notify();
            return;
        }
        self.transaction_ids.insert(
            id,
            TransactionCommand {
                source,
                database: key.1,
                kind: if rollback {
                    Transaction::Rollback
                } else {
                    Transaction::Commit
                },
                after,
            },
        );
        cx.notify();
    }

    /// The answer of a transaction command of a database.
    fn transaction_event_in(
        &mut self,
        source: &SourceId,
        database: Option<&str>,
        event: &Event,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = match event {
            Event::Done { id, .. } | Event::Error { id, .. } => *id,
            _ => return false,
        };
        let Some(command) = self.transaction_ids.remove(&id) else {
            return false;
        };
        let key = self.target_key(source, database);
        if command.source != *source || command.database != key.1 {
            return false;
        }
        match event {
            Event::Done { .. } => {
                if !matches!(command.kind, Transaction::AutoCommit(false)) {
                    self.pending.remove(&key);
                }
                if let Some(action) = command.after {
                    self.perform(action, cx);
                }
            }
            Event::Error { message, .. } => {
                self.errors
                    .insert(source.clone(), format!("The transaction failed: {message}"));
                self.status = Some("The transaction of the console is still open.".to_owned());
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// Does what waited for the user to decide the transaction of a source.
    fn perform(&mut self, action: PendingAction, cx: &mut Context<Self>) {
        match action {
            PendingAction::CloseConsole(path) => self.close_console(&path, cx),
            PendingAction::Disconnect(source) => self.disconnect(source, cx),
            PendingAction::RemoveSource(source) => self.remove_source(source, cx),
        }
    }

    /// The guard of a console tab: a transaction still open asks Commit, Rollback or
    /// Cancel before the tab goes.
    pub(crate) fn ask_console_close(
        &mut self,
        source: SourceId,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> bool {
        let database = self.console_database_of(&path);
        let target = self.database_target(&source, database.as_deref());
        if self.pending_count_in(&source, target.as_deref()) == 0 {
            return true;
        }
        self.question = Some(PendingQuestion {
            source,
            database: target,
            action: PendingAction::CloseConsole(path),
        });
        cx.notify();
        false
    }

    /// Closes the console tab of `path`, once no transaction waits for its answer.
    fn close_console(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(window) = self.window else {
            return;
        };
        let path = path.to_path_buf();
        // The guard of the tab asks again, and this time nothing waits.
        cx.defer(move |cx| {
            let _ = window.update(cx, |workspace, window, cx| {
                workspace.close_tab_of(&path, window, cx);
            });
        });
    }

    /// The state the Data Sources window starts from, read now.
    pub(crate) fn data_sources_snapshot(&mut self) -> Snapshot {
        self.refresh_catalog();
        Snapshot {
            sources: self.sources.clone(),
            support: self.support.clone().or_else(support),
            drivers: self.drivers.clone(),
            suggestions: self.suggestions.clone(),
            secrets_ready: self.secrets.ready(),
            secrets_reason: self.secrets.reason().map(str::to_owned),
            stored: self.passwords.keys().cloned().collect(),
        }
    }

    /// Data Sources and Drivers from Find Action: the window opens on the first connection, or on
    /// a new one when there is none. The panel learns its window when it is drawn, and it is not
    /// drawn before the Database tool has been shown, so the command passes its own window on.
    pub(crate) fn open_data_sources_from(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = window.window_handle().downcast::<Workspace>() {
            self.window = Some(handle);
        }
        let opening = self
            .sources
            .first()
            .map_or(Opening::New, |source| Opening::Edit(source.id.clone()));
        self.open_data_sources(opening, cx);
    }

    /// Opens the Data Sources window on a new connection, or on the connection `opening` names.
    /// The window is built after the update of the panel is over, so it may read the panel.
    pub(crate) fn open_data_sources(&mut self, opening: Opening, cx: &mut Context<Self>) {
        let Some(handle) = self.window else {
            return;
        };
        let snapshot = self.data_sources_snapshot();
        let panel = cx.entity();
        cx.defer(move |cx| {
            handle
                .update(cx, |workspace, window, cx| {
                    DataSourcesDialog::show(panel, snapshot, opening, workspace, window, cx)
                })
                .ok();
        });
    }

    /// Applies the changes of the Data Sources window: the removed connections go first, then
    /// each saved one is added or updated under its id. Returns the id of each saved connection
    /// in order, or `None` for a connection the list no longer has.
    pub(crate) fn apply_data_sources(
        &mut self,
        changes: Vec<SourceChange>,
        connect: bool,
        cx: &mut Context<Self>,
    ) -> Vec<Option<SourceId>> {
        let mut saved = Vec::new();
        for change in changes {
            match change {
                // A connection with an open transaction asks first, as Remove in the tree does.
                SourceChange::Remove(id) => self.remove_source_asked(id, cx),
                SourceChange::Save(edit) => saved.push(self.save_source(*edit, connect, cx)),
            }
        }
        self.save_sources(cx);
        saved
    }

    /// Adds or updates one connection of the list. A connection keeps its id, which names its
    /// console folder and its password. The store of passwords is written only when the
    /// password, the Save password flag or the user changed, so that a rename never removes a
    /// password. A connection the window adds is connected when `connect` is set, as Add was.
    fn save_source(
        &mut self,
        edit: SourceEdit,
        connect: bool,
        cx: &mut Context<Self>,
    ) -> Option<SourceId> {
        let SourceEdit {
            id,
            mut source,
            password,
            save_password,
            save_changed,
            account,
        } = edit;
        // The state of the project keeps no password of an address, whichever caller wrote
        // the edit: the store keeps it.
        source.url = tool_gateway::without_password(&source.url);
        source.name = source.name.trim().to_owned();
        if source.name.is_empty() {
            source.name = source_name(&source.url);
        }
        let typed = password.is_some();
        let mut address_moved = false;
        let (id, added) = match id {
            Some(id) => {
                let index = self.sources.iter().position(|known| known.id == id)?;
                let known = self.sources[index].clone();
                address_moved = known.kind != source.kind
                    || database::points_elsewhere(&known.url, &source.url);
                if known.url != source.url || known.kind != source.kind || known.user != source.user
                {
                    // The address of a live connection is gone: the helper reads a new one on
                    // the next open, and the schema of the old address must not be shown.
                    self.sessions.remove(&id);
                    self.connect_ids.remove(&id);
                    self.tables.remove(&id);
                    self.errors.remove(&id);
                    self.forget_databases(&id);
                }
                if address_moved || known.url != source.url || known.kind != source.kind {
                    // The cached schema belongs to the old address or product.
                    database::forget_schema_cache(&self.state_dir, &id);
                }
                if known.kind != source.kind || known.driver_jar != source.driver_jar {
                    self.driver_failed.remove(&id);
                }
                source.id = id.clone();
                self.sources[index] = source.clone();
                (id, false)
            }
            None => {
                let id = self.unique_id(&source.name);
                source.id = id.clone();
                self.sources.push(source.clone());
                (id, true)
            }
        };
        if let Some(password) = &password {
            if password.expose().is_empty() {
                self.passwords.remove(&id);
            } else {
                self.passwords.insert(id.clone(), password.clone());
                // The password the user typed in the window is the one the next attempt uses.
                self.connect_refused.remove(&id);
            }
        }
        if address_moved && !typed {
            // The password of the old address is not the password of the new one.
            self.passwords.remove(&id);
        }
        if self.secrets.ready() {
            let account_moved = !added && account != source.user;
            if account_moved {
                // The password of the old account is not the password of the new one.
                let mut old = source.clone();
                old.user = account;
                self.forget_password(&old, cx);
            }
            if address_moved && !typed {
                self.forget_password(&source, cx);
            } else if typed || save_changed || account_moved {
                match self.passwords.get(&id).cloned() {
                    Some(password) if save_password => {
                        self.remember_password(&source, password, cx)
                    }
                    _ => self.forget_password(&source, cx),
                }
            }
        }
        if added {
            self.selected = Some(id.clone());
            if connect {
                let password = self
                    .passwords
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| Secret::new(""));
                self.connect_source(source, password, cx);
            }
        }
        Some(id)
    }

    /// Tests a connection as the Data Sources window asks: the helper of its driver starts, is
    /// asked to connect, and its answer is the product of the server or the reason. The helper
    /// is closed with the answer. The password is the typed one, or the one the panel holds.
    pub(crate) fn probe_source(
        &self,
        source: Source,
        password: Option<Secret>,
        cx: &App,
    ) -> Task<Result<String, String>> {
        if let Some(reason) = database::running_parameter(&source.url) {
            return Task::ready(Err(reason));
        }
        if let Some(events) = self.probe_script.clone() {
            return Task::ready(probe_outcome(events));
        }
        if self.driver_missing(&source) {
            return Task::ready(Err(driver_message(&source)));
        }
        let Some(support) = self.support.clone().or_else(support) else {
            return Task::ready(Err(
                "The language support of the Database window is not ready.".to_owned(),
            ));
        };
        let jars = self.jars_of(&source);
        let password = password.unwrap_or_else(|| {
            self.passwords
                .get(&source.id)
                .cloned()
                .unwrap_or_else(|| Secret::new(""))
        });
        cx.background_executor().spawn(async move {
            probe_with_helper(support.helper(&jars), source.url, source.user, password)
        })
    }

    /// The answers a probe gives instead of a helper, for the window tests.
    #[cfg(test)]
    pub(crate) fn set_probe_script_for_test(&mut self, events: Vec<Event>) {
        self.probe_script = Some(events);
    }

    fn unique_id(&self, name: &str) -> SourceId {
        let base = slug(name);
        let mut id = base.clone();
        let mut serial = 2;
        while self.sources.iter().any(|source| source.id.as_str() == id) {
            id = format!("{base}-{serial}");
            serial += 1;
        }
        SourceId::new(id)
    }

    /// Connects a source and then does `then`. A source that is connected does it at once. A
    /// source without a driver is not asked for a password: its notice offers the download, and
    /// the download connects it. A source without a password of the window or of the store asks
    /// for one in a dialog, when it names a user. Every attempt shows its answer in the window
    /// of the source: the notice, the dialog, the status or the error.
    fn connect_then(&mut self, id: SourceId, then: AfterConnect, cx: &mut Context<Self>) {
        if self.sessions.contains_key(&id) || self.scripted.is_some() {
            self.perform_then(id, then, cx);
            return;
        }
        let Some(source) = self.sources.iter().find(|source| source.id == id).cloned() else {
            return;
        };
        self.refresh_catalog();
        self.after_connect.insert(id.clone(), then);
        self.show_attempt_of(&id, cx);
        // The attempt in flight does the new action too, once it has connected.
        if self.connect_ids.contains_key(&id) {
            self.status = Some("Connecting…".into());
            cx.notify();
            return;
        }
        if let Some(reason) = database::running_parameter(&source.url) {
            // An address that runs code on connect is refused before a password is asked.
            self.after_connect.remove(&id);
            self.errors.insert(id, reason);
            cx.notify();
            return;
        }
        if self.driver_missing(&source) || self.driver_failed.contains(&id) {
            // Nothing connects without a driver: the notice names the product and offers the
            // download, and the download connects the source and does what waits.
            cx.notify();
            return;
        }
        if self.connect_refused.contains(&id) {
            // The last attempt was refused: the dialog asks again, whatever the window holds.
            self.connect_or_ask(source, cx);
            return;
        }
        if let Some(password) = self.passwords.get(&id).cloned() {
            self.connect_source(source, password, cx);
            return;
        }
        if !self.secrets.ready() {
            self.connect_or_ask(source, cx);
            return;
        }
        let service = database::service_of(&source.id);
        let account = source.user.clone();
        let store = self.password_store.clone();
        let jobs = self.password_jobs.clone();
        // The store of the system answers in the background; the status shows that the attempt
        // waits for it, so a store that does not answer is not a silent attempt.
        self.status = Some("Connecting…".into());
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let _gate = jobs.gate.lock().unwrap_or_else(|error| error.into_inner());
            store.load(&service, &account)
        });
        cx.spawn(async move |this, cx| {
            let password = job.await;
            this.update(cx, |this, cx| {
                this.status = None;
                // The source may have gone while the store was read.
                if !this.sources.iter().any(|known| known.id == source.id) {
                    cx.notify();
                    return;
                }
                match password {
                    Some(password) => {
                        this.passwords.insert(source.id.clone(), password.clone());
                        this.connect_source(source, password, cx);
                    }
                    None => this.connect_or_ask(source, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// Connects a source with an empty password when it names no user; a source with a user
    /// asks for its password in a dialog.
    fn connect_or_ask(&mut self, source: Source, cx: &mut Context<Self>) {
        if source.user.trim().is_empty() {
            self.connect_source(source, Secret::new(""), cx);
        } else {
            self.ask_password(source, cx);
        }
    }

    /// Shows the dialog that asks for the password of a source over the window. Its Remember
    /// box is offered only when the store of the system can keep passwords.
    fn ask_password(&mut self, source: Source, cx: &mut Context<Self>) {
        let Some(handle) = self.window else {
            self.password_unavailable(&source.id, cx);
            return;
        };
        let panel = cx.weak_entity();
        let remember = self.secrets.ready();
        let id = source.id.clone();
        // The window is busy with the event that asked for the password: the dialog opens
        // once that event is done. A window that cannot take the dialog ends the attempt.
        cx.defer(move |cx| {
            let shown = handle.update(cx, |workspace, window, cx| {
                database_password::PasswordDialog::show(
                    panel.clone(),
                    source.id,
                    source.name,
                    remember,
                    workspace,
                    window,
                    cx,
                )
            });
            if shown.is_err() {
                let _ = panel.update(cx, |this, cx| this.password_unavailable(&id, cx));
            }
        });
    }

    /// The password of a source cannot be asked: the attempt ends with the reason under the
    /// source, and the next attempt asks again.
    fn password_unavailable(&mut self, id: &SourceId, cx: &mut Context<Self>) {
        self.after_connect.remove(id);
        self.errors.insert(
            id.clone(),
            "The password dialog could not open. Connect the source again.".into(),
        );
        cx.notify();
    }

    /// Selects the source whose attempt answers now, so that its notice, its status and its
    /// error show in the window.
    fn show_attempt_of(&mut self, id: &SourceId, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(id) {
            cx.notify();
        } else {
            self.select(id.clone(), cx);
        }
    }

    /// The password the dialog gave: the source connects with it. The password stays for the
    /// session, and goes to the store of the system when the user asked for it.
    pub(crate) fn password_answered(
        &mut self,
        id: SourceId,
        password: String,
        remember: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.sources.iter().find(|source| source.id == id).cloned() else {
            return;
        };
        let secret = Secret::new(password);
        self.passwords.insert(id, secret.clone());
        if remember && self.secrets.ready() {
            self.remember_password(&source, secret.clone(), cx);
        }
        self.connect_source(source, secret, cx);
    }

    /// The dialog closed without a password: what waited for the connection is dropped, and the
    /// window says so. The next attempt asks again.
    pub(crate) fn password_cancelled(&mut self, id: &SourceId, cx: &mut Context<Self>) {
        self.after_connect.remove(id);
        self.status = Some("The connection was cancelled.".into());
        cx.notify();
    }

    /// Does what a source waited for once it is connected.
    fn perform_then(&mut self, id: SourceId, then: AfterConnect, cx: &mut Context<Self>) {
        self.perform_then_in(id, None, then, cx);
    }

    /// Does what a source or one of its databases waited for once it is connected.
    fn perform_then_in(
        &mut self,
        id: SourceId,
        database: Option<&str>,
        then: AfterConnect,
        cx: &mut Context<Self>,
    ) {
        match then {
            AfterConnect::None => {}
            AfterConnect::Schema => {
                if database.is_none() {
                    self.request_schema(id, cx);
                }
            }
            AfterConnect::Run {
                text,
                max_rows,
                stop_on_error,
                guard,
            } => self.start_queue(id, database, text, max_rows, stop_on_error, guard, cx),
        }
    }

    /// Starts a helper of a database of the source and does `then` once it is connected,
    /// without reading the schema of the source or changing its tree.
    fn connect_database_then(
        &mut self,
        source: SourceId,
        database: String,
        then: AfterConnect,
        cx: &mut Context<Self>,
    ) {
        let key = (source.clone(), database.clone());
        if self.database_sessions.contains_key(&key) {
            self.perform_then_in(source, Some(database.as_str()), then, cx);
            return;
        }
        self.database_after_connect
            .entry(key.clone())
            .or_default()
            .push(then);
        self.connect_database_for_tree(source, database, cx);
    }

    /// The pointer of a drag of the divider: the tree takes the width the pointer shows, between
    /// its narrowest and what the console leaves.
    fn drag_tree(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let Some(drag) = self.tree_drag else {
            return;
        };
        let most = (f32::from(window.viewport_size().width) - RIGHT_MIN).max(TREE_MIN);
        let width = drag.value + f32::from(event.position.x) - drag.start;
        self.tree_width = Some(width.clamp(TREE_MIN, most));
        cx.notify();
    }

    /// The end of a drag of the divider: the width is kept with the sources.
    fn end_tree_drag(&mut self, cx: &mut Context<Self>) {
        if self.tree_drag.take().is_some() {
            self.save_sources(cx);
            cx.notify();
        }
    }

    /// The width of the tree while the user has not dragged it: the longest name of a source
    /// or of a schema, with the marks of its row, and never less than `TREE_MIN`.
    fn default_tree_width(&self, window: &mut Window, theme: &Theme) -> f32 {
        let longest = database_tree::entries(&self.tree_input())
            .iter()
            .filter(|entry| {
                matches!(
                    entry.kind,
                    database_tree::Kind::Source
                        | database_tree::Kind::Database
                        | database_tree::Kind::Schema
                )
            })
            .map(|entry| {
                let indent = entry.depth as f32 * 19.;
                text_width(window, &entry.label, theme.text) + indent + TREE_ROW_CHROME
            })
            .fold(0., f32::max);
        longest.max(TREE_MIN)
    }

    /// The key that copies the cell, as the panel reads it: Ctrl+C, or Cmd+C on macOS.
    /// The Copy Cell button names it in its tooltip.
    pub(crate) fn copy_cell_key() -> String {
        let text = if cfg!(target_os = "macos") {
            "cmd-c"
        } else {
            "ctrl-c"
        };
        keymap::shortcut_label(text, keymap::platform())
    }

    fn copy_cell(&mut self, cx: &mut Context<Self>) {
        let Some((row, column)) = self.selected_cell else {
            return;
        };
        let Some(result) = self.active().and_then(|tab| tab.result.as_ref()) else {
            return;
        };
        let Some(value) = result.rows.get(row).and_then(|row| row.get(column)) else {
            return;
        };
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(value_text(value)));
    }

    fn copy_row(&mut self, cx: &mut Context<Self>) {
        let Some((row, _)) = self.selected_cell else {
            return;
        };
        let Some(result) = self.active().and_then(|tab| tab.result.as_ref()) else {
            return;
        };
        let Some(values) = result.rows.get(row) else {
            return;
        };
        let text = values.iter().map(value_text).collect::<Vec<_>>().join("\t");
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(text));
    }

    /// Whether a cell of the result is selected, so the copy buttons have something to copy.
    fn copy_ready(&self) -> bool {
        let Some((row, column)) = self.selected_cell else {
            return false;
        };
        self.active()
            .and_then(|tab| tab.result.as_ref())
            .and_then(|result| result.rows.get(row))
            .is_some_and(|values| values.get(column).is_some())
    }

    fn sort_by(&mut self, column: usize, cx: &mut Context<Self>) {
        let ascending = !matches!(self.sort, Some((sorted, true)) if sorted == column);
        let Some(result) = self.active_mut().and_then(|tab| tab.result.as_mut()) else {
            return;
        };
        result.rows.sort_by(|left, right| {
            let left = left.get(column);
            let right = right.get(column);
            compare_values(left, right, ascending)
        });
        self.sort = Some((column, ascending));
        self.selected_cell = None;
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Ctrl+F over the result filters its loaded rows; over the tree it opens the filter
        // of the tree, as the filter buttons do.
        if event.keystroke.key == "f"
            && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.shift
            && self.focus.is_focused(window)
        {
            if self.result_has_rows() {
                self.toggle_result_filter(cx);
            } else {
                self.toggle_tree_filter(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        // The filter field of the result takes the keys while it is open.
        if self.result_filter_open {
            if event.keystroke.key == "escape" {
                self.close_result_filter(cx);
                cx.stop_propagation();
                return;
            }
            if self.result_filter.key_with_clipboard(event, false, cx) {
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        // The filter field of the tree takes the keys while it is open. Enter opens the data
        // of the first matching table; Escape is the Dismiss action of the render, which
        // closes the field.
        if self.tree_filter_open {
            match event.keystroke.key.as_str() {
                "enter" => {
                    if let Some((source, database, table)) = self.first_tree_match() {
                        self.open_data_in(source, database, table, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {
                    if self.tree_filter.key_with_clipboard(event, false, cx) {
                        self.reveal_first_tree_match(cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                }
            }
        }
        let stroke = &event.keystroke;
        // Typing over the tree opens its filter with the typed character, as in the IDE.
        // A printable key without Ctrl, Alt or Platform starts the filter; Shift stays for
        // capitals. Enter, Escape, the arrows and the F-keys have no printable character and
        // remain the keys of the tree.
        if self.tree_keys_apply(window)
            && !stroke.modifiers.control
            && !stroke.modifiers.alt
            && !stroke.modifiers.platform
            && let Some(text) = stroke.key_char.as_deref()
            && text.chars().count() == 1
            && !text.chars().any(char::is_control)
        {
            self.tree_filter_open = true;
            self.tree_filter.key_with_clipboard(event, false, cx);
            self.reveal_first_tree_match(cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        // F4 is Edit Source: the connection the tree shows selected opens in the Data Sources window.
        if stroke.key == "f4"
            && !stroke.modifiers.control
            && !stroke.modifiers.alt
            && !stroke.modifiers.shift
            && !stroke.modifiers.platform
        {
            if let Some(source) = self.selected.clone() {
                self.open_data_sources(Opening::Edit(source), cx);
                cx.stop_propagation();
            }
            return;
        }
        if (stroke.modifiers.control || stroke.modifiers.platform) && stroke.key == "f2" {
            self.stop(cx);
            cx.stop_propagation();
            return;
        }
        if (stroke.modifiers.control || stroke.modifiers.platform) && stroke.key == "c" {
            // A selected cell of the result copies its value. Without one, the panel with the
            // focus copies the name of the row the tree cursor is on.
            if self.copy_ready() {
                self.copy_cell(cx);
            } else if self.focus.is_focused(window) {
                self.copy_tree_name(cx);
            }
            cx.stop_propagation();
        }
    }

    /// The tree of the window: the migrations, then the sources with their schemas, groups,
    /// tables and the parts of the open tables, as `database_tree` builds them.
    fn tree(&mut self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        rows.extend(self.migration_rows(theme, cx));
        if self.sources.is_empty() {
            // The empty state of the list: the text and the action that opens a new source.
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(SPACE_S))
                    .py(px(SPACE_M))
                    .text_color(theme.text_muted)
                    .child("No data sources")
                    .child(
                        div()
                            .id("database-empty-create")
                            .debug_selector(|| "database-empty-create".to_owned())
                            .cursor_pointer()
                            .text_color(theme.accent)
                            .child("Create data source (Alt+Insert)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_data_sources(Opening::New, cx)
                            })),
                    )
                    .into_any_element(),
            );
        }
        let entries = database_tree::entries(&self.tree_input());
        let paths = database_tree::paths(&entries);
        let cursor = self.tree_cursor_index(&entries, &paths);
        for (index, entry) in entries.into_iter().enumerate() {
            let focused = cursor == Some(index);
            if focused && std::mem::take(&mut self.tree_reveal) {
                // A key moved the cursor: the row scrolls into view on this frame.
                self.tree_scroll.scroll_to_item(rows.len());
            }
            rows.push(self.tree_row_element(
                entry,
                paths[index].clone(),
                index,
                focused,
                theme,
                cx,
            ));
        }
        scrollable(
            "database-tree",
            &self.tree_scroll,
            div()
                .id("database-tree")
                .flex()
                .flex_col()
                .px(px(SPACE_XS))
                .overflow_y_scroll()
                .track_scroll(&self.tree_scroll)
                .children(rows),
            theme,
            window,
            cx,
        )
        .into_any_element()
    }

    /// What the tree is built from, as the state of this window holds it.
    fn tree_input(&self) -> database_tree::Input<'_> {
        database_tree::Input {
            sources: &self.sources,
            tables: &self.tables,
            databases: &self.server_databases,
            database_tables: &self.database_tables,
            database_loading: &self.database_loading,
            database_errors: &self.database_errors,
            loading: &self.schema_loading,
            folded: &self.folded,
            unfolded: &self.unfolded,
            expanded: &self.expanded,
            show_system: self.show_system_schemas,
            filter: &self.tree_filter.text,
        }
    }

    /// One row of the tree. The rows share the row of the tree widgets of the window, so they
    /// have one height, one indent per level and a full-width selection.
    fn tree_row_element(
        &self,
        entry: database_tree::Entry,
        path: Vec<String>,
        index: usize,
        focused: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if entry.kind == database_tree::Kind::Notice {
            // The line keeps the height and the indent of the rows around it.
            return div()
                .h(px(ROW_HEIGHT))
                .pl(px(entry.depth as f32 * 19. + ROW_PADDING_X))
                .flex()
                .items_center()
                .text_color(theme.text_muted)
                .child(entry.label)
                .into_any_element();
        }
        let row = TreeRow {
            id: entry.id.clone().into(),
            depth: entry.depth,
            label: entry.label.clone().into(),
            hint: entry.hint.clone().map(Into::into),
            icon: entry.icon,
            expandable: entry.expandable,
            open: entry.open,
            selected: focused,
        };
        let placement = match entry.hint_at {
            database_tree::HintAt::AfterLabel => HintPlacement::AfterLabel,
            database_tree::HintAt::Cut => HintPlacement::Cut,
            database_tree::HintAt::End => HintPlacement::End,
        };
        // A row that can open takes a press on its chevron: the press folds or opens it.
        let chevron = entry.expandable.then(|| {
            let action = entry.action.clone();
            let on_chevron: ChevronClick =
                Rc::new(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.tree_toggle(&action, cx)
                }));
            on_chevron
        });
        let element = tree_row_placed(row, placement, chevron, theme);
        // The state of the connection is the mark at the right edge of a source, and the
        // marks before it name the color of its tag and its read-only flag.
        let element = match &entry.action {
            database_tree::Action::Source(source) if entry.kind == database_tree::Kind::Source => {
                let connected = self.sessions.contains_key(source);
                let marks = safety_badge(
                    self.safety_for(source),
                    &format!("database-source-{source}"),
                    theme,
                );
                element.children(marks).child(
                    div()
                        .ml(px(SPACE_XS))
                        .flex_none()
                        // A connected source shows a green dot, as a passed state does.
                        .text_color(if connected {
                            theme.success
                        } else {
                            theme.text_muted
                        })
                        .child(if connected { "●" } else { "○" }),
                )
            }
            _ => element,
        };
        let name = entry.id.clone();
        let click = entry.action.clone();
        element
            .debug_selector(move || name)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.tree_click(&click, path.clone(), event.click_count(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.tree_menu_at(index, event.position, cx);
                }),
            )
            .into_any_element()
    }

    /// A click on a row of the tree. A source is selected, and a double click opens its
    /// console. A folder or a schema is folded or opened. A table is opened in the tree by
    /// a click, and a double click shows its rows.
    fn tree_click(
        &mut self,
        action: &database_tree::Action,
        path: Vec<String>,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The row the user clicked is the cursor, so the keys go on from it, and the tree has
        // the selection instead of a cell of the result.
        self.tree_cursor = Some(path);
        self.selected_cell = None;
        match action {
            database_tree::Action::Source(source) => {
                self.select(source.clone(), cx);
                if clicks >= 2 {
                    self.open_console(source.clone(), window, cx);
                }
            }
            database_tree::Action::Fold(fold) => {
                let open = database_tree::is_open(fold, &self.folded, &self.unfolded);
                self.set_fold(fold.clone(), !open);
                cx.notify();
            }
            database_tree::Action::Table {
                source,
                database,
                table,
            } => {
                if clicks >= 2 {
                    self.open_data_in(source.clone(), database.clone(), table.clone(), window, cx);
                }
                // A single click only selects the row: the columns of a table open by its
                // chevron or by the Right key, as in the IDE.
                cx.notify();
            }
            database_tree::Action::Database { source, database } => {
                let open = self.database_tree_open(source, database);
                self.set_database_fold(source.clone(), database.clone(), !open);
                if !open {
                    self.connect_database_for_tree(source.clone(), database.clone(), cx);
                }
                cx.notify();
            }
            database_tree::Action::None => {}
        }
    }

    /// Whether the keys of the tree apply now: the panel has the focus itself, and no field or
    /// dialog of the window takes the keys. The actions of the window run before the panel
    /// sees a key, so a key that belongs to another part of the window goes on to it.
    fn tree_keys_apply(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
            && self.params_ask.is_none()
            && self.export_dialog.is_none()
            && self.manage.is_none()
            && !self.tree_filter_open
            && !self.result_filter_open
    }

    /// A key of the tree. Up, Down, Home and End move the cursor over the rows. Right opens a
    /// folded row, or goes to the first child of an open one; Left folds an open row, or goes
    /// to the parent. Enter folds a row or opens a table, as the chevron and a double click
    /// do. Ctrl+Shift+F10 is always taken here, so the run configuration never gets it.
    fn tree_key(&mut self, key: TreeKey, window: &mut Window, cx: &mut Context<Self>) {
        if key != TreeKey::Console && !self.tree_keys_apply(window) {
            cx.propagate();
            return;
        }
        // The tree takes the keyboard, so the cell of the result is no longer the selection.
        self.selected_cell = None;
        let rows = database_tree::entries(&self.tree_input());
        let paths = database_tree::paths(&rows);
        let current = self.tree_cursor_index(&rows, &paths);
        match key {
            TreeKey::Previous | TreeKey::Next | TreeKey::First | TreeKey::Last => {
                if let Some(index) = current.and_then(|index| tree_step(&rows, index, key)) {
                    self.move_tree_cursor(index, &rows, &paths, cx);
                }
            }
            TreeKey::Expand => {
                let Some(index) = current else {
                    return;
                };
                let row = &rows[index];
                if row.expandable && !row.open {
                    self.tree_toggle(&row.action, cx);
                } else if row.expandable
                    && let Some(child) = tree_child(&rows, index)
                {
                    self.move_tree_cursor(child, &rows, &paths, cx);
                }
            }
            TreeKey::Collapse => {
                let Some(index) = current else {
                    return;
                };
                let row = &rows[index];
                if row.expandable && row.open {
                    self.tree_toggle(&row.action, cx);
                } else if let Some(parent) = tree_parent(&rows, index) {
                    self.move_tree_cursor(parent, &rows, &paths, cx);
                }
            }
            TreeKey::Open => {
                let Some(index) = current else {
                    return;
                };
                let row = &rows[index];
                match &row.action {
                    database_tree::Action::Table {
                        source,
                        database,
                        table,
                    } => self.open_data_in(
                        source.clone(),
                        database.clone(),
                        table.clone(),
                        window,
                        cx,
                    ),
                    action if row.expandable => self.tree_toggle(action, cx),
                    _ => {}
                }
            }
            TreeKey::Console => {
                // The console of the source of the row, or else of the selected source.
                let source = current
                    .and_then(|index| rows[index].action.source().cloned())
                    .or_else(|| self.selected.clone());
                if let Some(source) = source {
                    self.open_console(source, window, cx);
                }
            }
            TreeKey::NewSource => self.open_data_sources(Opening::New, cx),
            TreeKey::Delete => {
                if let Some(index) = current {
                    self.delete_of_row(&rows, index, cx);
                }
            }
            TreeKey::Rename => {
                let Some(index) = current else {
                    return;
                };
                let action = rows[index].action.clone();
                self.rename_of_row(&action, cx);
            }
            TreeKey::QuickDoc => {
                let Some(index) = current else {
                    return;
                };
                if let Some(target) = self.quick_doc_target_for_row(&rows, index) {
                    self.show_quick_doc(target, window, cx);
                }
            }
            TreeKey::Refresh => {
                // The source of the row under the cursor, or else the selected source.
                let source = current
                    .and_then(|index| rows[index].action.source().cloned())
                    .or_else(|| self.selected.clone());
                if let Some(source) = source {
                    self.refresh_source_schema(Some(source), cx);
                }
            }
        }
    }

    /// Moves the cursor to a row and has the tree scroll to it. A row of another source selects
    /// that source, as a click on the row does.
    fn move_tree_cursor(
        &mut self,
        index: usize,
        rows: &[database_tree::Entry],
        paths: &[Vec<String>],
        cx: &mut Context<Self>,
    ) {
        self.tree_cursor = Some(paths[index].clone());
        self.tree_reveal = true;
        if let Some(source) = rows[index].action.source()
            && self.selected.as_ref() != Some(source)
        {
            let source = source.clone();
            self.select(source, cx);
        }
        cx.notify();
    }

    /// The index of the row the cursor is on. Without a cursor, or when its row is gone, the row
    /// of the selected source stands for it, and the first row when no source is selected.
    fn tree_cursor_index(
        &self,
        rows: &[database_tree::Entry],
        paths: &[Vec<String>],
    ) -> Option<usize> {
        if let Some(cursor) = &self.tree_cursor
            && let Some(index) = paths.iter().position(|path| path == cursor)
        {
            return Some(index);
        }
        let selected = self.selected.as_ref();
        rows.iter()
            .position(|row| {
                matches!(&row.action, database_tree::Action::Source(source) if Some(source) == selected)
            })
            .or_else(|| (!rows.is_empty()).then_some(0))
    }

    /// Copies the name of the row the cursor is on, as Ctrl+C does with the tree in focus.
    fn copy_tree_name(&self, cx: &mut Context<Self>) {
        let rows = database_tree::entries(&self.tree_input());
        let paths = database_tree::paths(&rows);
        let Some(index) = self.tree_cursor_index(&rows, &paths) else {
            return;
        };
        cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(rows[index].label.clone()));
    }

    /// A press on the chevron of a row: the row folds or opens as a click on a folded node
    /// does. A source that opens connects, unless it is connected already.
    fn tree_toggle(&mut self, action: &database_tree::Action, cx: &mut Context<Self>) {
        match action {
            database_tree::Action::Source(source) => {
                let fold = Fold::Source(source.clone());
                let open = database_tree::is_open(&fold, &self.folded, &self.unfolded);
                self.set_fold(fold, !open);
                if !open && !self.sessions.contains_key(source) {
                    let then = if self.schema_loaded.contains(source) {
                        AfterConnect::None
                    } else {
                        AfterConnect::Schema
                    };
                    self.connect_then(source.clone(), then, cx);
                } else if !open
                    && !self.schema_loaded.contains(source)
                    && !self.schema_loading.contains(source)
                    && !self.schema_staged.contains_key(source)
                {
                    // A cached schema shows at once; refresh it in the background once.
                    self.request_schema(source.clone(), cx);
                }
            }
            database_tree::Action::Database { source, database } => {
                let open = self.database_tree_open(source, database);
                self.set_database_fold(source.clone(), database.clone(), !open);
                if !open {
                    self.connect_database_for_tree(source.clone(), database.clone(), cx);
                }
            }
            database_tree::Action::Fold(fold) => {
                let open = database_tree::is_open(fold, &self.folded, &self.unfolded);
                self.set_fold(fold.clone(), !open);
            }
            database_tree::Action::Table { source, table, .. } => self.toggle_table(
                source.clone(),
                (table.schema.clone(), table.name.clone()),
                cx,
            ),
            database_tree::Action::None => {}
        }
        cx.notify();
    }

    /// The menu of a row of the tree: a source, a schema, a table, or the documentation of
    /// a table, a column, an index or a foreign key.
    fn tree_menu_at(&mut self, index: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        let rows = database_tree::entries(&self.tree_input());
        let Some(row) = rows.get(index) else {
            return;
        };
        match &row.action {
            database_tree::Action::Source(source) => {
                self.select(source.clone(), cx);
                if let Some(known) = self
                    .sources
                    .iter()
                    .find(|known| known.id == *source)
                    .cloned()
                {
                    self.source_menu(known, position, cx);
                }
                return;
            }
            database_tree::Action::Database { source, database } => {
                self.select(source.clone(), cx);
                self.database_node_menu(source.clone(), database.clone(), position, cx);
                return;
            }
            database_tree::Action::Fold(database_tree::Fold::Schema { source, schema }) => {
                let database = database_before_row(&rows, index, source);
                self.select(source.clone(), cx);
                self.schema_node_menu(source.clone(), database, schema.clone(), position, cx);
                return;
            }
            database_tree::Action::Table {
                source,
                database,
                table,
            } => {
                self.table_menu(
                    source.clone(),
                    database.clone(),
                    table.clone(),
                    position,
                    cx,
                );
                return;
            }
            _ => {}
        }
        if row.kind == database_tree::Kind::Index
            && let Some((source, database, table, index)) = self.index_target_for_row(&rows, index)
        {
            self.index_menu(source, database, table, index, position, cx);
            return;
        }
        if let Some(target) = self.quick_doc_target_for_row(&rows, index) {
            self.quick_doc_menu(target, position, cx);
        }
    }

    /// The menu of an index row of the tree: its documentation, its rename and its drop.
    fn index_menu(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: Table,
        index: Index,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity();
        let dialect = self.dialect_of(&source);
        let source_name = self
            .sources
            .iter()
            .find(|known| known.id == source)
            .map_or_else(|| source.as_str().to_owned(), |known| known.name.clone());
        let quick_target = QuickDocTarget::Index {
            source_name,
            database: database.clone(),
            table: table.clone(),
            index: index.clone(),
            dialect,
        };
        let quick = panel.clone();
        let quick_entry = MenuEntry::new("Quick Documentation", move |window, cx| {
            quick.update(cx, |panel, cx| {
                panel.show_quick_doc(quick_target.clone(), window, cx)
            });
        })
        .shortcut("Ctrl+Q");
        let rename = panel.clone();
        let rename_source = source.clone();
        let rename_database = database.clone();
        let rename_table = table.clone();
        let rename_index = index.clone();
        let rename_entry = MenuEntry::new("Rename Index…", move |_window, cx| {
            rename.update(cx, |panel, cx| {
                let dialect = panel.dialect_of(&rename_source);
                let source = rename_source.clone();
                let database = rename_database.clone();
                let table = rename_table.clone();
                let index = rename_index.clone();
                panel.show_modal_later(cx, move |_panel, workspace, window, cx| {
                    RenameIndexModal::show(
                        source, database, table, index, dialect, workspace, window, cx,
                    );
                });
            });
        });
        let drop = panel;
        let drop_source = source;
        let drop_database = database;
        let drop_table = table;
        let drop_index = index;
        let drop_entry = MenuEntry::new("Drop Index…", move |_window, cx| {
            drop.update(cx, |panel, cx| {
                panel.open_drop_index(
                    drop_source.clone(),
                    drop_database.clone(),
                    drop_table.clone(),
                    drop_index.clone(),
                    cx,
                );
            });
        });
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, vec![quick_entry, rename_entry, drop_entry], cx)
        });
    }

    /// The source, database, table and index of an index row of the tree.
    fn index_target_for_row(
        &self,
        rows: &[database_tree::Entry],
        index: usize,
    ) -> Option<(SourceId, Option<String>, Table, Index)> {
        let row = rows.get(index)?;
        if row.kind != database_tree::Kind::Index {
            return None;
        }
        let (source, database, table) =
            (0..=index).rev().find_map(|at| match &rows[at].action {
                database_tree::Action::Table {
                    source,
                    database,
                    table,
                } => Some((source.clone(), database.clone(), table.clone())),
                _ => None,
            })?;
        let index = table
            .indexes
            .iter()
            .find(|index| index.name == row.label)?
            .clone();
        Some((source, database, table, index))
    }

    /// The menu of a schema node: a query console on its database, its rename and its drop,
    /// each with the statement the form previews before anything runs, and the diagram and
    /// the compare of its tables.
    fn schema_node_menu(
        &mut self,
        source: SourceId,
        database: Option<String>,
        schema: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if schema.is_empty() {
            return;
        }
        let panel = cx.entity();
        let new_console = panel.clone();
        let new_console_source = source.clone();
        let new_console_database = database.clone();
        let open_console = panel.clone();
        let open_console_source = source.clone();
        let open_console_database = database.clone();
        let rename = panel.clone();
        let rename_source = source.clone();
        let rename_database = database.clone();
        let rename_schema = schema.clone();
        let create = panel.clone();
        let create_source = source.clone();
        let create_schema = schema.clone();
        let create_view = panel.clone();
        let view_source = source.clone();
        let view_schema = schema.clone();
        let create_sequence = panel.clone();
        let sequence_source = source.clone();
        let sequence_schema = schema.clone();
        let create_function = panel.clone();
        let function_source = source.clone();
        let function_schema = schema.clone();
        let create_procedure = panel.clone();
        let procedure_source = source.clone();
        let procedure_schema = schema.clone();
        let drop = panel;
        let drop_source = source.clone();
        let drop_database = database.clone();
        let drop_schema = schema.clone();
        let diagram = cx.entity();
        let diagram_source = source.clone();
        let diagram_database = database.clone();
        let diagram_schema = schema.clone();
        let compare = cx.entity();
        let compare_source = source.clone();
        let compare_database = database;
        let entries = vec![
            MenuEntry::new("New Query Console", move |window, cx| {
                new_console.update(cx, |panel, cx| {
                    panel.new_console_tab(
                        new_console_source.clone(),
                        new_console_database.clone(),
                        None,
                        window,
                        cx,
                    )
                });
            }),
            MenuEntry::new("Open Console", move |window, cx| {
                open_console.update(cx, |panel, cx| {
                    panel.open_or_create_console_in(
                        open_console_source.clone(),
                        open_console_database.clone(),
                        window,
                        cx,
                    )
                });
            }),
            MenuEntry::separator(),
            MenuEntry::new("New Table…", move |_window, cx| {
                create.update(cx, |panel, cx| {
                    let dialect = panel.dialect_of(&create_source);
                    let source = create_source.clone();
                    let schema = create_schema.clone();
                    panel.show_modal_later(cx, move |_panel, workspace, window, cx| {
                        ModifyTableDialog::show_new(source, schema, dialect, workspace, window, cx);
                    });
                });
            })
            .icon("general/add"),
            MenuEntry::new("New View…", move |_window, cx| {
                create_view.update(cx, |panel, cx| {
                    let dialect = panel.dialect_of(&view_source);
                    let source = view_source.clone();
                    let schema = view_schema.clone();
                    panel.show_modal_later(cx, move |_panel, workspace, window, cx| {
                        CreateViewModal::show(source, schema, dialect, workspace, window, cx);
                    });
                });
            })
            .icon("general/add"),
            MenuEntry::new("New Sequence…", move |_window, cx| {
                create_sequence.update(cx, |panel, cx| {
                    let dialect = panel.dialect_of(&sequence_source);
                    let source = sequence_source.clone();
                    let schema = sequence_schema.clone();
                    panel.show_modal_later(cx, move |_panel, workspace, window, cx| {
                        CreateSequenceModal::show(source, schema, dialect, workspace, window, cx);
                    });
                });
            })
            .icon("general/add"),
            MenuEntry::new("New Function…", move |_window, cx| {
                create_function.update(cx, |panel, cx| {
                    let dialect = panel.dialect_of(&function_source);
                    let source = function_source.clone();
                    let schema = function_schema.clone();
                    panel.show_modal_later(cx, move |_panel, workspace, window, cx| {
                        CreateRoutineModal::show(
                            source,
                            schema,
                            dialect,
                            database::RoutineKind::Function,
                            workspace,
                            window,
                            cx,
                        );
                    });
                });
            })
            .icon("general/add"),
            MenuEntry::new("New Procedure…", move |_window, cx| {
                create_procedure.update(cx, |panel, cx| {
                    let dialect = panel.dialect_of(&procedure_source);
                    let source = procedure_source.clone();
                    let schema = procedure_schema.clone();
                    panel.show_modal_later(cx, move |_panel, workspace, window, cx| {
                        CreateRoutineModal::show(
                            source,
                            schema,
                            dialect,
                            database::RoutineKind::Procedure,
                            workspace,
                            window,
                            cx,
                        );
                    });
                });
            })
            .icon("general/add"),
            MenuEntry::new("Rename Schema…", move |_, cx| {
                rename.update(cx, |panel, cx| {
                    panel.open_manage(
                        rename_source.clone(),
                        ManageKind::RenameSchema,
                        rename_schema.clone(),
                        rename_database.clone(),
                        cx,
                    )
                });
            })
            .shortcut("Shift+F6")
            .keys("shift-f6"),
            MenuEntry::new("Drop Schema…", move |_, cx| {
                drop.update(cx, |panel, cx| {
                    panel.open_manage(
                        drop_source.clone(),
                        ManageKind::DropSchema,
                        drop_schema.clone(),
                        drop_database.clone(),
                        cx,
                    )
                });
            }),
            MenuEntry::separator(),
            MenuEntry::new("Show Diagram…", move |window, cx| {
                diagram.update(cx, |panel, cx| {
                    panel.show_schema_diagram(
                        diagram_source.clone(),
                        diagram_database.clone(),
                        Some(diagram_schema.clone()),
                        window,
                        cx,
                    )
                });
            }),
            MenuEntry::new("Compare Schema With…", move |window, cx| {
                compare.update(cx, |panel, cx| {
                    panel.open_compare(compare_source.clone(), compare_database.clone(), window, cx)
                });
            }),
        ];
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// The menu of a database node: a query console on it, a new schema in it, its rename and
    /// its drop, the diagram of all its tables and the compare of its schema.
    fn database_node_menu(
        &mut self,
        source: SourceId,
        database: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let create_schema = cx.entity();
        let create_source = source.clone();
        let create_database = database.clone();
        let new_console = cx.entity();
        let new_console_source = source.clone();
        let new_console_database = database.clone();
        let open_console = cx.entity();
        let open_console_source = source.clone();
        let open_console_database = database.clone();
        let rename = cx.entity();
        let rename_source = source.clone();
        let rename_database = database.clone();
        let drop = cx.entity();
        let drop_source = source.clone();
        let drop_database = database.clone();
        let diagram = cx.entity();
        let diagram_source = source.clone();
        let diagram_database = database.clone();
        let compare = cx.entity();
        let compare_source = source;
        let compare_database = database;
        let entries = vec![
            MenuEntry::new("New Query Console", move |window, cx| {
                new_console.update(cx, |panel, cx| {
                    panel.new_console_tab(
                        new_console_source.clone(),
                        Some(new_console_database.clone()),
                        None,
                        window,
                        cx,
                    )
                });
            }),
            MenuEntry::new("Open Console", move |window, cx| {
                open_console.update(cx, |panel, cx| {
                    panel.open_or_create_console_in(
                        open_console_source.clone(),
                        Some(open_console_database.clone()),
                        window,
                        cx,
                    )
                });
            }),
            MenuEntry::separator(),
            MenuEntry::new("New Schema…", move |_, cx| {
                create_schema.update(cx, |panel, cx| {
                    panel.open_manage(
                        create_source.clone(),
                        ManageKind::CreateSchema,
                        String::new(),
                        Some(create_database.clone()),
                        cx,
                    )
                });
            })
            .icon("general/add"),
            MenuEntry::new("Rename Database…", move |_, cx| {
                rename.update(cx, |panel, cx| {
                    panel.open_manage(
                        rename_source.clone(),
                        ManageKind::RenameDatabase,
                        rename_database.clone(),
                        None,
                        cx,
                    )
                });
            }),
            MenuEntry::new("Drop Database…", move |_, cx| {
                drop.update(cx, |panel, cx| {
                    panel.open_manage(
                        drop_source.clone(),
                        ManageKind::DropDatabase,
                        drop_database.clone(),
                        None,
                        cx,
                    )
                });
            }),
            MenuEntry::separator(),
            MenuEntry::new("Show Diagram…", move |window, cx| {
                diagram.update(cx, |panel, cx| {
                    panel.show_schema_diagram(
                        diagram_source.clone(),
                        Some(diagram_database.clone()),
                        None,
                        window,
                        cx,
                    )
                });
            }),
            MenuEntry::new("Compare Schema With…", move |window, cx| {
                compare.update(cx, |panel, cx| {
                    panel.open_compare(
                        compare_source.clone(),
                        Some(compare_database.clone()),
                        window,
                        cx,
                    )
                });
            }),
        ];
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// Whether the database node of a source is open, as the tree draws it: the database of
    /// the address starts open, and the others open when the user asks for them.
    fn database_tree_open(&self, source: &SourceId, database: &str) -> bool {
        let current = self
            .sources
            .iter()
            .find(|known| &known.id == source)
            .and_then(|known| database_name_of_url(&known.url));
        database_tree::database_is_open(
            source,
            database,
            current.as_deref(),
            &self.folded,
            &self.unfolded,
        )
    }

    /// Folds or opens a database node, keeping its state where the tree reads it.
    fn set_database_fold(&mut self, source: SourceId, database: String, open: bool) {
        let current = self
            .sources
            .iter()
            .find(|known| known.id == source)
            .and_then(|known| database_name_of_url(&known.url));
        let is_current = current
            .as_deref()
            .is_some_and(|current| current.eq_ignore_ascii_case(&database));
        let fold = database_tree::Fold::Database { source, database };
        if is_current {
            if open {
                self.folded.remove(&fold);
            } else {
                self.folded.insert(fold);
            }
        } else if open {
            self.unfolded.insert(fold);
        } else {
            self.unfolded.remove(&fold);
        }
    }

    /// Opens or folds a node of the tree. The keys and the indexes of a table start folded,
    /// so the sets keep what the user changed from the first state of each node.
    fn set_fold(&mut self, fold: database_tree::Fold, open: bool) {
        if fold.open_at_first() {
            if open {
                self.folded.remove(&fold);
            } else {
                self.folded.insert(fold);
            }
        } else if open {
            self.unfolded.insert(fold);
        } else {
            self.unfolded.remove(&fold);
        }
    }

    /// Folds the whole tree: the sources close, and the schemas and the groups of their tables
    /// fold. A source opens again by its chevron.
    fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
        self.unfolded.clear();
        self.folded.clear();
        for (source, databases) in &self.server_databases {
            for database in databases {
                self.folded.insert(database_tree::Fold::Database {
                    source: source.clone(),
                    database: database.clone(),
                });
            }
        }
        for (source, tables) in &self.tables {
            for table in tables {
                self.folded.insert(database_tree::Fold::Schema {
                    source: source.clone(),
                    schema: table.schema.clone(),
                });
                let group = if table.kind == TableKind::View {
                    "views"
                } else {
                    "tables"
                };
                self.folded.insert(database_tree::Fold::Group {
                    source: source.clone(),
                    schema: table.schema.clone(),
                    group,
                });
            }
        }
        cx.notify();
    }

    /// Opens the filter field over the tree, or closes it and drops its text.
    fn toggle_tree_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree_filter_open {
            self.close_tree_filter(cx);
            return;
        }
        self.tree_filter_open = true;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Closes the filter field; the tree lists every table again.
    fn close_tree_filter(&mut self, cx: &mut Context<Self>) {
        self.tree_filter_open = false;
        self.tree_filter = TextField::default();
        cx.notify();
    }

    /// Whether the active result holds rows the filter can hide.
    fn result_has_rows(&self) -> bool {
        self.active()
            .and_then(|tab| tab.result.as_ref())
            .is_some_and(|result| !result.columns.is_empty() && !result.rows.is_empty())
    }

    /// Opens the filter of the result, or closes it and drops its text.
    fn toggle_result_filter(&mut self, cx: &mut Context<Self>) {
        if self.result_filter_open {
            self.close_result_filter(cx);
            return;
        }
        self.result_filter_open = true;
        cx.notify();
    }

    /// Closes the filter of the result; the grid shows every loaded row again.
    fn close_result_filter(&mut self, cx: &mut Context<Self>) {
        self.result_filter_open = false;
        self.result_filter = TextField::default();
        cx.notify();
    }

    /// Opens the filter of the result with `text` in it and shows the rows that hold it. The
    /// top value of the statistics window comes here.
    fn filter_result_by_value(&mut self, text: String, cx: &mut Context<Self>) {
        self.result_filter = TextField::from_text(text);
        self.result_filter_open = true;
        cx.notify();
    }

    /// The field over the result while its filter is open: its text hides the rows that do
    /// not hold it.
    fn result_filter_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.result_filter_open {
            return None;
        }
        Some(
            div()
                .id("database-result-find")
                .debug_selector(|| "database-result-find".to_owned())
                .flex()
                .items_center()
                .flex_none()
                .h(px(FIELD_HEIGHT))
                .mx(px(SPACE_S))
                .my(px(SPACE_XS))
                .px(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .border_1()
                .border_color(theme.accent)
                .cursor_text()
                .children(text_field_children(
                    FieldMouse::off(),
                    &self.result_filter,
                    theme.text,
                    theme.text,
                    theme.selection,
                    theme.caret,
                    TEXT_SMALL,
                    true,
                ))
                .child(
                    div()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child("Filter rows"),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }

    /// The columns of the active result the grid draws, in order. A turned grid draws every
    /// column.
    fn visible_result_columns(&self) -> Vec<usize> {
        let Some(result) = self.active().and_then(|tab| tab.result.as_ref()) else {
            return Vec::new();
        };
        if self.result_transpose {
            return (0..result.columns.len()).collect();
        }
        (0..result.columns.len())
            .filter(|column| !self.hidden_result_columns.contains(column))
            .collect()
    }

    /// Hides a column of the active result. The last column that is drawn stays.
    fn hide_result_column(&mut self, column: usize, cx: &mut Context<Self>) {
        let Some(result) = self.active().and_then(|tab| tab.result.as_ref()) else {
            return;
        };
        if column >= result.columns.len() || self.result_transpose {
            return;
        }
        let visible = self.visible_result_columns();
        if visible.len() <= 1 || !visible.contains(&column) {
            return;
        }
        if self.hidden_result_columns.insert(column) {
            self.after_result_columns_changed(cx);
        }
    }

    /// Draws every column of the active result again.
    fn show_all_result_columns(&mut self, cx: &mut Context<Self>) {
        if !self.hidden_result_columns.is_empty() {
            self.hidden_result_columns.clear();
            cx.notify();
        }
    }

    /// Keeps the selected cell on a column that is still drawn once a column is hidden.
    fn after_result_columns_changed(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_result_columns();
        if visible.is_empty() {
            self.hidden_result_columns.clear();
            cx.notify();
            return;
        }
        if let Some((row, column)) = self.selected_cell
            && self.hidden_result_columns.contains(&column)
        {
            let column = visible
                .iter()
                .copied()
                .find(|shown| *shown > column)
                .unwrap_or(visible[0]);
            self.selected_cell = Some((row, column));
        }
        cx.notify();
    }

    /// The menu of a cell of the result: the DataGrip copies of the cell and of its row,
    /// its condition for a WHERE clause, and the whole value in a window of its own.
    fn result_cell_menu(
        &mut self,
        row: usize,
        column: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active() else {
            return;
        };
        let Some(result) = tab.result.as_ref() else {
            return;
        };
        let Some(values) = result.rows.get(row) else {
            return;
        };
        let Some(found) = result.columns.get(column) else {
            return;
        };
        let Some(value) = values.get(column) else {
            return;
        };
        let cell = value_text(value);
        let line = values.iter().map(value_text).collect::<Vec<_>>().join("\t");
        let json = row_json(result, values);
        let condition = where_condition(self.dialect_of(&tab.source), &found.name, value);
        let tab_id = tab.id;
        let name = found.name.clone();
        let workspace = self.workspace.clone();
        let opening = value.clone();
        let mut entries = vec![
            MenuEntry::new("Copy Cell", move |_, cx| {
                cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(cell.clone()));
            }),
            MenuEntry::new("Copy Row (TSV)", move |_, cx| {
                cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(line.clone()));
            }),
            MenuEntry::new("Copy as JSON", move |_, cx| {
                cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(json.clone()));
            }),
            MenuEntry::new("Copy WHERE Condition", move |_, cx| {
                cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(condition.clone()));
            }),
            MenuEntry::separator(),
            MenuEntry::new("View Value…", move |window, cx| {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| {
                        ResultValueModal::show(
                            name.clone(),
                            value_text(&opening),
                            workspace,
                            window,
                            cx,
                        );
                    });
                }
            }),
        ];
        // The whole result, or the row of the cell, as the text of a file: the copies of
        // DataGrip that put a CSV, a TSV, a Markdown table, INSERT statements or an HTML
        // table on the clipboard. The rows stay the whole result, as the Export form
        // writes them.
        let panel = cx.entity();
        let mut copies = Vec::new();
        for format in [
            ExportFormat::Csv,
            ExportFormat::Tsv,
            ExportFormat::Markdown,
            ExportFormat::SqlInsert,
            ExportFormat::Html,
        ] {
            let copy_panel = panel.clone();
            copies.push(MenuEntry::new(
                format!("Copy as {}", format.title()),
                move |_, cx| {
                    copy_panel.update(cx, |panel, cx| panel.copy_result_as(tab_id, format, cx));
                },
            ));
        }
        entries.push(MenuEntry::separator());
        entries.push(MenuEntry::submenu("Copy As", copies));
        // The statistics of the whole column of the result: the values are those the
        // console already has, and a top value filters the grid in one click.
        if let Some(entry) = self.result_stats_entry(column, cx) {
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

    /// The menu of the header of a column of the result: the name of the column, its
    /// statistics over the rows the console already has, and hiding or showing columns.
    fn result_header_menu(
        &mut self,
        column: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .active()
            .and_then(|tab| tab.result.as_ref())
            .and_then(|result| result.columns.get(column))
            .map(|found| found.name.clone())
        else {
            return;
        };
        let view = cx.entity();
        let mut entries = vec![MenuEntry::new("Copy Column Name", move |_, cx| {
            cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(name.clone()));
        })];
        if let Some(entry) = self.result_stats_entry(column, cx) {
            entries.push(MenuEntry::separator());
            entries.push(entry);
        }
        if !self.result_transpose {
            let visible = self.visible_result_columns();
            let can_hide = visible.len() > 1 && visible.contains(&column);
            let has_hidden = !self.hidden_result_columns.is_empty();
            if can_hide || has_hidden {
                entries.push(MenuEntry::separator());
                if can_hide {
                    let hide = view.clone();
                    entries.push(MenuEntry::new("Hide Column", move |_, cx| {
                        hide.update(cx, |view, cx| view.hide_result_column(column, cx));
                    }));
                }
                if has_hidden {
                    let show_all = view.clone();
                    entries.push(MenuEntry::new("Show All Columns", move |_, cx| {
                        show_all.update(cx, |view, cx| view.show_all_result_columns(cx));
                    }));
                }
            }
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// The Column Statistics row of the menus of the result: the profile of a column of the
    /// active result, and the filter a top value writes into the filter of the grid.
    fn result_stats_entry(&mut self, column: usize, cx: &mut Context<Self>) -> Option<MenuEntry> {
        let profile = {
            let result = self.active()?.result.as_ref()?;
            database::compute_column_stats_from_result(result, column)?
        };
        let stats_workspace = self.workspace.clone();
        let stats_panel = cx.entity();
        Some(MenuEntry::new("Column Statistics…", move |window, cx| {
            let Some(workspace) = stats_workspace.upgrade() else {
                return;
            };
            let filter_panel = stats_panel.clone();
            let on_filter: StatsFilter = Arc::new(move |text, _is_null, _window, cx| {
                filter_panel.update(cx, |panel, cx| {
                    panel.filter_result_by_value(text.clone(), cx)
                });
            });
            let profile = profile.clone();
            workspace.update(cx, |workspace, cx| {
                ColumnStatsModal::show(profile.clone(), Some(on_filter), workspace, window, cx)
            });
        }))
    }

    /// Shows the whole value of a cell of the result, as a double click on it does.
    fn show_value_viewer(
        &mut self,
        row: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active() else {
            return;
        };
        let Some(result) = tab.result.as_ref() else {
            return;
        };
        let Some(value) = result.rows.get(row).and_then(|values| values.get(column)) else {
            return;
        };
        let name = result
            .columns
            .get(column)
            .map_or_else(|| "Value".to_owned(), |found| found.name.clone());
        let text = value_text(value);
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            ResultValueModal::show(name, text, workspace, window, cx)
        });
    }

    /// The first table the filter lists, which Enter opens and which the tree highlights
    /// while the user types.
    fn first_tree_match(&self) -> Option<(SourceId, Option<String>, Table)> {
        if self.tree_filter.text.trim().is_empty() {
            return None;
        }
        database_tree::entries(&self.tree_input())
            .into_iter()
            .find_map(|row| match row.action {
                database_tree::Action::Table {
                    source,
                    database,
                    table,
                } => Some((source, database, table)),
                _ => None,
            })
    }

    /// Moves the cursor to the first table the filter lists, so it stands out in the tree.
    fn reveal_first_tree_match(&mut self, cx: &mut Context<Self>) {
        if self.tree_filter.text.trim().is_empty() {
            return;
        }
        let rows = database_tree::entries(&self.tree_input());
        let paths = database_tree::paths(&rows);
        if let Some(index) = rows
            .iter()
            .position(|row| matches!(row.action, database_tree::Action::Table { .. }))
        {
            self.tree_cursor = Some(paths[index].clone());
            self.tree_reveal = true;
            cx.notify();
        }
    }

    /// The field over the tree while the filter is open: its text is the filter.
    fn tree_filter_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.tree_filter_open {
            return None;
        }
        Some(
            div()
                .id("database-tree-filter")
                .debug_selector(|| "database-tree-filter".to_owned())
                .flex()
                .items_center()
                .h(px(FIELD_HEIGHT))
                .mx(px(SPACE_S))
                .my(px(SPACE_XS))
                .px(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .border_1()
                .border_color(theme.accent)
                .cursor_text()
                .children(text_field_children(
                    FieldMouse::off(),
                    &self.tree_filter,
                    theme.text,
                    theme.text,
                    theme.selection,
                    theme.caret,
                    TEXT_SMALL,
                    true,
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }

    /// Lists the system schemas or hides them again: the item of the options menu.
    pub(crate) fn toggle_system_schemas(&mut self, cx: &mut Context<Self>) {
        self.show_system_schemas = !self.show_system_schemas;
        cx.notify();
    }

    /// Runs a statement of a console, as Ctrl+Enter does on the statement at the caret.
    #[cfg(test)]
    pub(crate) fn run_statement_for_test(
        &mut self,
        source: SourceId,
        sql: String,
        cx: &mut Context<Self>,
    ) {
        self.run_sql(source, sql, None, cx);
    }

    /// Whether something the user asked for waits for the connection of the source.
    #[cfg(test)]
    pub(crate) fn waits_for_connection_for_test(&self, source: &SourceId) -> bool {
        self.after_connect.contains_key(source)
    }

    /// Keeps a password of the window for the source, as the password dialog does.
    #[cfg(test)]
    pub(crate) fn password_for_test(&mut self, source: SourceId, password: &str) {
        self.passwords.insert(source, Secret::new(password));
    }

    /// The sources that the window tried to connect, in order.
    #[cfg(test)]
    pub(crate) fn connect_log_for_test(&self) -> Vec<SourceId> {
        self.connect_log.clone()
    }

    /// The width the user dragged the tree to, or `None` while the width is the one of the names.
    #[cfg(test)]
    pub(crate) fn tree_width_for_test(&self) -> Option<f32> {
        self.tree_width
    }

    #[cfg(test)]
    pub(crate) fn tree_entries_for_test(&self) -> Vec<database_tree::Entry> {
        database_tree::entries(&self.tree_input())
    }

    /// Opens the tree up to `index_name`, the index of a table, and opens the menu of its
    /// row as a right click does, for the window tests of the index menu.
    #[cfg(test)]
    pub(crate) fn open_index_menu_for_test(
        &mut self,
        source: SourceId,
        schema: &str,
        table: &str,
        index_name: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.unfolded.insert(Fold::Source(source.clone()));
        self.unfolded.insert(Fold::Schema {
            source: source.clone(),
            schema: schema.to_owned(),
        });
        self.unfolded.insert(Fold::Group {
            source: source.clone(),
            schema: schema.to_owned(),
            group: "tables",
        });
        self.expanded
            .insert((source.clone(), schema.to_owned(), table.to_owned()));
        self.unfolded.insert(Fold::Part {
            source,
            schema: schema.to_owned(),
            table: table.to_owned(),
            part: "indexes",
        });
        let rows = database_tree::entries(&self.tree_input());
        let Some(index) = rows
            .iter()
            .position(|row| row.kind == database_tree::Kind::Index && row.label == index_name)
        else {
            return false;
        };
        self.tree_menu_at(
            index,
            Point {
                x: px(0.),
                y: px(0.),
            },
            cx,
        );
        cx.notify();
        true
    }

    #[cfg(test)]
    pub(crate) fn tree_filter_open_for_test(&self) -> bool {
        self.tree_filter_open
    }

    #[cfg(test)]
    pub(crate) fn tree_filter_text_for_test(&self) -> String {
        self.tree_filter.text.clone()
    }

    /// The rows of the migrations above the sources: the tool, its files in the order it
    /// runs them, and the state of each file when a connection read the history table.
    fn migration_rows(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        if self.migrations.is_empty() {
            return rows;
        }
        let tools = self
            .migrations
            .tools
            .iter()
            .map(|tool| tool.name())
            .collect::<Vec<_>>()
            .join(", ");
        let open = self.migrations_open;
        rows.push(
            div()
                .id("database-migrations")
                .debug_selector(|| "database-migrations".to_owned())
                .flex()
                .items_center()
                .gap(px(SPACE_XS))
                .h(px(CONTROL_HEIGHT))
                .px(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .child(icon(
                    if open {
                        "general/chevronDown"
                    } else {
                        "general/chevronRight"
                    },
                    theme,
                ))
                .child(div().flex_1().overflow_hidden().child("Migrations"))
                .child(
                    div()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child(tools),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.migrations_open = !this.migrations_open;
                    cx.notify();
                }))
                .into_any_element(),
        );
        if !open {
            return rows;
        }
        let model = self.migrations.clone();
        for (index, migration) in model.rows.iter().enumerate() {
            let issue = model.issue_of(&migration.path);
            let state = (self.history_read
                && migration.kind != MigrationKind::Changelog
                && migration.kind != MigrationKind::Include)
                .then_some(migration.state);
            let depth = migration.depth as f32;
            let label = migration.label.clone();
            let row_id = format!("database-migration-{index}");
            let selector = if issue.is_some() {
                format!("database-migration-{index}-issue")
            } else {
                row_id.clone()
            };
            let target = migration
                .target
                .clone()
                .filter(|target| target.is_file())
                .unwrap_or_else(|| migration.path.clone());
            let muted = migration.kind == MigrationKind::ChangeSet
                || migration.kind == MigrationKind::Include;
            let row = div()
                .id(row_id)
                .debug_selector(move || selector.clone())
                .flex()
                .items_center()
                .gap(px(SPACE_XS))
                .h(px(CONTROL_HEIGHT))
                .pl(px(SPACE_S + depth * SPACE_M))
                .pr(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .when(muted, |this| this.text_color(theme.text_muted))
                        .when(issue.is_some(), |this| {
                            this.text_color(theme.stripe_error).underline()
                        })
                        .child(label),
                )
                .when_some(state, |this, state| {
                    this.child(
                        div()
                            .text_color(match state {
                                MigrationState::Applied => theme.accent,
                                MigrationState::Failed | MigrationState::Changed => {
                                    theme.stripe_error
                                }
                                MigrationState::Pending => theme.text_muted,
                            })
                            .child(state.glyph()),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !target.exists() {
                        return;
                    }
                    this.open_migration(target.clone(), window, cx);
                }));
            rows.push(row.into_any_element());
        }
        rows
    }

    /// The result tabs of a console that Clear Results removes: the finished statements of
    /// the source and database, leaving the ones still running or counting.
    fn clearable_results(&self, source: &SourceId, database: Option<&str>) -> Vec<u64> {
        let database = self.database_target(source, database);
        self.results
            .iter()
            .filter(|tab| {
                &tab.source == source && tab.database == database && !tab.running() && !tab.counting
            })
            .map(|tab| tab.id)
            .collect()
    }

    /// Removes the result tabs of the console of a source and database, as Clear Results of
    /// its toolbar does. A statement still running or counting keeps its tab, so its answer
    /// still finds it.
    pub(crate) fn clear_results(
        &mut self,
        source: SourceId,
        database: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let removed = self.clearable_results(&source, database);
        if removed.is_empty() {
            return;
        }
        let active_removed = self.active_result.is_some_and(|id| removed.contains(&id));
        self.results.retain(|tab| !removed.contains(&tab.id));
        self.tabs_by_query.retain(|_, tab| !removed.contains(tab));
        if active_removed {
            self.active_result = self.results.last().map(|tab| tab.id);
            self.sort = None;
            self.selected_cell = None;
            self.hidden_result_columns.clear();
        }
        cx.notify();
    }

    /// The statements of the console as tabs: the one the grid shows is under the caret.
    fn result_tabs(&mut self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut strip = div()
            .id("database-result-tabs")
            .debug_selector(|| "database-result-tabs".to_owned())
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_S))
            .border_b_1()
            .border_color(theme.border);
        if self.results.is_empty() {
            return div().into_any_element();
        }
        let mut close = Vec::new();
        for (index, tab) in self.results.iter().enumerate() {
            let id = tab.id;
            let active = self.active_result == Some(id);
            let running = tab.running();
            let title = tab.title();
            let button = div()
                .id(("database-result-tab", index))
                .debug_selector({
                    let name = format!("database-result-tab-{index}");
                    move || name.clone()
                })
                .flex()
                .items_center()
                .gap(px(SPACE_XS))
                .h(px(CONTROL_HEIGHT))
                .px(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .when(active, |this| this.bg(theme.tab_selected))
                .cursor_pointer()
                .child(if running {
                    icon_sized("general/refresh", TEXT_SMALL, theme)
                } else {
                    icon_sized("toolwindows/database", TEXT_SMALL, theme)
                })
                .child(div().overflow_hidden().child(title))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active_result = Some(id);
                    this.sort = None;
                    this.selected_cell = None;
                    this.hidden_result_columns.clear();
                    cx.notify();
                }));
            let pinned = tab.pinned;
            strip = strip.child(button);
            strip = strip.child(
                icon_button(
                    ("database-result-pin", index),
                    "general/pin",
                    if pinned { "Unpin Result" } else { "Pin Result" },
                    None,
                    theme,
                )
                .debug_selector({
                    let name = format!("database-result-pin-{index}");
                    move || name.clone()
                })
                .when(pinned, |this| this.bg(theme.tab_selected))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(tab) = this.results.iter_mut().find(|tab| tab.id == id) {
                        tab.pinned = !tab.pinned;
                    }
                    cx.notify();
                })),
            );
            close.push(
                icon_button(
                    ("database-result-close", index),
                    "general/closeSmall",
                    "Close Result",
                    None,
                    theme,
                )
                .debug_selector({
                    let name = format!("database-result-close-{index}");
                    move || name.clone()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let was_active = this.active_result == Some(id);
                    this.results.retain(|tab| tab.id != id);
                    this.tabs_by_query.retain(|_, tab| *tab != id);
                    if was_active {
                        this.active_result = this.results.last().map(|tab| tab.id);
                        this.sort = None;
                        this.selected_cell = None;
                        this.hidden_result_columns.clear();
                    }
                    cx.notify();
                })),
            );
        }
        strip.children(close).into_any_element()
    }

    /// The row above the results: Execute, Stop and Explain Plan, the transaction of the
    /// console, Format SQL and History, and the source and schema the statements run
    /// against at the right edge, as the toolbar of DataGrip groups them.
    fn console_toolbar(
        &mut self,
        theme: &Theme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut bar = div()
            .id("database-console-toolbar")
            .debug_selector(|| "database-console-toolbar".to_owned())
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_S))
            .border_b_1()
            .border_color(theme.border);
        let selected = self.selected.clone();
        let console_database = selected
            .as_ref()
            .and_then(|source| self.console_database_for_source(source));
        let running = selected.as_ref().is_some_and(|source| {
            self.query_ids
                .contains_key(&self.target_key(source, console_database.as_deref()))
        });
        let connected = selected
            .as_ref()
            .is_some_and(|source| self.scripted.is_some() || self.sessions.contains_key(source));
        if let Some(source) = &selected {
            let id = source.clone();
            let execute_id = id.clone();
            // The execution group: Run, Stop and Explain Plan.
            bar = bar.child(
                icon_button(
                    "database-console-execute",
                    "run/run",
                    "Execute",
                    Some("Ctrl+Enter".into()),
                    theme,
                )
                .debug_selector(|| "database-console-execute".to_owned())
                .when(connected, |this| {
                    this.on_click(cx.listener(move |this, _, _, cx| {
                        this.execute_console(execute_id.clone(), cx)
                    }))
                }),
            );
            // Run Script runs every statement of the console, without the Choose Statement
            // window that Execute opens over a text of several parts.
            let script_id = id.clone();
            let run_script = icon_button(
                "database-console-run-script",
                "run/restart",
                "Run Script",
                None,
                theme,
            )
            .debug_selector(|| "database-console-run-script".to_owned());
            bar =
                bar.child(if connected {
                    run_script.on_click(cx.listener(move |this, _, _, cx| {
                        this.run_console_script(script_id.clone(), cx)
                    }))
                } else {
                    run_script.opacity(0.4)
                });
            // The Stop square is drawn only while a statement runs: over an empty result it
            // would look like a checkbox with no label.
            if running {
                bar = bar.child(
                    icon_button(
                        "database-console-stop",
                        "run/stop",
                        "Stop",
                        Some("Ctrl+F2".into()),
                        theme,
                    )
                    .debug_selector(|| "database-console-stop".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                );
            }
            let explain_id = id.clone();
            bar = bar.child(
                icon_button(
                    "database-console-explain",
                    "run/profiler",
                    "Explain Plan",
                    Some("Alt+Shift+E".into()),
                    theme,
                )
                .debug_selector(|| "database-console-explain".to_owned())
                .when(connected, |this| {
                    this.on_click(cx.listener(move |this, _, _, cx| {
                        this.explain_console(explain_id.clone(), cx)
                    }))
                }),
            );
            let analyze_id = id.clone();
            bar = bar.child(
                icon_button(
                    "database-console-explain-analyze",
                    "run/profiler",
                    "Explain Analyze",
                    None,
                    theme,
                )
                .debug_selector(|| "database-console-explain-analyze".to_owned())
                .when(connected, |this| {
                    this.on_click(cx.listener(move |this, _, _, cx| {
                        this.explain_console_analyze(analyze_id.clone(), cx)
                    }))
                }),
            );
            let object_id = id.clone();
            let object_path = self.console_path(&id);
            let object_ready = object_path
                .as_ref()
                .is_some_and(|path| self.console_view(path, cx).is_some());
            let open_object = icon_button(
                "database-console-open-object",
                "general/locate",
                "Go to Object",
                None,
                theme,
            )
            .debug_selector(|| "database-console-open-object".to_owned());
            bar = bar.child(if object_ready {
                open_object.on_click(cx.listener(move |this, _, window, cx| {
                    let Some(path) = this.console_path(&object_id) else {
                        return;
                    };
                    this.open_object_at_caret(object_id.clone(), &path, window, cx);
                }))
            } else {
                open_object.opacity(0.4)
            });

            // The transaction group: Auto-commit or Manual, and the decision of a manual
            // transaction.
            bar = bar.child(bar_separator(theme));
            let manual = !self.auto_commit_in(source, console_database.as_deref());
            let pending = self.pending_count_in(source, console_database.as_deref());
            let auto_id = id.clone();
            let auto_database = console_database.clone();
            let manual_id = id.clone();
            let manual_database = console_database.clone();
            let commit_id = id.clone();
            let commit_database = console_database.clone();
            let rollback_id = id.clone();
            let rollback_database = console_database.clone();
            bar = bar.child(
                small_button("database-console-auto-commit", "Auto-commit", theme)
                    .debug_selector(|| "database-console-auto-commit".to_owned())
                    .when(!manual, |this| this.bg(theme.tab_selected))
                    .when(connected, |this| {
                        this.on_click(cx.listener(move |this, _, _, cx| {
                            this.set_auto_commit_in(
                                auto_id.clone(),
                                auto_database.as_deref(),
                                true,
                                cx,
                            )
                        }))
                    }),
            );
            bar = bar.child(
                small_button("database-console-manual", "Manual", theme)
                    .debug_selector(|| "database-console-manual".to_owned())
                    .when(manual, |this| this.bg(theme.tab_selected))
                    .when(connected, |this| {
                        this.on_click(cx.listener(move |this, _, _, cx| {
                            this.set_auto_commit_in(
                                manual_id.clone(),
                                manual_database.as_deref(),
                                false,
                                cx,
                            )
                        }))
                    }),
            );
            if manual {
                bar = bar.child(
                    small_button("database-console-commit", "Commit", theme)
                        .debug_selector(|| "database-console-commit".to_owned())
                        .when(connected, |this| {
                            this.on_click(cx.listener(move |this, _, _, cx| {
                                this.decide_transaction_in(
                                    commit_id.clone(),
                                    commit_database.as_deref(),
                                    false,
                                    None,
                                    cx,
                                )
                            }))
                        }),
                );
                bar = bar.child(
                    small_button("database-console-rollback", "Rollback", theme)
                        .debug_selector(|| "database-console-rollback".to_owned())
                        .when(connected, |this| {
                            this.on_click(cx.listener(move |this, _, _, cx| {
                                this.decide_transaction_in(
                                    rollback_id.clone(),
                                    rollback_database.as_deref(),
                                    true,
                                    None,
                                    cx,
                                )
                            }))
                        }),
                );
                bar = bar.child(
                    div()
                        .debug_selector(|| "database-console-pending".to_owned())
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child(pending_text(pending)),
                );
            }

            // The editing group: Format SQL and the history of the statements.
            bar = bar.child(bar_separator(theme));
            let format_id = id.clone();
            bar = bar.child(
                icon_button(
                    "database-console-format-sql",
                    "general/wordWrap",
                    "Format SQL",
                    Some("Ctrl+Alt+L".into()),
                    theme,
                )
                .debug_selector(|| "database-console-format-sql".to_owned())
                .on_click(
                    cx.listener(move |this, _, _, cx| this.format_console(format_id.clone(), cx)),
                ),
            );
            let history_source = id.clone();
            bar = bar.child(
                icon_button(
                    "database-console-history",
                    "general/history",
                    "Browse Query History",
                    None,
                    theme,
                )
                .debug_selector(|| "database-console-history".to_owned())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.open_query_history(Some(history_source.clone()), window, cx)
                    }),
                ),
            );
            // The result group: the grid of the statement is turned, so a row of many
            // columns is read down the window as a row of many rows.
            bar = bar.child(bar_separator(theme));
            bar = bar.child(
                icon_button(
                    "database-result-transpose",
                    "general/compare",
                    "Transpose Result Table",
                    None,
                    theme,
                )
                .debug_selector(|| "database-result-transpose".to_owned())
                .when(self.result_transpose, |this| this.bg(theme.selection))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.result_transpose = !this.result_transpose;
                    this.selected_cell = None;
                    cx.notify();
                })),
            );
            // Compare Results… needs two results to compare: the active one and the other
            // tab of the console.
            let comparable = self.results_with_rows() >= 2;
            let compare = icon_button(
                "database-result-compare",
                "general/diff",
                "Compare Result Sets",
                None,
                theme,
            )
            .debug_selector(|| "database-result-compare".to_owned());
            bar = bar.child(if comparable {
                compare
                    .on_click(cx.listener(|this, _, window, cx| this.compare_results(window, cx)))
            } else {
                compare.opacity(0.4)
            });
            // Clear Results removes the finished result tabs of the console of the source
            // and the database picked in its toolbar.
            let clear_id = id.clone();
            let clear_database = console_database.clone();
            let has_results = !self
                .clearable_results(source, console_database.as_deref())
                .is_empty();
            let clear = icon_button(
                "database-result-clear",
                "general/clear",
                "Clear Results",
                None,
                theme,
            )
            .debug_selector(|| "database-result-clear".to_owned());
            bar = bar.child(if has_results {
                clear.on_click(cx.listener(move |this, _, _, cx| {
                    this.clear_results(clear_id.clone(), clear_database.as_deref(), cx);
                }))
            } else {
                clear.opacity(0.4)
            });
            // The rows a statement reads at a time, beside the grid it fills: the default
            // of the settings, a smaller page, or every row of the answer.
            bar = bar.child(
                toolbar_dropdown(
                    "database-result-limit",
                    None,
                    self.result_limit_label(cx),
                    theme,
                )
                .debug_selector(|| "database-result-limit".to_owned())
                .tooltip(|_, cx| tooltip("Max Rows per Query", None, cx))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    this.show_result_limit_menu(event.position(), cx)
                })),
            );

            // What the statements run against, at the right edge, as DataGrip names it.
            if let Some(job) = &self.export {
                let title = self
                    .export_title(job.tab_id)
                    .unwrap_or_else(|| "Result".to_owned());
                bar = bar.child(
                    div()
                        .debug_selector(|| "database-export-progress".to_owned())
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child(format!("Exporting {title}… {} rows", job.exporter.rows())),
                );
            } else if running {
                bar = bar.child(
                    div()
                        .debug_selector(|| "database-console-running".to_owned())
                        .text_color(theme.text_muted)
                        .child("Running…"),
                );
            }
            bar = bar.child(div().flex_1());
            bar = bar.child(self.source_badge(source, theme, cx));
        } else {
            bar = bar.child(div().flex_1());
        }
        bar.into_any_element()
    }

    /// The badge of the right edge of the console toolbar: the source and the schema the
    /// statements run against. A click opens the schemas of the source.
    fn source_badge(
        &self,
        source: &SourceId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let title = self.source_title(source);
        let kind = self
            .sources
            .iter()
            .find(|known| &known.id == source)
            .map_or("SQL", |known| known.kind.title());
        let database = self.console_database_for_source(source).or_else(|| {
            let database = self.default_database_for(source);
            (!database.is_empty()).then_some(database)
        });
        let schema = self
            .default_schema_in(source, database.as_deref())
            .unwrap_or_else(|| "default".to_owned());
        let target = match database {
            Some(database) => format!("{title} ({kind}) / {database} › {schema}"),
            None => format!("{title} ({kind}) › {schema}"),
        };
        let hover = theme.hover;
        let badge_source = source.clone();
        div()
            .id("database-console-schema")
            .debug_selector(|| "database-console-schema".to_owned())
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .h(px(FIELD_HEIGHT))
            .px(px(SPACE_S))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .tooltip(|_, cx| tooltip("Choose the default schema", None, cx))
            .child(icon_sized("toolwindows/database", TEXT_SMALL, theme))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text)
                    .child(target),
            )
            .children(safety_badge(
                self.safety_for(source),
                "database-console",
                theme,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let database = this.console_database_for_source(&badge_source).or_else(|| {
                        let database = this.default_database_for(&badge_source);
                        (!database.is_empty()).then_some(database)
                    });
                    this.schema_menu_in(badge_source.clone(), database, event.position, cx)
                }),
            )
    }

    /// Explains the statement at the caret of the open console, as the toolbar button
    /// does.
    fn explain_console(&mut self, source: SourceId, cx: &mut Context<Self>) {
        self.explain_console_in(source, false, cx);
    }

    /// Runs the statement at the caret of the open console and opens its analyzed plan, as
    /// the Explain Analyze button of the toolbar asks.
    fn explain_console_analyze(&mut self, source: SourceId, cx: &mut Context<Self>) {
        self.explain_console_in(source, true, cx);
    }

    /// Explains the statement at the caret of the open console; `analyze` runs it and reads
    /// the numbers of every step.
    fn explain_console_in(&mut self, source: SourceId, analyze: bool, cx: &mut Context<Self>) {
        let Some(path) = self.console_path(&source) else {
            return;
        };
        let view = self.workspace.upgrade().and_then(|workspace| {
            workspace
                .read(cx)
                .view_of(&path)
                .and_then(|view| view.downcast::<EditorView>().ok())
        });
        let statement = match view {
            Some(view) => {
                let selection = view.read(cx).selected_text();
                selection.or_else(|| {
                    let caret = view.read(cx).caret().0;
                    view.read(cx)
                        .text()
                        .and_then(|text| database::statement_at(&text, caret))
                })
            }
            None => std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| database::statement_at(&text, 0)),
        };
        if let Some(statement) = statement {
            let database = self.console_database_of(&path);
            self.explain_in(source, database, statement, analyze, cx);
        }
    }

    /// Formats the selection of the open console, or its whole text when nothing is
    /// selected, as one step of the undo of its editor.
    fn format_console(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let Some(path) = self.console_path(&source) else {
            return;
        };
        let Some(view) = self.workspace.upgrade().and_then(|workspace| {
            workspace
                .read(cx)
                .view_of(&path)
                .and_then(|view| view.downcast::<EditorView>().ok())
        }) else {
            return;
        };
        let settings = cx.try_global::<Settings>().cloned().unwrap_or_default();
        let Some(edit) = crate::database_console::format_editor_edit(view.read(cx), &settings)
        else {
            return;
        };
        view.update(cx, |view, cx| {
            view.apply_document_edits(vec![edit], cx);
        });
    }

    /// The schemas of a database as a menu; `None` is the database of the address.
    fn schema_menu_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let database = self.database_target(&source, database.as_deref());
        let schemas = self.schemas_in(&source, database.as_deref());
        if schemas.is_empty() {
            return;
        }
        let panel = cx.entity();
        let entries: Vec<MenuEntry> = schemas
            .into_iter()
            .map(|schema| {
                let panel = panel.clone();
                let source = source.clone();
                let database = database.clone();
                let chosen = schema.clone();
                MenuEntry::new(schema, move |_, cx| {
                    panel.update(cx, |panel, cx| {
                        match &database {
                            None => {
                                panel.default_schemas.insert(source.clone(), chosen.clone());
                            }
                            Some(database) => {
                                panel
                                    .database_schemas
                                    .insert((source.clone(), database.clone()), chosen.clone());
                            }
                        }
                        panel.sync_schema(&source, cx);
                        panel.refresh_sql_bars(cx);
                        cx.notify();
                    });
                })
            })
            .collect();
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// The databases of a source as a menu: the console runs its statements against the one
    /// the user picks.
    fn database_menu(
        &mut self,
        path: PathBuf,
        source: SourceId,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let databases = self.available_databases(&source);
        if databases.is_empty() {
            return;
        }
        let current = self
            .console_database_of(&path)
            .unwrap_or_else(|| self.default_database_for(&source));
        let panel = cx.entity();
        let entries: Vec<MenuEntry> = databases
            .into_iter()
            .map(|database| {
                let panel = panel.clone();
                let source = source.clone();
                let path = path.clone();
                let chosen = database.clone();
                let checked = database.eq_ignore_ascii_case(&current);
                let entry = MenuEntry::new(database, move |_, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.select_console_database(
                            path.clone(),
                            source.clone(),
                            chosen.clone(),
                            cx,
                        )
                    });
                });
                if checked {
                    entry.icon("general/check")
                } else {
                    entry
                }
            })
            .collect();
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// Runs the console of `path` against a database of its source from now on.
    fn select_console_database(
        &mut self,
        path: PathBuf,
        source: SourceId,
        database: String,
        cx: &mut Context<Self>,
    ) {
        self.console_databases
            .insert(path.clone(), database.clone());
        if !self.is_default_database(&source, Some(&database)) {
            // The helper of the database opens in the background; the tree keeps its tables.
            self.connect_database_for_tree(source.clone(), database, cx);
        } else if self.scripted.is_none() && !self.sessions.contains_key(&source) {
            let then = if self.schema_loaded.contains(&source) {
                AfterConnect::None
            } else {
                AfterConnect::Schema
            };
            self.connect_then(source.clone(), then, cx);
        }
        self.sync_completion_for_console(&path, &source, cx);
        self.refresh_sql_bars(cx);
        cx.notify();
    }

    /// The transaction mode menu of a console of a database.
    fn transaction_menu_in(
        &mut self,
        source: SourceId,
        database: Option<String>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let database = self.database_target(&source, database.as_deref());
        let panel = cx.weak_entity();
        let manual = !self.auto_commit_in(&source, database.as_deref());
        let entries: Vec<MenuEntry> = [("Auto-commit", true), ("Manual", false)]
            .into_iter()
            .map(|(label, on)| {
                let panel = panel.clone();
                let id = source.clone();
                let database = database.clone();
                let entry = MenuEntry::new(label, move |_, cx| {
                    let _ = panel.update(cx, |panel, cx| {
                        panel.set_auto_commit_in(id.clone(), database.as_deref(), on, cx)
                    });
                });
                if on != manual {
                    entry.icon("general/check")
                } else {
                    entry
                }
            })
            .collect();
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        });
    }

    /// Opens the Query History window of the console of a source, or of every source when
    /// the caller names none. The chosen SQL goes into the console it was opened from, or
    /// opens in a new console of its source and database.
    pub(crate) fn open_query_history(
        &mut self,
        source: Option<SourceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state_dir = self.state_dir.clone();
        let sources: Vec<(SourceId, String)> = self
            .sources
            .iter()
            .map(|known| (known.id.clone(), known.name.clone()))
            .collect();
        let panel = cx.entity().downgrade();
        let insert_source = source.clone();
        let pick: HistoryPick = Arc::new(move |action, window, cx| {
            panel
                .update(cx, |panel, cx| match action {
                    HistoryAction::Insert(sql) => {
                        let source = insert_source.clone().or_else(|| panel.selected.clone());
                        if let Some(source) = source {
                            panel.insert_in_console(&source, &sql, window, cx);
                        }
                    }
                    HistoryAction::NewConsole {
                        source,
                        database,
                        sql,
                    } => panel.new_console_tab(source, database, Some(sql), window, cx),
                })
                .ok();
        });
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            QueryHistoryDialog::show(state_dir, source, sources, pick, workspace, window, cx)
        });
    }

    /// Opens the documentation of a table, a column, an index or a foreign key of the tree,
    /// as Ctrl+Q does.
    fn show_quick_doc(
        &mut self,
        target: QuickDocTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            QuickDocModal::show(target, workspace, window, cx)
        });
    }

    /// The object the row at `index` of the tree documents: the table the row hangs below,
    /// and the column, the index or the foreign key the row itself stands for. A primary key
    /// row is not a foreign key, so it documents nothing.
    fn quick_doc_target_for_row(
        &self,
        rows: &[database_tree::Entry],
        index: usize,
    ) -> Option<QuickDocTarget> {
        let row = rows.get(index)?;
        let (source, database, table) =
            (0..=index).rev().find_map(|at| match &rows[at].action {
                database_tree::Action::Table {
                    source,
                    database,
                    table,
                } => Some((source.clone(), database.clone(), table.clone())),
                _ => None,
            })?;
        let source_name = self
            .sources
            .iter()
            .find(|known| known.id == source)
            .map_or_else(|| source.as_str().to_owned(), |known| known.name.clone());
        let dialect = self.dialect_of(&source);
        match row.kind {
            database_tree::Kind::Table => Some(QuickDocTarget::Table {
                source_name,
                database,
                table,
                dialect,
            }),
            database_tree::Kind::Column => {
                let column_index = table
                    .columns
                    .iter()
                    .position(|column| column.name == row.label)?;
                Some(QuickDocTarget::Column {
                    source_name,
                    database,
                    table,
                    column_index,
                    dialect,
                })
            }
            database_tree::Kind::Index => {
                let index = table
                    .indexes
                    .iter()
                    .find(|index| index.name == row.label)?
                    .clone();
                Some(QuickDocTarget::Index {
                    source_name,
                    database,
                    table,
                    index,
                    dialect,
                })
            }
            database_tree::Kind::Key => {
                let foreign_key = table
                    .foreign_keys
                    .iter()
                    .find(|key| row.label == format!("{} ({})", key.name, key.columns.join(", ")))?
                    .clone();
                Some(QuickDocTarget::ForeignKey {
                    source_name,
                    database,
                    table,
                    foreign_key,
                    dialect,
                })
            }
            _ => None,
        }
    }

    /// The menu of a table, a column, an index or a foreign key of the tree: the one entry
    /// is the documentation of the object.
    fn quick_doc_menu(
        &mut self,
        target: QuickDocTarget,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity();
        let entry = MenuEntry::new("Quick Documentation", move |window, cx| {
            panel.update(cx, |panel, cx| {
                panel.show_quick_doc(target.clone(), window, cx)
            });
        })
        .shortcut("Ctrl+Q");
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.show_menu(position, vec![entry], cx)
        });
    }

    fn result_table(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tab) = self.active() else {
            let hint = if self.selected.is_some() {
                "Run a statement in the console. Ctrl+Enter takes the statement at the caret."
            } else {
                "Choose a data source."
            };
            return div()
                .flex_1()
                .p(px(SPACE_L))
                .text_color(theme.text_muted)
                .child(hint)
                .into_any_element();
        };
        let result = tab.result.clone();
        let error = tab.error.clone();
        let summary = tab.summary();
        let plan = tab.plan.clone();
        let tab_id = tab.id;
        let cancelled = tab.cancelled;
        let counting = tab.counting;
        let target_label = {
            let title = self.source_title(&tab.source);
            let database = tab
                .database
                .clone()
                .or_else(|| {
                    let database = self.database_of(&tab.source);
                    (!database.is_empty()).then_some(database)
                })
                .unwrap_or_else(|| "default".to_owned());
            let schema = self
                .default_schema_in(&tab.source, tab.database.as_deref())
                .unwrap_or_else(|| "default".to_owned());
            format!("{title} / {database} · {schema}")
        };
        let count = tab.countable()
            && !self
                .query_ids
                .contains_key(&self.target_key(&tab.source, tab.database.as_deref()));
        let exportable = tab.can_export() && self.export.is_none();
        let chartable = result.as_ref().is_some_and(|result| {
            !database::numeric_columns(&result.columns, &result.rows).is_empty()
        });
        // The filter of the result hides rows of the answer already loaded: it never sends a
        // statement, so the database sees no second read.
        let filter = self.result_filter.text.trim().to_lowercase();
        let total_rows = result.as_ref().map_or(0, |result| result.rows.len());
        let visible_rows = result.as_ref().map_or(0, |result| {
            result
                .rows
                .iter()
                .filter(|row| row_matches(row, &filter))
                .count()
        });
        let load_more = tab.truncated
            && !cancelled
            && error.is_none()
            && self.scripted.is_none()
            && result
                .as_ref()
                .is_some_and(|result| !result.columns.is_empty());
        let footer = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_S))
            .text_size(px(TEXT_SMALL))
            .text_color(theme.text_muted)
            .child(
                div()
                    .debug_selector(|| "database-result-database".to_owned())
                    .child(target_label),
            )
            .child(
                div()
                    .debug_selector(|| "database-result-summary".to_owned())
                    .child(summary),
            )
            .children(count.then(|| {
                small_button("database-result-count", "Count rows", theme)
                    .debug_selector(|| "database-result-count".to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| this.count_rows(tab_id, cx)))
            }))
            .children(counting.then(|| {
                div()
                    .debug_selector(|| "database-result-counting".to_owned())
                    .child("Counting…")
            }))
            .children((total_rows > 0).then(|| {
                icon_button(
                    "database-result-find-button",
                    "general/filter",
                    "Filter Rows",
                    Some("Ctrl+F".into()),
                    theme,
                )
                .debug_selector(|| "database-result-find-button".to_owned())
                .when(self.result_filter_open, |this| this.bg(theme.tab_selected))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_result_filter(cx)))
            }))
            .children((!filter.is_empty()).then(|| {
                let text = format!("{visible_rows} / {total_rows} rows");
                let counter = div()
                    .debug_selector(|| "database-result-filter-count".to_owned())
                    .child(text.clone());
                #[cfg(test)]
                let counter = counter.child(bounds_probe(
                    "database-result-filter-count-text",
                    Some(text.into()),
                ));
                counter
            }))
            .children(load_more.then(|| {
                small_button("database-result-load-more", "Load More", theme)
                    .debug_selector(|| "database-result-load-more".to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| this.load_more(tab_id, cx)))
            }))
            .children(exportable.then(|| {
                small_button("database-result-export", "Export", theme)
                    .debug_selector(|| "database-result-export".to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| this.open_export(tab_id, cx)))
            }))
            .children(chartable.then(|| {
                small_button("database-result-chart", "Chart", theme)
                    .debug_selector(|| "database-result-chart".to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| this.open_chart(tab_id, cx)))
            }));
        if let Some(error) = error {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .debug_selector(|| "database-result-error".to_owned())
                        .p(px(SPACE_L))
                        .text_color(theme.stripe_error)
                        .child(error),
                )
                .child(footer)
                .into_any_element();
        }
        let Some(result) = result else {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .p(px(SPACE_L))
                        .text_color(theme.text_muted)
                        .child("Running…"),
                )
                .child(footer)
                .into_any_element();
        };
        if let Some(plan) = plan {
            let mut body = div().id("database-result-plan").flex().flex_col().w_full();
            if plan.is_tree() {
                let mut rows = Vec::new();
                for node in &plan.nodes {
                    plan_rows(node, 0, &mut rows);
                }
                for (depth, label) in rows {
                    body = body.child(
                        div()
                            .debug_selector(|| "database-result-plan-row".to_owned())
                            .pl(px(SPACE_S + SPACE_S * depth as f32))
                            .py(px(SPACE_XS))
                            .child(label),
                    );
                }
            } else {
                body = body.child(
                    div()
                        .debug_selector(|| "database-result-plan-text".to_owned())
                        .p(px(SPACE_S))
                        .child(plan.text),
                );
            }
            let grid = scrollable(
                "database-result-plan-scroll",
                &self.result_scroll,
                body.overflow_x_scroll().overflow_y_scroll().min_h_0(),
                theme,
                window,
                cx,
            )
            .flex_1()
            .min_h_0();
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(grid)
                .child(footer)
                .into_any_element();
        }
        if result.columns.is_empty() {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .debug_selector(|| "database-result-affected".to_owned())
                        .p(px(SPACE_L))
                        .child(format!(
                            "{} row(s) changed.",
                            result.update_count.unwrap_or_default()
                        )),
                )
                .child(footer)
                .into_any_element();
        }
        let selected = self.selected_cell;
        let visible_columns = self.visible_result_columns();
        let visible: Vec<usize> = result
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row_matches(row, &filter))
            .map(|(index, _)| index)
            .collect();
        let (header, body) = if self.result_transpose {
            // The turned grid: the columns of the result stand in the first column, and the
            // rows of the result are its columns, as Transpose in the data tab reads them.
            let mut header = div()
                .flex()
                .flex_none()
                .h(px(CONTROL_HEIGHT))
                .bg(theme.tab_selected);
            header = header.child(
                div()
                    .id("database-result-transposed-head-0")
                    .debug_selector(|| "database-result-transposed-head-0".to_owned())
                    .w(px(CELL_WIDTH))
                    .flex_none()
                    .px(px(SPACE_S))
                    .overflow_hidden()
                    .border_r_1()
                    .border_color(theme.border)
                    .child("Column"),
            );
            for row_index in &visible {
                header = header.child(
                    div()
                        .id(("database-result-transposed-head", *row_index))
                        .debug_selector(move || {
                            format!("database-result-transposed-head-{}", row_index + 1)
                        })
                        .w(px(CELL_WIDTH))
                        .flex_none()
                        .px(px(SPACE_S))
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(theme.border)
                        .child(format!("Row {}", row_index + 1)),
                );
            }
            let widths = (visible.len() + 1) as f32 * CELL_WIDTH;
            let mut body = div()
                .id("database-result-body")
                .flex()
                .flex_col()
                .min_w(px(widths));
            for (column, found) in result.columns.iter().enumerate() {
                let mut line = div()
                    .flex()
                    .flex_none()
                    .when(column % 2 == 1, |this| this.bg(theme.hover.opacity(0.3)));
                line = line.child(
                    div()
                        .id(("database-result-transposed-name", column))
                        .debug_selector(move || format!("database-result-transposed-name-{column}"))
                        .w(px(CELL_WIDTH))
                        .flex_none()
                        .px(px(SPACE_S))
                        .py(px(SPACE_XS))
                        .overflow_hidden()
                        .border_r_1()
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.tab_selected)
                        .child(found.name.clone()),
                );
                for row_index in &visible {
                    let (row_index, column) = (*row_index, column);
                    let value = result.rows.get(row_index).and_then(|row| row.get(column));
                    let is_selected = selected == Some((row_index, column));
                    let text = value.map(value_text).unwrap_or_default();
                    line = line.child(
                        div()
                            .id((
                                "database-result-transposed-cell",
                                column * result.rows.len() + row_index,
                            ))
                            .debug_selector(move || {
                                format!("database-result-transposed-cell-{column}-{row_index}")
                            })
                            .w(px(CELL_WIDTH))
                            .flex_none()
                            .px(px(SPACE_S))
                            .py(px(SPACE_XS))
                            .overflow_hidden()
                            .border_r_1()
                            .border_b_1()
                            .border_color(theme.border)
                            .when(is_selected, |this| this.bg(theme.selection))
                            .when(matches!(value, Some(Value::Null)), |this| {
                                this.text_color(theme.text_muted).italic()
                            })
                            .cursor_pointer()
                            .child(text)
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                this.selected_cell = Some((row_index, column));
                                if event.click_count() >= 2 {
                                    this.show_value_viewer(row_index, column, window, cx);
                                }
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.selected_cell = Some((row_index, column));
                                    this.result_cell_menu(row_index, column, event.position, cx);
                                }),
                            ),
                    );
                }
                body = body.child(line);
            }
            (header, body)
        } else {
            let mut header = div()
                .flex()
                .flex_none()
                .h(px(CONTROL_HEIGHT))
                .bg(theme.tab_selected);
            for column in &visible_columns {
                let column = *column;
                let Some(found) = result.columns.get(column) else {
                    continue;
                };
                let arrow = match self.sort {
                    Some((sorted, true)) if sorted == column => " ▲",
                    Some((sorted, false)) if sorted == column => " ▼",
                    _ => "",
                };
                let title = format!("{}{arrow}", found.name);
                header = header.child(
                    div()
                        .id(("database-head", column))
                        .debug_selector(move || format!("database-result-head-{column}"))
                        .w(px(CELL_WIDTH))
                        .flex_none()
                        .px(px(SPACE_S))
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(theme.border)
                        .cursor_pointer()
                        .child(title)
                        .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.result_header_menu(column, event.position, cx)
                            }),
                        ),
                );
            }
            let widths = visible_columns.len() as f32 * CELL_WIDTH;
            let mut body = div()
                .id("database-result-body")
                .flex()
                .flex_col()
                .min_w(px(widths));
            for (row_index, row) in result.rows.iter().enumerate() {
                if !row_matches(row, &filter) {
                    continue;
                }
                let mut line = div()
                    .flex()
                    .flex_none()
                    .when(row_index % 2 == 1, |this| this.bg(theme.hover.opacity(0.3)));
                for column in &visible_columns {
                    let column = *column;
                    let Some(value) = row.get(column) else {
                        continue;
                    };
                    let is_selected = selected == Some((row_index, column));
                    let text = value_text(value);
                    line = line.child(
                        div()
                            .id(("database-cell", row_index * result.columns.len() + column))
                            .debug_selector(move || format!("database-cell-{row_index}-{column}"))
                            .w(px(CELL_WIDTH))
                            .flex_none()
                            .px(px(SPACE_S))
                            .py(px(SPACE_XS))
                            .overflow_hidden()
                            .border_r_1()
                            .border_b_1()
                            .border_color(theme.border)
                            .when(is_selected, |this| this.bg(theme.selection))
                            .when(matches!(value, Value::Null), |this| {
                                this.text_color(theme.text_muted).italic()
                            })
                            .cursor_pointer()
                            .child(text)
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                this.selected_cell = Some((row_index, column));
                                if event.click_count() >= 2 {
                                    this.show_value_viewer(row_index, column, window, cx);
                                }
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.selected_cell = Some((row_index, column));
                                    this.result_cell_menu(row_index, column, event.position, cx);
                                }),
                            ),
                    );
                }
                body = body.child(line);
            }
            (header, body)
        };
        let grid = scrollable(
            "database-result",
            &self.result_scroll,
            div()
                .id("database-result")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_x_scroll()
                .overflow_y_scroll()
                .track_scroll(&self.result_scroll)
                .child(header)
                .child(body),
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h_0();
        let find = self.result_filter_row(theme, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(find)
            .child(grid)
            .child(footer)
            .into_any_element()
    }

    /// The error of the selected source and, when it has no driver, the way to download
    /// one: the message names the product before a helper would start without its driver.
    fn notice(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let selected = self.selected.clone()?;
        let source = self
            .sources
            .iter()
            .find(|source| source.id == selected)
            .cloned()?;
        let error = self.errors.get(&selected).cloned();
        let missing = self.driver_missing(&source) || self.driver_failed.contains(&selected);
        if error.is_none() && !missing {
            return None;
        }
        let mut block = div().flex().flex_col().gap(px(SPACE_XS)).p(px(SPACE_S));
        if let Some(error) = error {
            block = block.child(
                div()
                    .debug_selector(|| "database-error".to_owned())
                    .text_color(theme.stripe_error)
                    .child(error),
            );
        }
        if missing {
            let running = self
                .driver_download
                .as_ref()
                .is_some_and(|run| run.target == DownloadTarget::Source(selected.clone()));
            let mut line = div().flex().items_center().gap(px(SPACE_S));
            if running {
                if let Some(run) = &self.driver_download {
                    line = line.child(
                        div()
                            .debug_selector(|| "database-download-progress".to_owned())
                            .text_color(theme.text_muted)
                            .child(download_text(run)),
                    );
                }
                line = line.child(
                    small_button("database-download-cancel", "Cancel", theme)
                        .debug_selector(|| "database-download-cancel".to_owned())
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_download(cx))),
                );
            } else if let Some(package) = self.package_of(source.kind) {
                let id = selected.clone();
                line = line.child(
                    small_button("database-download-driver", "Download driver", theme)
                        .debug_selector(|| "database-download-driver".to_owned())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_download(DownloadTarget::Source(id.clone()), None, cx)
                        })),
                );
                line = line.child(
                    div()
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.text_muted)
                        .child(format!(
                            "{} · {} · {}",
                            package.coordinate, package.license, package.repository
                        )),
                );
            } else {
                line = line.child(
                    div()
                        .text_color(theme.text_muted)
                        .child("This product has no download."),
                );
            }
            block = block.child(
                div()
                    .debug_selector(|| "database-driver-missing".to_owned())
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_XS))
                    .child(
                        div()
                            .text_color(theme.stripe_error)
                            .child(driver_message(&source)),
                    )
                    .child(line),
            );
        }
        Some(block.into_any_element())
    }

    /// The question of a console close or a disconnect with a transaction still open.
    fn transaction_band(&mut self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(question) = &self.question else {
            return div().into_any_element();
        };
        let pending = self.pending_count_in(&question.source, question.database.as_deref());
        let name = self
            .sources
            .iter()
            .find(|source| source.id == question.source)
            .map_or_else(|| question.source.to_string(), |source| source.name.clone());
        let text = format!(
            "{name} has {}. Commit them before it closes?",
            pending_text(pending)
        );
        let commit = small_button("database-transaction-commit", "Commit", theme)
            .debug_selector(|| "database-transaction-commit".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                let Some(question) = this.question.take() else {
                    return;
                };
                this.decide_transaction_in(
                    question.source,
                    question.database.as_deref(),
                    false,
                    Some(question.action),
                    cx,
                );
            }));
        let rollback = small_button("database-transaction-rollback", "Rollback", theme)
            .debug_selector(|| "database-transaction-rollback".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                let Some(question) = this.question.take() else {
                    return;
                };
                this.decide_transaction_in(
                    question.source,
                    question.database.as_deref(),
                    true,
                    Some(question.action),
                    cx,
                );
            }));
        let cancel = small_button("database-transaction-cancel", "Cancel", theme)
            .debug_selector(|| "database-transaction-cancel".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                this.question = None;
                cx.notify();
            }));
        div()
            .id("database-transaction-question")
            .debug_selector(|| "database-transaction-question".to_owned())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(SPACE_M))
            .px(px(DIALOG_PADDING))
            .py(px(SPACE_S))
            .flex_none()
            .bg(theme.hover)
            .child(div().child(text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .child(commit)
                    .child(rollback)
                    .child(cancel),
            )
            .into_any_element()
    }

    /// The buttons over the tree: the new source, the refresh, the jump to the console of the
    /// selected source, Stop, and the folding of the whole tree.
    fn tree_toolbar(&mut self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_S))
            .border_b_1()
            .border_color(theme.border);
        bar = bar.child(
            icon_button("database-add", "general/add", "Data Source", None, theme)
                .debug_selector(|| "database-add".to_owned())
                .on_click(cx.listener(|this, _, _, cx| this.open_data_sources(Opening::New, cx))),
        );
        bar = bar.child(
            icon_button(
                "database-refresh",
                "general/refresh",
                "Refresh Schema",
                None,
                theme,
            )
            .debug_selector(|| "database-refresh".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                this.refresh_source_schema(this.selected.clone(), cx);
            })),
        );
        // The connection of the selected source: a press connects it or disconnects it, and
        // the tooltip names what it does.
        let selected = self.selected.clone();
        let connected = selected
            .as_ref()
            .is_some_and(|id| self.sessions.contains_key(id));
        let connect = icon_button(
            "database-connect",
            "general/link",
            if connected { "Disconnect" } else { "Connect" },
            None,
            theme,
        )
        .debug_selector(|| "database-connect".to_owned());
        bar = bar.child(match selected {
            Some(id) => connect.on_click(cx.listener(move |this, _, _, cx| {
                if this.sessions.contains_key(&id) {
                    this.disconnect_source(id.clone(), cx);
                } else {
                    this.connect_then(id.clone(), AfterConnect::Schema, cx);
                }
            })),
            None => connect.opacity(0.4),
        });
        let console = icon_button(
            "database-console",
            "general/openInToolWindow",
            "Jump to Console",
            None,
            theme,
        )
        .debug_selector(|| "database-console".to_owned());
        bar = bar.child(match self.selected.clone() {
            Some(id) => console.on_click(cx.listener(move |this, _, window, cx| {
                this.open_or_create_console(id.clone(), window, cx)
            })),
            None => console.opacity(0.4),
        });
        bar = bar.child(
            toolbar_dropdown(
                "database-consoles",
                Some(icon_sized("general/logs", TEXT_SMALL, theme).into_any_element()),
                "Consoles",
                theme,
            )
            .debug_selector(|| "database-consoles".to_owned())
            .tooltip(|_, cx| tooltip("All Query Consoles", None, cx))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                this.show_consoles_menu(event.position(), cx)
            })),
        );
        bar = bar.child(
            icon_button("database-stop", "run/stop", "Stop", None, theme)
                .debug_selector(|| "database-stop".to_owned())
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
        );
        bar = bar.child(
            icon_button("database-filter", "general/filter", "Filter", None, theme)
                .debug_selector(|| "database-filter".to_owned())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_tree_filter(window, cx))),
        );
        bar = bar.child(div().flex_1());
        bar = bar.child(
            icon_button(
                "database-collapse-all",
                "general/collapseAll",
                "Collapse All",
                None,
                theme,
            )
            .debug_selector(|| "database-collapse-all".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
        );
        bar = bar.child(
            icon_button(
                "database-shortcuts",
                "status/info",
                "Keyboard Shortcuts",
                None,
                theme,
            )
            .debug_selector(|| "database-shortcuts".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_modal_later(cx, |_panel, workspace, window, cx| {
                    ShortcutsModal::show(workspace, window, cx)
                })
            })),
        );
        bar.into_any_element()
    }

    fn toolbar(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .h(px(CONTROL_HEIGHT))
            .pl(px(SPACE_M))
            .pr(px(SPACE_S))
            .border_b_1()
            .border_color(theme.border);
        bar = bar.child(div().flex_1());
        for (index, action) in self.migrations.actions.clone().iter().enumerate() {
            let reason = action.unavailable.clone();
            let mut button = small_button(
                ("database-migrate", index),
                &format!("{} {}", action.tool.name(), action.kind.label()),
                theme,
            )
            .debug_selector(move || format!("database-migration-action-{index}"));
            if let Some(reason) = reason {
                let hint = SharedString::from(reason.clone());
                button = button
                    .text_color(theme.text_muted)
                    .cursor_default()
                    .tooltip(move |_, cx| tooltip(hint.clone(), None, cx));
            } else {
                button = button.on_click(cx.listener(move |this, _, window, cx| {
                    let Some(action) = this.migrations.actions.get(index).cloned() else {
                        return;
                    };
                    if action.kind == lang_api::MigrationActionKind::Clean {
                        this.clean_pending = Some(action);
                        this.show_modal_later(cx, |panel, workspace, window, cx| {
                            crate::database_modals::CleanModal::show(panel, workspace, window, cx)
                        });
                        cx.notify();
                    } else {
                        this.run_migration_action(&action, window, cx);
                    }
                }));
            }
            bar = bar.child(button);
        }
        // A dock of its own shows the status in its header, so the row does not repeat it.
        if self.results_dock.is_none()
            && let Some(status) = &self.status
        {
            bar = bar.child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(status.clone()),
            );
        }
        // Go to Object searches the tables, the views and the columns of every source the
        // tree loaded, as Quick Definition searches the files of the project. The row of
        // the window keeps it wide enough, whatever the width of the tree.
        let go_to = icon_button(
            "database-go-to-object",
            "general/search",
            "Go to Table or Object",
            None,
            theme,
        )
        .debug_selector(|| "database-go-to-object".to_owned());
        bar = bar.child(if self.sources.is_empty() {
            go_to.opacity(0.4)
        } else {
            go_to.on_click(cx.listener(|this, _, window, cx| this.go_to_object(window, cx)))
        });
        let copy_ready = self.copy_ready();
        let copy_cell = icon_button(
            "database-copy-cell",
            COPY_CELL_ICON,
            "Copy Cell",
            Some(DatabasePanel::copy_cell_key().into()),
            theme,
        )
        .debug_selector(|| "database-copy-cell".to_owned());
        bar = bar.child(if copy_ready {
            copy_cell.on_click(cx.listener(|this, _, _, cx| this.copy_cell(cx)))
        } else {
            copy_cell.opacity(0.4)
        });
        let copy_row = icon_button("database-copy-row", COPY_ROW_ICON, "Copy Row", None, theme)
            .debug_selector(|| "database-copy-row".to_owned());
        bar = bar.child(if copy_ready {
            copy_row.on_click(cx.listener(|this, _, _, cx| this.copy_row(cx)))
        } else {
            copy_row.opacity(0.4)
        });
        let _ = window;
        bar.into_any_element()
    }
}

impl Drop for DatabasePanel {
    fn drop(&mut self) {
        if let Some(scripted) = &self.scripted {
            scripted.closed.store(true, Ordering::Relaxed);
        }
        // A download of a closed window stops before it writes the rest of the file.
        if let Some(run) = &self.driver_download {
            run.cancel.cancel();
        }
    }
}

impl Render for DatabasePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        self.window = window.window_handle().downcast::<Workspace>();
        let workspace = self.workspace.clone();
        let options = crate::tool_menu::options_menu(
            workspace.clone(),
            workspace::DATABASE_TOOL,
            options_entries,
        );
        let hide = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.toggle_tool(DATABASE_TOOL, window, cx)
                })
                .ok();
        };
        let tree = self.tree(&theme, window, cx);
        let tree_bar = self.tree_toolbar(&theme, cx);
        let tree_filter = self.tree_filter_row(&theme, cx);
        let width = match self.tree_width {
            Some(width) => width,
            None => self.default_tree_width(window, &theme),
        }
        .max(TREE_MIN);
        let tree = div()
            .id("database-tree-pane")
            .debug_selector(|| "database-tree-pane".to_owned())
            .flex()
            .flex_col()
            .h_full()
            .child(tree_bar)
            .children(tree_filter)
            .child(div().flex_1().min_h_0().child(tree));
        // A product that gives the results a dock of their own leaves the tree alone in the
        // dock of the window, at its whole width.
        let docked = self.results_dock.is_some();
        let tree = if docked {
            tree.flex_1().w_full()
        } else {
            tree.flex_none().w(px(width))
        };
        let toolbar = (!docked).then(|| self.toolbar(&theme, window, cx));
        let content = if docked {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(tree)
                .into_any_element()
        } else {
            // The divider between the tree and the console: a drag of it sets the width of
            // the tree.
            let divider = div()
                .id("database-tree-split")
                .debug_selector(|| "database-tree-split".to_owned())
                .flex_none()
                .w(px(TREE_SPLIT))
                .h_full()
                .flex()
                .justify_center()
                .occlude()
                .cursor_col_resize()
                .child(div().w(px(1.)).h_full().bg(theme.border))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.tree_drag = Some(TreeDrag {
                            start: f32::from(event.position.x),
                            value: width,
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            let right = self.render_results_body(&theme, window, cx);
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(tree)
                .child(divider)
                .child(right)
                .into_any_element()
        };
        // The group of the header: its Options and actions show under the pointer over the window.
        island(&theme)
            .group("bottom-panel")
            .id("database-panel")
            .debug_selector(|| "database-panel".to_owned())
            .key_context("Database ToolWindow")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.key(event, window, cx)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.drag_tree(event, window, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_tree_drag(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_tree_drag(cx)),
            )
            .on_action(cx.listener(|this, _: &Stop, _, cx| this.stop(cx)))
            .on_action(cx.listener(|this, _: &TreePrevious, window, cx| {
                this.tree_key(TreeKey::Previous, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeNext, window, cx| {
                this.tree_key(TreeKey::Next, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeFirst, window, cx| {
                this.tree_key(TreeKey::First, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeLast, window, cx| {
                this.tree_key(TreeKey::Last, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeExpand, window, cx| {
                this.tree_key(TreeKey::Expand, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeCollapse, window, cx| {
                this.tree_key(TreeKey::Collapse, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeOpen, window, cx| {
                this.tree_key(TreeKey::Open, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeConsole, window, cx| {
                this.tree_key(TreeKey::Console, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeNewSource, window, cx| {
                this.tree_key(TreeKey::NewSource, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeDelete, window, cx| {
                this.tree_key(TreeKey::Delete, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeRename, window, cx| {
                this.tree_key(TreeKey::Rename, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeQuickDoc, window, cx| {
                this.tree_key(TreeKey::QuickDoc, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeRefresh, window, cx| {
                this.tree_key(TreeKey::Refresh, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenQueryHistory, window, cx| {
                let source = this.selected.clone();
                this.open_query_history(source, window, cx)
            }))
            // Escape is bound to Dismiss, which the keys of the window do not see: the
            // filter field of the tree closes on it, and any other Dismiss goes on to the
            // window.
            .on_action(cx.listener(|this, _: &workspace::Dismiss, _, cx| {
                let closed = this.tree_filter_open || this.result_filter_open;
                if this.tree_filter_open {
                    this.close_tree_filter(cx);
                }
                if this.result_filter_open {
                    this.close_result_filter(cx);
                }
                workspace::forward_dismiss(closed, cx);
            }))
            .flex()
            .flex_col()
            .h_full()
            .child(
                panel_header(
                    "Database",
                    "bottom-panel",
                    "database",
                    options,
                    hide,
                    &theme,
                )
                .debug_selector(|| "database-header".to_owned()),
            )
            .children(toolbar)
            .child(content)
    }
}

/// The results of the console alone: the body of the window when the product gives it a
/// dock of its own, and the right side of the window beside the tree otherwise.
impl DatabasePanel {
    pub(crate) fn render_results_body(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let notice = self.notice(theme, cx);
        let question = self.transaction_band(theme, cx);
        let console = self.console_toolbar(theme, window, cx);
        let tabs = self.result_tabs(theme, cx);
        let result = self.result_table(theme, window, cx);
        let mut body = div().flex().flex_col().flex_1().min_w_0().min_h_0();
        // A dock of its own has no row of its own for the actions and the copy buttons, so
        // the results take the row the tree left behind.
        if self.results_dock.is_some() {
            body = body.child(self.toolbar(theme, window, cx));
        }
        body.children(notice)
            .child(question)
            .child(console)
            .child(tabs)
            .child(result)
            .into_any_element()
    }
}

/// The results of the console in a dock of their own, under the editor. The panel draws
/// what [`DatabasePanel`] keeps, and follows it: a statement that ends, a tab that opens or
/// a notice that appears in the Database window redraws this panel in the same frame.
pub(crate) struct DatabaseResultsPanel {
    database: Entity<DatabasePanel>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
}

impl DatabaseResultsPanel {
    pub(crate) fn create(
        database: Entity<DatabasePanel>,
        workspace: WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Entity<Self> {
        let observed = database.clone();
        cx.new(move |cx| {
            cx.observe(&observed, |_, _, cx| cx.notify()).detach();
            Self {
                database,
                workspace,
                focus: cx.focus_handle(),
            }
        })
    }

    pub(crate) fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DatabaseResultsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let status = self.database.read(cx).status.clone();
        let workspace = self.workspace.clone();
        let hide = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.toggle_tool(DATABASE_RESULTS_TOOL, window, cx)
                })
                .ok();
        };
        let mut head = div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Results"),
            );
        if let Some(status) = status {
            head = head.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child(status),
            );
        }
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .flex_none()
            .h(px(CONTROL_HEIGHT))
            .pl(px(SPACE_M))
            .pr(px(SPACE_S))
            .text_size(px(UI_SIZE))
            .child(head)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_XS))
                    .flex_none()
                    .child(
                        toolbar_button(
                            "database-results-hide",
                            "general/hide",
                            "Hide",
                            Some("Shift+Escape".into()),
                            &theme,
                        )
                        .debug_selector(|| "database-results-hide".to_owned())
                        .on_click(hide),
                    ),
            );
        let body = self.database.update(cx, |database, cx| {
            database.render_results_body(&theme, window, cx)
        });
        island(&theme)
            .group("bottom-panel")
            .id("database-results-panel")
            .debug_selector(|| "database-results-panel".to_owned())
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .h_full()
            .child(header)
            .child(body)
    }
}

/// Alt+Shift+E: explains the statement at the caret of the open console in a tab of its
/// own. The key is clear of the IDEA keymap, where Ctrl+Shift+E is Recent Locations.
pub(crate) fn explain_plan(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let path = match workspace.active_path() {
        Some(path) => path,
        None => return,
    };
    let Some(root) = cx
        .try_global::<DatabaseConsoleRoot>()
        .map(|root| root.0.clone())
    else {
        return;
    };
    let Some(source) = database::source_of_console(&root, &path) else {
        return;
    };
    let Some(view) = workspace
        .active_view()
        .and_then(|view| view.downcast::<EditorView>().ok())
    else {
        return;
    };
    let selection = view.read(cx).selected_text();
    let text = selection.or_else(|| {
        let caret = view.read(cx).caret().0;
        view.read(cx)
            .text()
            .and_then(|text| database::statement_at(&text, caret))
    });
    let Some(text) = text else {
        return;
    };
    let Some(panel) = cx
        .try_global::<ActiveDatabase>()
        .map(|panel| panel.0.clone())
    else {
        return;
    };
    let dock = panel.read(cx).results_dock().unwrap_or(DATABASE_TOOL);
    workspace.show_tool(dock, window, cx);
    panel.update(cx, |panel, cx| panel.explain(source, text, cx));
}

/// The plain syntax of a console file: no grammar, but Ctrl+Enter belongs to the window.
pub(crate) fn install(state_dir: PathBuf, cx: &mut App) {
    cx.set_global(DatabaseConsoleRoot(state_dir.clone()));
    let console_dir = state_dir.clone();
    cx.set_global(RunFiles(Arc::new(move |path: &Path| {
        database::source_of_console(&console_dir, path).is_some()
            || crate::database_console::is_sql_file(path)
    })));
    crate::database_console::install(state_dir.clone(), cx);
    let mut extra = cx
        .try_global::<ExtraTemplates>()
        .map(|extra| extra.0.clone())
        .unwrap_or_default();
    let sql_templates: fn(&Path) -> Option<&'static editor_view::TemplateLanguage> =
        crate::database_console::templates_for;
    if !extra.contains(&sql_templates) {
        extra.push(sql_templates);
        cx.set_global(ExtraTemplates(extra));
    }
    let bar = cx.try_global::<FileBar>().map(|bar| bar.0.clone());
    cx.set_global(FileBar(Rc::new(
        move |path: &Path, window: &mut Window, cx: &mut Context<EditorView>| {
            sql_file_bar(path, window, cx)
                .or_else(|| bar.as_ref().and_then(|bar| bar(path, window, cx)))
        },
    )));
    let titles = cx.try_global::<TabTitles>().map(|titles| titles.0.clone());
    let title_root = state_dir.clone();
    cx.set_global(TabTitles(Rc::new(move |path: &Path, cx: &App| {
        console_tab_title(&title_root, path, cx)
            .or_else(|| titles.as_ref().and_then(|titles| titles(path, cx)))
    })));
}

/// The name and the icon of the tab of a console: the source it belongs to, as DataGrip
/// names the tab of a console, rather than `console.sql` of a folder of the state.
fn console_tab_title(
    state_dir: &Path,
    path: &Path,
    cx: &App,
) -> Option<(&'static str, SharedString)> {
    let source = database::source_of_console(state_dir, path)?;
    let panel = cx.try_global::<ActiveDatabase>()?.0.clone();
    let title = panel.read_with(cx, |panel, _| {
        let source_name = panel.source_title(&source);
        database::console_display_title(&source_name, path)
    });
    Some(("toolwindows/database", title.into()))
}

/// The row above the text of a SQL console or a `.sql` script of the project: what runs
/// its statements and how, as the toolbar of the Database window over its results.
fn sql_file_bar(
    path: &Path,
    _window: &mut Window,
    cx: &mut Context<EditorView>,
) -> Option<AnyElement> {
    if !crate::database_console::is_sql_file(path) {
        return None;
    }
    let root = cx.try_global::<DatabaseConsoleRoot>()?.0.clone();
    let console_source = database::source_of_console(&root, path);
    let panel = cx.try_global::<ActiveDatabase>()?.0.clone();
    // The row follows the window without a redraw of the file: the window keeps the
    // editor of each SQL file and notifies it when the state the row shows changes.
    let view = cx.entity().downgrade();
    let bar_path = path.to_path_buf();
    panel.update(cx, |panel, _| {
        panel.sql_views.insert(bar_path, view.clone());
    });
    let theme = *cx.global::<Theme>();
    let target = path.to_path_buf();
    let (source, source_label, running, manual, schemas, schema, database, databases, safety) =
        panel.read_with(cx, |panel, _| {
            let source = console_source
                .clone()
                .or_else(|| panel.file_sources.get(path).cloned());
            let label = source
                .as_ref()
                .map_or_else(|| "No data source".to_owned(), |id| panel.source_title(id));
            // The database the file runs against: the one picked for it, or the one the
            // source names, so the row always shows where the statements go.
            let database = source.as_ref().and_then(|id| {
                panel.console_database_of(path).or_else(|| {
                    let database = panel.default_database_for(id);
                    (!database.trim().is_empty()).then_some(database)
                })
            });
            let running = source.as_ref().is_some_and(|id| {
                panel
                    .query_ids
                    .contains_key(&panel.target_key(id, database.as_deref()))
            });
            let manual = source
                .as_ref()
                .is_some_and(|id| !panel.auto_commit_in(id, database.as_deref()));
            let schemas = source
                .as_ref()
                .map(|id| panel.schemas_in(id, database.as_deref()))
                .unwrap_or_default();
            let schema = source
                .as_ref()
                .and_then(|id| panel.default_schema_in(id, database.as_deref()));
            let databases = source
                .as_ref()
                .map(|id| panel.available_databases(id))
                .unwrap_or_default();
            let safety = source
                .as_ref()
                .map(|id| panel.safety_for(id))
                .unwrap_or_default();
            (
                source, label, running, manual, schemas, schema, database, databases, safety,
            )
        });
    let mut bar = div()
        .id("database-sql-file-bar")
        .debug_selector(|| "database-sql-file-bar".to_owned())
        .flex()
        .items_center()
        .gap(px(SPACE_XS))
        .h(px(CONTROL_HEIGHT))
        .px(px(SPACE_S))
        .border_b_1()
        .border_color(theme.border);
    let execute = icon_button(
        "database-sql-execute",
        "run/run",
        "Execute",
        Some("Ctrl+Enter".into()),
        &theme,
    )
    .debug_selector(|| "database-sql-execute".to_owned());
    // Execute connects a source that is not connected yet, as Ctrl+Enter does, and opens
    // the Database window where the result shows.
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            let target = target.clone();
            execute.on_click(move |_, window, cx: &mut App| {
                let workspace = panel.read(cx).workspace.clone();
                let dock = panel.read(cx).results_dock().unwrap_or(DATABASE_TOOL);
                workspace
                    .update(cx, |workspace, cx| workspace.show_tool(dock, window, cx))
                    .ok();
                panel.update(cx, |panel, cx| {
                    panel.execute_file(source.clone(), target.clone(), cx)
                });
            })
        }
        None => execute.opacity(0.4),
    });
    // Run Script runs every statement of the file, without the Choose Statement window
    // that Execute opens over a text of several parts.
    let run_script = icon_button(
        "database-sql-run-script",
        "run/restart",
        "Run Script",
        None,
        &theme,
    )
    .debug_selector(|| "database-sql-run-script".to_owned());
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            let target = target.clone();
            run_script.on_click(move |_, window, cx: &mut App| {
                let workspace = panel.read(cx).workspace.clone();
                let dock = panel.read(cx).results_dock().unwrap_or(DATABASE_TOOL);
                workspace
                    .update(cx, |workspace, cx| workspace.show_tool(dock, window, cx))
                    .ok();
                let view = panel.read(cx).workspace.upgrade().and_then(|workspace| {
                    workspace
                        .read(cx)
                        .view_of(&target)
                        .and_then(|view| view.downcast::<EditorView>().ok())
                });
                let text = view
                    .as_ref()
                    .and_then(|view| view.read(cx).text())
                    .or_else(|| std::fs::read_to_string(&target).ok());
                let Some(text) = text else {
                    return;
                };
                panel.update(cx, |panel, cx| {
                    panel.record_console_history(&target, &text);
                    let database = panel.console_database_of(&target);
                    panel.run_script_in(source.clone(), database, text, cx);
                });
            })
        }
        None => run_script.opacity(0.4),
    });
    // Stop keeps its place without a statement in flight, grey as in DataGrip, so the row
    // does not move under the pointer when a statement starts.
    let stop = icon_button(
        "database-sql-stop",
        "run/stop",
        "Stop",
        Some("Ctrl+F2".into()),
        &theme,
    )
    .debug_selector(|| "database-sql-stop".to_owned());
    bar = bar.child(match (&source, running) {
        (Some(source), true) => {
            let panel = panel.clone();
            let source = source.clone();
            let database = database.clone();
            stop.on_click(move |_, _, cx: &mut App| {
                panel.update(cx, |panel, cx| {
                    panel.stop_source_in(source.clone(), database.as_deref(), cx)
                });
            })
        }
        _ => stop.opacity(0.4),
    });
    // Explain Plan of the statement at the caret, beside Run and Stop, as DataGrip keeps
    // it: the plan opens in the dock where the results of the console show.
    let explain = icon_button(
        "console-explain",
        "run/profiler",
        "Explain Plan",
        Some("Alt+Shift+E".into()),
        &theme,
    )
    .debug_selector(|| "console-explain".to_owned());
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            let target = target.clone();
            explain.on_click(move |_, window, cx: &mut App| {
                let view = panel.read(cx).workspace.upgrade().and_then(|workspace| {
                    workspace
                        .read(cx)
                        .view_of(&target)
                        .and_then(|view| view.downcast::<EditorView>().ok())
                });
                let text = view.and_then(|view| {
                    let selection = view.read(cx).selected_text();
                    selection.or_else(|| {
                        let caret = view.read(cx).caret().0;
                        view.read(cx)
                            .text()
                            .and_then(|text| database::statement_at(&text, caret))
                    })
                });
                let Some(text) = text else {
                    return;
                };
                let workspace = panel.read(cx).workspace.clone();
                let dock = panel.read(cx).results_dock().unwrap_or(DATABASE_TOOL);
                workspace
                    .update(cx, |workspace, cx| workspace.show_tool(dock, window, cx))
                    .ok();
                panel.update(cx, |panel, cx| {
                    let database = panel.console_database_of(&target);
                    panel.explain_in(source.clone(), database, text, false, cx)
                });
            })
        }
        None => explain.opacity(0.4),
    });
    // Explain Analyze runs the statement of the caret and shows what every step of the plan
    // really did, beside Explain Plan.
    let analyze = icon_button(
        "console-explain-analyze",
        "run/profiler",
        "Explain Analyze",
        None,
        &theme,
    )
    .debug_selector(|| "console-explain-analyze".to_owned());
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            let target = target.clone();
            analyze.on_click(move |_, window, cx: &mut App| {
                let view = panel.read(cx).workspace.upgrade().and_then(|workspace| {
                    workspace
                        .read(cx)
                        .view_of(&target)
                        .and_then(|view| view.downcast::<EditorView>().ok())
                });
                let text = view.and_then(|view| {
                    let selection = view.read(cx).selected_text();
                    selection.or_else(|| {
                        let caret = view.read(cx).caret().0;
                        view.read(cx)
                            .text()
                            .and_then(|text| database::statement_at(&text, caret))
                    })
                });
                let Some(text) = text else {
                    return;
                };
                let workspace = panel.read(cx).workspace.clone();
                let dock = panel.read(cx).results_dock().unwrap_or(DATABASE_TOOL);
                workspace
                    .update(cx, |workspace, cx| workspace.show_tool(dock, window, cx))
                    .ok();
                panel.update(cx, |panel, cx| {
                    let database = panel.console_database_of(&target);
                    panel.explain_in(source.clone(), database, text, true, cx)
                });
            })
        }
        None => analyze.opacity(0.4),
    });
    let open_object = icon_button(
        "console-open-object",
        "general/locate",
        "Go to Object",
        None,
        &theme,
    )
    .debug_selector(|| "console-open-object".to_owned());
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            let target = target.clone();
            open_object.on_click(move |_, window, cx: &mut App| {
                panel.update(cx, |panel, cx| {
                    panel.open_object_at_caret(source.clone(), &target, window, cx)
                });
            })
        }
        None => open_object.opacity(0.4),
    });
    bar = bar.child(bar_separator(&theme));
    let mode = if manual { "Tx: Manual" } else { "Tx: Auto" };
    let tx = toolbar_dropdown("database-sql-tx", None, mode, &theme)
        .debug_selector(|| "database-sql-tx".to_owned());
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            let database = database.clone();
            tx.on_click(move |event: &ClickEvent, _, cx: &mut App| {
                panel.update(cx, |panel, cx| {
                    panel.transaction_menu_in(
                        source.clone(),
                        database.clone(),
                        event.position(),
                        cx,
                    )
                });
            })
        }
        None => tx.opacity(0.4),
    });
    if manual && let Some(source) = &source {
        let commit_panel = panel.clone();
        let commit_source = source.clone();
        let commit_database = database.clone();
        bar = bar.child(
            small_button("database-sql-commit", "Commit", &theme)
                .debug_selector(|| "database-sql-commit".to_owned())
                .tooltip(|_, cx| tooltip("Commit the transaction", None, cx))
                .on_click(move |_, _, cx: &mut App| {
                    commit_panel.update(cx, |panel, cx| {
                        panel.decide_transaction_in(
                            commit_source.clone(),
                            commit_database.as_deref(),
                            false,
                            None,
                            cx,
                        )
                    });
                }),
        );
        let rollback_panel = panel.clone();
        let rollback_source = source.clone();
        let rollback_database = database.clone();
        bar = bar.child(
            small_button("database-sql-rollback", "Rollback", &theme)
                .debug_selector(|| "database-sql-rollback".to_owned())
                .tooltip(|_, cx| tooltip("Roll back the transaction", None, cx))
                .on_click(move |_, _, cx: &mut App| {
                    rollback_panel.update(cx, |panel, cx| {
                        panel.decide_transaction_in(
                            rollback_source.clone(),
                            rollback_database.as_deref(),
                            true,
                            None,
                            cx,
                        )
                    });
                }),
        );
    }
    bar = bar.child(bar_separator(&theme));
    // Format SQL is the editing group: it formats the selection, or the whole console when
    // nothing is selected, as one step of the undo of the editor.
    let format = icon_button(
        "console-format-sql",
        "general/wordWrap",
        "Format SQL",
        Some("Ctrl+Alt+L".into()),
        &theme,
    )
    .debug_selector(|| "console-format-sql".to_owned())
    .on_click(cx.listener(|view, _, _, cx| {
        let settings = cx.try_global::<Settings>().cloned().unwrap_or_default();
        if let Some(edit) = crate::database_console::format_editor_edit(view, &settings) {
            view.apply_document_edits(vec![edit], cx);
        }
    }));
    bar = bar.child(format);
    let history = icon_button(
        "database-sql-history",
        "general/history",
        "Browse Query History",
        None,
        &theme,
    )
    .debug_selector(|| "database-sql-history".to_owned());
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            history.on_click(move |_: &ClickEvent, window, cx: &mut App| {
                panel.update(cx, |panel, cx| {
                    panel.open_query_history(Some(source.clone()), window, cx)
                });
            })
        }
        None => {
            let panel = panel.clone();
            history.on_click(move |_: &ClickEvent, window, cx: &mut App| {
                panel.update(cx, |panel, cx| panel.open_query_history(None, window, cx));
            })
        }
    });
    bar = bar.child(bar_separator(&theme));
    // The snippets of the console: a short abbreviation and the statement it stands for,
    // filled with the table the tree selects.
    let snippets = toolbar_dropdown(
        "database-sql-snippets",
        Some(icon_sized("general/newFile", TEXT_SMALL, &theme).into_any_element()),
        "Snippets",
        &theme,
    )
    .debug_selector(|| "database-sql-snippets".to_owned())
    .tooltip(|_, cx| tooltip("SQL Snippets", None, cx));
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            let path = target.clone();
            snippets.on_click(move |event: &ClickEvent, _, cx: &mut App| {
                panel.update(cx, |panel, cx| {
                    panel.show_snippets_menu(source.clone(), path.clone(), event.position(), cx)
                });
            })
        }
        None => snippets.opacity(0.4),
    });
    // The library of saved queries: the query of the console is one name away from it, and
    // a query of the library lands at the caret or runs against the source.
    let bookmarks = toolbar_dropdown(
        "database-sql-bookmarks",
        Some(icon_sized("general/star", TEXT_SMALL, &theme).into_any_element()),
        "Bookmarks",
        &theme,
    )
    .debug_selector(|| "database-sql-bookmarks".to_owned())
    .tooltip(|_, cx| tooltip("Saved Queries & Bookmarks", None, cx));
    bar = bar.child(match &source {
        Some(source) => {
            let panel = panel.clone();
            let source = source.clone();
            let path = target.clone();
            let editor = view.clone();
            bookmarks.on_click(move |_: &ClickEvent, window, cx: &mut App| {
                panel.update(cx, |panel, cx| {
                    panel.open_saved_queries(
                        source.clone(),
                        path.clone(),
                        editor.clone(),
                        window,
                        cx,
                    )
                });
            })
        }
        None => bookmarks.opacity(0.4),
    });
    bar = bar.child(div().flex_1());
    // The right end names what the statements run against: a console follows its source,
    // a script of the project picks one. The marks before the name say whether the source
    // is an environment of the user's color and whether it is read-only.
    bar = bar.children(safety_badge(safety, "database-sql", &theme));
    let is_console = console_source.is_some();
    if is_console && source.is_some() {
        let panel = panel.clone();
        let target = target.clone();
        let name = console_name(&target);
        bar = bar.child(
            toolbar_dropdown(
                "database-sql-console",
                Some(icon_sized("toolwindows/database", TEXT_SMALL, &theme).into_any_element()),
                name,
                &theme,
            )
            .debug_selector(|| "database-sql-console".to_owned())
            .tooltip(|_, cx| tooltip("Switch Console", None, cx))
            .on_click(move |event: &ClickEvent, _, cx: &mut App| {
                panel.update(cx, |panel, cx| {
                    panel.show_console_switch_menu(target.clone(), event.position(), cx)
                });
            }),
        );
    }
    let source_button = toolbar_dropdown(
        "database-sql-source",
        Some(icon_sized("toolwindows/database", TEXT_SMALL, &theme).into_any_element()),
        source_label,
        &theme,
    )
    .debug_selector(|| "database-sql-source".to_owned());
    bar = bar.child(if is_console {
        source_button.cursor_default()
    } else {
        let panel = panel.clone();
        let target = target.clone();
        source_button.on_click(move |_, window, cx: &mut App| {
            panel.update(cx, |panel, cx| {
                panel.show_sql_source_menu(target.clone(), window, cx)
            });
        })
    });
    // The database the file runs against: any SQL file names it, not only a console, so a
    // script of the project shows the database its statements go to.
    if !databases.is_empty()
        && let Some(source) = &source
    {
        let panel = panel.clone();
        let source = source.clone();
        let target = target.clone();
        let label = database.clone().unwrap_or_else(|| "default".to_owned());
        bar = bar.child(
            toolbar_dropdown("database-sql-database", None, label, &theme)
                .debug_selector(|| "database-sql-database".to_owned())
                .tooltip(|_, cx| tooltip("Target Database", None, cx))
                .on_click(move |event: &ClickEvent, _, cx: &mut App| {
                    panel.update(cx, |panel, cx| {
                        panel.database_menu(target.clone(), source.clone(), event.position(), cx)
                    });
                }),
        );
    }
    if !schemas.is_empty()
        && let Some(source) = &source
    {
        let panel = panel.clone();
        let source = source.clone();
        let database = database.clone();
        let label = schema.unwrap_or_else(|| "default".to_owned());
        bar = bar.child(
            toolbar_dropdown("database-sql-schema", None, label, &theme)
                .debug_selector(|| "database-sql-schema".to_owned())
                .on_click(move |event: &ClickEvent, _, cx: &mut App| {
                    panel.update(cx, |panel, cx| {
                        panel.schema_menu_in(source.clone(), database.clone(), event.position(), cx)
                    });
                }),
        );
    }
    Some(bar.into_any_element())
}

/// The name of a console file as the window shows it: `console`, `console 2` or the stem of
/// another `.sql` file of the console folder.
fn console_name(path: &Path) -> String {
    match database::console_number(path) {
        Some(1) => "console".to_owned(),
        Some(number) => format!("console {number}"),
        None => path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("console")
            .to_owned(),
    }
}

/// The rows the limit dropdown of the console toolbar offers, besides the whole result.
const RESULT_LIMITS: [usize; 4] = [100, 500, 1000, 5000];

/// What Execute runs of a SQL file: the selection or the only part the caret offers, the
/// parts the Choose Statement to Execute window asks about, or nothing.
enum SqlExecution {
    Run(String),
    Choose(Vec<ExecutionScope>, String),
    Empty,
}

/// The parts of a SQL file that Execute may run, read from the editor of the file or, with
/// no tab open, from the file itself.
fn sql_execution(path: &Path, view: Option<&Entity<EditorView>>, cx: &App) -> SqlExecution {
    let Some(view) = view else {
        // No tab of the file is open: the file still holds the statements the button runs,
        // and the first one is the one the caret would stand in.
        return std::fs::read_to_string(path)
            .ok()
            .and_then(|text| database::statement_at(&text, 0))
            .map_or(SqlExecution::Empty, SqlExecution::Run);
    };
    // A selection is what the user asked for: it runs as it stands, without a question.
    if let Some(text) = view.read(cx).selected_text() {
        return SqlExecution::Run(text);
    }
    let Some(text) = view.read(cx).text() else {
        return SqlExecution::Empty;
    };
    let (line, column) = view.read(cx).caret();
    let caret = database::byte_offset_at(&text, line, column);
    let mut candidates = database::execution_candidates(&text, caret);
    if candidates.len() <= 1 {
        return candidates
            .pop()
            .map_or(SqlExecution::Empty, |scope| SqlExecution::Run(scope.sql));
    }
    SqlExecution::Choose(candidates, text)
}

/// The marks a source carries into the tree, the badge of the console and the row above a
/// SQL file: the strip of the color of its tag and the `RO` badge of a read-only one, as
/// DataGrip marks an environment and a connection it protects. `selector` names the marks
/// for the window tests; a source with no color and no flag adds nothing.
fn safety_badge(safety: SourceSafety, selector: &str, theme: &Theme) -> Option<Div> {
    if safety.color == SourceColor::Default && !safety.read_only {
        return None;
    }
    let tag = format!("{selector}-tag");
    let read_only = format!("{selector}-ro");
    let mut badge = div().flex().flex_none().items_center().gap(px(SPACE_XS));
    if let Some(hue) = crate::database_sources::tag_color(safety.color) {
        badge = badge.child(
            div()
                .debug_selector(move || tag.clone())
                .flex_none()
                .w(px(2.))
                .h(px(12.))
                .rounded(px(1.))
                .bg(hue),
        );
    }
    if safety.read_only {
        badge = badge.child(
            div()
                .debug_selector(move || read_only.clone())
                .flex_none()
                .h(px(14.))
                .px(px(SPACE_XS))
                .flex()
                .items_center()
                .rounded(px(2.))
                .bg(theme.hover)
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.text_secondary)
                .child("RO"),
        );
    }
    Some(badge)
}

/// The thin line between the groups of the row above a SQL file.
fn bar_separator(theme: &Theme) -> Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(16.))
        .mx(px(SPACE_XS))
        .bg(theme.border)
}

/// Runs the selection or the statement at the caret of a `.sql` console or script, and
/// asks which part of a text with more than one part to run, as Ctrl+Enter does in
/// DataGrip. The answer is `false` when the file is not SQL, so another tool may take the
/// key; `_line` is the line the editor reported, while the run reads the caret itself.
pub(crate) fn run_line(
    view: &Entity<EditorView>,
    _line: usize,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> bool {
    let path = view.read(cx).path().to_path_buf();
    let sql_file = crate::database_console::is_sql_file(&path);
    let Some(panel) = cx
        .try_global::<ActiveDatabase>()
        .map(|panel| panel.0.clone())
    else {
        return false;
    };
    let source = panel.read(cx).source_of_script(&path);
    let Some(source) = source else {
        if sql_file {
            workspace.notify_warning(
                "Run SQL Script",
                "Choose a data source in the bar above the file.",
                cx,
            );
            return true;
        }
        return false;
    };
    let dock = panel.read(cx).results_dock().unwrap_or(DATABASE_TOOL);
    workspace.show_tool(dock, window, cx);
    // The console keeps the focus: the next statement is typed where the last one was
    // written, as in a console that runs what its editor holds.
    let focus = view.read(cx).focus_handle(cx);
    window.focus(&focus, cx);
    let editor = view.clone();
    panel.update(cx, |panel, cx| {
        panel.execute_file_in(source, path, Some(editor), cx)
    });
    true
}

/// Run SQL Script: every statement of the open `.sql` file, with the choice of the
/// settings about the first failure.
pub(crate) fn run_script(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(view) = workspace
        .active_view()
        .and_then(|view| view.downcast::<EditorView>().ok())
    else {
        return;
    };
    let path = view.read(cx).path().to_path_buf();
    if !crate::database_console::is_sql_file(&path) {
        return;
    }
    let Some(panel) = cx
        .try_global::<ActiveDatabase>()
        .map(|panel| panel.0.clone())
    else {
        return;
    };
    let source = panel.read(cx).source_of_script(&path);
    let Some(source) = source else {
        workspace.notify_warning(
            "Run SQL Script",
            "Choose a data source in the bar above the file.",
            cx,
        );
        return;
    };
    let Some(text) = view.read(cx).text() else {
        return;
    };
    let dock = panel.read(cx).results_dock().unwrap_or(DATABASE_TOOL);
    workspace.show_tool(dock, window, cx);
    let database = panel.read(cx).console_database_of(&path);
    panel.update(cx, |panel, cx| {
        panel.run_script_in(source, database, text, cx)
    });
}

/// Explain Plan or Explain Analyze of the statement at the caret of a `.sql` console or
/// script, from the context menu of its editor. `analyze` runs the statement and reads the
/// numbers of every step of its plan.
pub(crate) fn explain_sql_file(
    workspace: &mut Workspace,
    view: &Entity<EditorView>,
    analyze: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let path = view.read(cx).path().to_path_buf();
    if !crate::database_console::is_sql_file(&path) {
        return;
    }
    let Some(panel) = cx
        .try_global::<ActiveDatabase>()
        .map(|panel| panel.0.clone())
    else {
        return;
    };
    let Some(source) = panel.read(cx).source_of_script(&path) else {
        workspace.notify_warning(
            if analyze {
                "Explain Analyze"
            } else {
                "Explain Plan"
            },
            "Choose a data source in the bar above the file.",
            cx,
        );
        return;
    };
    let text = {
        let editor = view.read(cx);
        editor.selected_text().or_else(|| {
            let line = editor.caret().0;
            editor
                .text()
                .and_then(|text| database::statement_at(&text, line))
        })
    };
    let Some(text) = text else {
        return;
    };
    let dock = panel.read(cx).results_dock().unwrap_or(DATABASE_TOOL);
    workspace.show_tool(dock, window, cx);
    panel.update(cx, |panel, cx| {
        let database = panel.console_database_of(&path);
        panel.explain_in(source, database, text, analyze, cx)
    });
}

/// Stops the statement of the console or the script of `view`, as Ctrl+F2 does. The
/// answer is `false` when the file is not SQL, so another tool may take the key.
pub(crate) fn stop_line(
    view: &Entity<EditorView>,
    workspace: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> bool {
    let path = view.read(cx).path().to_path_buf();
    let Some(panel) = cx
        .try_global::<ActiveDatabase>()
        .map(|panel| panel.0.clone())
    else {
        return false;
    };
    let source = panel.read(cx).source_of_script(&path);
    let Some(source) = source else {
        return false;
    };
    let _ = workspace;
    let database = panel.read(cx).console_database_of(&path);
    panel.update(cx, |panel, cx| {
        panel.stop_source_in(source, database.as_deref(), cx)
    });
    true
}

/// The line of a download in flight: the version when it is known, the percent when the
/// server announced the size, the bytes otherwise.
fn download_text(run: &DriverDownload) -> String {
    let version = run
        .version
        .as_deref()
        .map(|version| format!(" {version}"))
        .unwrap_or_default();
    match run.progress.total() {
        Some(total) if total > 0 => format!(
            "Downloading the {} driver{version}: {}%",
            run.kind.title(),
            run.progress.written() * 100 / total
        ),
        _ => format!(
            "Downloading the {} driver{version}: {} KB",
            run.kind.title(),
            run.progress.written() / 1024
        ),
    }
}

/// The message of a source that has no driver to start the helper with.
/// The entries of the options menu of the window: whether the system schemas are listed.
fn options_entries(cx: &mut App) -> Vec<MenuEntry> {
    let Some(panel) = cx
        .try_global::<ActiveDatabase>()
        .map(|active| active.0.clone())
    else {
        return Vec::new();
    };
    let shown = panel.read(cx).show_system_schemas;
    let toggle = panel.clone();
    let mut entry = MenuEntry::new("Show system schemas", move |_, cx| {
        toggle.update(cx, |panel, cx| panel.toggle_system_schemas(cx));
    });
    if shown {
        entry = entry.icon("general/check");
    }
    let export = panel.clone();
    vec![
        entry,
        MenuEntry::separator(),
        MenuEntry::new("Export Data Sources…", move |_, cx| {
            export.update(cx, |panel, cx| panel.export_sources(cx));
        }),
        MenuEntry::new("Import Data Sources…", move |_, cx| {
            panel.update(cx, |panel, cx| panel.prompt_import_sources(cx));
        }),
    ]
}

fn driver_message(source: &Source) -> String {
    format!("No {} driver.", source.kind.title())
}

/// Whether the answer of a helper says that it found no driver to load.
fn driver_refused(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "no suitable driver",
        "classnotfoundexception",
        "no driver",
        "driver class",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

pub(crate) fn small_button(id: impl Into<ElementId>, label: &str, theme: &Theme) -> Stateful<Div> {
    let hover = theme.hover;
    let pressed = theme.pressed;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(FIELD_HEIGHT))
        .px(px(SPACE_M))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.control_border)
        .text_color(theme.text)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(label.to_owned())
}

/// The text of a cell of a history row. A missing value is empty, so that two texts are
/// compared as the database wrote them and never as `NULL`.
fn history_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        other => value_text(other),
    }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::Null => "NULL".to_owned(),
        Value::Integer(integer) => integer.to_string(),
        Value::Decimal(decimal) => decimal.clone(),
        Value::Real(real) => real.to_string(),
        Value::Boolean(boolean) => boolean.to_string(),
        Value::Text(text) | Value::Date(text) | Value::Time(text) | Value::Timestamp(text) => {
            text.clone()
        }
        Value::Binary { base64, bytes, .. } => {
            if base64.is_empty() {
                format!("[binary {bytes} bytes]")
            } else {
                format!("[binary {bytes} bytes] {base64}")
            }
        }
    }
}

/// Whether a row of the result holds the text of the filter in one of its cells, in any
/// case. An empty filter keeps every row.
fn row_matches(row: &[Value], filter: &str) -> bool {
    filter.is_empty()
        || row
            .iter()
            .any(|value| value_text(value).to_lowercase().contains(filter))
}

/// A value of the result as a JSON value, for `Copy as JSON`.
fn json_of(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Integer(integer) => serde_json::Value::from(*integer),
        Value::Real(real) => serde_json::Number::from_f64(*real)
            .map(serde_json::Value::Number)
            .unwrap_or_else(|| serde_json::Value::String(value_text(value))),
        Value::Boolean(boolean) => serde_json::Value::from(*boolean),
        Value::Decimal(decimal) => serde_json::from_str(decimal)
            .unwrap_or_else(|_| serde_json::Value::String(decimal.clone())),
        Value::Text(text) | Value::Date(text) | Value::Time(text) | Value::Timestamp(text) => {
            serde_json::Value::String(text.clone())
        }
        Value::Binary { .. } => serde_json::Value::String(value_text(value)),
    }
}

/// One row of the result as a JSON object, the column names as its keys.
fn row_json(result: &ResultSet, values: &[Value]) -> String {
    let mut object = serde_json::Map::new();
    for (column, value) in result.columns.iter().zip(values) {
        object.insert(column.name.clone(), json_of(value));
    }
    serde_json::to_string(&serde_json::Value::Object(object)).unwrap_or_default()
}

/// The condition of a cell for a WHERE clause: the name of its column, quoted by the
/// product, and its value as a literal, or `IS NULL`.
pub(crate) fn where_condition(dialect: Dialect, column: &str, value: &Value) -> String {
    let name = dialect.quote_name(column);
    match value {
        Value::Null => format!("{name} IS NULL"),
        Value::Integer(integer) => format!("{name} = {integer}"),
        Value::Decimal(decimal)
            if !decimal.is_empty()
                && decimal
                    .chars()
                    .all(|character| character.is_ascii_digit() || "+-.eE".contains(character)) =>
        {
            format!("{name} = {}", decimal.trim())
        }
        Value::Real(real) if real.is_finite() => format!("{name} = {real}"),
        Value::Boolean(true) => format!("{name} = TRUE"),
        Value::Boolean(false) => format!("{name} = FALSE"),
        other => format!("{name} = '{}'", value_text(other).replace('\'', "''")),
    }
}

/// A text as pretty-printed JSON when it is a JSON document, and as it stands otherwise.
fn pretty_json_text(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(|| text.to_owned())
}

fn value_bytes(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Integer(_) | Value::Real(_) | Value::Boolean(_) => 8,
        Value::Decimal(text)
        | Value::Text(text)
        | Value::Date(text)
        | Value::Time(text)
        | Value::Timestamp(text) => text.len(),
        Value::Binary { base64, .. } => base64.len(),
    }
}

/// A `COUNT(*)` of a limited statement, so its tab can say how many rows it has in all
/// when the user asks. Only a statement that yields rows is counted, and only a plain
/// derived table is asked, which every dialect here understands. A `WITH` that writes is
/// left alone: the count would run its `INSERT`, `UPDATE` or `DELETE` a second time.
fn count_statement(statement: &str) -> Option<String> {
    let trimmed = statement.trim().trim_end_matches(';').trim();
    if !database::countable_statement(trimmed) {
        return None;
    }
    Some(format!("SELECT COUNT(*) FROM (\n{trimmed}\n) arro_count"))
}

/// The number a count row carries.
fn count_of(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(count) => u64::try_from(*count).ok(),
        Value::Decimal(text) | Value::Text(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn compare_values(
    left: Option<&Value>,
    right: Option<&Value>,
    ascending: bool,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let order = match (left, right) {
        (Some(Value::Null), Some(Value::Null)) => Ordering::Equal,
        (Some(Value::Null), _) => Ordering::Greater,
        (_, Some(Value::Null)) => Ordering::Less,
        (Some(Value::Integer(left)), Some(Value::Integer(right))) => left.cmp(right),
        (Some(Value::Real(left)), Some(Value::Real(right))) => {
            left.partial_cmp(right).unwrap_or(Ordering::Equal)
        }
        (Some(Value::Integer(left)), Some(Value::Real(right))) => {
            (*left as f64).partial_cmp(right).unwrap_or(Ordering::Equal)
        }
        (Some(Value::Real(left)), Some(Value::Integer(right))) => left
            .partial_cmp(&(*right as f64))
            .unwrap_or(Ordering::Equal),
        (Some(Value::Boolean(left)), Some(Value::Boolean(right))) => left.cmp(right),
        (Some(left), Some(right)) => value_text(left).cmp(&value_text(right)),
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
    };
    if ascending { order } else { order.reverse() }
}

/// The text a statement adds to a console: a blank line after the text that is there, and a
/// line end after the statement, so the next one starts on a line of its own.
fn statement_addition(existing: &str, sql: &str) -> String {
    let mut addition = String::new();
    if !existing.is_empty() {
        if !existing.ends_with('\n') {
            addition.push('\n');
        }
        addition.push('\n');
    }
    addition.push_str(sql);
    if !sql.ends_with('\n') {
        addition.push('\n');
    }
    addition
}

/// Appends a statement to the console file of a source, whether the file is there or not.
fn append_to_console_file(path: &Path, sql: &str) -> std::io::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let mut text = std::fs::read_to_string(path).unwrap_or_default();
    text.push_str(&statement_addition(&text, sql));
    std::fs::write(path, text)
}

/// The name of a table or a view as the question of a destructive action says it.
fn table_title(table: &Table) -> String {
    if table.schema.is_empty() {
        table.name.clone()
    } else {
        format!("{}.{}", table.schema, table.name)
    }
}

/// The Rename Table or Rename View row of the menu of a table or a view: Shift+F6 opens the
/// same form.
fn rename_table_entry(
    panel: Entity<DatabasePanel>,
    source: SourceId,
    database: Option<String>,
    table: Table,
) -> MenuEntry {
    let label = if table.kind == TableKind::View {
        "Rename View…"
    } else {
        "Rename Table…"
    };
    let name = table.name.clone();
    MenuEntry::new(label, move |_, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_manage(
                source.clone(),
                ManageKind::RenameTable(table.clone()),
                name.clone(),
                database.clone(),
                cx,
            )
        });
    })
    .shortcut("Shift+F6")
    .keys("shift-f6")
}

/// The database a schema row hangs below: the nearest database row above it, before the
/// row of its source.
fn database_before_row(
    rows: &[database_tree::Entry],
    index: usize,
    source: &SourceId,
) -> Option<String> {
    for row in rows[..=index].iter().rev() {
        match &row.action {
            database_tree::Action::Source(_) => return None,
            database_tree::Action::Database {
                source: known,
                database,
            } if known == source => return Some(database.clone()),
            _ => {}
        }
    }
    None
}

/// The SQL Scripts group of the menu of a table or a view: the DDL and the statement
/// templates the user starts from.
fn sql_scripts_menu(
    panel: Entity<DatabasePanel>,
    source: SourceId,
    database: Option<String>,
    table: Table,
) -> MenuEntry {
    let ddl = panel.clone();
    let ddl_source = source.clone();
    let ddl_table = table.clone();
    let join = panel.clone();
    let join_source = source.clone();
    let join_database = database.clone();
    let join_table = table.clone();
    let copy = panel.clone();
    let copy_source = source.clone();
    let copy_table = table.clone();
    let mut entries = vec![
        MenuEntry::new("Generate DDL to Query Console", move |window, cx| {
            ddl.update(cx, |panel, cx| {
                panel.generate_ddl_to_console(ddl_source.clone(), ddl_table.clone(), window, cx)
            })
        }),
        MenuEntry::new("Generate JOIN Query", move |window, cx| {
            join.update(cx, |panel, cx| {
                panel.generate_join_to_console(
                    join_source.clone(),
                    join_database.clone(),
                    join_table.clone(),
                    window,
                    cx,
                )
            })
        }),
        MenuEntry::new("Copy DDL", move |_, cx| {
            copy.update(cx, |panel, cx| {
                panel.copy_ddl(copy_source.clone(), copy_table.clone(), cx)
            })
        }),
        MenuEntry::separator(),
    ];
    for (label, template) in [
        ("SELECT Template", SqlTemplate::Select),
        ("INSERT Template", SqlTemplate::Insert),
        ("UPDATE Template", SqlTemplate::Update),
        ("DELETE Template", SqlTemplate::Delete),
    ] {
        let panel = panel.clone();
        let source = source.clone();
        let table = table.clone();
        entries.push(MenuEntry::new(label, move |window, cx| {
            panel.update(cx, |panel, cx| {
                panel.insert_template(source.clone(), table.clone(), template, window, cx)
            })
        }));
    }
    MenuEntry::submenu("SQL Scripts", entries)
}

/// The tab of a table of a database; `None` is the table of the source itself.
fn data_path_in(root: &Path, source: &SourceId, database: Option<&str>, table: &Table) -> PathBuf {
    let database = database
        .filter(|name| !name.trim().is_empty())
        .map(|name| format!("{}-", slug(name)))
        .unwrap_or_default();
    root.join(".database").join(format!(
        "{}-{database}{}-{}.data",
        slug(source.as_str()),
        slug(&table.schema),
        slug(&table.name)
    ))
}

fn source_name(url: &str) -> String {
    let tail = url
        .rsplit(['/', ':', ';'])
        .find(|part| !part.is_empty() && !part.contains('='))
        .unwrap_or("source");
    let name = tail.trim().replace('\\', "/");
    let name = name.rsplit('/').next().unwrap_or("source");
    if name.is_empty() {
        "source".to_owned()
    } else {
        name.to_owned()
    }
}

/// The product a tool names, in the kinds the Database window offers.
fn driver_kind(name: &str) -> Option<DriverKind> {
    match name.trim().to_ascii_lowercase().as_str() {
        "h2" => Some(DriverKind::H2),
        "postgresql" | "postgres" => Some(DriverKind::PostgreSql),
        "mysql" => Some(DriverKind::MySql),
        "mariadb" => Some(DriverKind::MariaDb),
        "sqlite" => Some(DriverKind::Sqlite),
        "oracle" => Some(DriverKind::Oracle),
        "sqlserver" | "sql server" | "mssql" => Some(DriverKind::SqlServer),
        _ => None,
    }
}

fn slug(name: &str) -> String {
    let id: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let id = id.trim_matches('-').to_owned();
    if id.is_empty() {
        "source".to_owned()
    } else {
        id
    }
}

/// The probe of the drawn password: a test reads that only dots are drawn.
/// The store of the passwords of a window that has none of its own: the store of the machine.
#[cfg(not(test))]
fn default_passwords() -> Arc<dyn PasswordStore> {
    Arc::new(database::SystemPasswords)
}

/// The store of a window of the tests that has none of its own: it keeps nothing, so that a
/// test never reads or writes the store of the machine.
#[cfg(test)]
fn default_passwords() -> Arc<dyn PasswordStore> {
    Arc::new(NoPasswords)
}

#[cfg(test)]
struct NoPasswords;

#[cfg(test)]
impl PasswordStore for NoPasswords {
    fn available(&self) -> Result<(), String> {
        Err("The tests keep no passwords.".to_owned())
    }

    fn store(&self, _service: &str, _account: &str, _password: &Secret) -> Result<(), String> {
        Err("The tests keep no passwords.".to_owned())
    }

    fn load(&self, _service: &str, _account: &str) -> Option<Secret> {
        None
    }

    fn delete(&self, _service: &str, _account: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The width of a line of the interface text at the UI size, in logical pixels: the names
/// of the tree are measured with it.
fn text_width(window: &Window, text: &str, color: Hsla) -> f32 {
    let run = TextRun {
        len: text.len(),
        font: font(UI_FONT),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(
        text.to_owned().into(),
        px(UI_SIZE),
        std::slice::from_ref(&run),
        None,
    );
    f32::from(line.width())
}

impl DatabasePanel {
    /// The table the cursor of the tree names, with its source and the dialect of the
    /// source. A column, a key or an index below a table answers with that table. Used by
    /// the actions of a table that do not come from its menu, such as the command that
    /// opens the Modify Table dialog.
    pub(crate) fn selected_table(&self) -> Option<(SourceId, Table, Dialect)> {
        let entries = database_tree::entries(&self.tree_input());
        let paths = database_tree::paths(&entries);
        let index = self.tree_cursor_index(&entries, &paths)?;
        for path in paths[index].iter().rev() {
            let found = entries.iter().find(|entry| &entry.id == path)?;
            if let database_tree::Action::Table { source, table, .. } = &found.action {
                return Some((source.clone(), table.clone(), self.dialect_of(source)));
            }
        }
        None
    }

    /// Runs the `CREATE INDEX` statement of the New Index window and reads the schema of the
    /// source again once it is done, so the tree shows the index as it is now.
    pub(crate) fn run_create_index(
        &mut self,
        source: SourceId,
        statement: String,
        cx: &mut Context<Self>,
    ) {
        self.schema_stale.insert(source.clone());
        self.status = Some(format!(
            "The index is sent to {}.",
            self.source_title(&source)
        ));
        self.run_sql(source, statement, None, cx);
        cx.notify();
    }

    /// Runs the `ALTER INDEX` or `DROP INDEX` statement of the Rename Index and Drop Index
    /// windows against the database of the table and reads the schema of the source again
    /// once it is done.
    pub(crate) fn run_index_statement(
        &mut self,
        source: SourceId,
        database: Option<String>,
        statement: String,
        cx: &mut Context<Self>,
    ) {
        self.schema_stale.insert(source.clone());
        self.status = Some(format!(
            "The index is sent to {}.",
            self.source_title(&source)
        ));
        self.run_sql_in(source, database, statement, None, cx);
        cx.notify();
    }

    /// Runs the `CREATE SEQUENCE` statement of the New Sequence window and reads the schema
    /// of the source again once it is done.
    pub(crate) fn run_create_sequence(
        &mut self,
        source: SourceId,
        statement: String,
        cx: &mut Context<Self>,
    ) {
        self.schema_stale.insert(source.clone());
        self.status = Some(format!(
            "The sequence is sent to {}.",
            self.source_title(&source)
        ));
        self.run_sql(source, statement, None, cx);
        cx.notify();
    }

    /// Opens the branches of the tree that hold a table, puts the cursor on its row and
    /// scrolls the tree to it, as Select in Database Tree does in DataGrip.
    pub(crate) fn reveal_table(
        &mut self,
        source: SourceId,
        database: Option<String>,
        table: &Table,
        cx: &mut Context<Self>,
    ) {
        self.unfolded.insert(Fold::Source(source.clone()));
        if let Some(database) = database.as_ref().filter(|name| !name.is_empty()) {
            self.unfolded.insert(Fold::Database {
                source: source.clone(),
                database: database.clone(),
            });
        }
        self.unfolded.insert(Fold::Schema {
            source: source.clone(),
            schema: table.schema.clone(),
        });
        let group = if table.kind == TableKind::View {
            "views"
        } else {
            "tables"
        };
        self.unfolded.insert(Fold::Group {
            source: source.clone(),
            schema: table.schema.clone(),
            group,
        });
        self.expanded
            .insert((source.clone(), table.schema.clone(), table.name.clone()));
        let rows = database_tree::entries(&self.tree_input());
        let paths = database_tree::paths(&rows);
        let mut exact = None;
        let mut fallback = None;
        for (index, row) in rows.iter().enumerate() {
            if let database_tree::Action::Table {
                source: known,
                database: row_database,
                table: row_table,
            } = &row.action
                && known == &source
                && row_table.name == table.name
                && row_table.schema == table.schema
            {
                if row_database.as_deref() == database.as_deref() {
                    exact = Some(paths[index].clone());
                    break;
                }
                if fallback.is_none() {
                    fallback = Some(paths[index].clone());
                }
            }
        }
        self.selected_cell = None;
        if let Some(path) = exact.or(fallback) {
            self.tree_cursor = Some(path);
            self.tree_reveal = true;
        }
        cx.notify();
    }

    /// Runs the `CREATE VIEW` statement of the Create View window and reads the schema of the
    /// source again once it is done, so the tree shows the view as it is now.
    pub(crate) fn run_create_view(
        &mut self,
        source: SourceId,
        statement: String,
        cx: &mut Context<Self>,
    ) {
        self.schema_stale.insert(source.clone());
        self.status = Some(format!(
            "The view is sent to {}.",
            self.source_title(&source)
        ));
        self.run_sql(source, statement, None, cx);
        cx.notify();
    }

    /// Runs the statements of the Modify Table dialog as one script and reads the schema of
    /// the source again once they are done, so the tree shows the table as it is now.
    pub(crate) fn run_modify_table(
        &mut self,
        source: SourceId,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if statements.is_empty() {
            return;
        }
        let text = statements.join("\n");
        self.schema_stale.insert(source.clone());
        self.status = Some(format!(
            "The structure of the table is sent to {}.",
            self.source_title(&source)
        ));
        self.run_sql(source, text, None, cx);
        cx.notify();
    }

    /// Runs the `CREATE FUNCTION` or `CREATE PROCEDURE` statement of the New Function and
    /// New Procedure windows and reads the schema of the source again once it is done.
    pub(crate) fn run_create_routine(
        &mut self,
        source: SourceId,
        statement: String,
        cx: &mut Context<Self>,
    ) {
        self.schema_stale.insert(source.clone());
        self.status = Some(format!(
            "The routine is sent to {}.",
            self.source_title(&source)
        ));
        self.run_sql(source, statement, None, cx);
        cx.notify();
    }

    /// Runs the `CREATE TRIGGER` statement of the New Trigger window and reads the schema of
    /// the source again once it is done.
    pub(crate) fn run_create_trigger(
        &mut self,
        source: SourceId,
        statement: String,
        cx: &mut Context<Self>,
    ) {
        self.schema_stale.insert(source.clone());
        self.status = Some(format!(
            "The trigger is sent to {}.",
            self.source_title(&source)
        ));
        self.run_sql(source, statement, None, cx);
        cx.notify();
    }

    /// Keeps the text a console is about to run in its local history, as DataGrip keeps the
    /// text of a console before Execute. A file outside the consoles of the sources is not
    /// touched: the IDE keeps the history of a project file itself.
    fn record_console_history(&mut self, path: &Path, text: &str) {
        if database::source_of_console(&self.state_dir, path).is_none() {
            return;
        }
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        self.console_revisions.record(path, text, at);
        let _ = self.console_revisions.save(&self.state_dir);
    }

    /// Opens the Local History window of a console.
    fn show_console_history(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let revisions = self.console_revisions.revisions_of(&path);
        let restore_path = path.clone();
        let panel = cx.entity().downgrade();
        let on_restore: OnConsoleRestore = Arc::new(move |text, window, cx| {
            let _ = panel.update(cx, |panel, cx| {
                panel.restore_console_text(restore_path.clone(), text, window, cx)
            });
        });
        self.show_modal_later(cx, move |_panel, workspace, window, cx| {
            ConsoleHistoryModal::show(revisions, on_restore, workspace, window, cx);
        });
    }

    /// Writes a text of the local history back into a console, both the file and the tab
    /// that shows it, and opens the console.
    fn restore_console_text(
        &mut self,
        path: PathBuf,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = std::fs::write(&path, &text) {
            self.status = Some(format!("The console is not restored: {error}"));
            cx.notify();
            return;
        }
        let view = self.workspace.upgrade().and_then(|workspace| {
            workspace
                .read(cx)
                .view_of(&path)
                .and_then(|view| view.downcast::<EditorView>().ok())
        });
        if let Some(view) = view {
            view.update(cx, |view, cx| {
                let len = view.text().map_or(0, |text| text.len());
                view.replace_text(0..len, &text, cx);
            });
        }
        if let Some(source) = database::source_of_console(&self.state_dir, &path) {
            self.open_console_tab(source, path, window, cx);
        }
        self.status = Some("The console is restored from its local history.".to_owned());
        cx.notify();
    }
}

/// The width of the question of a read-only source.
const READ_ONLY_WIDTH: f32 = 520.;

/// The question of a read-only source: a run that would change the data waits here, and
/// `Execute Anyway` sends the statements the user already asked for. Nothing goes to the
/// database before the answer.
pub(crate) struct ConfirmReadOnlyModal {
    panel: Entity<DatabasePanel>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the window opened.
    return_focus: Option<FocusHandle>,
    _panel: Subscription,
}

impl ConfirmReadOnlyModal {
    pub(crate) fn show(
        panel: Entity<DatabasePanel>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let observed = panel.clone();
        let view = cx.new(|cx| {
            let subscription = cx.observe(&observed, |_, _, cx| cx.notify());
            Self {
                panel,
                workspace: weak,
                focus: cx.focus_handle(),
                return_focus,
                _panel: subscription,
            }
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel
            .update(cx, |panel, cx| panel.cancel_read_only(cx));
        self.dismiss(window, cx);
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel
            .update(cx, |panel, cx| panel.confirm_read_only(cx));
        self.dismiss(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.confirm(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Render for ConfirmReadOnlyModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let Some(ask) = self.panel.read(cx).read_only_ask.clone() else {
            cx.defer_in(window, |this, window, cx| this.dismiss(window, cx));
            return div().into_any_element();
        };
        let name = self.panel.read(cx).source_title(&ask.source);
        let detail = format!(
            "The connection '{name}' is read-only. Statement '{}' may modify data.",
            ask.verb
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(detail.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(SPACE_S))
                    .child(
                        small_button("database-read-only-cancel", "Cancel", &theme)
                            .debug_selector(|| "database-read-only-cancel".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        small_button("database-read-only-confirm", "Execute Anyway", &theme)
                            .text_color(theme.stripe_error)
                            .debug_selector(|| "database-read-only-confirm".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            );
        #[cfg(test)]
        let body = body.child(bounds_probe("database-read-only-text", Some(detail.into())));
        let shell = surface(&theme)
            .id("database-read-only")
            .debug_selector(|| "database-read-only".to_owned())
            .key_context("DatabaseReadOnly")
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
        let viewport = window.viewport_size();
        let (view_width, view_height) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = READ_ONLY_WIDTH.min(view_width - 2. * DIALOG_PADDING);
        let place = DialogPlace {
            left: ((view_width - width) / 2.).max(0.),
            top: (view_height * 0.3).max(0.),
            width,
            height: None,
        };
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .child(body);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-read-only",
                title: "Read-Only Data Source".into(),
                extra: None,
                place,
                min: (360., 160.),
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

/// The width of the window of a value.
const VALUE_WIDTH: f32 = 640.;
/// The height of the area of a value.
const VALUE_HEIGHT: f32 = 380.;

/// The whole value of a cell of the result: a scrollable text, pretty-printed when it is
/// JSON, and a button that copies it.
pub(crate) struct ResultValueModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the window opened.
    return_focus: Option<FocusHandle>,
    title: String,
    text: String,
    copied: bool,
    scroll: ScrollHandle,
}

impl ResultValueModal {
    /// Opens the value `text` of the column `title` over the window.
    pub(crate) fn show(
        title: String,
        text: String,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let text = pretty_json_text(&text);
        let view = cx.new(|cx| Self {
            workspace: weak,
            focus: cx.focus_handle(),
            return_focus,
            title,
            text,
            copied: false,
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

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.text.clone()));
        self.copied = true;
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close(window, cx);
        }
    }
}

impl Render for ResultValueModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let viewport = window.viewport_size();
        let (view_width, view_height) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = VALUE_WIDTH.min(view_width - 2. * DIALOG_PADDING);
        let place = DialogPlace {
            left: ((view_width - width) / 2.).max(0.),
            top: (view_height * 0.12).max(0.),
            width,
            height: None,
        };
        let content = div()
            .id("database-result-value-lines")
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .p(px(SPACE_M))
            .track_scroll(&self.scroll)
            .font_family(MONO_FONT)
            .text_size(px(CODE_SIZE))
            .text_color(theme.code)
            .child(self.text.clone());
        #[cfg(test)]
        let content = content.child(bounds_probe(
            "database-result-value-text",
            Some(self.text.replace('\n', "  ").into()),
        ));
        let area = scrollable(
            "database-result-value-scroll",
            &self.scroll,
            content.overflow_y_scroll(),
            &theme,
            window,
            cx,
        );
        let body = div()
            .h(px(VALUE_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .bg(theme.popup_bg)
            .child(area);
        let copy = dialog_button(
            "database-result-value-copy",
            "database-result-value-copy".to_owned(),
            "Copy Value",
            true,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.copy(cx)));
        let close = dialog_button(
            "database-result-value-close",
            "database-result-value-close".to_owned(),
            "Close",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let mut buttons = DialogButtons::new().primary(copy).other(close);
        if self.copied {
            buttons = buttons.extra(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("Copied to the clipboard."),
            );
        }
        let shell = surface(&theme)
            .id("database-result-value")
            .debug_selector(|| "database-result-value".to_owned())
            .key_context("DatabaseResultValue")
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
            .child(
                div()
                    .text_size(px(TEXT_TITLE))
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(self.title.clone()),
            )
            .child(body)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        let frame = dialog_window(
            DialogSpec {
                key: "database-result-value",
                title: format!("Value of {}", self.title).into(),
                extra: None,
                place,
                min: (480., 320.),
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
mod tests {
    use super::{
        Column, ConsoleResult, DriverKind, ResultSet, Source, SourceId, Value, compare_values,
        count_statement, driver_message, driver_refused, group_digits, slug, source_name,
    };
    use std::time::Duration;

    #[test]
    fn the_sources_file_never_holds_a_password() {
        let source = Source {
            id: SourceId::new("owners"),
            name: "Owners".into(),
            kind: DriverKind::H2,
            url: "jdbc:h2:mem:owners".into(),
            user: "sa".into(),
            module: None,
            driver_jar: None,
        };
        let text = serde_json::to_string(&source).unwrap();
        assert!(!text.contains("password"));
    }

    #[test]
    fn a_source_name_comes_from_the_address() {
        assert_eq!(source_name("jdbc:h2:mem:petclinic"), "petclinic");
        assert_eq!(
            source_name("jdbc:postgresql://localhost:5432/owners"),
            "owners"
        );
        assert_eq!(source_name("jdbc:sqlite:C:/data/pets.db"), "pets.db");
    }

    #[test]
    fn a_slug_is_a_folder_name() {
        assert_eq!(slug("Pet Clinic"), "pet-clinic");
        assert_eq!(slug("../old"), "old");
        assert_eq!(slug(""), "source");
    }

    #[test]
    fn a_driver_that_the_helper_could_not_load_offers_its_download() {
        let source = Source {
            id: SourceId::new("owners"),
            name: "Owners".into(),
            kind: DriverKind::PostgreSql,
            url: "jdbc:postgresql://localhost:5432/owners".into(),
            user: "pet".into(),
            module: None,
            driver_jar: None,
        };

        assert_eq!(driver_message(&source), "No PostgreSQL driver.");
        assert!(driver_refused(
            "org.postgresql.util.PSQLException: No suitable driver found"
        ));
        assert!(driver_refused(
            "ClassNotFoundException: org.postgresql.Driver"
        ));
        assert!(!driver_refused(
            "FATAL: password authentication failed for user \"pet\""
        ));
        assert!(!driver_refused("Connection refused (Connection refused)"));
    }

    #[test]
    fn null_sorts_last_and_numbers_compare_as_numbers() {
        let null = Value::Null;
        let ten = Value::Integer(10);
        let two = Value::Integer(2);
        assert_eq!(
            compare_values(Some(&ten), Some(&two), true),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_values(Some(&null), Some(&two), true),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_values(Some(&ten), Some(&two), false),
            std::cmp::Ordering::Less
        );
    }

    fn finished(update_count: Option<u64>, rows: usize, total: Option<u64>) -> ConsoleResult {
        let mut tab =
            ConsoleResult::new(1, "SELECT ID FROM OWNERS".into(), SourceId::new("s"), None);
        tab.elapsed = Some(Duration::from_millis(12));
        tab.total = total;
        tab.result = Some(ResultSet {
            columns: vec![Column::default()],
            rows: vec![vec![Value::Null]; rows],
            update_count,
            truncated: false,
        });
        tab
    }

    #[test]
    fn a_tab_says_how_many_rows_it_changed_or_read() {
        let changed = finished(Some(3), 0, None);
        assert_eq!(changed.rows_text(), "3 rows affected");
        assert_eq!(changed.summary(), "12 ms · 3 rows affected");

        let read = finished(None, 1, None);
        assert_eq!(read.rows_text(), "1 row");

        let portion = finished(None, 500, Some(12_840));
        assert_eq!(portion.rows_text(), "500 rows of 12\u{a0}840");

        // Until the user asks for the count, the tab only says that there is more.
        let mut limited = ConsoleResult::new(
            1,
            "SELECT ID FROM OWNERS".into(),
            SourceId::new("s"),
            Some(500),
        );
        limited.result = Some(ResultSet {
            columns: vec![Column::default()],
            rows: vec![vec![Value::Null]; 500],
            update_count: None,
            truncated: false,
        });
        limited.settle(false, false);
        limited.elapsed = Some(Duration::from_millis(12));
        assert_eq!(limited.rows_text(), "500+ rows");
        assert!(limited.countable());
    }

    #[test]
    fn a_limited_select_is_countable_and_an_update_is_not() {
        assert_eq!(
            count_statement("SELECT ID FROM OWNERS;\n").as_deref(),
            Some("SELECT COUNT(*) FROM (\nSELECT ID FROM OWNERS\n) arro_count")
        );
        assert!(count_statement("WITH o AS (SELECT 1) SELECT * FROM o").is_some());
        // A CTE that writes would run its write again inside the count.
        assert_eq!(
            count_statement("WITH moved AS (DELETE FROM OWNERS RETURNING ID) SELECT * FROM moved"),
            None
        );
        assert_eq!(count_statement("UPDATE OWNERS SET NAME = 'x'"), None);
        assert_eq!(count_statement("   "), None);
    }

    #[test]
    fn a_row_count_groups_its_digits() {
        assert_eq!(group_digits(1), "1");
        assert_eq!(group_digits(12_840), "12\u{a0}840");
        assert_eq!(group_digits(1_234_567), "1\u{a0}234\u{a0}567");
    }
}
