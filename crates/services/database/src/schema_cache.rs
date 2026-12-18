//! The schema of a source kept in the state folder, so the tree shows its tables on the
//! next launch while a fresh reading goes in the background.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::schema::Table;
use crate::sources::{DriverKind, Source, SourceId, state_folder};

/// The folder of the cached schemas inside the state folder of the database window.
const FOLDER: &str = "schema-cache";

/// The last schema a source read, kept on disk. A cache whose address or product no longer
/// matches the source is ignored, so an edited connection never shows the tables of the old
/// one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSchemaCache {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub kind: DriverKind,
    #[serde(default)]
    pub tables: Vec<Table>,
    /// The databases of the server, from `SchemaDone`.
    #[serde(default)]
    pub databases: Vec<String>,
    #[serde(default)]
    pub current_schema: Option<String>,
    /// The schemas of the other databases of the server, read through their helpers.
    #[serde(default)]
    pub database_tables: BTreeMap<String, Vec<Table>>,
}

/// The file of the cached schema of a source.
pub fn schema_cache_path(state_dir: &Path, source: &SourceId) -> PathBuf {
    state_folder(state_dir)
        .join(FOLDER)
        .join(format!("{}.json", safe_name(source.as_str())))
}

/// Reads the cached schema of a source. A missing or broken file, or a cache of another
/// address or product, gives `None`.
pub fn load_schema_cache(state_dir: &Path, source: &Source) -> Option<SourceSchemaCache> {
    let text = fs::read_to_string(schema_cache_path(state_dir, &source.id)).ok()?;
    let cache: SourceSchemaCache = serde_json::from_str(&text).ok()?;
    (cache.url == source.url && cache.kind == source.kind).then_some(cache)
}

/// Reads the cached schema of every source that has one, in the order of `sources`.
pub fn load_schema_caches(
    state_dir: &Path,
    sources: &[Source],
) -> Vec<(SourceId, SourceSchemaCache)> {
    sources
        .iter()
        .filter_map(|source| {
            load_schema_cache(state_dir, source).map(|cache| (source.id.clone(), cache))
        })
        .collect()
}

/// Writes the cached schema through a temporary file of its own, so that a crash in the
/// middle of a write leaves the previous cache whole.
pub fn save_schema_cache(
    state_dir: &Path,
    source: &Source,
    cache: &SourceSchemaCache,
) -> io::Result<()> {
    let file = schema_cache_path(state_dir, &source.id);
    if let Some(directory) = file.parent() {
        fs::create_dir_all(directory)?;
    }
    let text = serde_json::to_string_pretty(cache)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let temporary = unique_temporary(&file);
    fs::write(&temporary, text)?;
    match fs::rename(&temporary, &file) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

/// Drops the cached schema of a source; a missing file is fine.
pub fn forget_schema_cache(state_dir: &Path, source: &SourceId) {
    let _ = fs::remove_file(schema_cache_path(state_dir, source));
}

/// A temporary file beside `file` that two concurrent saves of one source do not share.
fn unique_temporary(file: &Path) -> PathBuf {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let name = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("schema");
    file.with_file_name(format!(".{name}.{}.{serial}.tmp", std::process::id()))
}

/// A name of a file that keeps the identity of a source and cannot leave the state folder:
/// only letters, digits, `-` and `_` stay.
fn safe_name(id: &str) -> String {
    let name: String = id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() || name == "." || name == ".." {
        "source".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Column, ColumnKind, ForeignKey, Index, TableKind};

    fn source(id: &str, url: &str) -> Source {
        Source {
            id: SourceId::new(id),
            name: "PetClinic".into(),
            kind: DriverKind::PostgreSql,
            url: url.into(),
            user: "sa".into(),
            module: None,
            driver_jar: None,
        }
    }

    fn table(name: &str, kind: TableKind) -> Table {
        Table {
            schema: "PUBLIC".into(),
            name: name.into(),
            kind,
            columns: vec![
                Column {
                    name: "ID".into(),
                    type_name: "INTEGER".into(),
                    kind: ColumnKind::Integer,
                    nullable: false,
                    primary_key: true,
                },
                Column {
                    name: "NAME".into(),
                    type_name: "VARCHAR(40)".into(),
                    kind: ColumnKind::Text,
                    nullable: true,
                    primary_key: false,
                },
            ],
            indexes: vec![Index {
                name: "IDX_NAME".into(),
                unique: true,
                columns: vec!["NAME".into()],
            }],
            foreign_keys: vec![ForeignKey {
                name: "FK_OWNER".into(),
                columns: vec!["ID".into()],
                referenced_table: "OWNERS".into(),
                referenced_columns: vec!["ID".into()],
            }],
            partial: true,
        }
    }

    fn cache(source: &Source) -> SourceSchemaCache {
        SourceSchemaCache {
            url: source.url.clone(),
            kind: source.kind,
            tables: vec![
                table("OWNERS", TableKind::Table),
                table("VETS", TableKind::View),
            ],
            databases: vec!["app".into(), "analytics".into()],
            current_schema: Some("PUBLIC".into()),
            database_tables: BTreeMap::from([(
                "analytics".into(),
                vec![table("EVENTS", TableKind::Table)],
            )]),
        }
    }

    #[test]
    fn a_saved_cache_is_read_back_with_every_field() {
        let directory = test_support::TempDir::new("database-schema-cache");
        let source = source("owners", "jdbc:postgresql://localhost:5432/owners");
        let cache = cache(&source);

        save_schema_cache(directory.path(), &source, &cache).unwrap();
        let read = load_schema_cache(directory.path(), &source).expect("the cache is read");

        assert_eq!(read, cache);
        assert_eq!(read.tables[0].columns.len(), 2);
        assert_eq!(read.tables[0].indexes[0].columns, vec!["NAME"]);
        assert_eq!(read.tables[0].foreign_keys[0].referenced_table, "OWNERS");
        assert!(read.tables[0].partial);
        assert_eq!(read.tables[1].kind, TableKind::View);
        assert_eq!(read.database_tables["analytics"][0].name, "EVENTS");
    }

    #[test]
    fn a_changed_address_or_product_does_not_use_the_old_cache() {
        let directory = test_support::TempDir::new("database-schema-cache-mismatch");
        let original = source("owners", "jdbc:postgresql://localhost:5432/owners");
        save_schema_cache(directory.path(), &original, &cache(&original)).unwrap();

        let moved = source("owners", "jdbc:postgresql://localhost:5432/other");
        assert_eq!(load_schema_cache(directory.path(), &moved), None);

        let mut other_kind = source("owners", "jdbc:postgresql://localhost:5432/owners");
        other_kind.kind = DriverKind::MySql;
        assert_eq!(load_schema_cache(directory.path(), &other_kind), None);
    }

    #[test]
    fn a_broken_or_missing_file_gives_no_cache() {
        let directory = test_support::TempDir::new("database-schema-cache-broken");
        let source = source("owners", "jdbc:postgresql://localhost:5432/owners");
        assert_eq!(load_schema_cache(directory.path(), &source), None);

        let file = schema_cache_path(directory.path(), &source.id);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{not json").unwrap();
        assert_eq!(load_schema_cache(directory.path(), &source), None);
    }

    #[test]
    fn a_partial_file_reads_with_the_missing_fields_empty() {
        let directory = test_support::TempDir::new("database-schema-cache-partial");
        let source = source("owners", "jdbc:postgresql://localhost:5432/owners");
        let file = schema_cache_path(directory.path(), &source.id);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            r#"{"url":"jdbc:postgresql://localhost:5432/owners","kind":"PostgreSql"}"#,
        )
        .unwrap();

        let read = load_schema_cache(directory.path(), &source).expect("the cache is read");
        assert!(read.tables.is_empty());
        assert!(read.databases.is_empty());
        assert_eq!(read.current_schema, None);
        assert!(read.database_tables.is_empty());
    }

    #[test]
    fn forgetting_a_cache_removes_its_file() {
        let directory = test_support::TempDir::new("database-schema-cache-forget");
        let source = source("owners", "jdbc:postgresql://localhost:5432/owners");
        save_schema_cache(directory.path(), &source, &cache(&source)).unwrap();
        let file = schema_cache_path(directory.path(), &source.id);
        assert!(file.is_file());

        forget_schema_cache(directory.path(), &source.id);
        assert!(!file.exists());
        assert_eq!(load_schema_cache(directory.path(), &source), None);
        // Forgetting a cache that is not there is fine.
        forget_schema_cache(directory.path(), &source.id);
    }

    #[test]
    fn the_source_id_is_sanitized_for_the_file_name() {
        let directory = test_support::TempDir::new("database-schema-cache-name");
        let source = source("a/b:c", "jdbc:postgresql://localhost:5432/owners");
        let file = schema_cache_path(directory.path(), &source.id);
        assert_eq!(file.file_name().unwrap().to_str().unwrap(), "a_b_c.json");
        assert_eq!(
            file.parent(),
            Some(
                directory
                    .path()
                    .join("database")
                    .join("schema-cache")
                    .as_path()
            )
        );
    }

    #[test]
    fn caches_are_loaded_in_the_order_of_the_sources_without_the_mismatched_ones() {
        let directory = test_support::TempDir::new("database-schema-cache-all");
        let first = source("first", "jdbc:postgresql://localhost:5432/first");
        let missing = source("missing", "jdbc:postgresql://localhost:5432/missing");
        let third = source("third", "jdbc:postgresql://localhost:5432/third");
        save_schema_cache(directory.path(), &first, &cache(&first)).unwrap();
        save_schema_cache(directory.path(), &third, &cache(&third)).unwrap();

        let loaded = load_schema_caches(directory.path(), &[first.clone(), missing, third.clone()]);
        let ids: Vec<SourceId> = loaded.iter().map(|(id, _)| id.clone()).collect();
        assert_eq!(ids, vec![first.id.clone(), third.id.clone()]);
        assert_eq!(loaded[1].1, cache(&third));
    }
}
