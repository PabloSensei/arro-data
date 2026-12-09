//! The queries a console ran, kept across the sessions of a project.
//!
//! The history lives in `<state_dir>/database/query-history.json` together with the markers
//! the user put on a query. A query that runs again with the same text, source and database
//! moves to the top instead of standing twice in the list, and keeps its marker. The list
//! keeps [`MAX_ENTRIES`] entries: the oldest entries without a marker go first, and the
//! marked ones stay longer.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sources::{SourceId, state_folder};

/// The file of the history inside the state folder of the database window.
const HISTORY_FILE: &str = "query-history.json";
/// The version of the file, for a later change of its shape.
const VERSION: u32 = 1;
/// The most entries the history keeps. The marked entries go past this limit last.
pub const MAX_ENTRIES: usize = 500;

/// One query that ran: what ran, where it ran and how it ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    /// Milliseconds since the Unix epoch, from the clock of the machine.
    pub timestamp_ms: u64,
    pub source_id: SourceId,
    pub source_name: String,
    pub database: Option<String>,
    pub sql: String,
    pub elapsed_ms: Option<u64>,
    pub rows: Option<usize>,
    /// The number of changed rows a statement that changes them reported.
    pub update_count: Option<u64>,
    pub error: Option<String>,
    pub starred: bool,
}

impl HistoryEntry {
    /// The first line of the SQL that has text, for a row of the list.
    pub fn first_line(&self) -> &str {
        self.sql
            .lines()
            .find(|line| !line.trim().is_empty())
            .map(str::trim)
            .unwrap_or_default()
    }

    /// Whether the query ended with an error.
    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }
}

/// What the list of the window keeps: the search, the source, the markers and the errors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryFilter {
    /// A part of the SQL, the name of the source, the database or the text of the error, in
    /// any case. An empty text keeps everything.
    pub query: String,
    /// Only the entries of this source; `None` keeps every source.
    pub source: Option<SourceId>,
    pub only_starred: bool,
    pub only_errors: bool,
}

impl HistoryFilter {
    fn accepts(&self, entry: &HistoryEntry) -> bool {
        if self.only_starred && !entry.starred {
            return false;
        }
        if self.only_errors && !entry.is_error() {
            return false;
        }
        if let Some(source) = &self.source
            && &entry.source_id != source
        {
            return false;
        }
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let error = entry.error.as_deref().unwrap_or_default();
        let database = entry.database.as_deref().unwrap_or_default();
        [
            entry.sql.as_str(),
            entry.source_name.as_str(),
            database,
            error,
        ]
        .iter()
        .any(|text| text.to_lowercase().contains(&query))
    }
}

/// The history of a project, the newest entry first.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryStore {
    #[serde(default = "version")]
    version: u32,
    entries: Vec<HistoryEntry>,
    /// The id the next entry gets; it is not a part of the file, an entry that is read back
    /// keeps its own id.
    #[serde(skip)]
    next_id: u64,
}

fn version() -> u32 {
    VERSION
}

impl Default for HistoryStore {
    fn default() -> Self {
        Self {
            version: VERSION,
            entries: Vec::new(),
            next_id: 1,
        }
    }
}

fn history_file(state_dir: &Path) -> PathBuf {
    state_folder(state_dir).join(HISTORY_FILE)
}

impl HistoryStore {
    /// Reads the history. A missing or broken file is an empty history: the file only keeps
    /// the queries that ran, and the next save writes it again.
    pub fn load(state_dir: &Path) -> Self {
        let entries = fs::read_to_string(history_file(state_dir))
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .map(|saved| saved.entries)
            .unwrap_or_default();
        let next_id = entries.iter().map(|entry| entry.id).max().unwrap_or(0) + 1;
        Self {
            version: VERSION,
            entries,
            next_id,
        }
    }

    /// Writes the history through a temporary file, so that a crash in the middle of the
    /// write does not lose the history of the earlier sessions.
    pub fn save(&self, state_dir: &Path) -> io::Result<()> {
        let file = history_file(state_dir);
        if let Some(directory) = file.parent() {
            fs::create_dir_all(directory)?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let temporary = file.with_extension("tmp");
        fs::write(&temporary, text)?;
        match fs::rename(&temporary, &file) {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                Err(error)
            }
        }
    }

    /// The entries, the newest first.
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// How many entries the history keeps.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry with `id`, when the history still keeps it.
    pub fn get(&self, id: u64) -> Option<&HistoryEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Puts a query on top. A query with the same text, source and database moves to the top
    /// instead of standing twice, and keeps the marker and the id it had; `entry.id` of zero
    /// means a query the history has not seen yet, and it gets a new id.
    pub fn record(&mut self, entry: HistoryEntry) {
        let mut entry = entry;
        if let Some(index) = self.entries.iter().position(|known| {
            known.source_id == entry.source_id
                && known.database == entry.database
                && known.sql == entry.sql
        }) {
            let known = self.entries.remove(index);
            entry.id = known.id;
            entry.starred = known.starred || entry.starred;
        }
        if entry.id == 0 {
            entry.id = self.next_id;
        }
        self.next_id = self.next_id.max(entry.id + 1);
        self.entries.insert(0, entry);
        self.trim();
    }

    /// Flips the marker of the entry with `id` and returns whether it stands marked after
    /// the call. An entry the history does not hold stays unmarked.
    pub fn toggle_star(&mut self, id: u64) -> bool {
        match self.entries.iter_mut().find(|entry| entry.id == id) {
            Some(entry) => {
                entry.starred = !entry.starred;
                entry.starred
            }
            None => false,
        }
    }

    /// Drops the entry with `id` and returns whether the history held it.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        self.entries.len() != before
    }

    /// Drops the history, keeping the marked entries when `keep_starred` says so.
    pub fn clear(&mut self, keep_starred: bool) {
        if keep_starred {
            self.entries.retain(|entry| entry.starred);
        } else {
            self.entries.clear();
        }
    }

    /// The entries the filter keeps, the newest first.
    pub fn filter(&self, filter: &HistoryFilter) -> Vec<&HistoryEntry> {
        self.entries
            .iter()
            .filter(|entry| filter.accepts(entry))
            .collect()
    }

    /// The time of an entry for the window: the date and the time in UTC, as
    /// `YYYY-MM-DD HH:MM:SS`. No time zone of the machine is read, so a history file that
    /// moves between machines keeps one order.
    pub fn format_timestamp(timestamp_ms: u64) -> String {
        let seconds = timestamp_ms / 1000;
        let days = (seconds / 86_400) as i64;
        let of_day = seconds % 86_400;
        let (year, month, day) = civil_from_days(days);
        format!(
            "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
            of_day / 3600,
            (of_day / 60) % 60,
            of_day % 60
        )
    }

    /// The oldest entries without a marker go first; a history that is all markers drops
    /// its oldest marked entry.
    fn trim(&mut self) {
        while self.entries.len() > MAX_ENTRIES {
            let at = self
                .entries
                .iter()
                .rposition(|entry| !entry.starred)
                .unwrap_or(self.entries.len() - 1);
            self.entries.remove(at);
        }
    }
}

/// The civil date of a day counted from 1970-01-01, as written by Howard Hinnant in
/// "chrono-Compatible Low-Level Date Algorithms" (public domain).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, sql: &str) -> HistoryEntry {
        HistoryEntry {
            id,
            timestamp_ms: 1_700_000_000_000 + id * 1000,
            source_id: SourceId::new("owners"),
            source_name: "Owners".into(),
            database: Some("public".into()),
            sql: sql.into(),
            elapsed_ms: Some(12),
            rows: Some(5),
            update_count: None,
            error: None,
            starred: false,
        }
    }

    fn other_source(mut entry: HistoryEntry) -> HistoryEntry {
        entry.source_id = SourceId::new("reporting");
        entry.source_name = "Reporting".into();
        entry
    }

    #[test]
    fn a_recorded_query_stands_first_and_gets_its_own_id() {
        let mut store = HistoryStore::default();
        store.record(entry(0, "SELECT 1"));
        store.record(entry(0, "SELECT 2"));

        let entries = store.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].sql, "SELECT 2");
        assert_eq!(entries[1].sql, "SELECT 1");
        assert_ne!(entries[0].id, entries[1].id);
    }

    #[test]
    fn a_query_that_ran_again_moves_to_the_top_and_keeps_its_marker() {
        let mut store = HistoryStore::default();
        store.record(entry(0, "SELECT 1"));
        store.record(entry(0, "SELECT 2"));
        let first = store.entries()[1].id;
        assert!(store.toggle_star(first));

        let mut again = entry(0, "SELECT 1");
        again.timestamp_ms = 1_800_000_000_000;
        store.record(again);

        let entries = store.entries();
        assert_eq!(entries.len(), 2, "the query stands once");
        assert_eq!(entries[0].sql, "SELECT 1");
        assert_eq!(entries[0].id, first, "the id of the query stays");
        assert!(entries[0].starred, "the marker of the query stays");
        assert_eq!(entries[0].timestamp_ms, 1_800_000_000_000);
    }

    #[test]
    fn the_limit_drops_the_oldest_queries_without_a_marker_first() {
        let mut store = HistoryStore::default();
        let starred = entry(0, "SELECT starred");
        store.record(starred);
        let starred_id = store.entries()[0].id;
        assert!(store.toggle_star(starred_id));
        for index in 0..MAX_ENTRIES + 20 {
            store.record(entry(0, &format!("SELECT {index}")));
        }

        assert_eq!(store.len(), MAX_ENTRIES);
        assert!(
            store.get(starred_id).is_some(),
            "the marked query outlives the limit"
        );
        assert!(
            !store.entries().iter().any(|entry| entry.sql == "SELECT 0"),
            "the oldest query without a marker goes"
        );
    }

    #[test]
    fn a_saved_history_is_read_back_with_its_markers() {
        let directory = test_support::TempDir::new("database-history");
        let mut store = HistoryStore::default();
        store.record(entry(0, "SELECT 1"));
        store.record(entry(0, "SELECT 2"));
        let starred = store.entries()[1].id;
        assert!(store.toggle_star(starred));
        store.save(directory.path()).unwrap();

        let read = HistoryStore::load(directory.path());
        assert_eq!(read.entries(), store.entries());
        assert_eq!(read.get(starred).map(|entry| entry.starred), Some(true));
    }

    #[test]
    fn a_search_keeps_the_sql_the_source_the_database_and_the_error_in_any_case() {
        let mut store = HistoryStore::default();
        store.record(entry(0, "SELECT * FROM users"));
        let mut failed = other_source(entry(0, "SELECT * FROM orders"));
        failed.database = Some("sales".into());
        failed.error = Some("relation orders does not exist".into());
        store.record(failed);

        let keep = |query: &str| {
            store
                .filter(&HistoryFilter {
                    query: query.into(),
                    ..Default::default()
                })
                .into_iter()
                .map(|entry| entry.sql.clone())
                .collect::<Vec<_>>()
        };

        assert_eq!(keep("USERS"), vec!["SELECT * FROM users"]);
        assert_eq!(keep("reporting"), vec!["SELECT * FROM orders"]);
        assert_eq!(keep("sales"), vec!["SELECT * FROM orders"]);
        assert_eq!(keep("does not exist"), vec!["SELECT * FROM orders"]);
        assert_eq!(keep("").len(), 2);
    }

    #[test]
    fn the_filters_keep_the_source_the_errors_and_the_marked_entries_alone() {
        let mut store = HistoryStore::default();
        store.record(entry(0, "SELECT 1"));
        let mut failed = entry(0, "SELECT 2");
        failed.error = Some("boom".into());
        store.record(failed);
        let third = store.entries()[1].id;
        assert!(store.toggle_star(third));

        let source = store
            .filter(&HistoryFilter {
                source: Some(SourceId::new("owners")),
                ..Default::default()
            })
            .len();
        assert_eq!(source, 2);
        assert!(
            store
                .filter(&HistoryFilter {
                    source: Some(SourceId::new("reporting")),
                    ..Default::default()
                })
                .is_empty()
        );
        assert_eq!(
            store
                .filter(&HistoryFilter {
                    only_errors: true,
                    ..Default::default()
                })
                .len(),
            1
        );
        assert_eq!(
            store
                .filter(&HistoryFilter {
                    only_starred: true,
                    ..Default::default()
                })
                .len(),
            1
        );
    }

    #[test]
    fn a_cleared_history_keeps_the_marked_entries_when_it_is_told_to() {
        let mut store = HistoryStore::default();
        store.record(entry(0, "SELECT 1"));
        store.record(entry(0, "SELECT 2"));
        let starred = store.entries()[1].id;
        assert!(store.toggle_star(starred));

        store.clear(true);
        assert_eq!(store.len(), 1);
        assert_eq!(store.entries()[0].id, starred);

        store.clear(false);
        assert!(store.is_empty());
    }

    #[test]
    fn an_entry_is_removed_by_its_id() {
        let mut store = HistoryStore::default();
        store.record(entry(0, "SELECT 1"));
        let id = store.entries()[0].id;

        assert!(store.remove(id));
        assert!(!store.remove(id));
        assert!(store.is_empty());
    }

    #[test]
    fn a_timestamp_is_written_as_a_utc_date_and_time() {
        assert_eq!(
            HistoryStore::format_timestamp(1_704_164_640_000),
            "2024-01-02 03:04:00"
        );
        assert_eq!(HistoryStore::format_timestamp(0), "1970-01-01 00:00:00");
    }
}
