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

use crate::sources::{DriverKind, Source, SourceId, next_named_console_path, state_folder};

/// The prefix of the configuration folders of DataGrip.
const ROOT_PREFIX: &str = "DataGrip";
/// The file of the hashes of the consoles that were imported.
const IMPORT_FILE: &str = "datagrip-import.json";
/// The file of the DataGrip source ids that were matched to the sources of the project.
const SOURCES_FILE: &str = "datagrip-sources.json";
/// The prefix of the console files that the import writes.
const CONSOLE_STEM_PREFIX: &str = "datagrip-";

/// One data source of DataGrip: what the project needs to offer it for import. Passwords
/// and other secrets are never read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataGripSource {
    /// The `uuid`, or the `id`, of the `<data-source>` element.
    pub id: String,
    /// The name of the source in DataGrip.
    pub name: String,
    /// The product of the source.
    pub kind: DriverKind,
    /// The JDBC URL of the source.
    pub url: String,
    /// The user name of the source, when one is set.
    pub user: String,
}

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

fn sources_file(state_dir: &Path) -> PathBuf {
    state_folder(state_dir).join(SOURCES_FILE)
}

fn load_map(file: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_map(file: &Path, store: &BTreeMap<String, String>) -> io::Result<()> {
    if let Some(directory) = file.parent() {
        fs::create_dir_all(directory)?;
    }
    let text = serde_json::to_string_pretty(store)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let temporary = file.with_extension("tmp");
    fs::write(&temporary, text)?;
    match fs::rename(&temporary, file) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

fn load_store(state_dir: &Path) -> BTreeMap<String, String> {
    load_map(&import_file(state_dir))
}

fn save_store(state_dir: &Path, store: &BTreeMap<String, String>) -> io::Result<()> {
    save_map(&import_file(state_dir), store)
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
    for parsed in parse_data_source_elements(xml) {
        let Some(name) = parsed.name else {
            continue;
        };
        if let Some(uuid) = parsed.uuid {
            sources.insert(uuid, name.clone());
        }
        if let Some(id) = parsed.id {
            sources.insert(id, name);
        }
    }
    sources
}

/// One `<data-source>` element as the options file of DataGrip writes it.
#[derive(Default)]
struct ParsedDataSource {
    uuid: Option<String>,
    id: Option<String>,
    name: Option<String>,
    url: Option<String>,
    user: Option<String>,
    driver_ref: Option<String>,
}

/// Every `<data-source>` element of an options file, including the self-closing ones.
fn parse_data_source_elements(xml: &str) -> Vec<ParsedDataSource> {
    let mut sources = Vec::new();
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
        let tag = &xml[start..end];
        let mut parsed = ParsedDataSource::default();
        for (key, value) in parse_attributes(tag) {
            match key.as_str() {
                "name" => parsed.name = Some(value),
                "uuid" => parsed.uuid = Some(value),
                "id" => parsed.id = Some(value),
                "jdbc-url" => parsed.url = Some(value),
                "user-name" => parsed.user = Some(value),
                "driver-ref" => parsed.driver_ref = Some(value),
                _ => {}
            }
        }
        if tag.trim_end().ends_with('/') {
            sources.push(parsed);
            index = end + 1;
            continue;
        }
        let body_start = end + 1;
        let Some(close_offset) = xml[body_start..].find("</data-source") else {
            sources.push(parsed);
            break;
        };
        let close = body_start + close_offset;
        let body = &xml[body_start..close];
        if let Some(url) = child_text(body, "jdbc-url")
            && parsed
                .url
                .as_deref()
                .is_none_or(|known| known.trim().is_empty())
        {
            parsed.url = Some(url);
        }
        if let Some(user) = child_text(body, "user-name")
            && parsed
                .user
                .as_deref()
                .is_none_or(|known| known.trim().is_empty())
        {
            parsed.user = Some(user);
        }
        if let Some(driver_ref) = child_text(body, "driver-ref")
            && parsed
                .driver_ref
                .as_deref()
                .is_none_or(|known| known.trim().is_empty())
        {
            parsed.driver_ref = Some(driver_ref);
        }
        sources.push(parsed);
        index = close + "</data-source".len();
    }
    sources
}

/// The text of a child element, with CDATA unwrapped and XML entities decoded.
fn child_text(parent: &str, name: &str) -> Option<String> {
    let bytes = parent.as_bytes();
    let open = format!("<{name}");
    let close = format!("</{name}");
    let mut index = 0;
    while let Some(offset) = parent[index..].find(&open) {
        let after = index + offset + open.len();
        let Some(&next) = bytes.get(after) else {
            break;
        };
        if !(next.is_ascii_whitespace() || next == b'>' || next == b'/') {
            index = after;
            continue;
        }
        let tag_end = find_tag_end(parent, after)?;
        if parent[after..tag_end].trim_end().ends_with('/') {
            index = tag_end + 1;
            continue;
        }
        let content_start = tag_end + 1;
        let close_offset = parent[content_start..].find(&close)?;
        let content_end = content_start + close_offset;
        let text = element_text(&parent[content_start..content_end]);
        if !text.is_empty() {
            return Some(text);
        }
        index = content_end + close.len();
    }
    None
}

fn element_text(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(inner) = raw
        .strip_prefix("<![CDATA[")
        .and_then(|rest| rest.strip_suffix("]]>"))
    {
        return inner.trim().to_owned();
    }
    decode_entities(raw).trim().to_owned()
}

fn parse_data_source_url(parsed: &ParsedDataSource) -> String {
    parsed
        .url
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

fn driver_kind(driver_ref: &str, url: &str) -> Option<DriverKind> {
    kind_from_driver_ref(driver_ref).or_else(|| kind_from_jdbc_url(url))
}

fn kind_from_driver_ref(driver_ref: &str) -> Option<DriverKind> {
    let compact: String = driver_ref
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect();
    if compact.is_empty() {
        return None;
    }
    if compact.contains("postgres") {
        Some(DriverKind::PostgreSql)
    } else if compact.contains("mariadb") {
        Some(DriverKind::MariaDb)
    } else if compact.contains("mysql") {
        Some(DriverKind::MySql)
    } else if compact.contains("sqlite") {
        Some(DriverKind::Sqlite)
    } else if compact.contains("oracle") {
        Some(DriverKind::Oracle)
    } else if compact.contains("sqlserver")
        || compact.contains("mssql")
        || compact.contains("jtds")
        || compact.contains("microsoft")
    {
        Some(DriverKind::SqlServer)
    } else if compact == "h2" || compact == "h2database" {
        Some(DriverKind::H2)
    } else {
        None
    }
}

fn kind_from_jdbc_url(url: &str) -> Option<DriverKind> {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("jdbc:postgresql:") {
        Some(DriverKind::PostgreSql)
    } else if lower.starts_with("jdbc:mariadb:") {
        Some(DriverKind::MariaDb)
    } else if lower.starts_with("jdbc:mysql:") {
        Some(DriverKind::MySql)
    } else if lower.starts_with("jdbc:sqlite:") {
        Some(DriverKind::Sqlite)
    } else if lower.starts_with("jdbc:h2:") {
        Some(DriverKind::H2)
    } else if lower.starts_with("jdbc:oracle:") {
        Some(DriverKind::Oracle)
    } else if lower.starts_with("jdbc:sqlserver:") || lower.starts_with("jdbc:jtds:sqlserver") {
        Some(DriverKind::SqlServer)
    } else {
        None
    }
}

/// Every supported data source with a name and an address under the roots, without
/// repeated ids, sorted by name and then id.
pub fn discover_sources(roots: &[PathBuf]) -> Vec<DataGripSource> {
    let mut sources = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        let Ok(xml) = fs::read_to_string(root.join("options").join("dataSources.xml")) else {
            continue;
        };
        for parsed in parse_data_source_elements(&xml) {
            let id = parsed
                .uuid
                .clone()
                .or_else(|| parsed.id.clone())
                .map(|value| value.trim().to_owned())
                .unwrap_or_default();
            let name = parsed
                .name
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            let url = parse_data_source_url(&parsed);
            if id.is_empty() || name.is_empty() || url.is_empty() {
                continue;
            }
            let Some(kind) = driver_kind(parsed.driver_ref.as_deref().unwrap_or_default(), &url)
            else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            sources.push(DataGripSource {
                id,
                name,
                kind,
                url,
                user: parsed
                    .user
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
    }
    sources.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    sources
}

/// The DataGrip source ids that were matched to the sources of the project.
pub fn imported_sources(state_dir: &Path) -> BTreeMap<String, String> {
    load_map(&sources_file(state_dir))
}

/// Remembers that a DataGrip source stands for a source of the project.
pub fn record_imported_source(
    state_dir: &Path,
    datagrip_id: &str,
    source_id: &SourceId,
) -> io::Result<()> {
    record_imported_sources(state_dir, &[(datagrip_id.to_owned(), source_id.clone())])
}

/// Remembers several matches of DataGrip sources to the sources of the project with one
/// atomic write.
pub fn record_imported_sources(
    state_dir: &Path,
    mappings: &[(String, SourceId)],
) -> io::Result<()> {
    if mappings.is_empty() {
        return Ok(());
    }
    let mut store = imported_sources(state_dir);
    for (datagrip_id, source_id) in mappings {
        store.insert(datagrip_id.clone(), source_id.as_str().to_owned());
    }
    save_map(&sources_file(state_dir), &store)
}

/// Records the mappings of the DataGrip sources that match a source of the project by
/// product and address, when no mapping to a live source exists yet. Returns how many
/// mappings were written.
pub fn map_existing_sources(
    roots: &[PathBuf],
    state_dir: &Path,
    existing: &[Source],
) -> io::Result<usize> {
    let discovered = discover_sources(roots);
    let mut imported = imported_sources(state_dir);
    map_existing_in(&discovered, state_dir, existing, &mut imported)
}

fn map_existing_in(
    discovered: &[DataGripSource],
    state_dir: &Path,
    existing: &[Source],
    imported: &mut BTreeMap<String, String>,
) -> io::Result<usize> {
    let mut mappings = Vec::new();
    for source in discovered {
        if let Some(mapped) = imported.get(&source.id)
            && existing
                .iter()
                .any(|known| known.id.as_str() == mapped.as_str())
        {
            continue;
        }
        let Some(known) = existing
            .iter()
            .find(|known| known.kind == source.kind && known.url.trim() == source.url.trim())
        else {
            continue;
        };
        if imported.get(&source.id).map(String::as_str) != Some(known.id.as_str()) {
            mappings.push((source.id.clone(), known.id.clone()));
            imported.insert(source.id.clone(), known.id.as_str().to_owned());
        }
    }
    let mapped = mappings.len();
    if !mappings.is_empty() {
        record_imported_sources(state_dir, &mappings)?;
    }
    Ok(mapped)
}

/// The DataGrip sources that the project does not have yet: ones whose mapping points to a
/// source that still exists and ones with the same product and address as an existing
/// source are left out. A source that matches an existing one by product and address gets
/// its mapping recorded, so its consoles find the source too.
pub fn pending_sources(
    roots: &[PathBuf],
    state_dir: &Path,
    existing: &[Source],
) -> Vec<DataGripSource> {
    let discovered = discover_sources(roots);
    let mut imported = imported_sources(state_dir);
    let _ = map_existing_in(&discovered, state_dir, existing, &mut imported);
    discovered
        .into_iter()
        .filter(|source| {
            !imported.get(&source.id).is_some_and(|mapped| {
                existing
                    .iter()
                    .any(|known| known.id.as_str() == mapped.as_str())
            })
        })
        .collect()
}

/// The first part of a console id: the id of the DataGrip source its folder names.
pub fn source_key_of_console(console_id: &str) -> Option<&str> {
    let key = console_id.split('/').next()?.trim();
    (!key.is_empty()).then_some(key)
}

/// The id of the DataGrip source of a console, when its id begins with one.
pub fn source_id_of_console(console: &DataGripConsole) -> Option<&str> {
    source_key_of_console(&console.id)
}

/// The source of the project a console of DataGrip was matched to, when the mapping
/// exists and the source is still in the project.
pub fn mapped_source_for_console(
    state_dir: &Path,
    console_id: &str,
    existing_ids: &HashSet<String>,
) -> Option<SourceId> {
    let key = source_key_of_console(console_id)?;
    let mapped = imported_sources(state_dir).remove(key)?;
    existing_ids
        .contains(&mapped)
        .then(|| SourceId::new(mapped))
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
        let key = &text[key_start..key_end];
        // Secrets of DataGrip, such as `password`, are skipped without being decoded or kept.
        let keep = matches!(
            key,
            "name" | "uuid" | "id" | "jdbc-url" | "user-name" | "driver-ref"
        );
        let value = if bytes[index] == b'"' || bytes[index] == b'\'' {
            let quote = bytes[index];
            index += 1;
            let value_start = index;
            while index < bytes.len() && bytes[index] != quote {
                index += 1;
            }
            let value = if keep {
                decode_entities(&text[value_start..index])
            } else {
                String::new()
            };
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
            if keep {
                decode_entities(&text[value_start..index])
            } else {
                String::new()
            }
        };
        if keep {
            attributes.push((key.to_owned(), value));
        }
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

    const THIRD_UUID: &str = "33333333-3333-3333-3333-333333333333";
    const FOURTH_UUID: &str = "44444444-4444-4444-4444-444444444444";

    fn source(id: &str, name: &str, kind: DriverKind, url: &str) -> Source {
        Source {
            id: SourceId::new(id),
            name: name.to_owned(),
            kind,
            url: url.to_owned(),
            user: String::new(),
            module: None,
            driver_jar: None,
        }
    }

    #[test]
    fn parses_jdbc_url_user_and_driver_ref_from_the_sources_xml() {
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <application>\n\
             <component name=\"DataSourceManagerImpl\">\n\
             <data-source source=\"LOCAL\" name=\"Orders &amp; Co\" uuid=\"{UUID}\">\n\
               <driver-ref>postgresql</driver-ref>\n\
               <jdbc-url>jdbc:postgresql://localhost:5432/orders?ssl=true&amp;mode=require</jdbc-url>\n\
               <user-name>postgres</user-name>\n\
               <password>never-read</password>\n\
             </data-source>\n\
             <data-source name=\"Local DB\" id=\"{SECOND_UUID}\">\n\
               <driver-ref>sqlite</driver-ref>\n\
               <jdbc-url><![CDATA[jdbc:sqlite:C:/data/app.db]]></jdbc-url>\n\
             </data-source>\n\
             <data-source name=\"Empty\" uuid=\"{THIRD_UUID}\" />\n\
             <data-source name=\"Broken\n"
        );
        let parsed = parse_data_source_elements(&xml);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].uuid.as_deref(), Some(UUID));
        assert_eq!(parsed[0].name.as_deref(), Some("Orders & Co"));
        assert_eq!(
            parsed[0].url.as_deref(),
            Some("jdbc:postgresql://localhost:5432/orders?ssl=true&mode=require")
        );
        assert_eq!(parsed[0].user.as_deref(), Some("postgres"));
        assert_eq!(parsed[0].driver_ref.as_deref(), Some("postgresql"));
        assert_eq!(parsed[1].id.as_deref(), Some(SECOND_UUID));
        assert_eq!(parsed[1].url.as_deref(), Some("jdbc:sqlite:C:/data/app.db"));
        assert_eq!(parsed[2].url, None);

        let directory = TempDir::new("database-datagrip-parse-sources");
        write(
            &directory.path().join("options").join("dataSources.xml"),
            &xml,
        );
        let roots = vec![directory.path().to_path_buf()];
        let sources = discover_sources(&roots);
        assert_eq!(
            sources,
            vec![
                DataGripSource {
                    id: SECOND_UUID.to_owned(),
                    name: "Local DB".to_owned(),
                    kind: DriverKind::Sqlite,
                    url: "jdbc:sqlite:C:/data/app.db".to_owned(),
                    user: String::new(),
                },
                DataGripSource {
                    id: UUID.to_owned(),
                    name: "Orders & Co".to_owned(),
                    kind: DriverKind::PostgreSql,
                    url: "jdbc:postgresql://localhost:5432/orders?ssl=true&mode=require".to_owned(),
                    user: "postgres".to_owned(),
                },
            ]
        );

        assert_eq!(
            parse_data_sources(&xml).get(UUID).map(String::as_str),
            Some("Orders & Co")
        );
        assert_eq!(
            parse_data_sources(&xml)
                .get(SECOND_UUID)
                .map(String::as_str),
            Some("Local DB")
        );
    }

    #[test]
    fn discover_sources_sorts_dedups_and_skips_unsupported_sources() {
        let first = TempDir::new("database-datagrip-discover-first");
        let second = TempDir::new("database-datagrip-discover-second");
        write(
            &first.path().join("options").join("dataSources.xml"),
            &format!(
                "<application>\n\
                 <data-source name=\"Zeta\" uuid=\"{UUID}\">\n\
                   <driver-ref>unknown-driver</driver-ref>\n\
                   <jdbc-url>jdbc:oracle:thin:@host:1521:xe</jdbc-url>\n\
                   <user-name>system</user-name>\n\
                 </data-source>\n\
                 <data-source name=\"Alpha\" uuid=\"{THIRD_UUID}\">\n\
                   <driver-ref>mysql</driver-ref>\n\
                   <jdbc-url>jdbc:mysql://localhost:3306/shop</jdbc-url>\n\
                 </data-source>\n\
                 <data-source name=\"No Url\" uuid=\"{FOURTH_UUID}\">\n\
                   <driver-ref>postgresql</driver-ref>\n\
                 </data-source>\n\
                 <data-source name=\"Unknown\" uuid=\"55555555-5555-5555-5555-555555555555\">\n\
                   <driver-ref>redshift</driver-ref>\n\
                   <jdbc-url>jdbc:redshift://host/db</jdbc-url>\n\
                 </data-source>\n\
                 </application>\n"
            ),
        );
        write(
            &second.path().join("options").join("dataSources.xml"),
            &format!(
                "<application>\n\
                 <data-source name=\"Alpha Duplicate\" id=\"{THIRD_UUID}\">\n\
                   <driver-ref>mysql</driver-ref>\n\
                   <jdbc-url>jdbc:mysql://other:3306/shop</jdbc-url>\n\
                 </data-source>\n\
                 <data-source name=\"Jdbc Only\" uuid=\"{SECOND_UUID}\">\n\
                   <jdbc-url>jdbc:sqlserver://localhost:1433;databaseName=app</jdbc-url>\n\
                 </data-source>\n\
                 </application>\n"
            ),
        );
        let roots = vec![first.path().to_path_buf(), second.path().to_path_buf()];
        let sources = discover_sources(&roots);
        assert_eq!(
            sources
                .iter()
                .map(|source| (source.id.as_str(), source.name.as_str(), source.kind))
                .collect::<Vec<_>>(),
            vec![
                (THIRD_UUID, "Alpha", DriverKind::MySql),
                (SECOND_UUID, "Jdbc Only", DriverKind::SqlServer),
                (UUID, "Zeta", DriverKind::Oracle),
            ]
        );
        assert_eq!(sources[2].user, "system");
        assert_eq!(
            driver_kind("mariadb", "jdbc:mysql://localhost/db"),
            Some(DriverKind::MariaDb)
        );
        assert_eq!(
            driver_kind("jtds", "jdbc:jtds:sqlserver://localhost/db"),
            Some(DriverKind::SqlServer)
        );
        assert_eq!(driver_kind("h2", "jdbc:h2:mem:test"), Some(DriverKind::H2));
    }

    #[test]
    fn pending_sources_skips_mapped_and_duplicate_sources() {
        let directory = TempDir::new("database-datagrip-pending-sources");
        let state = TempDir::new("database-datagrip-pending-state");
        write(
            &directory.path().join("options").join("dataSources.xml"),
            &format!(
                "<application>\n\
                 <data-source name=\"Mapped\" uuid=\"{UUID}\">\n\
                   <driver-ref>postgresql</driver-ref>\n\
                   <jdbc-url>jdbc:postgresql://localhost:5432/mapped</jdbc-url>\n\
                 </data-source>\n\
                 <data-source name=\"Same Address\" uuid=\"{SECOND_UUID}\">\n\
                   <driver-ref>postgresql</driver-ref>\n\
                   <jdbc-url>jdbc:postgresql://localhost:5432/existing</jdbc-url>\n\
                 </data-source>\n\
                 <data-source name=\"New\" uuid=\"{THIRD_UUID}\">\n\
                   <driver-ref>sqlite</driver-ref>\n\
                   <jdbc-url>jdbc:sqlite:C:/data/new.db</jdbc-url>\n\
                 </data-source>\n\
                 </application>\n"
            ),
        );
        let existing = vec![
            source(
                "mapped-source",
                "Mapped",
                DriverKind::PostgreSql,
                "jdbc:postgresql://localhost:5432/mapped",
            ),
            source(
                "existing",
                "Existing",
                DriverKind::PostgreSql,
                "jdbc:postgresql://localhost:5432/existing",
            ),
        ];
        record_imported_source(state.path(), UUID, &SourceId::new("mapped-source")).unwrap();
        let roots = vec![directory.path().to_path_buf()];
        let pending = pending_sources(&roots, state.path(), &existing);
        assert_eq!(
            pending
                .iter()
                .map(|source| source.id.as_str())
                .collect::<Vec<_>>(),
            vec![THIRD_UUID]
        );
        let imported = imported_sources(state.path());
        assert_eq!(
            imported.get(UUID).map(String::as_str),
            Some("mapped-source")
        );
        assert_eq!(
            imported.get(SECOND_UUID).map(String::as_str),
            Some("existing"),
            "a source that matches an existing one records its mapping"
        );
        assert!(!imported.contains_key(THIRD_UUID));
        assert!(pending_sources(&roots, state.path(), &[]).len() == 3);
    }

    #[test]
    fn map_existing_sources_records_matches_and_leaves_other_urls_pending() {
        let directory = TempDir::new("database-datagrip-map-existing");
        let state = TempDir::new("database-datagrip-map-existing-state");
        write(
            &directory.path().join("options").join("dataSources.xml"),
            &format!(
                "<application>\n\
                 <data-source name=\"Existing\" uuid=\"{UUID}\">\n\
                   <driver-ref>postgresql</driver-ref>\n\
                   <jdbc-url>jdbc:postgresql://localhost:5432/existing</jdbc-url>\n\
                 </data-source>\n\
                 <data-source name=\"Other\" uuid=\"{SECOND_UUID}\">\n\
                   <driver-ref>postgresql</driver-ref>\n\
                   <jdbc-url>jdbc:postgresql://localhost:5432/other</jdbc-url>\n\
                 </data-source>\n\
                 </application>\n"
            ),
        );
        let existing = vec![source(
            "existing",
            "Existing",
            DriverKind::PostgreSql,
            "jdbc:postgresql://localhost:5432/existing",
        )];
        let roots = vec![directory.path().to_path_buf()];
        assert_eq!(
            map_existing_sources(&roots, state.path(), &existing).unwrap(),
            1
        );
        assert_eq!(
            map_existing_sources(&roots, state.path(), &existing).unwrap(),
            0
        );
        let imported = imported_sources(state.path());
        assert_eq!(imported.get(UUID).map(String::as_str), Some("existing"));
        assert!(!imported.contains_key(SECOND_UUID));
        let pending = pending_sources(&roots, state.path(), &existing);
        assert_eq!(
            pending
                .iter()
                .map(|source| source.id.as_str())
                .collect::<Vec<_>>(),
            vec![SECOND_UUID]
        );
        let existing_ids: HashSet<String> = ["existing".to_owned()].into_iter().collect();
        assert_eq!(
            mapped_source_for_console(state.path(), &format!("{UUID}/console.sql"), &existing_ids),
            Some(SourceId::new("existing"))
        );
    }

    #[test]
    fn imported_sources_store_round_trips_and_maps_consoles() {
        let state = TempDir::new("database-datagrip-sources-store");
        assert!(imported_sources(state.path()).is_empty());
        record_imported_sources(
            state.path(),
            &[
                (UUID.to_owned(), SourceId::new("local-orders")),
                (SECOND_UUID.to_owned(), SourceId::new("local-local")),
            ],
        )
        .unwrap();
        assert_eq!(
            imported_sources(state.path()),
            BTreeMap::from([
                (UUID.to_owned(), "local-orders".to_owned()),
                (SECOND_UUID.to_owned(), "local-local".to_owned()),
            ])
        );
        record_imported_source(state.path(), UUID, &SourceId::new("local-updated")).unwrap();
        assert_eq!(
            imported_sources(state.path()).get(UUID).map(String::as_str),
            Some("local-updated")
        );

        let console = DataGripConsole {
            id: format!("{SECOND_UUID}/console.sql"),
            name: "console".to_owned(),
            sql: "SELECT 1;\n".to_owned(),
            source_name: Some("Different Name".to_owned()),
        };
        assert_eq!(source_id_of_console(&console), Some(SECOND_UUID));
        assert_eq!(source_key_of_console("plain.sql"), Some("plain.sql"));
        assert_eq!(source_key_of_console("/console.sql"), None);
        let existing: HashSet<String> = ["local-local".to_owned()].into_iter().collect();
        assert_eq!(
            mapped_source_for_console(state.path(), &console.id, &existing),
            Some(SourceId::new("local-local"))
        );
        let gone: HashSet<String> = ["local-orders".to_owned()].into_iter().collect();
        assert_eq!(
            mapped_source_for_console(state.path(), &console.id, &gone),
            None
        );
        assert_eq!(
            mapped_source_for_console(state.path(), "unknown/console.sql", &existing),
            None
        );
    }
}
