//! The SQL queries a user keeps under a name and a folder: the library of the Database
//! window, the way Query Bookmarks work in DataGrip.
//!
//! The library lives in `<state_dir>/database/saved-queries.json`. A save under a name and a
//! folder the library already holds keeps the id of that entry and replaces its SQL, so the
//! row of the list does not jump and the library does not grow duplicates. Every other save
//! gets an id of its own. A missing or broken file is an empty library: the file only keeps
//! the queries a user saved, and the next save writes it again.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::sources::state_folder;

/// The file of the library inside the state folder of the database window.
const SAVED_QUERIES_FILE: &str = "saved-queries.json";

/// One query a user saved under a name and a folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQuery {
    /// The id of the entry, made when it is first saved and kept when it is saved again.
    pub id: String,
    /// The name the user gave the query.
    pub name: String,
    /// The folder of the library the query belongs to; it may be empty.
    pub folder: String,
    /// The SQL the query stands for.
    pub sql: String,
    /// The product the query came from, such as `PostgreSql`; it stays with the SQL.
    pub dialect: Option<String>,
    /// Milliseconds since the Unix epoch, from the clock of the machine.
    pub updated_at: u64,
}

impl SavedQuery {
    /// The first line of the SQL that has text, for a row that shows no room for the whole
    /// query.
    pub fn first_line(&self) -> &str {
        self.sql
            .lines()
            .find(|line| !line.trim().is_empty())
            .map(str::trim)
            .unwrap_or_default()
    }
}

/// The saved queries of the window, in the order the user saved them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkStore {
    #[serde(default)]
    queries: Vec<SavedQuery>,
}

fn saved_queries_file(state_dir: &Path) -> PathBuf {
    state_folder(state_dir).join(SAVED_QUERIES_FILE)
}

impl BookmarkStore {
    /// Reads the library. A missing or broken file is an empty library: the file only keeps
    /// what a user saved, and the next save writes it again.
    pub fn load(state_dir: &Path) -> Self {
        fs::read_to_string(saved_queries_file(state_dir))
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the library through a temporary file, so that a crash in the middle of the
    /// write does not lose the queries of the earlier sessions.
    pub fn save(&self, state_dir: &Path) -> io::Result<()> {
        let file = saved_queries_file(state_dir);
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

    /// The saved queries, in the order they were saved.
    pub fn all(&self) -> &[SavedQuery] {
        &self.queries
    }

    /// The folders the library holds, each once and without the empty one, in the
    /// alphabetical order the filter of the window shows them.
    pub fn folders(&self) -> Vec<String> {
        let mut folders: Vec<String> = self
            .queries
            .iter()
            .map(|query| query.folder.trim())
            .filter(|folder| !folder.is_empty())
            .map(str::to_owned)
            .collect();
        folders.sort_by_key(|folder| folder.to_lowercase());
        folders.dedup();
        folders
    }

    /// Saves a query under a name and a folder. A name and a folder the library already holds
    /// update that entry and keep its id; any other pair adds an entry with an id of its own.
    /// A name or an SQL text of spaces alone is refused with the reason the window shows.
    pub fn save_query(
        &mut self,
        name: &str,
        folder: &str,
        sql: &str,
        dialect: Option<String>,
    ) -> Result<SavedQuery, String> {
        let name = name.trim();
        let folder = folder.trim();
        if name.is_empty() {
            return Err("The query has no name.".to_owned());
        }
        if sql.trim().is_empty() {
            return Err("The query has no SQL.".to_owned());
        }
        let updated_at = now_ms();
        if let Some(query) = self.queries.iter_mut().find(|query| {
            query.name.eq_ignore_ascii_case(name) && query.folder.eq_ignore_ascii_case(folder)
        }) {
            query.sql = sql.to_owned();
            query.dialect = dialect;
            query.updated_at = updated_at;
            return Ok(query.clone());
        }
        let query = SavedQuery {
            id: self.fresh_id(updated_at),
            name: name.to_owned(),
            folder: folder.to_owned(),
            sql: sql.to_owned(),
            dialect,
            updated_at,
        };
        self.queries.push(query.clone());
        Ok(query)
    }

    /// Replaces the query with `id` with the given name, folder, SQL and dialect, keeping its
    /// id and its place in the library. A name and a folder of another query are refused, so
    /// the library never holds two queries of the same name and folder.
    pub fn update_query(
        &mut self,
        id: &str,
        name: &str,
        folder: &str,
        sql: &str,
        dialect: Option<String>,
    ) -> Result<SavedQuery, String> {
        if !self.queries.iter().any(|query| query.id == id) {
            return Err("The query is no longer in the library.".to_owned());
        }
        let name = name.trim();
        let folder = folder.trim();
        if name.is_empty() {
            return Err("The query has no name.".to_owned());
        }
        if sql.trim().is_empty() {
            return Err("The query has no SQL.".to_owned());
        }
        if self.queries.iter().any(|query| {
            query.id != id
                && query.name.eq_ignore_ascii_case(name)
                && query.folder.eq_ignore_ascii_case(folder)
        }) {
            return Err("The library already has a query with this name and folder.".to_owned());
        }
        let updated_at = now_ms();
        let query = self
            .queries
            .iter_mut()
            .find(|query| query.id == id)
            .expect("the query was found above");
        query.name = name.to_owned();
        query.folder = folder.to_owned();
        query.sql = sql.to_owned();
        query.dialect = dialect;
        query.updated_at = updated_at;
        Ok(query.clone())
    }

    /// Drops the query with `id` and returns whether the library held it.
    pub fn delete(&mut self, id: &str) -> bool {
        let before = self.queries.len();
        self.queries.retain(|query| query.id != id);
        self.queries.len() != before
    }

    /// The queries the text keeps, in the order they were saved. The text is matched in any
    /// case against the name, the folder and the SQL itself; an empty text keeps every query.
    /// `folder` keeps one folder alone, and `None` keeps every folder.
    pub fn search(&self, query: &str, folder: Option<&str>) -> Vec<&SavedQuery> {
        let needle = query.trim().to_lowercase();
        self.queries
            .iter()
            .filter(|saved| {
                if let Some(folder) = folder
                    && !saved.folder.eq_ignore_ascii_case(folder)
                {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                [&saved.name, &saved.folder, &saved.sql]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&needle))
            })
            .collect()
    }

    /// An id no query of the library has, made of the time of the save.
    fn fresh_id(&self, updated_at: u64) -> String {
        let mut counter = 0;
        loop {
            let id = format!("{updated_at}-{counter}");
            if !self.queries.iter().any(|query| query.id == id) {
                return id;
            }
            counter += 1;
        }
    }
}

/// Milliseconds since the Unix epoch. A clock before the epoch counts as zero.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_query_is_read_back_with_its_name_folder_and_sql() {
        let directory = test_support::TempDir::new("database-saved-queries");
        let mut store = BookmarkStore::load(directory.path());
        assert!(store.all().is_empty(), "a missing file is an empty library");

        let saved = store
            .save_query(
                "Active users",
                "Reports",
                "SELECT * FROM users WHERE active;",
                Some("PostgreSql".into()),
            )
            .expect("the query is saved");
        assert_eq!(saved.name, "Active users");
        assert_eq!(saved.folder, "Reports");
        assert!(!saved.id.is_empty());
        store
            .save(directory.path())
            .expect("the library is written");

        let read = BookmarkStore::load(directory.path());
        assert_eq!(read.all(), store.all());
        assert_eq!(read.all()[0].id, saved.id);
        assert_eq!(
            read.all()[0].dialect.as_deref(),
            Some("PostgreSql"),
            "the dialect of the console stays with the query"
        );
    }

    #[test]
    fn a_name_or_sql_of_spaces_alone_is_refused() {
        let mut store = BookmarkStore::default();
        assert!(store.save_query("  ", "", "SELECT 1", None).is_err());
        assert!(store.save_query("Query", "", "  \n\t", None).is_err());
        assert!(store.all().is_empty(), "a refused query is not added");
    }

    #[test]
    fn the_same_name_and_folder_update_the_entry_instead_of_adding_one() {
        let mut store = BookmarkStore::default();
        let first = store
            .save_query("Users", "Reports", "SELECT 1", None)
            .expect("the query is saved");
        let second = store
            .save_query("users", "reports", "SELECT 2", None)
            .expect("the query is saved again");

        assert_eq!(store.all().len(), 1, "the library keeps one entry");
        assert_eq!(second.id, first.id, "the id of the entry stays");
        assert_eq!(store.all()[0].sql, "SELECT 2", "the SQL is replaced");
    }

    #[test]
    fn the_search_keeps_the_text_and_the_folder_and_delete_drops_a_query() {
        let mut store = BookmarkStore::default();
        let users = store
            .save_query("Active users", "Reports", "SELECT * FROM users;", None)
            .expect("the first query is saved");
        let orders = store
            .save_query("Open orders", "Sales", "SELECT * FROM orders;", None)
            .expect("the second query is saved");

        let ids = |found: Vec<&SavedQuery>| {
            found
                .iter()
                .map(|query| query.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(store.search("USERS", None)), vec![users.id.clone()]);
        assert_eq!(
            ids(store.search("", Some("reports"))),
            vec![users.id.clone()],
            "the folder filter keeps the folder in any case"
        );
        assert_eq!(
            ids(store.search("orders", Some("Reports"))),
            Vec::<String>::new(),
            "the text and the folder are both kept"
        );
        assert_eq!(ids(store.search("", None)).len(), 2);
        assert_eq!(
            store.folders(),
            vec!["Reports".to_owned(), "Sales".to_owned()]
        );

        assert!(store.delete(&orders.id));
        assert!(!store.delete(&orders.id), "a query is dropped once");
        assert_eq!(
            ids(store.search("", None)),
            vec![users.id.clone()],
            "the other query stays"
        );
    }

    #[test]
    fn updating_a_query_changes_its_fields_and_keeps_its_id_and_place() {
        let mut store = BookmarkStore::default();
        let first = store
            .save_query("Users", "Reports", "SELECT 1", None)
            .expect("the first query is saved");
        let second = store
            .save_query("Orders", "Sales", "SELECT 2", None)
            .expect("the second query is saved");

        let updated = store
            .update_query(
                &first.id,
                " Active users ",
                " Analytics ",
                "SELECT 3",
                Some("MySql".into()),
            )
            .expect("the query is updated");
        assert_eq!(updated.id, first.id, "the id of the entry stays");
        assert_eq!(updated.name, "Active users");
        assert_eq!(updated.folder, "Analytics");
        assert_eq!(updated.sql, "SELECT 3");
        assert_eq!(updated.dialect.as_deref(), Some("MySql"));
        assert!(updated.updated_at >= first.updated_at);
        assert_eq!(store.all().len(), 2, "the library does not grow");
        assert_eq!(store.all()[0], updated, "the entry keeps its place");
        assert_eq!(store.all()[1], second, "the other query is untouched");
    }

    #[test]
    fn updating_to_the_name_and_folder_of_another_query_is_refused() {
        let mut store = BookmarkStore::default();
        let first = store
            .save_query("Active users", "Reports", "SELECT 1", None)
            .expect("the first query is saved");
        let second = store
            .save_query("Orders", "Sales", "SELECT 2", None)
            .expect("the second query is saved");

        assert_eq!(
            store.update_query(&first.id, "orders", "SALES", "SELECT 3", None),
            Err("The library already has a query with this name and folder.".to_owned())
        );
        assert_eq!(store.all(), &[first.clone(), second.clone()]);

        let updated = store
            .update_query(&first.id, "ACTIVE USERS", "reports", "SELECT 9", None)
            .expect("keeping its own name and folder is not a collision");
        assert_eq!(updated.id, first.id);
        assert_eq!(updated.sql, "SELECT 9");
    }

    #[test]
    fn updating_with_an_empty_name_or_sql_is_refused() {
        let mut store = BookmarkStore::default();
        let saved = store
            .save_query("Users", "Reports", "SELECT 1", None)
            .expect("the query is saved");

        assert_eq!(
            store.update_query(&saved.id, "  ", "Reports", "SELECT 1", None),
            Err("The query has no name.".to_owned())
        );
        assert_eq!(
            store.update_query(&saved.id, "Users", "Reports", "  \n\t", None),
            Err("The query has no SQL.".to_owned())
        );
        assert_eq!(store.all(), &[saved]);
    }

    #[test]
    fn updating_an_unknown_id_is_refused() {
        let mut store = BookmarkStore::default();
        let saved = store
            .save_query("Users", "Reports", "SELECT 1", None)
            .expect("the query is saved");

        assert_eq!(
            store.update_query("missing", "Users", "Reports", "SELECT 2", None),
            Err("The query is no longer in the library.".to_owned())
        );
        assert_eq!(store.all(), &[saved]);
    }

    #[test]
    fn an_updated_query_is_read_back_from_the_file() {
        let directory = test_support::TempDir::new("database-saved-queries-update");
        let mut store = BookmarkStore::load(directory.path());
        let saved = store
            .save_query("Users", "Reports", "SELECT 1", None)
            .expect("the query is saved");
        let updated = store
            .update_query(
                &saved.id,
                "Active users",
                "Sales",
                "SELECT 2",
                Some("PostgreSql".into()),
            )
            .expect("the query is updated");
        store
            .save(directory.path())
            .expect("the library is written");

        let read = BookmarkStore::load(directory.path());
        assert_eq!(read.all(), &[updated]);
        assert_eq!(read.all()[0].id, saved.id);
    }

    #[test]
    fn a_broken_file_is_an_empty_library() {
        let directory = test_support::TempDir::new("database-saved-queries-broken");
        let folder = state_folder(directory.path());
        fs::create_dir_all(&folder).expect("the state folder is made");
        fs::write(folder.join(SAVED_QUERIES_FILE), "{ not json")
            .expect("the broken file is written");

        assert!(BookmarkStore::load(directory.path()).all().is_empty());
    }
}
