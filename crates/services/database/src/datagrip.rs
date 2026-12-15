//! Importing the SQL consoles of DataGrip.
//!
//! DataGrip keeps its consoles under `<config>/consoles/db/<uuid>/<file>.sql` and the names
//! of its sources in `<config>/options/dataSources.xml`. Only the SQL text and the name of
//! the source are read: the connection settings are never looked at or kept. The import
//! remembers the hash of every console it wrote, so a console of DataGrip that did not
//! change is not imported twice, while an edited one is imported again.

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::sources::{SourceId, next_named_console_path, state_folder};

/// The prefix of the configuration folders of DataGrip.
const ROOT_PREFIX: &str = "DataGrip";
/// The file of the hashes of the consoles that were imported.
const IMPORT_FILE: &str = "datagrip-import.json";
/// The prefix of the console files that the import writes.
const CONSOLE_STEM_PREFIX: &str = "datagrip-";

/// One console of DataGrip: its SQL text and the source it belonged to, when one matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataGripConsole {
    /// The stable id of the console: its path under `consoles/db`, with `/` separators.
    pub id: String,
    /// The name of the console: the stem of its file, with `console_1` shown as `console 1`.
    pub name: String,
    /// The SQL text of the file.
    pub sql: String,
    /// The name of the source whose id matches the folder of the console.
    pub source_name: Option<String>,
}

/// The configuration folders of DataGrip that exist on this machine, sorted.
pub fn default_roots() -> Vec<PathBuf> {
    let mut parents = Vec::new();
    #[cfg(windows)]
    {
        for variable in ["APPDATA", "LOCALAPPDATA"] {
            if let Some(base) = env::var_os(variable) {
                parents.push(PathBuf::from(base).join("JetBrains"));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env::var_os("HOME") {
            parents.push(
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("JetBrains"),
            );
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let config = env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("HOME")
                    .filter(|value| !value.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            });
        if let Some(config) = config {
            parents.push(config.join("JetBrains"));
        }
    }
    roots_with_prefix(&parents)
}

/// The existing DataGrip folders under the parents of the configuration of a platform.
fn roots_with_prefix(parents: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for parent in parents {
        let Ok(entries) = fs::read_dir(parent) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with(ROOT_PREFIX) {
                roots.push(entry.path());
            }
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

/// Every non-empty console under the roots, in a stable order, without repeats by id.
pub fn discover_consoles(roots: &[PathBuf]) -> Vec<DataGripConsole> {
    let mut consoles = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        let database = root.join("consoles").join("db");
        if !database.is_dir() {
            continue;
        }
        let sources = data_sources(root);
        let mut files = Vec::new();
        collect_sql(&database, Path::new(""), &mut files);
        for (relative, stem, sql) in files {
            let id = path_id(&relative);
            if !seen.insert(id.clone()) {
                continue;
            }
            let folder = relative
                .components()
                .next()
                .and_then(|component| component.as_os_str().to_str())
                .unwrap_or_default();
            consoles.push(DataGripConsole {
                id,
                name: console_name(&stem),
                sql,
                source_name: sources.get(folder).cloned(),
            });
        }
    }
    consoles.sort_by(|left, right| {
        left.source_name
            .as_deref()
            .unwrap_or_default()
            .cmp(right.source_name.as_deref().unwrap_or_default())
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.id.cmp(&right.id))
    });
    consoles
}

/// The consoles of the roots that were not imported yet or whose SQL changed since.
pub fn pending_consoles(roots: &[PathBuf], state_dir: &Path) -> Vec<DataGripConsole> {
    let store = load_store(state_dir);
    discover_consoles(roots)
        .into_iter()
        .filter(|console| {
            store.get(&console.id).map(String::as_str) != Some(content_hash(&console.sql).as_str())
        })
        .collect()
}

/// The ids of the consoles that were imported before. A missing or broken store is empty.
pub fn imported_ids(state_dir: &Path) -> HashSet<String> {
    load_store(state_dir).into_keys().collect()
}

/// Writes every console as a new console file of the source and remembers its hash.
pub fn import_consoles(
    state_dir: &Path,
    source: &SourceId,
    consoles: &[DataGripConsole],
) -> io::Result<Vec<PathBuf>> {
    let mut store = load_store(state_dir);
    let mut paths = Vec::with_capacity(consoles.len());
    for console in consoles {
        let stem = console_stem(&console.name);
        let path = next_named_console_path(state_dir, source, &stem);
        if let Some(directory) = path.parent()
            && let Err(error) = fs::create_dir_all(directory)
        {
            let _ = save_store(state_dir, &store);
            return Err(error);
        }
        if let Err(error) = fs::write(&path, console.sql.as_bytes()) {
            let _ = save_store(state_dir, &store);
            return Err(error);
        }
        store.insert(console.id.clone(), content_hash(&console.sql));
        paths.push(path);
    }
    save_store(state_dir, &store)?;
    Ok(paths)
}

/// The stem of the console file of an imported console: a safe name with the `datagrip-`
/// prefix, where `console` becomes `datagrip-console` and `console 1` becomes
/// `datagrip-console-1`. A name with nothing to keep also becomes `datagrip-console`.
fn console_stem(name: &str) -> String {
    let mut tail = String::new();
    for character in name.chars() {
        if character.is_alphanumeric() || character == '_' {
            tail.push(character);
        } else if !tail.is_empty() && !tail.ends_with('-') {
            tail.push('-');
        }
    }
    let tail = tail.trim_end_matches('-');
    if tail.is_empty() {
        format!("{CONSOLE_STEM_PREFIX}console")
    } else {
        format!("{CONSOLE_STEM_PREFIX}{tail}")
    }
}

/// The FNV-1a hash of the SQL text, as 16 lower-case hex digits.
fn content_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn import_file(state_dir: &Path) -> PathBuf {
    state_folder(state_dir).join(IMPORT_FILE)
}

fn load_store(state_dir: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(import_file(state_dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_store(state_dir: &Path, store: &BTreeMap<String, String>) -> io::Result<()> {
    let file = import_file(state_dir);
    if let Some(directory) = file.parent() {
        fs::create_dir_all(directory)?;
    }
    let text = serde_json::to_string_pretty(store)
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

/// Reads the SQL files under `consoles/db` without following links or leaving the folder.
fn collect_sql(directory: &Path, relative: &Path, files: &mut Vec<(PathBuf, String, String)>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let child = relative.join(name);
        if file_type.is_dir() {
            collect_sql(&path, &child, files);
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("sql"))
            && let Ok(sql) = fs::read_to_string(&path)
            && !sql.trim().is_empty()
        {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(name)
                .to_owned();
            files.push((child, stem, sql));
        }
    }
}

fn path_id(relative: &Path) -> String {
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The name of a console from the stem of its file: `console.sql` is `console` and
/// `console_1.sql` is `console 1`; any other file keeps its stem.
fn console_name(stem: &str) -> String {
    if stem.eq_ignore_ascii_case("console") {
        return "console".to_owned();
    }
    if let Some(rest) = stem.strip_prefix("console_")
        && !rest.is_empty()
        && rest.bytes().all(|byte| byte.is_ascii_digit())
    {
        return format!("console {rest}");
    }
    stem.to_owned()
}

/// The source names of a configuration folder: the `uuid` and `id` attributes of its
/// `<data-source>` elements, to the `name` attribute. A missing or broken file is empty.
fn data_sources(root: &Path) -> BTreeMap<String, String> {
    let Ok(xml) = fs::read_to_string(root.join("options").join("dataSources.xml")) else {
        return BTreeMap::new();
    };
    parse_data_sources(&xml)
}

fn parse_data_sources(xml: &str) -> BTreeMap<String, String> {
    let mut sources = BTreeMap::new();
    let bytes = xml.as_bytes();
    let mut index = 0;
    while let Some(offset) = xml[index..].find("<data-source") {
        let start = index + offset + "<data-source".len();
        let Some(&next) = bytes.get(start) else {
            break;
        };
        if !(next.is_ascii_whitespace() || next == b'>' || next == b'/') {
            index = start;
            continue;
        }
        let Some(end) = find_tag_end(xml, start) else {
            break;
        };
        let mut name = None;
        let mut uuid = None;
        let mut id = None;
        for (key, value) in parse_attributes(&xml[start..end]) {
            match key.as_str() {
                "name" => name = Some(value),
                "uuid" => uuid = Some(value),
                "id" => id = Some(value),
                _ => {}
            }
        }
        if let Some(name) = name {
            if let Some(uuid) = uuid {
                sources.insert(uuid, name.clone());
            }
            if let Some(id) = id {
                sources.insert(id, name);
            }
        }
        index = end + 1;
    }
    sources
}

fn find_tag_end(xml: &str, start: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut quote = None;
    let mut index = start;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(active) if byte == active => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(index),
            None => {}
        }
        index += 1;
    }
    None
}

fn parse_attributes(text: &str) -> Vec<(String, String)> {
    let bytes = text.as_bytes();
    let mut attributes = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let key_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && bytes[index] != b'='
            && bytes[index] != b'/'
            && bytes[index] != b'>'
        {
            index += 1;
        }
        let key_end = index;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if key_end == key_start || index >= bytes.len() || bytes[index] != b'=' {
            if index == key_start {
                index += 1;
            }
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let value = if bytes[index] == b'"' || bytes[index] == b'\'' {
            let quote = bytes[index];
            index += 1;
            let value_start = index;
            while index < bytes.len() && bytes[index] != quote {
                index += 1;
            }
            let value = decode_entities(&text[value_start..index]);
            if index < bytes.len() {
                index += 1;
            }
            value
        } else {
            let value_start = index;
            while index < bytes.len() && !bytes[index].is_ascii_whitespace() && bytes[index] != b'>'
            {
                index += 1;
            }
            decode_entities(&text[value_start..index])
        };
        attributes.push((text[key_start..key_end].to_owned(), value));
    }
    attributes
}

fn decode_entities(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use test_support::TempDir;

    use super::*;

    const UUID: &str = "11111111-1111-1111-1111-111111111111";
    const SECOND_UUID: &str = "22222222-2222-2222-2222-222222222222";

    fn write(path: &Path, text: &str) {
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    fn fixture() -> TempDir {
        let directory = TempDir::new("database-datagrip");
        let root = directory.path();
        write(
            &root.join("options").join("dataSources.xml"),
            &format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <application>\n\
                 <component name=\"DataSourceManagerImpl\">\n\
                 <data-source uuid=\"{UUID}\" name=\"Analytics\" password=\"not-read\" />\n\
                 <data-source name=\"Reporting &amp; Co\" id=\"{SECOND_UUID}\"/>\n\
                 </component>\n\
                 </application>\n"
            ),
        );
        write(
            &root
                .join("consoles")
                .join("db")
                .join(UUID)
                .join("console.sql"),
            "SELECT * FROM users;\n",
        );
        write(
            &root
                .join("consoles")
                .join("db")
                .join(UUID)
                .join("console_1.sql"),
            "SELECT count(*) FROM orders;\n",
        );
        write(
            &root
                .join("consoles")
                .join("db")
                .join(UUID)
                .join("console_2.sql"),
            "  \n\t ",
        );
        write(
            &root
                .join("consoles")
                .join("db")
                .join(UUID)
                .join(".history")
                .join("console.sql"),
            "SELECT 1;\n",
        );
        write(
            &root
                .join("consoles")
                .join("db")
                .join(UUID)
                .join(".hidden.sql"),
            "SELECT 2;\n",
        );
        write(&root.join("other").join("console.sql"), "SELECT 3;\n");
        directory
    }

    fn ids(consoles: &[DataGripConsole]) -> Vec<String> {
        consoles.iter().map(|console| console.id.clone()).collect()
    }

    #[test]
    fn discovers_only_non_empty_visible_sql_in_stable_order() {
        let directory = fixture();
        let consoles = discover_consoles(&[directory.path().to_path_buf()]);
        assert_eq!(
            ids(&consoles),
            vec![
                format!("{UUID}/console.sql"),
                format!("{UUID}/console_1.sql"),
            ]
        );
        assert_eq!(consoles[0].name, "console");
        assert_eq!(consoles[1].name, "console 1");
        assert_eq!(consoles[0].sql, "SELECT * FROM users;\n");
        assert_eq!(consoles[1].sql, "SELECT count(*) FROM orders;\n");
        assert_eq!(consoles[0].source_name.as_deref(), Some("Analytics"));
        assert_eq!(consoles[1].source_name.as_deref(), Some("Analytics"));
        assert_eq!(
            consoles,
            discover_consoles(&[directory.path().to_path_buf()])
        );
    }

    #[test]
    fn reads_the_id_attribute_and_survives_a_broken_xml() {
        let directory = TempDir::new("database-datagrip-xml");
        let root = directory.path();
        write(
            &root
                .join("consoles")
                .join("db")
                .join(SECOND_UUID)
                .join("query.sql"),
            "SELECT 1;\n",
        );
        let consoles = discover_consoles(&[root.to_path_buf()]);
        assert_eq!(consoles.len(), 1);
        assert_eq!(consoles[0].source_name, None);

        write(
            &root.join("options").join("dataSources.xml"),
            &format!("<application><data-source name=\"Reporting\" id=\"{SECOND_UUID}\"/>"),
        );
        let consoles = discover_consoles(&[root.to_path_buf()]);
        assert_eq!(consoles[0].source_name.as_deref(), Some("Reporting"));

        write(
            &root.join("options").join("dataSources.xml"),
            "<application><data-source name=\"Broken",
        );
        let consoles = discover_consoles(&[root.to_path_buf()]);
        assert_eq!(consoles[0].source_name, None);
    }

    #[test]
    fn pending_import_and_change_round_trip() {
        let directory = fixture();
        let state = TempDir::new("database-datagrip-state");
        let root = directory.path().to_path_buf();
        let roots = vec![root.clone()];
        let source = SourceId::new("imported");

        let before = pending_consoles(&roots, state.path());
        assert_eq!(before.len(), 2);

        let paths = import_consoles(state.path(), &source, &before).unwrap();
        let folder = state
            .path()
            .join("database")
            .join("console")
            .join("imported");
        assert_eq!(
            paths,
            vec![
                folder.join("datagrip-console.sql"),
                folder.join("datagrip-console-1.sql")
            ]
        );
        assert_eq!(
            fs::read_to_string(&paths[0]).unwrap(),
            "SELECT * FROM users;\n"
        );
        assert_eq!(
            fs::read_to_string(&paths[1]).unwrap(),
            "SELECT count(*) FROM orders;\n"
        );
        assert!(
            state
                .path()
                .join("database")
                .join("datagrip-import.json")
                .is_file(),
            "the store is saved next to the history"
        );
        assert!(pending_consoles(&roots, state.path()).is_empty());

        let changed = root
            .join("consoles")
            .join("db")
            .join(UUID)
            .join("console.sql");
        write(&changed, "SELECT * FROM users WHERE active;\n");
        let pending = pending_consoles(&roots, state.path());
        assert_eq!(ids(&pending), vec![format!("{UUID}/console.sql")]);
        assert_eq!(pending[0].sql, "SELECT * FROM users WHERE active;\n");

        let again = import_consoles(state.path(), &source, &pending).unwrap();
        assert_eq!(again, vec![folder.join("datagrip-console-2.sql")]);
        assert_eq!(
            fs::read_to_string(&again[0]).unwrap(),
            "SELECT * FROM users WHERE active;\n"
        );
        assert!(pending_consoles(&roots, state.path()).is_empty());
        assert_eq!(
            fs::read_to_string(&changed).unwrap(),
            "SELECT * FROM users WHERE active;\n"
        );
    }

    #[test]
    fn imported_consoles_get_readable_names_and_a_repeat_import_never_overwrites() {
        let directory = fixture();
        let state = TempDir::new("database-datagrip-names");
        let root = directory.path().to_path_buf();
        let roots = vec![root];
        let source = SourceId::new("imported");
        let folder = state
            .path()
            .join("database")
            .join("console")
            .join("imported");
        let consoles = discover_consoles(&roots);
        assert_eq!(
            consoles
                .iter()
                .map(|console| console_stem(&console.name))
                .collect::<Vec<_>>(),
            vec![
                "datagrip-console".to_owned(),
                "datagrip-console-1".to_owned()
            ]
        );
        assert_eq!(console_stem(""), "datagrip-console");
        assert_eq!(console_stem("  "), "datagrip-console");
        assert_eq!(console_stem("my/query:1"), "datagrip-my-query-1");

        let paths = import_consoles(state.path(), &source, &[consoles[0].clone()]).unwrap();
        assert_eq!(paths, vec![folder.join("datagrip-console.sql")]);
        let imported = imported_ids(state.path());
        assert_eq!(imported.len(), 1);
        assert!(imported.contains(&consoles[0].id));
        assert!(!imported.contains(&consoles[1].id));
        assert_eq!(
            ids(&pending_consoles(&roots, state.path())),
            vec![consoles[1].id.clone()]
        );

        let again = import_consoles(state.path(), &source, &[consoles[0].clone()]).unwrap();
        assert_eq!(again, vec![folder.join("datagrip-console-2.sql")]);
        assert_eq!(
            fs::read_to_string(&paths[0]).unwrap(),
            "SELECT * FROM users;\n",
            "the earlier console file is kept"
        );
        assert_eq!(
            fs::read_to_string(&again[0]).unwrap(),
            "SELECT * FROM users;\n"
        );
        assert!(
            pending_consoles(&roots, state.path())
                .iter()
                .all(|console| console.id != consoles[0].id)
        );
        assert!(imported_ids(state.path()).contains(&consoles[0].id));

        let broken = TempDir::new("database-datagrip-broken-store");
        write(
            &broken.path().join("database").join(IMPORT_FILE),
            "{not json",
        );
        assert!(imported_ids(broken.path()).is_empty());
        let missing = TempDir::new("database-datagrip-missing-store");
        assert!(imported_ids(missing.path()).is_empty());
    }

    #[test]
    fn import_reports_a_bad_state_path_without_panicking() {
        let directory = TempDir::new("database-datagrip-bad");
        let blocked = directory.path().join("blocked");
        fs::write(&blocked, "not a directory").unwrap();
        let console = DataGripConsole {
            id: format!("{UUID}/console.sql"),
            name: "console".to_owned(),
            sql: "SELECT 1;\n".to_owned(),
            source_name: None,
        };
        let _error = import_consoles(&blocked, &SourceId::new(""), &[console]).unwrap_err();
    }

    #[test]
    fn default_roots_does_not_fail() {
        let _ = default_roots();
    }

    #[test]
    fn roots_with_prefix_keeps_only_existing_datagrip_folders_sorted() {
        let directory = TempDir::new("database-datagrip-roots");
        let parent = directory.path().join("JetBrains");
        fs::create_dir_all(parent.join("DataGrip2024.3")).unwrap();
        fs::create_dir_all(parent.join("DataGrip2025.1")).unwrap();
        fs::create_dir_all(parent.join("IntelliJIdea2025.1")).unwrap();
        fs::write(parent.join("DataGrip2026.1"), "not a folder").unwrap();
        let roots = roots_with_prefix(&[parent.clone(), parent, directory.path().join("missing")]);
        assert_eq!(
            roots,
            vec![
                directory.path().join("JetBrains").join("DataGrip2024.3"),
                directory.path().join("JetBrains").join("DataGrip2025.1"),
            ]
        );
    }
}
