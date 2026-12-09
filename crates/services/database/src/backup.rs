//! The command lines of the dump and restore tools of a database product.
//!
//! The tools are the ones a server ships: `pg_dump`, `pg_restore` and `psql` for
//! PostgreSQL, and `mysqldump` and `mysql` for MySQL and MariaDB. The builders make the
//! arguments and the environment of one run and start nothing, so a window may build a
//! preview of a command on its frame. Only [`find_cli_tool`] reads the disk, and a window
//! calls it away from its frame.
//!
//! A password reaches a tool only through its environment (`PGPASSWORD` or `MYSQL_PWD`): it
//! is never an argument and [`BackupCommand::display_command`] never shows it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::sources::{DriverKind, Secret, Source};

/// A command-line tool that writes or reads a backup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BackupTool {
    PgDump,
    PgRestore,
    Psql,
    MysqlDump,
    Mysql,
}

impl BackupTool {
    /// The file name of the tool on this system.
    pub fn executable_name(self) -> &'static str {
        #[cfg(windows)]
        {
            match self {
                Self::PgDump => "pg_dump.exe",
                Self::PgRestore => "pg_restore.exe",
                Self::Psql => "psql.exe",
                Self::MysqlDump => "mysqldump.exe",
                Self::Mysql => "mysql.exe",
            }
        }
        #[cfg(not(windows))]
        {
            match self {
                Self::PgDump => "pg_dump",
                Self::PgRestore => "pg_restore",
                Self::Psql => "psql",
                Self::MysqlDump => "mysqldump",
                Self::Mysql => "mysql",
            }
        }
    }

    /// The name the window shows for the tool.
    pub fn title(self) -> &'static str {
        match self {
            Self::PgDump => "pg_dump",
            Self::PgRestore => "pg_restore",
            Self::Psql => "psql",
            Self::MysqlDump => "mysqldump",
            Self::Mysql => "mysql",
        }
    }

    /// The variable that carries the password to the tool. A tool that takes no password
    /// from the environment has none.
    fn password_variable(self) -> Option<&'static str> {
        match self {
            Self::PgDump | Self::PgRestore | Self::Psql => Some("PGPASSWORD"),
            Self::MysqlDump | Self::Mysql => Some("MYSQL_PWD"),
        }
    }
}

/// The parts of a JDBC address that a command-line tool needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JdbcTarget {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub database: Option<String>,
    /// The file of an embedded database, such as an H2 or SQLite file.
    pub file: Option<PathBuf>,
}

/// The host, the port, the database and the file of a JDBC address of `kind`. An address
/// that cannot be read gives an empty target, and the caller reports what it misses.
pub fn parse_jdbc_target(kind: DriverKind, url: &str) -> JdbcTarget {
    let text = url.trim();
    let text = strip_prefix_ignore_case(text, "jdbc:").unwrap_or(text);
    match kind {
        DriverKind::PostgreSql => strip_product(text, "postgresql")
            .map(network_target)
            .or_else(|| strip_product(text, "postgres").map(network_target))
            .unwrap_or_default(),
        // The two products share the address of the client, and a source may name either.
        DriverKind::MySql | DriverKind::MariaDb => strip_product(text, "mysql")
            .or_else(|| strip_product(text, "mariadb"))
            .map(network_target)
            .unwrap_or_default(),
        DriverKind::H2 => strip_product(text, "h2").map(h2_target).unwrap_or_default(),
        DriverKind::Sqlite => strip_product(text, "sqlite")
            .map(sqlite_target)
            .unwrap_or_default(),
        DriverKind::Oracle | DriverKind::SqlServer => JdbcTarget::default(),
    }
}

/// What comes after `<product>:` of an address, when the address names that product.
fn strip_product<'a>(text: &'a str, product: &str) -> Option<&'a str> {
    let rest = strip_prefix_ignore_case(text, product)?;
    rest.strip_prefix(':')
}

/// `prefix` at the start of `text`, ignoring the case of an ASCII prefix.
fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| text.get(prefix.len()..))
        .flatten()
}

fn network_target(rest: &str) -> JdbcTarget {
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let end = rest.find(['/', '?', ';', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    // `user:password@host` names the host after the last `@`.
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = split_host_port(authority);
    let database = database_of(&rest[end..]).or_else(|| parameter(rest, DATABASE_NAMES));
    JdbcTarget {
        host: non_empty(host),
        port,
        database,
        file: None,
    }
}

/// The parameters an address may name its database by.
const DATABASE_NAMES: &[&str] = &["databaseName", "database"];

fn split_host_port(authority: &str) -> (String, Option<u16>) {
    if let Some(end) = authority.find(']') {
        let host = authority[..=end].to_owned();
        let port = authority[end + 1..]
            .strip_prefix(':')
            .and_then(|port| port.parse().ok());
        return (host, port);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|digit| digit.is_ascii_digit()) => {
            (host.to_owned(), port.parse().ok())
        }
        _ => (authority.to_owned(), None),
    }
}

/// The first part of the path of an address, or nothing for an empty path.
fn database_of(rest: &str) -> Option<String> {
    let path = rest.split(['?', ';', '#']).next().unwrap_or(rest);
    let name = path.trim_start_matches('/').split('/').next()?.trim();
    non_empty(name.to_owned())
}

fn parameter(rest: &str, names: &[&str]) -> Option<String> {
    rest.split(['?', ';', '&'])
        .skip(1)
        .filter_map(|token| token.split_once('='))
        .find(|(name, _)| {
            names
                .iter()
                .any(|known| name.trim().eq_ignore_ascii_case(known))
        })
        .map(|(_, value)| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn h2_target(rest: &str) -> JdbcTarget {
    let rest = rest.split(';').next().unwrap_or(rest);
    if let Some(file) = strip_prefix_ignore_case(rest, "file:") {
        return JdbcTarget {
            file: non_empty_path(file),
            ..JdbcTarget::default()
        };
    }
    if let Some(after) = strip_prefix_ignore_case(rest, "mem:") {
        return JdbcTarget {
            database: non_empty(after.split(';').next().unwrap_or(after).to_owned()),
            ..JdbcTarget::default()
        };
    }
    if let Some((_, after)) = rest.split_once("://") {
        let end = after.find(['/', ';']).unwrap_or(after.len());
        let (host, port) = split_host_port(&after[..end]);
        let path = after.get(end..).unwrap_or_default().trim_start_matches('/');
        return JdbcTarget {
            host: non_empty(host),
            port,
            database: None,
            file: non_empty_path(path),
        };
    }
    JdbcTarget {
        file: non_empty_path(rest),
        ..JdbcTarget::default()
    }
}

fn sqlite_target(rest: &str) -> JdbcTarget {
    let rest = rest.split('?').next().unwrap_or(rest);
    if rest.eq_ignore_ascii_case(":memory:") {
        return JdbcTarget {
            database: Some(":memory:".to_owned()),
            ..JdbcTarget::default()
        };
    }
    let path = strip_prefix_ignore_case(rest, "file:").unwrap_or(rest);
    JdbcTarget {
        file: non_empty_path(path),
        ..JdbcTarget::default()
    }
}

fn non_empty(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

fn non_empty_path(text: &str) -> Option<PathBuf> {
    (!text.trim().is_empty()).then(|| PathBuf::from(text))
}

/// The typical folders a server installs its tools into, after the folders of `PATH`.
fn typical_folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    #[cfg(windows)]
    {
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            let program_files = PathBuf::from(program_files);
            folders.extend(versioned_folders(&program_files.join("PostgreSQL"), "bin"));
            folders.extend(versioned_folders(&program_files.join("MySQL"), "bin"));
            folders.extend(product_folders(&program_files, "MariaDB"));
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles(x86)") {
            let program_files = PathBuf::from(program_files);
            folders.extend(versioned_folders(&program_files.join("PostgreSQL"), "bin"));
        }
    }
    #[cfg(unix)]
    {
        folders.extend(
            ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"]
                .iter()
                .map(PathBuf::from),
        );
    }
    folders
}

/// The `bin` folders under `root`, where `root` holds the version folders of a server
/// (`PostgreSQL/16`) or the folders of the product itself (`MySQL Server 8.0`).
#[cfg(windows)]
fn versioned_folders(root: &Path, leaf: &str) -> Vec<PathBuf> {
    let mut names = subfolders(root);
    names.sort();
    names.reverse();
    names
        .into_iter()
        .map(|name| name.join(leaf))
        .filter(|path| path.is_dir())
        .collect()
}

/// The `bin` folders of the product folders of `root` whose name starts with `product`,
/// such as `MariaDB 11.4`.
#[cfg(windows)]
fn product_folders(root: &Path, product: &str) -> Vec<PathBuf> {
    subfolders(root)
        .into_iter()
        .filter(|path| {
            path.file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| name.starts_with(product))
        })
        .map(|name| name.join("bin"))
        .filter(|path| path.is_dir())
        .collect()
}

#[cfg(windows)]
fn subfolders(root: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(root) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// The first folder that holds the tool: the folders of `PATH` first, then the folders a
/// server installs its tools into.
pub fn find_cli_tool(tool: BackupTool) -> Option<PathBuf> {
    let name = tool.executable_name();
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    folders.extend(typical_folders());
    for folder in folders {
        let candidate = folder.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The text format of a dump of PostgreSQL.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DumpFormat {
    /// A file of SQL statements that `psql` reads.
    #[default]
    PlainSql,
    /// The archive of `pg_restore`.
    Custom,
    /// A `tar` archive of `pg_restore`.
    Tar,
}

impl DumpFormat {
    /// The suffix the dialog offers for the file of the format.
    pub fn extension(self) -> &'static str {
        match self {
            Self::PlainSql => "sql",
            Self::Custom => "dump",
            Self::Tar => "tar",
        }
    }

    /// The name of the format, as the dialog offers it.
    pub fn title(self) -> &'static str {
        match self {
            Self::PlainSql => "Plain SQL",
            Self::Custom => "Custom",
            Self::Tar => "Tar",
        }
    }

    /// The formats of the dialog, in the order it shows them.
    pub fn all() -> [Self; 3] {
        [Self::PlainSql, Self::Custom, Self::Tar]
    }

    fn flag(self) -> &'static str {
        match self {
            Self::PlainSql => "--format=plain",
            Self::Custom => "--format=custom",
            Self::Tar => "--format=tar",
        }
    }
}

/// What a dump writes and how the tool writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DumpOptions {
    pub tool_path: PathBuf,
    pub file: PathBuf,
    pub format: DumpFormat,
    pub clean: bool,
    pub if_exists: bool,
    pub no_owner: bool,
    pub schema_only: bool,
    pub data_only: bool,
    pub schema: Option<String>,
}

/// What a restore reads and how the tool reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreOptions {
    pub tool_path: PathBuf,
    pub file: PathBuf,
    pub clean: bool,
    pub if_exists: bool,
    pub no_owner: bool,
    pub single_transaction: bool,
}

/// One run of a tool, before the process starts. The password, when there is one, is in
/// `env` and nowhere else.
#[derive(Debug)]
pub struct BackupCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, Secret)>,
}

impl BackupCommand {
    /// The command as the dialog shows it: the program and its arguments, quoted where a
    /// space needs it. The environment is not a part of it, so the password is not either.
    pub fn display_command(&self) -> String {
        let mut text = quoted(&self.program.to_string_lossy());
        for arg in &self.args {
            text.push(' ');
            text.push_str(&quoted(arg));
        }
        text
    }
}

fn quoted(text: &str) -> String {
    if text.is_empty() {
        return "\"\"".to_owned();
    }
    if text
        .chars()
        .any(|character| character.is_whitespace() || character == '"')
    {
        return format!("\"{}\"", text.replace('"', "\\\""));
    }
    text.to_owned()
}

/// The tool that dumps `kind` without a server-side script, when the product has one.
pub fn default_dump_tool(kind: DriverKind) -> Option<BackupTool> {
    match kind {
        DriverKind::PostgreSql => Some(BackupTool::PgDump),
        DriverKind::MySql | DriverKind::MariaDb => Some(BackupTool::MysqlDump),
        DriverKind::H2 | DriverKind::Sqlite | DriverKind::Oracle | DriverKind::SqlServer => None,
    }
}

/// The tool that restores `file` into `kind`. For PostgreSQL a plain `.sql` file goes to
/// `psql` and an archive goes to `pg_restore`.
pub fn default_restore_tool(kind: DriverKind, file: &Path) -> Option<BackupTool> {
    match kind {
        DriverKind::PostgreSql => Some(if is_plain_sql(file) {
            BackupTool::Psql
        } else {
            BackupTool::PgRestore
        }),
        DriverKind::MySql | DriverKind::MariaDb => Some(BackupTool::Mysql),
        DriverKind::H2 | DriverKind::Sqlite | DriverKind::Oracle | DriverKind::SqlServer => None,
    }
}

fn is_plain_sql(file: &Path) -> bool {
    file.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("sql"))
}

/// The tool a restore of `file` runs, when the dialog knows which one the file belongs to.
fn restore_tool(options: &RestoreOptions) -> BackupTool {
    let name = options
        .tool_path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.contains("pg_restore") {
        BackupTool::PgRestore
    } else if name.contains("psql") {
        BackupTool::Psql
    } else if name.contains("mysql") {
        BackupTool::Mysql
    } else if is_plain_sql(&options.file) {
        BackupTool::Psql
    } else {
        BackupTool::PgRestore
    }
}

/// The command that dumps `source` into the file of `options`. The password, when the
/// caller has one, goes into the environment of the tool.
pub fn build_dump_command(
    source: &Source,
    password: Option<&Secret>,
    options: &DumpOptions,
) -> Result<BackupCommand, String> {
    if default_dump_tool(source.kind).is_none() {
        return Err(format!(
            "{} has no command-line dump tool: run a SQL script instead.",
            source.kind.title()
        ));
    }
    if options.tool_path.as_os_str().is_empty() {
        return Err("Choose the path of the dump tool.".to_owned());
    }
    if options.file.as_os_str().is_empty() {
        return Err("Choose the file of the backup.".to_owned());
    }
    let target = parse_jdbc_target(source.kind, &source.url);
    match source.kind {
        DriverKind::PostgreSql => {
            let mut args = postgres_connection_args(source, &target)?;
            args.push(format!("--dbname={}", database_name(&target)?));
            args.push(format!("--file={}", options.file.display()));
            args.push(options.format.flag().to_owned());
            if options.clean {
                args.push("--clean".to_owned());
            }
            if options.if_exists {
                args.push("--if-exists".to_owned());
            }
            if options.no_owner {
                args.push("--no-owner".to_owned());
            }
            if options.schema_only {
                args.push("--schema-only".to_owned());
            }
            if options.data_only {
                args.push("--data-only".to_owned());
            }
            if let Some(schema) = options.schema.as_deref().map(str::trim)
                && !schema.is_empty()
            {
                args.push(format!("--schema={schema}"));
            }
            Ok(BackupCommand {
                program: options.tool_path.clone(),
                args,
                env: password_env(BackupTool::PgDump, password),
            })
        }
        DriverKind::MySql | DriverKind::MariaDb => {
            let mut args = mysql_connection_args(source, &target, "--user")?;
            args.push(format!("--result-file={}", options.file.display()));
            if options.schema_only && options.data_only {
                return Err(
                    "A dump cannot hold the schema only and the data only at once.".to_owned(),
                );
            }
            if options.clean || options.if_exists {
                args.push("--add-drop-table".to_owned());
            } else {
                args.push("--skip-add-drop-table".to_owned());
            }
            if options.schema_only {
                args.push("--no-data".to_owned());
            }
            if options.data_only {
                args.push("--no-create-info".to_owned());
            }
            let database = options
                .schema
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .or_else(|| target.database.clone())
                .ok_or_else(|| "The address of the source does not name a database.".to_owned())?;
            args.push(database);
            Ok(BackupCommand {
                program: options.tool_path.clone(),
                args,
                env: password_env(BackupTool::MysqlDump, password),
            })
        }
        kind => Err(format!(
            "{} has no command-line dump tool: run a SQL script instead.",
            kind.title()
        )),
    }
}

/// The command that restores `options.file` into `source`. The tool follows from the tool
/// path and, when the path names no tool, from the file: a plain `.sql` file goes to
/// `psql`, an archive to `pg_restore`.
pub fn build_restore_command(
    source: &Source,
    password: Option<&Secret>,
    options: &RestoreOptions,
) -> Result<BackupCommand, String> {
    if default_restore_tool(source.kind, &options.file).is_none() {
        return Err(format!(
            "{} has no command-line restore tool: run a SQL script instead.",
            source.kind.title()
        ));
    }
    if options.tool_path.as_os_str().is_empty() {
        return Err("Choose the path of the restore tool.".to_owned());
    }
    if options.file.as_os_str().is_empty() {
        return Err("Choose the file of the backup.".to_owned());
    }
    let target = parse_jdbc_target(source.kind, &source.url);
    let tool = restore_tool(options);
    match source.kind {
        DriverKind::PostgreSql => {
            let mut args = postgres_connection_args(source, &target)?;
            args.push(format!("--dbname={}", database_name(&target)?));
            match tool {
                BackupTool::Psql => {
                    args.push(format!("--file={}", options.file.display()));
                    if options.single_transaction {
                        args.push("--single-transaction".to_owned());
                    }
                    Ok(BackupCommand {
                        program: options.tool_path.clone(),
                        args,
                        env: password_env(BackupTool::Psql, password),
                    })
                }
                _ => {
                    if options.clean {
                        args.push("--clean".to_owned());
                    }
                    if options.if_exists {
                        args.push("--if-exists".to_owned());
                    }
                    if options.no_owner {
                        args.push("--no-owner".to_owned());
                    }
                    if options.single_transaction {
                        args.push("--single-transaction".to_owned());
                    }
                    args.push(options.file.display().to_string());
                    Ok(BackupCommand {
                        program: options.tool_path.clone(),
                        args,
                        env: password_env(BackupTool::PgRestore, password),
                    })
                }
            }
        }
        DriverKind::MySql | DriverKind::MariaDb => {
            let mut args = mysql_connection_args(source, &target, "--user")?;
            let database = target
                .database
                .clone()
                .ok_or_else(|| "The address of the source does not name a database.".to_owned())?;
            args.push(format!("--database={database}"));
            Ok(BackupCommand {
                program: options.tool_path.clone(),
                args,
                env: password_env(BackupTool::Mysql, password),
            })
        }
        kind => Err(format!(
            "{} has no command-line restore tool: run a SQL script instead.",
            kind.title()
        )),
    }
}

/// The host, the port and the user of a PostgreSQL connection, when the address names them.
fn postgres_connection_args(source: &Source, target: &JdbcTarget) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let host = target
        .host
        .as_deref()
        .filter(|host| !host.is_empty())
        .ok_or_else(|| "The address of the source does not name a host.".to_owned())?;
    args.push(format!("--host={host}"));
    if let Some(port) = target.port {
        args.push(format!("--port={port}"));
    }
    if !source.user.trim().is_empty() {
        args.push(format!("--username={}", source.user.trim()));
    }
    Ok(args)
}

/// The host, the port and the user of a MySQL or MariaDB connection, when the address
/// names them. `user_flag` is `--user`, which both the client and the dump use.
fn mysql_connection_args(
    source: &Source,
    target: &JdbcTarget,
    user_flag: &str,
) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let host = target
        .host
        .as_deref()
        .filter(|host| !host.is_empty())
        .ok_or_else(|| "The address of the source does not name a host.".to_owned())?;
    args.push(format!("--host={host}"));
    if let Some(port) = target.port {
        args.push(format!("--port={port}"));
    }
    if !source.user.trim().is_empty() {
        args.push(format!("{user_flag}={}", source.user.trim()));
    }
    Ok(args)
}

fn database_name(target: &JdbcTarget) -> Result<String, String> {
    target
        .database
        .clone()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "The address of the source does not name a database.".to_owned())
}

/// The environment that carries `password` to `tool`. A source without a password gets no
/// variable, so the tool reads its own store of passwords.
fn password_env(tool: BackupTool, password: Option<&Secret>) -> Vec<(String, Secret)> {
    let Some(password) = password.filter(|password| !password.expose().is_empty()) else {
        return Vec::new();
    };
    let Some(name) = tool.password_variable() else {
        return Vec::new();
    };
    vec![(name.to_owned(), password.clone())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::SourceId;

    fn source(kind: DriverKind, url: &str) -> Source {
        Source {
            id: SourceId::new("owners"),
            name: "Owners".into(),
            kind,
            url: url.into(),
            user: "app".into(),
            module: None,
            driver_jar: None,
        }
    }

    fn dump_options(format: DumpFormat) -> DumpOptions {
        DumpOptions {
            tool_path: PathBuf::from("pg_dump"),
            file: PathBuf::from("owners.dump"),
            format,
            clean: false,
            if_exists: false,
            no_owner: false,
            schema_only: false,
            data_only: false,
            schema: None,
        }
    }

    fn restore_options(tool: &str, file: &str) -> RestoreOptions {
        RestoreOptions {
            tool_path: PathBuf::from(tool),
            file: PathBuf::from(file),
            clean: false,
            if_exists: false,
            no_owner: false,
            single_transaction: false,
        }
    }

    #[test]
    fn backup_an_address_gives_its_host_port_and_database() {
        assert_eq!(
            parse_jdbc_target(
                DriverKind::PostgreSql,
                "jdbc:postgresql://db.local:5432/owners?ssl=true"
            ),
            JdbcTarget {
                host: Some("db.local".into()),
                port: Some(5432),
                database: Some("owners".into()),
                file: None,
            }
        );
        assert_eq!(
            parse_jdbc_target(DriverKind::PostgreSql, "jdbc:postgresql://db.local/owners"),
            JdbcTarget {
                host: Some("db.local".into()),
                port: None,
                database: Some("owners".into()),
                file: None,
            }
        );
        assert_eq!(
            parse_jdbc_target(
                DriverKind::MySql,
                "jdbc:mysql://db.local/owners?useSSL=false"
            ),
            JdbcTarget {
                host: Some("db.local".into()),
                port: None,
                database: Some("owners".into()),
                file: None,
            }
        );
        assert_eq!(
            parse_jdbc_target(DriverKind::MariaDb, "jdbc:mariadb://db.local:3306/owners"),
            JdbcTarget {
                host: Some("db.local".into()),
                port: Some(3306),
                database: Some("owners".into()),
                file: None,
            }
        );
    }

    #[test]
    fn backup_an_embedded_address_gives_its_file() {
        assert_eq!(
            parse_jdbc_target(
                DriverKind::H2,
                "jdbc:h2:file:C:/data/owners;DB_CLOSE_DELAY=-1"
            ),
            JdbcTarget {
                host: None,
                port: None,
                database: None,
                file: Some(PathBuf::from("C:/data/owners")),
            }
        );
        assert_eq!(
            parse_jdbc_target(DriverKind::Sqlite, "jdbc:sqlite:C:/data/owners.db"),
            JdbcTarget {
                host: None,
                port: None,
                database: None,
                file: Some(PathBuf::from("C:/data/owners.db")),
            }
        );
        assert_eq!(
            parse_jdbc_target(DriverKind::H2, "jdbc:h2:mem:owners"),
            JdbcTarget {
                database: Some("owners".into()),
                ..JdbcTarget::default()
            }
        );
        assert_eq!(
            parse_jdbc_target(DriverKind::Sqlite, "jdbc:sqlite::memory:"),
            JdbcTarget {
                database: Some(":memory:".into()),
                ..JdbcTarget::default()
            }
        );
    }

    #[test]
    fn backup_the_restore_tool_follows_the_file() {
        assert_eq!(
            default_restore_tool(DriverKind::PostgreSql, Path::new("owners.sql")),
            Some(BackupTool::Psql)
        );
        assert_eq!(
            default_restore_tool(DriverKind::PostgreSql, Path::new("owners.SQL")),
            Some(BackupTool::Psql)
        );
        for file in [
            "owners.dump",
            "owners.backup",
            "owners.tar",
            "owners.custom",
        ] {
            assert_eq!(
                default_restore_tool(DriverKind::PostgreSql, Path::new(file)),
                Some(BackupTool::PgRestore),
                "{file}"
            );
        }
        assert_eq!(
            default_restore_tool(DriverKind::MySql, Path::new("owners.sql")),
            Some(BackupTool::Mysql)
        );
        assert_eq!(
            default_restore_tool(DriverKind::MariaDb, Path::new("owners.dump")),
            Some(BackupTool::Mysql)
        );
        assert_eq!(
            default_restore_tool(DriverKind::H2, Path::new("owners.sql")),
            None
        );
        assert_eq!(
            default_restore_tool(DriverKind::Sqlite, Path::new("owners.sql")),
            None
        );
        assert_eq!(
            default_dump_tool(DriverKind::PostgreSql),
            Some(BackupTool::PgDump)
        );
        assert_eq!(
            default_dump_tool(DriverKind::MariaDb),
            Some(BackupTool::MysqlDump)
        );
        assert_eq!(default_dump_tool(DriverKind::Sqlite), None);
    }

    #[test]
    fn backup_pg_dump_writes_the_format_and_the_options() {
        let source = source(
            DriverKind::PostgreSql,
            "jdbc:postgresql://db.local:5432/owners",
        );
        let mut options = dump_options(DumpFormat::PlainSql);
        assert_eq!(
            build_dump_command(&source, None, &options).unwrap().args,
            [
                "--host=db.local",
                "--port=5432",
                "--username=app",
                "--dbname=owners",
                "--file=owners.dump",
                "--format=plain",
            ]
        );

        options.format = DumpFormat::Custom;
        assert!(
            build_dump_command(&source, None, &options)
                .unwrap()
                .args
                .contains(&"--format=custom".to_owned())
        );
        options.format = DumpFormat::Tar;
        assert!(
            build_dump_command(&source, None, &options)
                .unwrap()
                .args
                .contains(&"--format=tar".to_owned())
        );
    }

    #[test]
    fn backup_pg_dump_writes_every_option_the_dialog_offers() {
        let source = source(
            DriverKind::PostgreSql,
            "jdbc:postgresql://db.local:5432/owners",
        );
        let options = DumpOptions {
            clean: true,
            if_exists: true,
            no_owner: true,
            schema_only: true,
            schema: Some("public".into()),
            ..dump_options(DumpFormat::Custom)
        };
        let args = build_dump_command(&source, None, &options).unwrap().args;
        for expected in [
            "--clean",
            "--if-exists",
            "--no-owner",
            "--schema-only",
            "--schema=public",
            "--format=custom",
        ] {
            assert!(args.contains(&expected.to_owned()), "{expected}");
        }
    }

    #[test]
    fn backup_mysqldump_writes_the_file_and_the_database() {
        let source = source(DriverKind::MySql, "jdbc:mysql://db.local:3306/owners");
        let mut options = DumpOptions {
            tool_path: PathBuf::from("mysqldump"),
            file: PathBuf::from("owners.sql"),
            ..dump_options(DumpFormat::PlainSql)
        };
        assert_eq!(
            build_dump_command(&source, None, &options).unwrap().args,
            [
                "--host=db.local",
                "--port=3306",
                "--user=app",
                "--result-file=owners.sql",
                "--skip-add-drop-table",
                "owners",
            ]
        );
        options.clean = true;
        options.schema_only = true;
        let args = build_dump_command(&source, None, &options).unwrap().args;
        assert!(!args.contains(&"--skip-add-drop-table".to_owned()));
        assert!(args.contains(&"--add-drop-table".to_owned()));
        assert!(args.contains(&"--no-data".to_owned()));
    }

    #[test]
    fn backup_pg_restore_and_psql_read_their_files() {
        let source = source(
            DriverKind::PostgreSql,
            "jdbc:postgresql://db.local:5432/owners",
        );
        let pg_restore = RestoreOptions {
            clean: true,
            if_exists: true,
            no_owner: true,
            single_transaction: true,
            ..restore_options("pg_restore", "owners.dump")
        };
        assert_eq!(
            build_restore_command(&source, None, &pg_restore)
                .unwrap()
                .args,
            [
                "--host=db.local",
                "--port=5432",
                "--username=app",
                "--dbname=owners",
                "--clean",
                "--if-exists",
                "--no-owner",
                "--single-transaction",
                "owners.dump",
            ]
        );

        let psql = RestoreOptions {
            single_transaction: true,
            ..restore_options("psql", "owners.sql")
        };
        assert_eq!(
            build_restore_command(&source, None, &psql).unwrap().args,
            [
                "--host=db.local",
                "--port=5432",
                "--username=app",
                "--dbname=owners",
                "--file=owners.sql",
                "--single-transaction",
            ]
        );
    }

    #[test]
    fn backup_mysql_reads_its_database() {
        let source = source(DriverKind::MariaDb, "jdbc:mariadb://db.local:3306/owners");
        let options = restore_options("mysql", "owners.sql");
        assert_eq!(
            build_restore_command(&source, None, &options).unwrap().args,
            [
                "--host=db.local",
                "--port=3306",
                "--user=app",
                "--database=owners",
            ]
        );
    }

    #[test]
    fn backup_a_password_goes_to_the_environment_and_never_to_the_command() {
        let password = Secret::new("s3cret");
        let pg = source(
            DriverKind::PostgreSql,
            "jdbc:postgresql://db.local:5432/owners",
        );
        let options = DumpOptions {
            no_owner: true,
            ..dump_options(DumpFormat::Custom)
        };
        let command = build_dump_command(&pg, Some(&password), &options).unwrap();
        assert!(
            !command.args.iter().any(|arg| arg.contains("s3cret")),
            "the password is never an argument"
        );
        assert!(
            !command.display_command().contains("s3cret"),
            "the password is never in the preview"
        );
        assert_eq!(command.env.len(), 1);
        assert_eq!(command.env[0].0, "PGPASSWORD");
        assert_eq!(command.env[0].1.expose(), "s3cret");

        let mysql = source(DriverKind::MySql, "jdbc:mysql://db.local:3306/owners");
        let restore = restore_options("mysql", "owners.sql");
        let command = build_restore_command(&mysql, Some(&password), &restore).unwrap();
        assert!(!command.args.iter().any(|arg| arg.contains("s3cret")));
        assert!(!command.display_command().contains("s3cret"));
        assert_eq!(command.env[0].0, "MYSQL_PWD");
    }

    #[test]
    fn backup_an_address_without_a_host_or_database_says_so() {
        let without_host = source(DriverKind::PostgreSql, "jdbc:postgresql:///owners");
        assert_eq!(
            build_dump_command(&without_host, None, &dump_options(DumpFormat::PlainSql))
                .unwrap_err(),
            "The address of the source does not name a host."
        );
        let without_database = source(DriverKind::PostgreSql, "jdbc:postgresql://db.local:5432");
        assert_eq!(
            build_dump_command(&without_database, None, &dump_options(DumpFormat::PlainSql))
                .unwrap_err(),
            "The address of the source does not name a database."
        );
    }

    #[test]
    fn backup_a_product_without_a_tool_says_to_run_a_script() {
        let source = source(DriverKind::Sqlite, "jdbc:sqlite:C:/data/owners.db");
        let error =
            build_dump_command(&source, None, &dump_options(DumpFormat::PlainSql)).unwrap_err();
        assert!(error.contains("run a SQL script"), "{error}");
    }
}
