//! The connections of a project and the secrets of their users.
//!
//! A source keeps what a project may share: its kind, its address, its user and the module
//! whose driver it uses. The password is a [`Secret`]: it is never written to a file, never
//! put on a command line and never shown by [`std::fmt::Debug`].

use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base::Cancel;
use serde::{Deserialize, Serialize};

use crate::session::Launch;

/// The folder of the sources and of the console files inside the state folder.
const FOLDER: &str = "database";
const SOURCES_FILE: &str = "sources.json";
const CONSOLE_FOLDER: &str = "console";
const CONSOLE_FILE: &str = "console.sql";
/// The stem the first console file has, and the start of the stem of the next ones.
const CONSOLE_PREFIX: &str = "console";
const CONSOLE_PREFIX_DASH: &str = "console-";

/// The stable name of a source, from the folder of its console.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SourceId(String);

impl SourceId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The database products the dialog offers. The address template of each lives in the
/// language layer, which is the only place that knows how its driver spells one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DriverKind {
    #[default]
    H2,
    PostgreSql,
    MySql,
    MariaDb,
    Sqlite,
    Oracle,
    SqlServer,
}

impl DriverKind {
    /// The name of the product, as the window and the form show it.
    pub fn title(self) -> &'static str {
        match self {
            Self::H2 => "H2",
            Self::PostgreSql => "PostgreSQL",
            Self::MySql => "MySQL",
            Self::MariaDb => "MariaDB",
            Self::Sqlite => "SQLite",
            Self::Oracle => "Oracle",
            Self::SqlServer => "SQL Server",
        }
    }
}

/// One connection, as the project state keeps it. No password is a part of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: SourceId,
    pub name: String,
    pub kind: DriverKind,
    /// The address as the driver wrote it, from the user or from a project file.
    pub url: String,
    pub user: String,
    /// The module whose dependencies hold the driver, when one was found.
    pub module: Option<String>,
    /// A driver file the user picked, when it is not among the dependencies.
    pub driver_jar: Option<PathBuf>,
}

/// A password that a caller may pass to a helper and read nowhere else.
pub use platform::secrets::Secret;

/// A product of the dialog and the address its driver expects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VendorTemplate {
    pub kind: DriverKind,
    pub title: String,
    /// `{host}`, `{port}`, `{database}` and `{file}` are filled by the dialog.
    pub url_template: String,
    pub host: String,
    pub port: Option<u16>,
}

/// A driver the project already has, with the files that carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Driver {
    pub kind: DriverKind,
    pub label: String,
    pub jars: Vec<PathBuf>,
    pub module: Option<String>,
}

/// A driver the language layer can fetch from the repository of its ecosystem, with the
/// license the window shows next to the button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverPackage {
    pub kind: DriverKind,
    /// The coordinate of the artifact in its repository, as the window shows it.
    pub coordinate: String,
    /// The license of the driver, as the window shows it.
    pub license: String,
    /// The repository the file comes from, as the window shows it.
    pub repository: String,
}

/// How far a download has come: the bytes written and the size the server announced.
#[derive(Debug, Default)]
pub struct DownloadProgress {
    written: AtomicU64,
    total: AtomicU64,
}

impl DownloadProgress {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the bytes written so far; `total` is `None` until the server says.
    pub fn set(&self, written: u64, total: Option<u64>) {
        self.written.store(written, Ordering::Relaxed);
        self.total.store(total.unwrap_or(0), Ordering::Relaxed);
    }

    /// The bytes written so far.
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }

    /// The whole size of the file, when the server announced it.
    pub fn total(&self) -> Option<u64> {
        match self.total.load(Ordering::Relaxed) {
            0 => None,
            total => Some(total),
        }
    }
}

/// A source a project file suggests, for the dialog to offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub module: String,
    /// The profile of the file, as `application-<profile>.properties` names it; `None`
    /// for a file that every profile shares.
    pub profile: Option<String>,
    pub url: String,
    pub user: String,
    pub kind: Option<DriverKind>,
    pub driver_jar: Option<PathBuf>,
}

/// What the language layer adds to the window: the address templates of its drivers, the
/// drivers of the project and how to start the helper with them.
pub trait Support: Send + Sync {
    fn vendors(&self) -> Vec<VendorTemplate>;

    fn drivers(&self) -> Vec<Driver>;

    fn suggestions(&self) -> Vec<Suggestion>;

    /// Starts the helper with the given driver files. The launch carries no password.
    fn helper(&self, jars: &[PathBuf]) -> Result<Launch, String>;

    /// The drivers of the language layer that the user may download.
    fn packages(&self) -> Vec<DriverPackage> {
        Vec::new()
    }

    /// The stable versions of the driver of `kind`, the newest first. Reads the network:
    /// the window calls it away from its frame.
    fn versions(&self, _kind: DriverKind) -> Result<Vec<String>, String> {
        Err("No driver can be downloaded for this source.".to_owned())
    }

    /// Downloads the driver of `kind`, or the newest stable version when `version` is
    /// empty, into the data folder of the IDE and returns its jar. Reads the network and
    /// writes a file, so the window calls it away from its frame. A driver downloaded
    /// earlier is returned without a request. `progress` follows the bytes and `cancel`
    /// stops the download.
    fn download(
        &self,
        _kind: DriverKind,
        _version: Option<&str>,
        _progress: &DownloadProgress,
        _cancel: &Cancel,
    ) -> Result<PathBuf, String> {
        Err("No driver can be downloaded for this source.".to_owned())
    }
}

/// The sources of one project, kept in its state folder. Passwords are not a part of it. The
/// width of the tree of the Database window is kept with them, when the user has dragged it.
#[derive(Clone, Debug, Default)]
pub struct SourceStore {
    pub sources: Vec<Source>,
    pub tree_width: Option<f32>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    sources: Vec<Source>,
    #[serde(default)]
    tree_width: Option<f32>,
}

impl SourceStore {
    /// Reads the sources. A missing or broken file is an empty list: the file only keeps
    /// what the dialog entered, and the next save writes it again.
    pub fn load(state_dir: &Path) -> Self {
        let file = sources_file(state_dir);
        fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<Saved>(&text).ok())
            .map(|saved| Self {
                sources: saved.sources,
                tree_width: saved.tree_width,
            })
            .unwrap_or_default()
    }

    /// Writes the sources through a temporary file, so that a crash in the middle of the
    /// write does not lose the connections the user entered earlier.
    pub fn save(&self, state_dir: &Path) -> io::Result<()> {
        let file = sources_file(state_dir);
        if let Some(directory) = file.parent() {
            fs::create_dir_all(directory)?;
        }
        let saved = Saved {
            version: 1,
            sources: self.sources.clone(),
            tree_width: self.tree_width,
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
}

/// The folder of the state of the database window.
pub fn state_folder(state_dir: &Path) -> PathBuf {
    state_dir.join(FOLDER)
}

fn sources_file(state_dir: &Path) -> PathBuf {
    state_folder(state_dir).join(SOURCES_FILE)
}

/// The folder of the console files of a source.
fn console_folder(state_dir: &Path, source: &SourceId) -> PathBuf {
    state_folder(state_dir)
        .join(CONSOLE_FOLDER)
        .join(safe_name(source.as_str()))
}

/// The console file of a source: a `.sql` file in the state folder of the project.
pub fn console_path(state_dir: &Path, source: &SourceId) -> PathBuf {
    console_folder(state_dir, source).join(CONSOLE_FILE)
}

/// Creates the folder of the console file and an empty file, when they are not there yet.
pub fn ensure_console(state_dir: &Path, source: &SourceId) -> io::Result<PathBuf> {
    let file = console_path(state_dir, source);
    if let Some(directory) = file.parent() {
        fs::create_dir_all(directory)?;
    }
    if !file.exists() {
        fs::write(&file, "")?;
    }
    Ok(file)
}

/// A console file of a source: the first one is `console.sql`, the next ones are
/// `console-2.sql`, `console-3.sql` and so on. A `.sql` file of another name keeps its stem
/// as its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleFile {
    pub source: SourceId,
    pub path: PathBuf,
    pub name: String,
    pub number: usize,
}

/// The number and the name of a console file, from its name alone: `console.sql` is number
/// 1, `console-<n>.sql` is number `n`, and any other `.sql` file is named after its stem.
fn console_parts(path: &Path) -> Option<(usize, String)> {
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("sql"))
    {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let lower = stem.to_ascii_lowercase();
    if lower == CONSOLE_PREFIX {
        return Some((1, CONSOLE_PREFIX.to_owned()));
    }
    if let Some(digits) = lower.strip_prefix(CONSOLE_PREFIX_DASH)
        && !digits.is_empty()
        && digits.bytes().all(|digit| digit.is_ascii_digit())
        && let Ok(number) = digits.parse::<usize>()
        && number >= 2
    {
        return Some((number, format!("{CONSOLE_PREFIX} {number}")));
    }
    Some((usize::MAX, stem.to_owned()))
}

/// The number of a console file: 1 for `console.sql`, `n` for `console-<n>.sql`, and
/// `None` for a `.sql` file of another name.
pub fn console_number(path: &Path) -> Option<usize> {
    match console_parts(path)? {
        (usize::MAX, _) => None,
        (number, _) => Some(number),
    }
}

/// The title of the tab of a console: the name of its source for the first console, and the
/// name of the source with the console in brackets for the next ones.
pub fn console_display_title(source_name: &str, path: &Path) -> String {
    match console_parts(path) {
        Some((1, _)) => source_name.to_owned(),
        Some((number, _)) if number != usize::MAX => {
            format!("{source_name} ({CONSOLE_PREFIX} {number})")
        }
        _ => {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(CONSOLE_PREFIX);
            format!("{source_name} ({stem})")
        }
    }
}

/// Every console file of a source, from its folder, sorted by number and then by name.
pub fn list_consoles(state_dir: &Path, source: &SourceId) -> Vec<ConsoleFile> {
    let directory = console_folder(state_dir, source);
    let Ok(entries) = fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut files: Vec<ConsoleFile> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if !path.is_file() {
                return None;
            }
            let (number, name) = console_parts(&path)?;
            Some(ConsoleFile {
                source: source.clone(),
                path,
                name,
                number,
            })
        })
        .collect();
    files.sort_by(|left, right| {
        left.number
            .cmp(&right.number)
            .then_with(|| left.name.cmp(&right.name))
    });
    files
}

/// Every console file of every source, in the order of `sources`.
pub fn list_all_consoles(state_dir: &Path, sources: &[Source]) -> Vec<ConsoleFile> {
    sources
        .iter()
        .flat_map(|source| list_consoles(state_dir, &source.id))
        .collect()
}

/// The file a new console of a source takes: `console.sql` while it is free, and otherwise
/// the lowest free number from 2.
pub fn next_console_path(state_dir: &Path, source: &SourceId) -> PathBuf {
    let directory = console_folder(state_dir, source);
    let first = directory.join(CONSOLE_FILE);
    if !first.exists() {
        return first;
    }
    let mut number = 2;
    loop {
        let file = directory.join(format!("{CONSOLE_PREFIX}-{number}.sql"));
        if !file.exists() {
            return file;
        }
        number += 1;
    }
}

/// The file a new console of `source` with a given stem takes: `<stem>.sql` while it is
/// free, otherwise `<stem>-2.sql`, `<stem>-3.sql` and so on.
pub fn next_named_console_path(state_dir: &Path, source: &SourceId, stem: &str) -> PathBuf {
    let directory = console_folder(state_dir, source);
    let first = directory.join(format!("{stem}.sql"));
    if !first.exists() {
        return first;
    }
    let mut number = 2;
    loop {
        let file = directory.join(format!("{stem}-{number}.sql"));
        if !file.exists() {
            return file;
        }
        number += 1;
    }
}

/// Creates the folder of a source and an empty console file under the next free name.
pub fn new_console(state_dir: &Path, source: &SourceId) -> io::Result<PathBuf> {
    let file = next_console_path(state_dir, source);
    if let Some(directory) = file.parent() {
        fs::create_dir_all(directory)?;
    }
    if !file.exists() {
        fs::write(&file, "")?;
    }
    Ok(file)
}

/// The characters that no file name keeps: a folder, a volume or a device stands behind
/// each of them.
const FORBIDDEN_NAME_CHARACTERS: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// The stem of a console file from the name the user typed: the trailing `.sql` goes, the
/// characters no file name keeps go, and a name that leaves the folder of its source is
/// refused. `analytics.sql` and `analytics` give `analytics`.
pub fn sanitize_console_stem(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    let stem = trimmed
        .get(trimmed.len().saturating_sub(4)..)
        .filter(|tail| tail.eq_ignore_ascii_case(".sql"))
        .map_or(trimmed, |_| trimmed[..trimmed.len() - 4].trim());
    if stem.is_empty() {
        return Err("A console needs a name".to_owned());
    }
    // A name that walks out of the folder is refused rather than cleaned, so the file the
    // user asked for is never silently another one.
    if Path::new(stem).components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::CurDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err("A console name cannot leave the folder of its source".to_owned());
    }
    let cleaned: String = stem
        .chars()
        .filter(|character| {
            !FORBIDDEN_NAME_CHARACTERS.contains(character) && !character.is_control()
        })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return Err("A console needs a name of letters, digits or a dot".to_owned());
    }
    Ok(cleaned.to_owned())
}

/// Whether two paths name the same file, as a change of the case of a name does on Windows.
fn same_file(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// Refuses a path that is not a file of the console folder of `source`: a file of another
/// folder, a folder itself or a file below a subfolder of it.
fn console_file_of(state_dir: &Path, source: &SourceId, path: &Path) -> io::Result<()> {
    let folder = console_folder(state_dir, source);
    let folder = folder.canonicalize().unwrap_or(folder);
    let parent = path.parent().map(|parent| {
        parent
            .canonicalize()
            .unwrap_or_else(|_| parent.to_path_buf())
    });
    if parent.as_deref() != Some(folder.as_path()) || path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a console of this source", path.display()),
        ));
    }
    Ok(())
}

/// Renames a console file of `source` to `<stem>.sql`, where `new_name` is the name without
/// the extension, and returns the new path. A name that would leave the console folder, and
/// a file that already carries the name, are refused: the console keeps its own name.
pub fn rename_console_file(
    state_dir: &Path,
    source: &SourceId,
    old_path: &Path,
    new_name: &str,
) -> io::Result<PathBuf> {
    console_file_of(state_dir, source, old_path)?;
    let stem = sanitize_console_stem(new_name)
        .map_err(|reason| io::Error::new(io::ErrorKind::InvalidInput, reason))?;
    let target = console_folder(state_dir, source).join(format!("{stem}.sql"));
    let same = target.exists() && same_file(old_path, &target);
    if target.exists() && !same {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", target.display()),
        ));
    }
    if target != old_path {
        fs::rename(old_path, &target)?;
    }
    Ok(target)
}

/// Copies a console file of `source` under the next free name of its folder, and returns
/// the copy. A source file that is not there gives an empty console.
pub fn duplicate_console_file(
    state_dir: &Path,
    source: &SourceId,
    src_path: &Path,
) -> io::Result<PathBuf> {
    let target = next_console_path(state_dir, source);
    if let Some(directory) = target.parent() {
        fs::create_dir_all(directory)?;
    }
    if src_path.is_file() {
        fs::copy(src_path, &target)?;
    } else {
        fs::write(&target, "")?;
    }
    Ok(target)
}

/// Removes a console file of `source`. A file that is already gone counts as removed; a path
/// outside the console folder of the source is refused.
pub fn delete_console_file(state_dir: &Path, source: &SourceId, path: &Path) -> io::Result<()> {
    console_file_of(state_dir, source, path)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// The source whose console is `path`, when a `.sql` file lies in the console folder of one.
pub fn source_of_console(state_dir: &Path, path: &Path) -> Option<SourceId> {
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("sql"))
    {
        return None;
    }
    let root = state_folder(state_dir).join(CONSOLE_FOLDER);
    // The file may not exist yet while the editor asks whether Ctrl+Enter belongs to it.
    let (root, path) = match (root.canonicalize(), path.canonicalize()) {
        (Ok(root), Ok(path)) => (root, path),
        _ => (root, path.to_path_buf()),
    };
    let relative = path.strip_prefix(&root).ok()?;
    let mut parts = relative.components();
    let Component::Normal(folder) = parts.next()? else {
        return None;
    };
    let source = folder.to_str()?;
    match parts.next() {
        Some(Component::Normal(file))
            if Path::new(file)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("sql")) =>
        {
            (parts.next().is_none()).then(|| SourceId::new(source))
        }
        _ => None,
    }
}

/// A name of a folder that keeps the identity of a source and cannot leave the state
/// folder: only letters, digits, `-` and `_` stay.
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

/// The password names a JDBC address may carry as a parameter or a property, as in
/// `jdbc:postgresql://db/owners?password=s3cret` or `jdbc:sqlserver://db;password=s3cret`.
const PASSWORD_NAMES: &[&str] = &["password", "passwd", "pwd"];

/// The address of another database of the same server, for the databases the tree lists under
/// a source. PostgreSQL, MySQL and MariaDB name the database in the path of the address, SQL
/// Server in its `databaseName` property; a product whose address has no database of its own
/// keeps the address as it is.
pub fn url_for_database(kind: DriverKind, base_url: &str, database: &str) -> String {
    match kind {
        DriverKind::PostgreSql | DriverKind::MySql | DriverKind::MariaDb => {
            let Some((scheme, rest)) = base_url.split_once("://") else {
                return base_url.to_owned();
            };
            let end = rest.find(['/', '?', ';']).unwrap_or(rest.len());
            let authority = &rest[..end];
            let tail = &rest[end..];
            match tail.split_once('?') {
                Some((_, query)) => format!("{scheme}://{authority}/{database}?{query}"),
                None => format!("{scheme}://{authority}/{database}"),
            }
        }
        DriverKind::SqlServer => {
            let head = base_url.split(';').next().unwrap_or(base_url);
            let mut parts: Vec<String> = Vec::new();
            let mut named = false;
            for part in base_url.split(';').skip(1) {
                let name = part
                    .split_once('=')
                    .map(|(name, _)| name.trim())
                    .unwrap_or_default();
                if name.eq_ignore_ascii_case("databaseName")
                    || name.eq_ignore_ascii_case("database")
                {
                    if !named {
                        parts.push(format!("databaseName={database}"));
                        named = true;
                    }
                    continue;
                }
                if !part.is_empty() {
                    parts.push(part.to_owned());
                }
            }
            if !named {
                parts.insert(0, format!("databaseName={database}"));
            }
            let mut url = head.to_owned();
            for part in parts {
                url.push(';');
                url.push_str(&part);
            }
            url
        }
        _ => base_url.to_owned(),
    }
}

/// The parameters of an address that make its driver run code or load a script as soon as
/// it connects. Such an address is refused: a connection is a place to read a database, not
/// a way to run what a project file or an agent wrote.
///
/// * `INIT`, `RUNSCRIPT` run a script of the product (H2).
/// * `autoDeserialize` makes the product read a serialized object and build it (MySQL).
/// * `socketFactory`, `socketFactoryArg`, `sslfactory` name a class the driver builds, which
///   is code from outside the project (PostgreSQL, MySQL).
/// * `allowLoadLocalInfile`, `allowLoadLocalInfileInPath`, `allowUrlInLocalInfile` read a
///   file of this machine or a URL on the request of the server (MySQL).
const RUNNING_PARAMETERS: &[&str] = &[
    "INIT",
    "RUNSCRIPT",
    "autoDeserialize",
    "socketFactory",
    "socketFactoryArg",
    "sslfactory",
    "allowLoadLocalInfile",
    "allowLoadLocalInfileInPath",
    "allowUrlInLocalInfile",
];

/// The parameter of an address that runs code or loads a script, with the reason the window
/// shows; `None` for an address that only names a database.
pub fn running_parameter(url: &str) -> Option<String> {
    let name = url
        .split(['?', ';', '&'])
        .skip(1)
        .filter_map(|token| token.split(['=', ' ']).next())
        .map(str::trim)
        .find(|name| {
            RUNNING_PARAMETERS
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known))
        })?;
    Some(format!(
        "The address sets {name}, which runs code or loads a script when the driver connects."
    ))
}

/// The parameters of an address after its first `?` or `;`, as name and value.
fn parameters(url: &str) -> impl Iterator<Item = (&str, &str)> {
    url.split(['?', ';', '&'])
        .skip(1)
        .filter_map(|token| token.split_once('='))
        .map(|(name, value)| (name.trim(), value.trim()))
}

/// Whether two addresses name another machine, port or database, so that a password kept
/// for the first must not go to the second. An address that cannot be read counts as
/// another one: asking for the password again is safe, sending it to a stranger is not.
pub fn points_elsewhere(old: &str, new: &str) -> bool {
    address_target(old) != address_target(new)
}

/// The product, host, port and database of an address, as two addresses compare.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct AddressTarget {
    product: String,
    host: String,
    port: String,
    database: String,
}

fn address_target(url: &str) -> AddressTarget {
    let text = url.trim();
    let text = if text
        .get(..5)
        .is_some_and(|head| head.eq_ignore_ascii_case("jdbc:"))
    {
        &text[5..]
    } else {
        text
    };
    let (product, base) = match text.find(':') {
        Some(at) => (text[..at].to_ascii_lowercase(), &text[at + 1..]),
        None => (text.to_ascii_lowercase(), ""),
    };
    let base = strip_user_information(base);
    let mut target = AddressTarget {
        product,
        ..AddressTarget::default()
    };
    // The part after `//` of an address, or after the `://` of a sub-protocol such as
    // `jdbc:h2:tcp://host/db`.
    let authority = base
        .strip_prefix("//")
        .or_else(|| base.find("://").map(|at| &base[at + 3..]));
    let rest = if let Some(after) = authority {
        let end = after.find(['/', '?', ';', '#']).unwrap_or(after.len());
        let (host, port) = split_authority(&after[..end]);
        target.host = host;
        target.port = port;
        after.get(end..).unwrap_or_default()
    } else if let Some(after) = base.strip_prefix('@') {
        // The thin form of Oracle: `@host:port:sid`.
        let mut parts = after.splitn(3, ':');
        target.host = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
        target.port = parts.next().unwrap_or_default().trim().to_owned();
        target.database = parts.next().unwrap_or_default().trim().to_owned();
        return target;
    } else {
        &base
    };
    target.database = database_of(rest);
    if target.port.is_empty() {
        target.port = default_port(&target.product).to_owned();
    }
    target
}

/// `user:password@` in front of the address, without the user information: a change of it is
/// not a change of the machine.
fn strip_user_information(base: &str) -> String {
    let start = if base.starts_with("//") {
        Some(2)
    } else {
        base.find("://").map(|at| at + 3)
    };
    let Some(start) = start else {
        return base.to_owned();
    };
    let text = &base[start..];
    let Some(at) = text.find('@') else {
        return base.to_owned();
    };
    let end = text.find(['/', '?', ';', '#']).unwrap_or(text.len());
    if at > end {
        return base.to_owned();
    }
    format!("{}{}", &base[..start], &text[at + 1..])
}

/// The host and the port of an authority such as `db.local:5432` or `[::1]:5432`.
fn split_authority(authority: &str) -> (String, String) {
    if let Some(end) = authority.find(']') {
        let host = authority[..=end].to_ascii_lowercase();
        let port = authority[end + 1..]
            .strip_prefix(':')
            .unwrap_or_default()
            .to_owned();
        return (host, port);
    }
    match authority.rsplit_once(':') {
        Some((host, port))
            if !port.is_empty() && port.chars().all(|digit| digit.is_ascii_digit()) =>
        {
            (host.to_ascii_lowercase(), port.to_owned())
        }
        _ => (authority.to_ascii_lowercase(), String::new()),
    }
}

/// The database of the rest of an address: a `databaseName` or `database` property when one
/// is there, and otherwise the first part of the path.
fn database_of(rest: &str) -> String {
    if let Some((_, value)) = parameters(rest).find(|(name, _)| {
        name.eq_ignore_ascii_case("databaseName") || name.eq_ignore_ascii_case("database")
    }) {
        return value.to_owned();
    }
    rest.split(['?', ';'])
        .next()
        .unwrap_or_default()
        .trim_start_matches('/')
        .to_owned()
}

/// The port a product uses when the address names none.
fn default_port(product: &str) -> &'static str {
    match product {
        "postgresql" | "postgres" => "5432",
        "mysql" | "mariadb" => "3306",
        "sqlserver" => "1433",
        "oracle" => "1521",
        "h2" => "9092",
        _ => "",
    }
}

/// The address without its password, and the password it carried: in a `password`,
/// `passwd` or `pwd` parameter or after the user of its user information. An address that
/// keeps a password is never written to the state folder.
pub fn split_password(url: &str) -> (String, Option<Secret>) {
    let (text, user_information) = strip_user_password(url);
    let (text, parameter) = strip_parameter_password(&text);
    let password = parameter
        .or(user_information)
        .filter(|text| !text.is_empty());
    (text, password.map(Secret::new))
}

/// `scheme://user:password@host` without the password of the user information.
fn strip_user_password(text: &str) -> (String, Option<String>) {
    let Some(scheme) = text.find("://") else {
        return (text.to_owned(), None);
    };
    let rest = &text[scheme + 3..];
    let Some(at) = rest.find('@') else {
        return (text.to_owned(), None);
    };
    let host_end = rest.find(['/', '?', ';', '#']).unwrap_or(rest.len());
    if at > host_end {
        return (text.to_owned(), None);
    }
    let user_information = &rest[..at];
    let Some(colon) = user_information.find(':') else {
        return (text.to_owned(), None);
    };
    let password = user_information[colon + 1..].to_owned();
    (
        format!("{}{}{}", &text[..scheme + 3], &rest[..colon], &rest[at..]),
        Some(password),
    )
}

/// The address without its password parameters, and the first password they carried.
fn strip_parameter_password(text: &str) -> (String, Option<String>) {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut password = None;
    let mut at = 0;
    while at < bytes.len() {
        let starts_a_value = at == 0 || matches!(bytes[at - 1], b'?' | b'&' | b';');
        if !starts_a_value {
            at += 1;
            continue;
        }
        let Some(name) = PASSWORD_NAMES.iter().find(|name| {
            text.get(at..at + name.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(name))
        }) else {
            at += 1;
            continue;
        };
        let mut cursor = at + name.len();
        if bytes.get(cursor) != Some(&b'=') {
            at = cursor;
            continue;
        }
        cursor += 1;
        let value_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| !matches!(byte, b'&' | b';' | b'\n' | b'\r' | b' '))
        {
            cursor += 1;
        }
        if password.is_none() {
            password = Some(text[value_start..cursor].to_owned());
        }
        // The chunk goes with the separator that opened it, so no `&&` or `;` is left; a `?`
        // stays when another parameter follows it, and goes otherwise.
        let (from, to) = match at.checked_sub(1).map(|index| bytes[index]) {
            Some(b'?') => match bytes.get(cursor) {
                Some(b'&' | b';') => (at, cursor + 1),
                _ => (at - 1, cursor),
            },
            Some(b'&' | b';') => (at - 1, cursor),
            _ => (at, cursor),
        };
        out.push_str(&text[copied..from]);
        copied = to;
        at = to;
    }
    out.push_str(&text[copied..]);
    (out, password)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, name: &str) -> Source {
        Source {
            id: SourceId::new(id),
            name: name.to_owned(),
            kind: DriverKind::H2,
            url: "jdbc:h2:mem:owners".to_owned(),
            user: "sa".to_owned(),
            module: None,
            driver_jar: None,
        }
    }

    #[test]
    fn a_saved_source_is_read_back_without_a_password() {
        let directory = test_support::TempDir::new("database-sources");
        let store = SourceStore {
            sources: vec![Source {
                id: SourceId::new("owners"),
                name: "Owners".into(),
                kind: DriverKind::H2,
                url: "jdbc:h2:mem:owners".into(),
                user: "sa".into(),
                module: Some("app".into()),
                driver_jar: None,
            }],
            tree_width: None,
        };

        store.save(directory.path()).unwrap();
        let read = SourceStore::load(directory.path());

        assert_eq!(read.sources, store.sources);
        let text = fs::read_to_string(sources_file(directory.path())).unwrap();
        assert!(!text.contains("password"));
    }

    #[test]
    fn a_console_file_names_its_source_and_nothing_outside_it() {
        let directory = test_support::TempDir::new("database-console");
        let source = SourceId::new("owners");
        let console = ensure_console(directory.path(), &source).unwrap();
        fs::write(&console, "SELECT 1;").unwrap();

        assert_eq!(
            source_of_console(directory.path(), &console),
            Some(source.clone())
        );
        assert_eq!(source_of_console(directory.path(), &console), Some(source));
        assert_eq!(
            source_of_console(directory.path(), &directory.path().join("other.sql")),
            None
        );
    }

    #[test]
    fn a_new_console_takes_the_next_number_of_its_source() {
        let directory = test_support::TempDir::new("database-consoles-number");
        let source = SourceId::new("owners");
        let first = ensure_console(directory.path(), &source).unwrap();
        assert_eq!(console_number(&first), Some(1));

        let second = new_console(directory.path(), &source).unwrap();
        assert_eq!(
            second.file_name().and_then(|name| name.to_str()),
            Some("console-2.sql")
        );
        assert_eq!(console_number(&second), Some(2));

        let third = new_console(directory.path(), &source).unwrap();
        assert_eq!(
            third.file_name().and_then(|name| name.to_str()),
            Some("console-3.sql")
        );
        assert_eq!(console_number(&third), Some(3));
    }

    #[test]
    fn a_new_console_skips_the_numbers_that_are_taken() {
        let directory = test_support::TempDir::new("database-consoles-skip");
        let source = SourceId::new("owners");
        ensure_console(directory.path(), &source).unwrap();
        let folder = directory.path().join("database/console/owners");
        fs::write(folder.join("console-3.sql"), "").unwrap();

        assert_eq!(
            next_console_path(directory.path(), &source).file_name(),
            Some("console-2.sql".as_ref())
        );
        let second = new_console(directory.path(), &source).unwrap();
        assert_eq!(second.file_name(), Some("console-2.sql".as_ref()));
        assert_eq!(
            next_console_path(directory.path(), &source).file_name(),
            Some("console-4.sql".as_ref())
        );
    }

    #[test]
    fn a_named_console_takes_a_free_number_in_its_folder() {
        let directory = test_support::TempDir::new("database-console-named");
        let source = SourceId::new("owners");
        let first = next_named_console_path(directory.path(), &source, "datagrip-console");
        assert_eq!(
            first.file_name().and_then(|name| name.to_str()),
            Some("datagrip-console.sql")
        );
        fs::create_dir_all(first.parent().unwrap()).unwrap();
        fs::write(&first, "").unwrap();
        let second = next_named_console_path(directory.path(), &source, "datagrip-console");
        assert_eq!(
            second.file_name().and_then(|name| name.to_str()),
            Some("datagrip-console-2.sql")
        );
        fs::write(&second, "").unwrap();
        let third = next_named_console_path(directory.path(), &source, "datagrip-console");
        assert_eq!(
            third.file_name().and_then(|name| name.to_str()),
            Some("datagrip-console-3.sql")
        );
        let other = next_named_console_path(directory.path(), &source, "datagrip-console-1");
        assert_eq!(
            other.file_name().and_then(|name| name.to_str()),
            Some("datagrip-console-1.sql")
        );
    }

    #[test]
    fn a_console_is_renamed_inside_its_folder_only() {
        let directory = test_support::TempDir::new("database-console-rename");
        let source = SourceId::new("owners");
        ensure_console(directory.path(), &source).unwrap();
        let second = new_console(directory.path(), &source).unwrap();
        fs::write(&second, "SELECT 2;").unwrap();

        let renamed =
            rename_console_file(directory.path(), &source, &second, "orders-report").unwrap();
        assert_eq!(
            renamed.file_name().and_then(|name| name.to_str()),
            Some("orders-report.sql")
        );
        assert!(!second.exists(), "the old name is gone");
        assert_eq!(fs::read_to_string(&renamed).unwrap(), "SELECT 2;");

        let escaped = rename_console_file(directory.path(), &source, &renamed, "../evil");
        assert!(escaped.is_err(), "a name that leaves the folder is refused");
        assert!(renamed.exists(), "the console keeps its name");

        let conflict = rename_console_file(directory.path(), &source, &renamed, "console");
        assert_eq!(conflict.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(renamed.exists(), "a taken name leaves the console alone");

        let outside = directory.path().join("outside.sql");
        fs::write(&outside, "").unwrap();
        let refused = rename_console_file(directory.path(), &source, &outside, "inside");
        assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert!(
            outside.exists(),
            "a file of another folder is not a console"
        );
    }

    #[test]
    fn a_console_is_duplicated_and_deleted_inside_its_folder_only() {
        let directory = test_support::TempDir::new("database-console-copy");
        let source = SourceId::new("owners");
        let first = ensure_console(directory.path(), &source).unwrap();
        fs::write(&first, "SELECT 1;").unwrap();

        let copy = duplicate_console_file(directory.path(), &source, &first).unwrap();
        assert_eq!(
            copy.file_name().and_then(|name| name.to_str()),
            Some("console-2.sql")
        );
        assert_eq!(fs::read_to_string(&copy).unwrap(), "SELECT 1;");

        delete_console_file(directory.path(), &source, &copy).unwrap();
        assert!(!copy.exists(), "the removed console is gone");
        assert!(
            delete_console_file(directory.path(), &source, &copy).is_ok(),
            "a console that is already gone counts as removed"
        );

        let outside = directory.path().join("outside.sql");
        fs::write(&outside, "SELECT 0;").unwrap();
        assert!(delete_console_file(directory.path(), &source, &outside).is_err());
        assert!(
            outside.exists(),
            "a file of another folder is not a console"
        );
    }

    #[test]
    fn the_consoles_of_a_source_are_listed_by_number_and_name() {
        let directory = test_support::TempDir::new("database-consoles-list");
        let source = SourceId::new("owners");
        ensure_console(directory.path(), &source).unwrap();
        new_console(directory.path(), &source).unwrap();
        let folder = directory.path().join("database/console/owners");
        fs::write(folder.join("console-4.sql"), "").unwrap();
        fs::write(folder.join("notes.sql"), "").unwrap();
        fs::write(folder.join("notes.txt"), "").unwrap();

        let consoles = list_consoles(directory.path(), &source);
        let names: Vec<&str> = consoles.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["console", "console 2", "console 4", "notes"]);
        let numbers: Vec<usize> = consoles.iter().map(|file| file.number).collect();
        assert_eq!(numbers, [1, 2, 4, usize::MAX]);
        assert!(
            consoles.iter().all(|file| file.source == source),
            "every file names its source"
        );
    }

    #[test]
    fn the_consoles_of_all_sources_follow_the_order_of_the_sources() {
        let directory = test_support::TempDir::new("database-consoles-all");
        let owners = SourceId::new("owners");
        let visits = SourceId::new("visits");
        ensure_console(directory.path(), &owners).unwrap();
        ensure_console(directory.path(), &visits).unwrap();
        let sources = [source("visits", "Visits"), source("owners", "Owners")];

        let consoles = list_all_consoles(directory.path(), &sources);
        let order: Vec<&str> = consoles.iter().map(|file| file.source.as_str()).collect();
        assert_eq!(order, ["visits", "owners"]);
    }

    #[test]
    fn every_sql_file_of_the_console_folder_names_its_source() {
        let directory = test_support::TempDir::new("database-console-any");
        let source = SourceId::new("owners");
        ensure_console(directory.path(), &source).unwrap();
        let second = new_console(directory.path(), &source).unwrap();
        let folder = directory.path().join("database/console/owners");
        let nested = folder.join("nested").join("console-3.sql");
        fs::create_dir_all(nested.parent().unwrap()).unwrap();
        fs::write(&nested, "").unwrap();
        fs::write(folder.join("notes.txt"), "").unwrap();

        assert_eq!(
            source_of_console(directory.path(), &second),
            Some(source.clone())
        );
        assert_eq!(
            source_of_console(directory.path(), &nested),
            None,
            "a file below a subfolder is not a console"
        );
        assert_eq!(
            source_of_console(directory.path(), &folder.join("notes.txt")),
            None
        );
        assert_eq!(
            source_of_console(directory.path(), &directory.path().join("other.sql")),
            None
        );
    }

    #[test]
    fn the_title_of_a_console_names_its_source_and_number() {
        let source = SourceId::new("owners");
        let first = console_path(Path::new("state"), &source);
        assert_eq!(console_display_title("PetClinic", &first), "PetClinic");
        assert_eq!(
            console_display_title("PetClinic", &first.with_file_name("console-2.sql")),
            "PetClinic (console 2)"
        );
        assert_eq!(
            console_display_title("PetClinic", &first.with_file_name("notes.sql")),
            "PetClinic (notes)"
        );
    }

    #[test]
    fn a_name_with_a_separator_cannot_leave_the_state_folder() {
        let path = console_path(Path::new("state"), &SourceId::new("../old/h2"));

        assert!(!path.to_string_lossy().contains(".."));
        assert_eq!(
            path,
            Path::new("state/database/console/___old_h2/console.sql")
        );
    }

    #[test]
    fn url_for_database_puts_the_name_in_the_path_of_a_server_address() {
        assert_eq!(
            url_for_database(
                DriverKind::PostgreSql,
                "jdbc:postgresql://localhost:5432/",
                "app_db"
            ),
            "jdbc:postgresql://localhost:5432/app_db"
        );
        assert_eq!(
            url_for_database(
                DriverKind::PostgreSql,
                "jdbc:postgresql://db:5432/owners?sslmode=require",
                "analytics"
            ),
            "jdbc:postgresql://db:5432/analytics?sslmode=require"
        );
        assert_eq!(
            url_for_database(
                DriverKind::MySql,
                "jdbc:mysql://localhost:3306/petclinic?useSSL=false",
                "analytics"
            ),
            "jdbc:mysql://localhost:3306/analytics?useSSL=false"
        );
        assert_eq!(
            url_for_database(
                DriverKind::MariaDb,
                "jdbc:mariadb://db/petclinic",
                "analytics"
            ),
            "jdbc:mariadb://db/analytics"
        );
    }

    #[test]
    fn url_for_database_sets_the_property_of_a_sql_server_address() {
        assert_eq!(
            url_for_database(
                DriverKind::SqlServer,
                "jdbc:sqlserver://db:1433;databaseName=owners;encrypt=true",
                "analytics"
            ),
            "jdbc:sqlserver://db:1433;databaseName=analytics;encrypt=true"
        );
        assert_eq!(
            url_for_database(DriverKind::SqlServer, "jdbc:sqlserver://db", "analytics"),
            "jdbc:sqlserver://db;databaseName=analytics"
        );
    }

    #[test]
    fn url_for_database_keeps_a_file_address_and_an_unknown_product() {
        for (kind, url) in [
            (DriverKind::H2, "jdbc:h2:mem:owners"),
            (DriverKind::Sqlite, "jdbc:sqlite:owners.db"),
            (DriverKind::Oracle, "jdbc:oracle:thin:@db:1521:ORCL"),
        ] {
            assert_eq!(url_for_database(kind, url, "analytics"), url);
        }
    }

    #[test]
    fn another_host_port_or_database_is_another_target() {
        assert!(!points_elsewhere(
            "jdbc:postgresql://db.local:5432/owners",
            "jdbc:postgresql://db.local:5432/owners"
        ));
        assert!(!points_elsewhere(
            "jdbc:postgresql://DB.LOCAL/owners",
            "jdbc:postgresql://db.local:5432/owners"
        ));
        assert!(!points_elsewhere(
            "jdbc:postgresql://user:first@db.local/owners",
            "jdbc:postgresql://user:second@db.local/owners?password=x"
        ));
        assert!(points_elsewhere(
            "jdbc:postgresql://db.local:5432/owners",
            "jdbc:postgresql://other.local:5432/owners"
        ));
        assert!(points_elsewhere(
            "jdbc:postgresql://db.local:5432/owners",
            "jdbc:postgresql://db.local:5433/owners"
        ));
        assert!(points_elsewhere(
            "jdbc:postgresql://db.local:5432/owners",
            "jdbc:postgresql://db.local:5432/neighbours"
        ));
        assert!(points_elsewhere(
            "jdbc:sqlserver://db.local;databaseName=owners",
            "jdbc:sqlserver://db.local;databaseName=neighbours"
        ));
        assert!(points_elsewhere(
            "jdbc:h2:tcp://db.local/~/owners",
            "jdbc:h2:tcp://other.local/~/owners"
        ));
        assert!(!points_elsewhere(
            "jdbc:h2:mem:owners",
            "jdbc:h2:mem:owners"
        ));
        assert!(points_elsewhere(
            "jdbc:h2:mem:owners",
            "jdbc:h2:mem:neighbours"
        ));
    }

    #[test]
    fn an_address_that_runs_code_or_a_script_is_named() {
        for url in [
            "jdbc:h2:mem:x;INIT=RUNSCRIPT FROM 'http://a'",
            "jdbc:h2:mem:x;runscript from 'x.sql'",
            "jdbc:mysql://db/x?autoDeserialize=true",
            "jdbc:postgresql://db/x?socketFactory=com.example.Factory",
            "jdbc:mysql://db/x?allowLoadLocalInfile=true",
            "jdbc:mysql://db/x?allowUrlInLocalInfile=true&user=app",
        ] {
            assert!(running_parameter(url).is_some(), "{url}");
        }
        assert!(running_parameter("jdbc:h2:mem:x;DB_CLOSE_DELAY=-1").is_none());
        assert!(running_parameter("jdbc:postgresql://db/x?user=app&ssl=true").is_none());
    }

    #[test]
    fn a_password_of_the_address_goes_to_its_owner() {
        assert_eq!(
            split_password("jdbc:postgresql://db/owners?user=app&password=s3cret"),
            (
                "jdbc:postgresql://db/owners?user=app".to_owned(),
                Some(Secret::new("s3cret"))
            )
        );
        assert_eq!(
            split_password("jdbc:postgresql://db/owners?password=s3cret&user=app"),
            (
                "jdbc:postgresql://db/owners?user=app".to_owned(),
                Some(Secret::new("s3cret"))
            )
        );
        assert_eq!(
            split_password("jdbc:postgresql://db/owners?password=s3cret"),
            (
                "jdbc:postgresql://db/owners".to_owned(),
                Some(Secret::new("s3cret"))
            )
        );
        assert_eq!(
            split_password("jdbc:sqlserver://db;user=app;password=s3cret;encrypt=true"),
            (
                "jdbc:sqlserver://db;user=app;encrypt=true".to_owned(),
                Some(Secret::new("s3cret"))
            )
        );
        assert_eq!(
            split_password("jdbc:mysql://user:s3cret@db/owners"),
            (
                "jdbc:mysql://user@db/owners".to_owned(),
                Some(Secret::new("s3cret"))
            )
        );
        assert_eq!(
            split_password("jdbc:h2:mem:test"),
            ("jdbc:h2:mem:test".to_owned(), None)
        );
    }
}
