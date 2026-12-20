//! Database connections, their schema and the requests of a console.
//!
//! The database itself is reached by a helper that runs next to the project: one helper
//! process per source, line-delimited JSON over its standard streams. This crate owns the
//! protocol, the process and the files of the sources; it has no UI and does no work on
//! the caller's thread. The helper and the search for a driver belong to the language
//! layer, which hands this crate a [`Launch`].

mod backup;
mod caret;
mod chart;
mod complete;
mod console;
mod console_history;
mod data;
pub mod datagrip;
mod ddl;
mod diagram;
mod explain;
mod export;
mod format;
mod history;
mod import;
mod join;
mod modify_table;
mod passwords;
mod protocol;
mod quick_doc;
mod references;
mod routine;
mod schema;
mod schema_cache;
mod session;
mod snippets;
mod sources;
mod trigger;

pub use backup::{
    BackupCommand, BackupTool, DumpFormat, DumpOptions, JdbcTarget, RestoreOptions,
    build_dump_command, build_restore_command, default_dump_tool, default_restore_tool,
    find_cli_tool, parse_jdbc_target,
};
pub use caret::identifier_at;
pub use chart::{CHART_MAX_BARS, ChartData, chart_data, number_of, numeric_columns};
pub use complete::{
    SqlContext, SqlProblem, SqlSuggestion, SuggestionKind, TableUse, complete, context,
    countable_statement, problems, single_table,
};
pub use console::{
    Parameter, asked_parameters, bind_parameters, changes_databases, changes_structure, parameters,
    split_statements, statement_at,
};
pub use console_history::{
    ConsoleHistory, ConsoleRevision, MAX_PER_CONSOLE as MAX_CONSOLE_REVISIONS,
};
pub use data::{
    Cell, DataModel, DataRow, Dialect, NO_KEY, PageQuery, Plan, RowKind, SortKey, Statement,
    TableRef, csv, identifying_columns, insert_literal, parse_paste, tsv,
};
pub use ddl::{
    CreateDatabaseOptions, create_database_statement, create_database_statement_with_options,
    create_index_statement, create_schema_statement, create_sequence_statement,
    create_view_statement, delete_template, drop_database_statement, drop_index_statement,
    drop_schema_statement, drop_statement, insert_template, rename_database_statement,
    rename_index_statement, rename_schema_statement, rename_table_statement, select_template,
    table_ddl, truncate_statement, update_template,
};
pub use explain::{
    ExplainNode, ExplainPlan, explain_analyze_statement, explain_statement, plan_of,
};
pub use export::{ExportFormat, Exporter, SelectionStats, format_selection, selection_stats};
pub use format::{FormatOptions, KeywordCase, format_sql, format_sql_range};
pub use history::{HistoryEntry, HistoryFilter, HistoryStore, MAX_ENTRIES as MAX_HISTORY_ENTRIES};
pub use import::{
    ColumnMapping, ImportFormat, ImportOptions, ParsedImport, auto_map_columns,
    build_insert_batches, parse_import_file, parse_import_text,
};
pub use join::join_statement;
pub use modify_table::{
    ColumnDraft, ForeignKeyDraft, IndexDraft, ReferentialAction, TableDraft, create_table_ddl,
    diff_table_ddl,
};
pub use passwords::{PasswordStore, SystemPasswords, service_of};
pub use protocol::{Command, Event, PROTOCOL, Param, Value};
pub use quick_doc::{
    ColumnDoc, ForeignKeyDoc, IndexDoc, QuickDoc, QuickDocKind, QuickDocSummary, QuickDocTarget,
    build_quick_doc,
};
pub use references::{ReferencingTable, referencing_tables};
pub use routine::{RoutineKind, create_routine_statement};
pub use schema::{
    Column, ColumnKind, ForeignKey, Index, ResultSet, Schema, Table, TableKind, default_schema,
    is_system_schema,
};
pub use schema_cache::{
    SourceSchemaCache, forget_schema_cache, load_schema_cache, load_schema_caches,
    save_schema_cache, schema_cache_path,
};
pub use session::{Launch, Session, explain_output};
pub use sources::{
    ConsoleFile, DownloadProgress, Driver, DriverKind, DriverPackage, Secret, Source, SourceId,
    SourceStore, Suggestion, Support, VendorTemplate, console_display_title, console_number,
    console_path, delete_console_file, duplicate_console_file, ensure_console, list_all_consoles,
    list_consoles, new_console, next_console_path, next_named_console_path, points_elsewhere,
    rename_console_file, running_parameter, sanitize_console_stem, source_of_console,
    split_password, state_folder, url_for_database,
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

pub use diagram::{
    ErColumn, ErDiagram, ErDiagramInput, ErEdge, ErNode, build_er_diagram, export_mermaid_er,
    verify_no_overlaps,
};
mod compare;
pub use compare::{
    CompareKind, DiffMark, ItemDiff, SchemaCompareResult, TableCompareEntry, compare_schemas,
    compare_schemas_with, compare_tables,
};
mod column_stats;
pub use column_stats::{
    ColumnProfile, TOP_VALUES, ValueFrequency, compute_column_stats,
    compute_column_stats_from_result, format_stats_summary,
};
pub use snippets::{SqlSnippet, builtin_snippets, expand_snippet, matching_snippets};
pub use trigger::{TriggerEvent, TriggerTiming, create_trigger_statement};

mod generator;
pub use generator::{
    ColumnGenerator, DEFAULT_BATCH_SIZE, DEFAULT_SEED, GeneratorKind, GeneratorPlan, choices_for,
    default_plan, generate_insert_batches, generate_rows, infer_column_generator,
};

mod sources_io;
pub use sources_io::{
    BUNDLE_VERSION, ImportSourcesReport, SourcesBundle, export_sources_json,
    merge_imported_sources, parse_sources_json,
};

mod safety;
pub use safety::{SourceColor, SourceSafety, SourceSafetyStore, is_mutating_statement};

mod result_diff;
pub use result_diff::{
    ResultCellDiff, ResultDiff, ResultDiffSummary, ResultRowDiff, ResultRowDiffKind,
    compare_results, format_diff_markdown,
};

mod object_search;
pub use object_search::{
    ObjectEntry, ObjectKind, ObjectMatch, collect_object_entries, search_database_objects,
};

mod smart_match;
pub use smart_match::{SmartMatch, smart_match};

mod statement_scope;
pub use statement_scope::{
    ExecutionScope, ExecutionScopeKind, byte_offset_at, execution_candidates,
};

mod bookmarks;
pub use bookmarks::{BookmarkStore, SavedQuery};
pub use datagrip::{
    DataGripConsole, DataGripSource, default_roots, discover_consoles, discover_sources,
    import_consoles, imported_ids, imported_sources, map_existing_sources,
    mapped_source_for_console, pending_consoles, pending_sources, record_imported_source,
    record_imported_sources, source_id_of_console, source_key_of_console,
};
