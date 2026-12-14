//! What keeps a connection from being changed by accident: the color of its tag and its
//! read-only flag.
//!
//! The safety of a connection is not a part of the address: it lives in
//! `<state_dir>/database/source-safety.json`, one entry per source, so a project file that
//! names the same address does not carry a flag of another machine. [`is_mutating_statement`]
//! tells the statements that change data or structure from the ones that only read, for the
//! window to refuse a change on a read-only source.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sources::{SourceId, state_folder};

/// The file of the safety of the sources inside the state folder of the database window.
const SAFETY_FILE: &str = "source-safety.json";
/// The version of the file, for a later change of its shape.
const VERSION: u32 = 1;

/// The color of the tag of a source, as DataGrip paints the environment of a connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceColor {
    #[default]
    Default,
    Red,
    Amber,
    Green,
    Blue,
    Purple,
}

impl SourceColor {
    /// Every color the window offers, in the order of its row.
    pub fn all() -> &'static [SourceColor] {
        &[
            Self::Default,
            Self::Red,
            Self::Amber,
            Self::Green,
            Self::Blue,
            Self::Purple,
        ]
    }

    /// The name of the color, as the window writes it in a tooltip.
    pub fn title(self) -> &'static str {
        match self {
            Self::Default => "None",
            Self::Red => "Red",
            Self::Amber => "Amber",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
        }
    }

    /// The name of the environment the color marks, as the badge of the source reads it; an
    /// empty text for a source without a color.
    pub fn tag_name(self) -> &'static str {
        match self {
            Self::Default => "",
            Self::Red => "Production",
            Self::Amber => "Staging",
            Self::Green => "Dev",
            Self::Blue => "Local",
            Self::Purple => "Analytics",
        }
    }
}

/// The safety of one source: whether a statement that changes the database is refused, and
/// the color of its tag.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSafety {
    pub read_only: bool,
    pub color: SourceColor,
}

/// The safety of the sources of a project, kept in its state folder.
#[derive(Clone, Debug, Default)]
pub struct SourceSafetyStore {
    entries: BTreeMap<SourceId, SourceSafety>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    #[serde(default)]
    sources: BTreeMap<SourceId, SourceSafety>,
}

fn safety_file(state_dir: &Path) -> PathBuf {
    state_folder(state_dir).join(SAFETY_FILE)
}

impl SourceSafetyStore {
    /// Reads the safety of the sources. A missing or broken file is an empty store: the file
    /// only keeps what the dialog entered, and the next save writes it again.
    pub fn load(state_dir: &Path) -> Self {
        let entries = fs::read_to_string(safety_file(state_dir))
            .ok()
            .and_then(|text| serde_json::from_str::<Saved>(&text).ok())
            .map(|saved| saved.sources)
            .unwrap_or_default();
        Self { entries }
    }

    /// Writes the safety through a temporary file, so that a crash in the middle of the write
    /// does not lose the flags of the earlier sessions.
    pub fn save(&self, state_dir: &Path) -> io::Result<()> {
        let file = safety_file(state_dir);
        if let Some(directory) = file.parent() {
            fs::create_dir_all(directory)?;
        }
        let saved = Saved {
            version: VERSION,
            sources: self.entries.clone(),
        };
        let text = serde_json::to_string_pretty(&saved)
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

    /// The safety of a source; a source the store has no entry for is not protected and has
    /// no color.
    pub fn get(&self, id: &SourceId) -> SourceSafety {
        self.entries.get(id).cloned().unwrap_or_default()
    }

    /// Records the safety of a source. The default one takes its entry away, so the file
    /// keeps only the sources that say something.
    pub fn set(&mut self, id: SourceId, safety: SourceSafety) {
        if safety == SourceSafety::default() {
            self.entries.remove(&id);
        } else {
            self.entries.insert(id, safety);
        }
    }

    /// Forgets the safety of a source, as a removed connection does.
    pub fn remove(&mut self, id: &SourceId) {
        self.entries.remove(id);
    }
}

/// The keywords that change data or the structure of a database, as the source shows them
/// in the message it refuses a statement with.
const MUTATING: &[&str] = &[
    "INSERT", "UPDATE", "DELETE", "MERGE", "DROP", "TRUNCATE", "ALTER", "CREATE", "REPLACE",
    "GRANT", "REVOKE",
];

/// The keywords that only read, and end the search for a change in a `WITH` list.
const READING: &[&str] = &[
    "SELECT", "VALUES", "EXPLAIN", "SHOW", "DESCRIBE", "DESC", "PRAGMA",
];

/// The keyword of a word, in either case, when it changes a database.
fn mutating_word(word: &str) -> Option<&'static str> {
    MUTATING
        .iter()
        .copied()
        .find(|keyword| word.eq_ignore_ascii_case(keyword))
}

/// Whether the word only reads a database.
fn reading_word(word: &str) -> bool {
    READING
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword))
}

/// The keyword of the statement that changes a database, or `None` for a statement that only
/// reads, an empty text and a text that is only comments.
///
/// The text is read the way a driver reads it: the leading spaces, the `--` lines and the
/// `/* */` blocks are skipped, and so is a list of `WITH` expressions, whose change follows
/// the parentheses. The word has to be a word: a string literal such as `'DELETE ...'` is
/// nothing the database runs.
pub fn is_mutating_statement(sql: &str) -> Option<&'static str> {
    let mut tokens = Tokens::new(sql);
    let first = match tokens.next()? {
        Token::Word(word) => word,
        Token::Open | Token::Close => return None,
    };
    if !first.eq_ignore_ascii_case("WITH") {
        return mutating_word(first);
    }
    // `WITH x AS (SELECT ...) DELETE ...` changes the database with the statement after the
    // list; the parentheses hold the expressions themselves, which may read or write.
    let mut depth = 0usize;
    for token in tokens {
        match token {
            Token::Open => depth += 1,
            Token::Close => depth = depth.saturating_sub(1),
            Token::Word(word) if depth == 0 => {
                if let Some(keyword) = mutating_word(word) {
                    return Some(keyword);
                }
                if reading_word(word) {
                    return None;
                }
            }
            Token::Word(_) => {}
        }
    }
    None
}

/// A token of a statement that matters to its first keyword: a word or a parenthesis. The
/// spaces, the comments, the strings and the quoted names are skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token<'a> {
    Word(&'a str),
    Open,
    Close,
}

struct Tokens<'a> {
    rest: &'a str,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        Self { rest: text }
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            self.rest = skip_trivia(self.rest);
            let character = self.rest.chars().next()?;
            match character {
                '(' => {
                    self.rest = &self.rest[1..];
                    return Some(Token::Open);
                }
                ')' => {
                    self.rest = &self.rest[1..];
                    return Some(Token::Close);
                }
                '\'' | '"' | '`' => {
                    self.rest = skip_quoted(self.rest, character);
                }
                _ if starts_word(character) => {
                    let end = self
                        .rest
                        .char_indices()
                        .find(|(_, character)| !is_word(*character))
                        .map_or(self.rest.len(), |(at, _)| at);
                    let word = &self.rest[..end];
                    self.rest = &self.rest[end..];
                    return Some(Token::Word(word));
                }
                _ => {
                    self.rest = &self.rest[character.len_utf8()..];
                }
            }
        }
    }
}

/// The text without its leading spaces and comments.
fn skip_trivia(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start();
        if let Some(rest) = trimmed.strip_prefix("--") {
            text = rest.split_once('\n').map_or("", |(_, rest)| rest);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("/*") {
            text = rest.split_once("*/").map_or("", |(_, rest)| rest);
            continue;
        }
        return trimmed;
    }
}

/// The text after the quoted part that begins with `quote`, a doubled quote being one quote
/// inside it. An unterminated part runs to the end of the text.
fn skip_quoted(text: &str, quote: char) -> &str {
    let mut characters = text.char_indices();
    characters.next();
    while let Some((at, character)) = characters.next() {
        if character != quote {
            continue;
        }
        match characters.next() {
            Some((_, doubled)) if doubled == quote => {}
            _ => return &text[at + character.len_utf8()..],
        }
    }
    ""
}

/// Whether a word may start with the character: a letter, an underscore or a variable mark.
fn starts_word(character: char) -> bool {
    character.is_alphabetic() || matches!(character, '_' | '$' | '@' | '#')
}

/// Whether the character is a part of a word: the digits of a name count.
fn is_word(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '$' | '@' | '#')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn safety(read_only: bool, color: SourceColor) -> SourceSafety {
        SourceSafety { read_only, color }
    }

    #[test]
    fn the_safety_of_a_source_is_read_back_and_a_missing_file_is_empty() {
        let directory = test_support::TempDir::new("database-source-safety");
        let mut store = SourceSafetyStore::load(directory.path());
        assert_eq!(store.get(&SourceId::new("owners")), SourceSafety::default());

        store.set(SourceId::new("owners"), safety(true, SourceColor::Red));
        store.set(SourceId::new("visits"), safety(false, SourceColor::Green));
        store.save(directory.path()).unwrap();
        let read = SourceSafetyStore::load(directory.path());

        assert_eq!(
            read.get(&SourceId::new("owners")),
            safety(true, SourceColor::Red)
        );
        assert_eq!(
            read.get(&SourceId::new("visits")),
            safety(false, SourceColor::Green)
        );
        assert_eq!(read.get(&SourceId::new("gone")), SourceSafety::default());
    }

    #[test]
    fn a_broken_file_is_an_empty_store_and_a_removed_entry_is_gone() {
        let directory = test_support::TempDir::new("database-source-safety-broken");
        fs::create_dir_all(state_folder(directory.path())).unwrap();
        fs::write(safety_file(directory.path()), "{").unwrap();
        let mut store = SourceSafetyStore::load(directory.path());
        assert_eq!(store.get(&SourceId::new("owners")), SourceSafety::default());

        store.set(SourceId::new("owners"), safety(true, SourceColor::Blue));
        store.remove(&SourceId::new("owners"));
        store.save(directory.path()).unwrap();
        assert_eq!(
            SourceSafetyStore::load(directory.path()).get(&SourceId::new("owners")),
            SourceSafety::default()
        );
    }

    #[test]
    fn the_statements_that_change_a_database_are_named() {
        for (sql, keyword) in [
            ("INSERT INTO owners VALUES (1)", "INSERT"),
            ("insert into owners values (1)", "INSERT"),
            ("UPDATE owners SET name = 'x'", "UPDATE"),
            ("DELETE FROM owners", "DELETE"),
            ("MERGE INTO owners KEY (id) VALUES (1)", "MERGE"),
            ("DROP TABLE owners", "DROP"),
            ("TRUNCATE TABLE owners", "TRUNCATE"),
            ("ALTER TABLE owners ADD COLUMN age INT", "ALTER"),
            ("CREATE TABLE owners (id INT)", "CREATE"),
            ("REPLACE INTO owners VALUES (1)", "REPLACE"),
            ("GRANT SELECT ON owners TO app", "GRANT"),
            ("REVOKE SELECT ON owners FROM app", "REVOKE"),
            (
                "WITH old AS (SELECT id FROM owners) DELETE FROM owners",
                "DELETE",
            ),
            (
                "  -- a note\n/* another */ UPDATE owners SET name = 'x'",
                "UPDATE",
            ),
        ] {
            assert_eq!(is_mutating_statement(sql), Some(keyword), "{sql}");
        }
    }

    #[test]
    fn the_statements_that_only_read_a_database_are_not_mutating() {
        for sql in [
            "SELECT * FROM owners",
            "select 1",
            "WITH old AS (SELECT id FROM owners) SELECT * FROM old",
            "WITH RECURSIVE x (n) AS (VALUES (1)) SELECT n FROM x",
            "EXPLAIN SELECT * FROM owners",
            "SHOW TABLES",
            "DESCRIBE owners",
            "DESC owners",
            "PRAGMA table_info(owners)",
            "VALUES (1), (2)",
            "-- DELETE FROM owners\nSELECT 1",
            "/* DELETE FROM owners */ SELECT 1",
            "'DELETE FROM owners'",
            "",
            "   ",
            "-- nothing here",
            "/* nothing here */",
        ] {
            assert_eq!(is_mutating_statement(sql), None, "{sql}");
        }
    }
}
