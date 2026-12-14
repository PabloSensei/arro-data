//! The text a SQL console held each time it ran, as the Local History of DataGrip keeps it.
//!
//! A revision is written before Execute sends the statements, and only when the text of the
//! console differs from the newest revision of that file: a run of the same text does not
//! grow the history. The revisions live in `<state_dir>/database/console-history.json`, and a
//! console keeps the newest [`MAX_PER_CONSOLE`] of them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sources::state_folder;

/// The file of the history inside the state folder of the database window.
const CONSOLE_HISTORY_FILE: &str = "console-history.json";

/// How many revisions one console keeps.
pub const MAX_PER_CONSOLE: usize = 30;

/// One text a console held when Execute ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleRevision {
    /// The console file the text was read from.
    pub path: String,
    /// Milliseconds since the Unix epoch, from the clock of the machine.
    pub at: u64,
    /// The whole text of the console.
    pub text: String,
}

impl ConsoleRevision {
    /// The first line of the SQL that has text, for a row that shows no room for the whole
    /// text.
    pub fn first_line(&self) -> &str {
        self.text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
    }
}

/// The revisions of every console, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleHistory {
    #[serde(default)]
    revisions: Vec<ConsoleRevision>,
}

fn console_history_file(state_dir: &Path) -> PathBuf {
    state_folder(state_dir).join(CONSOLE_HISTORY_FILE)
}

fn key_of(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl ConsoleHistory {
    /// Reads the history. A missing or broken file is an empty history: the file only keeps
    /// what Execute wrote, and the next run writes it again.
    pub fn load(state_dir: &Path) -> Self {
        fs::read_to_string(console_history_file(state_dir))
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the history through a temporary file, so a crash in the middle of the write
    /// does not lose the revisions of the earlier runs.
    pub fn save(&self, state_dir: &Path) -> io::Result<()> {
        let file = console_history_file(state_dir);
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

    /// Writes the text of a console as a revision, unless it repeats the newest revision of
    /// that console. The oldest revisions of the console go once it holds
    /// [`MAX_PER_CONSOLE`] of them. A text of spaces alone is not a revision.
    pub fn record(&mut self, path: &Path, text: &str, at: u64) {
        if text.trim().is_empty() {
            return;
        }
        let key = key_of(path);
        if self
            .revisions
            .iter()
            .find(|revision| revision.path == key)
            .is_some_and(|newest| newest.text == text)
        {
            return;
        }
        self.revisions.insert(
            0,
            ConsoleRevision {
                path: key.clone(),
                at,
                text: text.to_owned(),
            },
        );
        let mut kept = 0;
        self.revisions.retain(|revision| {
            revision.path != key || {
                kept += 1;
                kept <= MAX_PER_CONSOLE
            }
        });
    }

    /// The revisions of one console, newest first.
    pub fn revisions_of(&self, path: &Path) -> Vec<ConsoleRevision> {
        let key = key_of(path);
        self.revisions
            .iter()
            .filter(|revision| revision.path == key)
            .cloned()
            .collect()
    }

    /// Every revision, newest first.
    pub fn all(&self) -> &[ConsoleRevision] {
        &self.revisions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use test_support::TempDir;

    fn path(name: &str) -> PathBuf {
        PathBuf::from(format!("consoles/{name}.sql"))
    }

    #[test]
    fn a_run_writes_its_text_once_and_a_repeat_does_not() {
        let mut history = ConsoleHistory::default();
        let console = path("console");
        history.record(&console, "SELECT 1;", 10);
        history.record(&console, "SELECT 1;", 20);
        assert_eq!(
            history.revisions_of(&console).len(),
            1,
            "a repeat is the same revision"
        );
        history.record(&console, "SELECT 2;", 30);
        let revisions = history.revisions_of(&console);
        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0].text, "SELECT 2;");
        assert_eq!(revisions[0].at, 30);
        assert_eq!(revisions[1].text, "SELECT 1;");
    }

    #[test]
    fn the_revisions_of_a_console_stop_at_the_cap() {
        let mut history = ConsoleHistory::default();
        let console = path("console");
        for index in 0..(MAX_PER_CONSOLE + 5) {
            history.record(&console, &format!("SELECT {index};"), index as u64);
        }
        let revisions = history.revisions_of(&console);
        assert_eq!(revisions.len(), MAX_PER_CONSOLE);
        assert_eq!(
            revisions[0].text,
            format!("SELECT {};", MAX_PER_CONSOLE + 4)
        );
    }

    #[test]
    fn each_console_keeps_its_own_texts_and_an_empty_one_is_no_revision() {
        let mut history = ConsoleHistory::default();
        history.record(&path("console"), "SELECT 1;", 1);
        history.record(&path("console 2"), "SELECT 2;", 2);
        history.record(&path("console 3"), "   \n", 3);
        assert_eq!(history.revisions_of(&path("console")).len(), 1);
        assert_eq!(history.revisions_of(&path("console 2")).len(), 1);
        assert!(history.revisions_of(&path("console 3")).is_empty());
        assert_eq!(history.all().len(), 2);
    }

    #[test]
    fn the_history_survives_a_save_and_a_load() {
        let directory = TempDir::new("database-console-history");
        let mut history = ConsoleHistory::default();
        history.record(&path("console"), "SELECT 1;", 7);
        history
            .save(directory.path())
            .expect("the history is written");
        let read = ConsoleHistory::load(directory.path());
        assert_eq!(read, history);
        assert_eq!(
            read.revisions_of(&path("console"))[0].first_line(),
            "SELECT 1;"
        );
    }

    #[test]
    fn a_broken_history_file_reads_as_an_empty_history() {
        let directory = TempDir::new("database-console-history-broken");
        let file = console_history_file(directory.path());
        fs::create_dir_all(file.parent().expect("a folder")).expect("the folder is made");
        fs::write(&file, "{ not json").expect("the file is written");
        assert!(ConsoleHistory::load(directory.path()).all().is_empty());
    }
}
