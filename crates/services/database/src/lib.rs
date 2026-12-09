//! Database connections, their schema and the requests of a console.
//!
//! The database itself is reached by a helper that runs next to the project: one helper
//! process per source, line-delimited JSON over its standard streams. This crate owns the
//! protocol, the process and the files of the sources; it has no UI and does no work on
//! the caller's thread. The helper and the search for a driver belong to the language
//! layer, which hands this crate a [`Launch`].

mod backup;
mod complete;
mod console;
mod data;
mod ddl;
mod explain;
mod export;
mod format;
mod history;
mod modify_table;
mod passwords;
mod protocol;
mod quick_doc;
mod schema;
mod session;
mod sources;

pub use backup::{
    BackupCommand, BackupTool, DumpFormat, DumpOptions, JdbcTarget, RestoreOptions,
    build_dump_command, build_restore_command, default_dump_tool, default_restore_tool,
    find_cli_tool, parse_jdbc_target,
};
pub use complete::{
    SqlContext, SqlProblem, SqlSuggestion, SuggestionKind, TableUse, complete, context,
    countable_statement, problems, single_table,
};
pub use console::{
    Parameter, asked_parameters, bind_parameters, changes_databases, changes_structure, parameters,
    split_statements, statement_at,
};
pub use data::{
    Cell, DataModel, DataRow, Dialect, NO_KEY, PageQuery, Plan, RowKind, Statement, TableRef, csv,
    identifying_columns, insert_literal, tsv,
};
pub use ddl::{
    CreateDatabaseOptions, create_database_statement, create_database_statement_with_options,
    create_schema_statement, delete_template, drop_database_statement, drop_schema_statement,
    drop_statement, insert_template, rename_database_statement, rename_schema_statement,
    rename_table_statement, select_template, table_ddl, truncate_statement, update_template,
};
pub use explain::{ExplainNode, ExplainPlan, explain_statement, plan_of};
pub use export::{ExportFormat, Exporter, SelectionStats, format_selection, selection_stats};
pub use format::{FormatOptions, KeywordCase, format_sql, format_sql_range};
pub use history::{HistoryEntry, HistoryFilter, HistoryStore, MAX_ENTRIES as MAX_HISTORY_ENTRIES};
pub use modify_table::{
    ColumnDraft, ForeignKeyDraft, IndexDraft, ReferentialAction, TableDraft, diff_table_ddl,
};
pub use passwords::{PasswordStore, SystemPasswords, service_of};
pub use protocol::{Command, Event, PROTOCOL, Param, Value};
pub use quick_doc::{
    ColumnDoc, ForeignKeyDoc, IndexDoc, QuickDoc, QuickDocKind, QuickDocSummary, QuickDocTarget,
    build_quick_doc,
};
pub use schema::{
    Column, ColumnKind, ForeignKey, Index, ResultSet, Schema, Table, TableKind, default_schema,
    is_system_schema,
};
pub use session::{Launch, Session, explain_output};
pub use sources::{
    ConsoleFile, DownloadProgress, Driver, DriverKind, DriverPackage, Secret, Source, SourceId,
    SourceStore, Suggestion, Support, VendorTemplate, console_display_title, console_number,
    console_path, ensure_console, list_all_consoles, list_consoles, new_console, next_console_path,
    points_elsewhere, running_parameter, source_of_console, split_password, state_folder,
    url_for_database,
};

/// How many rows one message carries before the console asks for the next one.
pub const BATCH_ROWS: usize = 500;
/// The most text one message carries besides the row count.
pub const BATCH_BYTES: usize = 256 * 1024;
/// The rows one result keeps; a longer result is shown up to here and marked truncated.
pub const MAX_RESULT_ROWS: usize = 10_000;
/// The bytes one result keeps, across all its messages.
pub const MAX_RESULT_BYTES: usize = 8 * 1024 * 1024;
/// How long a connection may take before the helper is ended and the source says why.
pub const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a cancelled statement may take before the helper is ended.
pub const CANCEL_GRACE: std::time::Duration = std::time::Duration::from_secs(5);
/// How long a value of a binary column may be before the rest is left out.
pub const MAX_BINARY_BYTES: usize = 4 * 1024;
/// How long a large text value may be before the rest is left out.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
