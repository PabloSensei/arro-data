//! The stores of passwords of Linux and the other Unix systems. The Secret Service of the
//! desktop through `secret-tool` of `libsecret-tools` is the store of a machine that has the
//! program and a session of D-Bus; a local vault of the product is the store of every other
//! machine, so that Save password works out of the box without a package of the desktop.
//!
//! A secret dealt with by the tool travels on its standard input and never on its command
//! line or in the environment, where any other process of the session could read it. The
//! local vault keeps its secrets in a file of its own, within a folder of the user alone.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::{DeleteAnswer, Secret, delete_is_done, secret_from_lookup};

/// The program of `libsecret-tools`.
const TOOL: &str = "secret-tool";
/// A path of the program of the caller, which the tests point at a stand-in. A path set
/// here is trusted as the whole answer: the session check is for a machine's own tool.
const TOOL_PATH: &str = "ARRO_SECRET_TOOL";
/// The file of the local vault of the caller, which the tests name so that no test reads or
/// writes the vault of a user. A path set here is the whole answer as well.
const VAULT_PATH: &str = "ARRO_SECRETS_FILE";
/// How long one call of the tool may take before it is killed.
const TIMEOUT: Duration = Duration::from_secs(10);
/// How often a waiting call checks whether the tool has finished.
const TICK: Duration = Duration::from_millis(10);

fn program() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(TOOL_PATH) {
        return Some(PathBuf::from(path));
    }
    let path = std::env::var_os("PATH")?;
    for folder in std::env::split_paths(&path) {
        let candidate = folder.join(TOOL);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn has_session() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|address| !address.is_empty())
}

fn missing(message: &str) -> String {
    format!("{message} Install the `libsecret-tools` package for the Secret Service.")
}

/// The tool a caller named outright, which is the whole answer: a test or a build points it
/// at its own stand-in, and a missing file there is an error rather than a reason to fall
/// back to the local vault.
fn forced_tool() -> Option<PathBuf> {
    std::env::var_os(TOOL_PATH).map(PathBuf::from)
}

/// Whether the caller named the local vault itself, which is the whole answer as well.
fn forced_vault() -> bool {
    forced_tool().is_none() && std::env::var_os(VAULT_PATH).is_some_and(|path| !path.is_empty())
}

pub fn available() -> Result<(), String> {
    if let Some(path) = forced_tool() {
        // A path the caller named is the whole answer: a missing file is the failure of a
        // stand-in, never a reason to keep the password somewhere else.
        if !path.is_file() {
            return Err(missing("The `secret-tool` program is not a file."));
        }
        return Ok(());
    }
    if forced_vault() {
        return vault::ready();
    }
    if program().is_some() && has_session() {
        return Ok(());
    }
    // No tool, no session of D-Bus, or neither: the local vault of the product keeps the
    // password, and its path is the only thing left that could be unavailable.
    vault::ready()
}

pub fn store(service: &str, account: &str, secret: &Secret) -> Result<(), String> {
    if let Some(tool) = forced_tool() {
        return store_in_tool(&tool, service, account, secret);
    }
    if forced_vault() {
        return vault::store(service, account, secret);
    }
    let Some(tool) = program() else {
        return vault::store(service, account, secret);
    };
    match store_in_tool(&tool, service, account, secret) {
        Ok(()) => {
            // A copy that an earlier fallback left is not the password any more.
            let _ = vault::delete(service, account);
            Ok(())
        }
        Err(tool_error) => vault::store(service, account, secret).map_err(|vault_error| {
            format!("{tool_error} The local password vault could not keep it either: {vault_error}")
        }),
    }
}

fn store_in_tool(tool: &Path, service: &str, account: &str, secret: &Secret) -> Result<(), String> {
    let label = format!("{service} ({account})");
    let arguments = [
        "store".to_owned(),
        format!("--label={label}"),
        "service".to_owned(),
        service.to_owned(),
        "account".to_owned(),
        account.to_owned(),
    ];
    run(tool, &arguments, Some(secret.expose().as_bytes()))?;
    Ok(())
}

pub fn load(service: &str, account: &str) -> Option<Secret> {
    if let Some(tool) = forced_tool() {
        return load_from_tool(&tool, service, account);
    }
    if forced_vault() {
        return vault::load(service, account);
    }
    if let Some(tool) = program()
        && let Some(secret) = load_from_tool(&tool, service, account)
    {
        return Some(secret);
    }
    vault::load(service, account)
}

fn load_from_tool(tool: &Path, service: &str, account: &str) -> Option<Secret> {
    let arguments = [
        "lookup".to_owned(),
        "service".to_owned(),
        service.to_owned(),
        "account".to_owned(),
        account.to_owned(),
    ];
    let answer = run(tool, &arguments, None).ok()?;
    secret_from_lookup(&answer)
}

pub fn delete(service: &str, account: &str) -> Result<(), String> {
    if let Some(tool) = forced_tool() {
        return delete_from_tool(&tool, service, account);
    }
    if forced_vault() {
        return vault::delete(service, account).map(|_| ());
    }
    let Some(tool) = program() else {
        return vault::delete(service, account).map(|_| ());
    };
    match delete_from_tool(&tool, service, account) {
        Ok(()) => {
            let _ = vault::delete(service, account);
            Ok(())
        }
        // A store that the tool could not reach may have kept the password in the vault:
        // an entry removed there is a delete that did its work.
        Err(tool_error) => match vault::delete(service, account) {
            Ok(true) => Ok(()),
            _ => Err(tool_error),
        },
    }
}

fn delete_from_tool(tool: &Path, service: &str, account: &str) -> Result<(), String> {
    let arguments = [
        "clear".to_owned(),
        "service".to_owned(),
        service.to_owned(),
        "account".to_owned(),
        account.to_owned(),
    ];
    let ended = execute(tool, &arguments, None)?;
    let answer = DeleteAnswer::Program {
        code: ended.status.code(),
        stderr: String::from_utf8_lossy(&ended.stderr).into_owned(),
    };
    if delete_is_done(answer) {
        Ok(())
    } else {
        Err(ended.failure())
    }
}

/// A call of the tool that ended, with what it wrote: the caller decides what a failure
/// means, because `delete` treats one of them as done and no other call does.
struct Ended {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Ended {
    /// The text of a call that failed: the code and the words of the tool, which name the
    /// reason for the user. `secret-tool` never writes a secret to its error stream.
    fn failure(&self) -> String {
        let code = self.status.code().unwrap_or(-1);
        let stderr = String::from_utf8_lossy(&self.stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            format!("The `secret-tool` program ended with code {code}.")
        } else {
            format!("The `secret-tool` program ended with code {code}: {stderr}")
        }
    }
}

/// Starts the tool, writes the secret to its standard input, and waits for it with a
/// timeout. The output and the error of the tool are read on their own threads, so a
/// program that writes more than a pipe holds cannot block this call.
fn execute(tool: &Path, arguments: &[String], input: Option<&[u8]>) -> Result<Ended, String> {
    let mut child = Command::new(tool)
        .args(arguments)
        // The caller tells a missing entry from a failure by the words of the error
        // stream, so the tool is asked for the untranslated words of the C locale.
        .env("LC_ALL", "C")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            missing(&format!(
                "The `secret-tool` program did not start: {error}."
            ))
        })?;
    let stdout = child
        .stdout
        .take()
        .map(|mut stream| thread_reader(move || read_all(&mut stream)));
    let stderr = child
        .stderr
        .take()
        .map(|mut stream| thread_reader(move || read_all(&mut stream)));
    let writer = input.map(|bytes| {
        let bytes = bytes.to_vec();
        child.stdin.take().map(|mut stream| {
            thread_reader(move || {
                // The tool reads the secret up to the end of the stream, then stores it.
                let _ = stream.write_all(&bytes);
            })
        })
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(missing(&format!(
                    "The `secret-tool` program could not be awaited: {error}."
                )));
            }
        }
        if started.elapsed() >= TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(missing("The `secret-tool` program did not answer in time."));
        }
        std::thread::sleep(TICK);
    };
    if let Some(writer) = writer.flatten() {
        let _ = writer.join();
    }
    let stdout = stdout
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    let stderr = stderr
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    Ok(Ended {
        status,
        stdout,
        stderr,
    })
}

/// A call of the tool that must succeed for the answer to matter.
fn run(tool: &Path, arguments: &[String], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let ended = execute(tool, arguments, input)?;
    if ended.status.success() {
        Ok(ended.stdout)
    } else {
        Err(ended.failure())
    }
}

/// A thread whose result the caller waits for, and never the answer of a panic.
fn thread_reader<T: Send + 'static>(
    read: impl FnOnce() -> T + Send + 'static,
) -> std::thread::JoinHandle<T> {
    std::thread::spawn(read)
}

fn read_all(stream: &mut impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    bytes
}

/// The local vault: the store of a machine without the Secret Service, whether it has no
/// `secret-tool` or no session of D-Bus. One binary file of the product folder keeps the
/// secrets of every connection. Each file carries a mask of its own, so a password never
/// lies in it as the text that a `grep` or a `cat` of the file would show. The mask is no
/// cipher: the file is protected by the permissions of the user alone, which is all a store
/// of the desktop gives when it is not there.
mod vault {
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    use super::Secret;

    /// What the file starts with, so that a file of another kind is never read as a vault.
    const MAGIC: &[u8] = b"ARRO-SECRETS-V1\n";
    /// The size of the mask of one file.
    const MASK: usize = 32;
    /// The name of the vault in the folder of the product.
    const FILE: &str = "secrets.vault";

    type Entry = (String, String, Vec<u8>);

    /// Whether the file of the vault can be written: its folder is made private on the way.
    pub(super) fn ready() -> Result<(), String> {
        ensured_path().map(|_| ())
    }

    pub(super) fn store(service: &str, account: &str, secret: &Secret) -> Result<(), String> {
        let path = ensured_path()?;
        let mut entries = read_for_store(&path)?;
        entries.retain(|(known_service, known_account, _)| {
            !(known_service == service && known_account == account)
        });
        entries.push((
            service.to_owned(),
            account.to_owned(),
            secret.expose().as_bytes().to_vec(),
        ));
        write(&path, &entries)
    }

    pub(super) fn load(service: &str, account: &str) -> Option<Secret> {
        let path = path().ok()?;
        read(&path)
            .into_iter()
            .find(|(known_service, known_account, _)| {
                known_service == service && known_account == account
            })
            .and_then(|(_, _, value)| std::str::from_utf8(&value).ok().map(Secret::new))
    }

    /// Removes the entry and reports whether the vault held it; an absent file or entry is
    /// not an error.
    pub(super) fn delete(service: &str, account: &str) -> Result<bool, String> {
        let path = path()?;
        if !path.is_file() {
            return Ok(false);
        }
        let mut entries = read(&path);
        let before = entries.len();
        entries.retain(|(known_service, known_account, _)| {
            !(known_service == service && known_account == account)
        });
        if entries.len() == before {
            return Ok(false);
        }
        write(&path, &entries)?;
        Ok(true)
    }

    /// The file of the vault: the one the variable names, or `secrets.vault` in the folder
    /// of the product. A read of a machine that never stored a password makes no folder.
    fn path() -> Result<PathBuf, String> {
        if let Some(path) = std::env::var_os(super::VAULT_PATH).filter(|path| !path.is_empty()) {
            return Ok(PathBuf::from(path));
        }
        Ok(base::app::folder("APPDATA").join(FILE))
    }

    /// [`path`] with the folder of the file in place, for a call that writes.
    fn ensured_path() -> Result<PathBuf, String> {
        let path = path()?;
        let Some(folder) = path.parent() else {
            return Ok(path);
        };
        if std::env::var_os(super::VAULT_PATH).is_some_and(|path| !path.is_empty()) {
            fs::create_dir_all(folder).map_err(|error| {
                format!("The folder of the local password vault could not be created: {error}")
            })?;
        } else {
            private_folder(folder)?;
        }
        Ok(path)
    }

    /// Makes the folder of the product private to the user, as the store of a desktop is.
    pub(super) fn private_folder(folder: &Path) -> Result<(), String> {
        if !folder.is_dir() {
            if let Some(parent) = folder.parent() {
                fs::create_dir_all(parent).map_err(|error| {
                    format!("The folder of the local password vault could not be created: {error}")
                })?;
            }
            fs::create_dir(folder).map_err(|error| {
                format!("The folder of the local password vault could not be created: {error}")
            })?;
        }
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).map_err(|error| {
            format!("The folder of the local password vault could not be protected: {error}")
        })
    }

    /// The entries of the file, or none when it is absent or damaged: a damaged vault costs
    /// the passwords that were in it, which the next store replaces, and never stops a
    /// connection from being saved.
    fn read(path: &Path) -> Vec<Entry> {
        let Ok(bytes) = fs::read(path) else {
            return Vec::new();
        };
        decode(&bytes).unwrap_or_default()
    }

    /// The entries of the file for a call that writes the whole file back. A file that
    /// exists but cannot be read is an error rather than an empty list, so that a call of a
    /// short moment does not throw away the passwords that are still there.
    fn read_for_store(path: &Path) -> Result<Vec<Entry>, String> {
        match fs::read(path) {
            Ok(bytes) => Ok(decode(&bytes).unwrap_or_default()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(format!(
                "The local password vault could not be read: {error}"
            )),
        }
    }

    /// Replaces the file through a temporary file of the same folder, so that a machine
    /// that stops in the middle leaves the old vault whole.
    fn write(path: &Path, entries: &[Entry]) -> Result<(), String> {
        static TEMPORARY: AtomicU64 = AtomicU64::new(0);
        let serial = TEMPORARY.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let folder = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let temporary = folder.join(format!(
            ".secrets-{}-{stamp}-{serial}.tmp",
            std::process::id()
        ));
        let written = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&encode(entries))?;
            file.sync_all()
        })();
        if let Err(error) = written {
            let _ = fs::remove_file(&temporary);
            return Err(format!(
                "The local password vault could not be written: {error}"
            ));
        }
        if let Err(error) = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600)) {
            let _ = fs::remove_file(&temporary);
            return Err(format!(
                "The local password vault could not be protected: {error}"
            ));
        }
        fs::rename(&temporary, path).map_err(|error| {
            let _ = fs::remove_file(&temporary);
            format!("The local password vault could not be replaced: {error}")
        })
    }

    fn encode(entries: &[Entry]) -> Vec<u8> {
        let mask = random_mask();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&mask);
        bytes.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        let mut stream = Mask::new(&mask);
        for (service, account, secret) in entries {
            bytes.extend_from_slice(&(service.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&(account.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&(secret.len() as u32).to_le_bytes());
            bytes.extend_from_slice(service.as_bytes());
            bytes.extend_from_slice(account.as_bytes());
            bytes.extend(secret.iter().map(|byte| byte ^ stream.next()));
        }
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Vec<Entry>> {
        let rest = bytes.strip_prefix(MAGIC)?;
        let (mask, mut rest) = rest.split_at_checked(MASK)?;
        let (count, tail) = read_u32(rest)?;
        rest = tail;
        let mut stream = Mask::new(mask);
        let mut entries = Vec::new();
        for _ in 0..count {
            let (service_length, tail) = read_u32(rest)?;
            let (account_length, tail) = read_u32(tail)?;
            let (secret_length, tail) = read_u32(tail)?;
            let (service, tail) = tail.split_at_checked(service_length as usize)?;
            let (account, tail) = tail.split_at_checked(account_length as usize)?;
            let (secret, tail) = tail.split_at_checked(secret_length as usize)?;
            entries.push((
                String::from_utf8(service.to_vec()).ok()?,
                String::from_utf8(account.to_vec()).ok()?,
                secret.iter().map(|byte| byte ^ stream.next()).collect(),
            ));
            rest = tail;
        }
        rest.is_empty().then_some(entries)
    }

    fn read_u32(bytes: &[u8]) -> Option<(u32, &[u8])> {
        let (head, tail) = bytes.split_at_checked(4)?;
        Some((u32::from_le_bytes(head.try_into().ok()?), tail))
    }

    /// The bytes that hide the secrets of one file: the mask of the file seeds a small
    /// generator, so the same password never writes the same bytes twice.
    struct Mask {
        state: u64,
        block: [u8; 8],
        index: usize,
    }

    impl Mask {
        fn new(mask: &[u8]) -> Self {
            let mut state = 0xcbf2_9ce4_8422_2325u64;
            for &byte in mask {
                state ^= u64::from(byte);
                state = state.wrapping_mul(0x0000_0100_0000_01b3);
            }
            Self {
                state,
                block: [0; 8],
                index: 8,
            }
        }

        fn next(&mut self) -> u8 {
            if self.index == self.block.len() {
                self.state ^= self.state >> 12;
                self.state ^= self.state << 25;
                self.state ^= self.state >> 27;
                self.block = self.state.wrapping_mul(0x2545_f491_4f6c_dd1d).to_le_bytes();
                self.index = 0;
            }
            let byte = self.block[self.index];
            self.index += 1;
            byte
        }
    }

    fn random_mask() -> [u8; MASK] {
        let mut mask = [0u8; MASK];
        if let Ok(mut source) = File::open("/dev/urandom")
            && source.read_exact(&mut mask).is_ok()
        {
            return mask;
        }
        // A machine without `/dev/urandom` still gets a mask of its own from the clock and
        // the process, which keeps a password out of the clear of a grep just as well.
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or(0);
        let mut state = stamp ^ u64::from(std::process::id()) ^ 0x9e37_79b9_7f4a_7c15;
        for byte in &mut mask {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            *byte = (state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u8;
        }
        mask
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::{Mutex, MutexGuard};

    use super::*;

    /// The variable of the test program is global to the process, so the tests of the
    /// stand-in run one at a time.
    static LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Points the module at a stand-in for the time of one test, and puts the variable
    /// back even when an assertion fails.
    struct ToolPath;

    impl ToolPath {
        fn set(path: &std::path::Path) -> Self {
            // SAFETY: the lock of this module keeps every test of the variable apart.
            unsafe { std::env::set_var(TOOL_PATH, path) };
            Self
        }
    }

    impl Drop for ToolPath {
        fn drop(&mut self) {
            // SAFETY: the lock of this module keeps every test of the variable apart.
            unsafe { std::env::remove_var(TOOL_PATH) };
        }
    }

    /// Names the file of the local vault for the time of one test, and takes the direct
    /// path of the tool away, so the test never reaches a real store. Both variables go
    /// back even when an assertion fails.
    struct VaultFile {
        file: Option<std::ffi::OsString>,
        tool: Option<std::ffi::OsString>,
    }

    impl VaultFile {
        fn set(path: &std::path::Path) -> Self {
            let file = std::env::var_os(VAULT_PATH);
            let tool = std::env::var_os(TOOL_PATH);
            // SAFETY: the lock of this module keeps every test of the variables apart.
            unsafe {
                std::env::set_var(VAULT_PATH, path);
                std::env::remove_var(TOOL_PATH);
            }
            Self { file, tool }
        }
    }

    impl Drop for VaultFile {
        fn drop(&mut self) {
            // SAFETY: the lock of this module keeps every test of the variables apart.
            unsafe {
                match self.file.take() {
                    Some(file) => std::env::set_var(VAULT_PATH, file),
                    None => std::env::remove_var(VAULT_PATH),
                }
                if let Some(tool) = self.tool.take() {
                    std::env::set_var(TOOL_PATH, tool);
                }
            }
        }
    }

    /// A `secret-tool` that writes its arguments and its standard input into a folder
    /// of the test, and answers `lookup` with a text of the test.
    fn stand_in(folder: &std::path::Path, answer: &str) -> PathBuf {
        let script = folder.join("secret-tool");
        let args = folder.join("args");
        let input = folder.join("input");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 printf '%s\\n' \"$@\" > '{}'\n\
                 cat > '{}'\n\
                 if [ \"$1\" = lookup ]; then printf '%s\\n' '{}'; fi\n\
                 exit 0\n",
                args.display(),
                input.display(),
                answer
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&script).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&script, permissions).unwrap();
        }
        script
    }

    #[test]
    fn store_sends_the_arguments_and_the_secret_on_the_standard_input() {
        let _guard = lock();
        let folder = test_support::TempDir::new("secret-tool-store");
        let script = stand_in(folder.path(), "");
        let _tool = ToolPath::set(&script);
        let secret = Secret::new("hunter2");

        store("Arro/database/owners", "sa", &secret).unwrap();

        let args = fs::read_to_string(folder.path().join("args")).unwrap();
        let lines: Vec<&str> = args.lines().collect();
        assert_eq!(lines[0], "store");
        // One argument of `--label=`, as `secret-tool store --label='Label' attribute value`
        // takes it, so the spaces of the label never split it.
        assert_eq!(lines[1], "--label=Arro/database/owners (sa)");
        assert_eq!(
            &lines[2..],
            ["service", "Arro/database/owners", "account", "sa"]
        );
        assert!(
            !args.contains("hunter2"),
            "the password is not an argument: {args}"
        );
        let input = fs::read_to_string(folder.path().join("input")).unwrap();
        assert_eq!(input, "hunter2");
    }

    #[test]
    fn lookup_reads_the_secret_and_clear_asks_for_the_same_entry() {
        let _guard = lock();
        let folder = test_support::TempDir::new("secret-tool-load");
        let script = stand_in(folder.path(), "from-the-store");
        let _tool = ToolPath::set(&script);

        let loaded = load("Arro/database/owners", "sa").expect("the stand-in answers");
        assert_eq!(loaded.expose(), "from-the-store");
        let args = fs::read_to_string(folder.path().join("args")).unwrap();
        assert_eq!(
            args.lines().collect::<Vec<_>>(),
            ["lookup", "service", "Arro/database/owners", "account", "sa"]
        );

        delete("Arro/database/owners", "sa").unwrap();
        let args = fs::read_to_string(folder.path().join("args")).unwrap();
        assert_eq!(
            args.lines().collect::<Vec<_>>(),
            ["clear", "service", "Arro/database/owners", "account", "sa"]
        );
    }

    #[test]
    fn a_missing_tool_names_the_package_to_install() {
        let _guard = lock();
        let folder = test_support::TempDir::new("secret-tool-missing");
        let _tool = ToolPath::set(&folder.path().join("no-such-secret-tool"));
        let error = available().unwrap_err();
        assert!(error.contains("libsecret-tools"), "{error}");
    }

    /// Puts a folder first in `PATH` and clears the direct path of the tool, so `program`
    /// has to find the stand-in through the search path. Both variables go back even when
    /// an assertion fails.
    #[cfg(target_os = "linux")]
    struct SearchPath {
        path: Option<std::ffi::OsString>,
        tool: Option<std::ffi::OsString>,
    }

    #[cfg(target_os = "linux")]
    impl SearchPath {
        fn set(folder: &std::path::Path) -> Self {
            let path = std::env::var_os("PATH");
            let tool = std::env::var_os(TOOL_PATH);
            let mut folders = vec![folder.to_path_buf()];
            if let Some(value) = &path {
                folders.extend(std::env::split_paths(value));
            }
            let search = std::env::join_paths(folders).expect("a search path of the test");
            // SAFETY: the lock of this module keeps every test of the variables apart.
            unsafe {
                std::env::set_var("PATH", search);
                std::env::remove_var(TOOL_PATH);
            }
            Self { path, tool }
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for SearchPath {
        fn drop(&mut self) {
            // SAFETY: the lock of this module keeps every test of the variables apart.
            unsafe {
                match self.path.take() {
                    Some(path) => std::env::set_var("PATH", path),
                    None => std::env::remove_var("PATH"),
                }
                if let Some(tool) = self.tool.take() {
                    std::env::set_var(TOOL_PATH, tool);
                }
            }
        }
    }

    /// A `secret-tool` that writes the locale of the call into a folder of the test and
    /// ends with `code`, saying `stderr`. The script uses the builtins of the shell alone,
    /// so the search path of the test may stay the one of the machine.
    #[cfg(target_os = "linux")]
    fn failing_stand_in(folder: &std::path::Path, code: i32, stderr: &str) -> PathBuf {
        let script = folder.join(TOOL);
        let locale = folder.join("locale");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 printf '%s' \"$LC_ALL\" > '{}'\n\
                 printf '%s\\n' '{stderr}' >&2\n\
                 exit {code}\n",
                locale.display()
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&script).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&script, permissions).unwrap();
        }
        script
    }

    /// `secret-tool clear` may end with a failure when the store has nothing to remove,
    /// and the module promises that an absent entry is not an error.
    #[cfg(target_os = "linux")]
    #[test]
    fn clear_of_an_absent_entry_is_not_an_error() {
        let _guard = lock();
        let folder = test_support::TempDir::new("secret-tool-clear-absent");
        failing_stand_in(
            folder.path(),
            1,
            "clear: No such secret item at path /org/freedesktop/secrets/collection/login/7",
        );
        let _path = SearchPath::set(folder.path());

        delete("Arro/database/owners", "sa").unwrap();

        let locale = fs::read_to_string(folder.path().join("locale")).unwrap();
        assert_eq!(locale, "C", "the words of the tool are read untranslated");
    }

    /// Every other failure of the tool stays an error and carries its own words.
    #[cfg(target_os = "linux")]
    #[test]
    fn clear_that_failed_for_another_reason_is_an_error() {
        let _guard = lock();
        let folder = test_support::TempDir::new("secret-tool-clear-failed");
        failing_stand_in(
            folder.path(),
            1,
            "clear: Cannot autolaunch D-Bus without X11 $DISPLAY",
        );
        let _path = SearchPath::set(folder.path());

        let error = delete("Arro/database/owners", "sa").unwrap_err();
        assert!(error.contains("code 1"), "{error}");
        assert!(error.contains("Cannot autolaunch D-Bus"), "{error}");
    }

    /// The local vault takes the place of the tool of a machine that has none: a password
    /// survives a rewrite of the file, a replaced entry wins, and a delete of the last entry
    /// leaves nothing to read.
    #[test]
    fn the_local_vault_keeps_a_secret_over_a_rewrite_and_a_delete() {
        let _guard = lock();
        let folder = test_support::TempDir::new("secrets-vault-keep");
        let _file = VaultFile::set(&folder.path().join("secrets.vault"));

        store("Arro/database/owners", "sa", &Secret::new("hunter2")).unwrap();
        assert_eq!(
            load("Arro/database/owners", "sa").map(|secret| secret.expose().to_owned()),
            Some("hunter2".to_owned())
        );

        store("Arro/database/orders", "sa", &Secret::new("other")).unwrap();
        store("Arro/database/owners", "sa", &Secret::new("replaced")).unwrap();
        assert_eq!(
            load("Arro/database/owners", "sa").map(|secret| secret.expose().to_owned()),
            Some("replaced".to_owned()),
            "a store replaces the secret of the same entry"
        );
        assert_eq!(
            load("Arro/database/orders", "sa").map(|secret| secret.expose().to_owned()),
            Some("other".to_owned()),
            "another entry stays"
        );

        delete("Arro/database/owners", "sa").unwrap();
        assert!(load("Arro/database/owners", "sa").is_none());
        assert!(
            load("Arro/database/orders", "sa").is_some(),
            "a delete takes one entry alone"
        );
        delete("Arro/database/owners", "sa").unwrap();
        assert!(
            load("Arro/database/owners", "sa").is_none(),
            "a delete of an absent entry is not an error"
        );

        delete("Arro/database/orders", "sa").unwrap();
        assert!(load("Arro/database/orders", "sa").is_none());
    }

    /// The file of the vault hides the password behind the mask of the file, so a `grep` or
    /// a `cat` of it never shows the text the user typed.
    #[test]
    fn the_local_vault_keeps_no_password_in_the_clear() {
        let _guard = lock();
        let folder = test_support::TempDir::new("secrets-vault-clear");
        let path = folder.path().join("secrets.vault");
        let _file = VaultFile::set(&path);
        let password = "hunter2-in-the-clear";

        store("Arro/database/owners", "sa", &Secret::new(password)).unwrap();

        let bytes = fs::read(&path).unwrap();
        let needle: &[u8] = password.as_bytes();
        assert!(
            !bytes.windows(needle.len()).any(|window| window == needle),
            "the password is not in the file as the text of the user"
        );
    }

    /// The file of the vault belongs to the user alone.
    #[test]
    fn the_local_vault_file_is_private() {
        use std::os::unix::fs::PermissionsExt;

        let _guard = lock();
        let folder = test_support::TempDir::new("secrets-vault-mode");
        let path = folder.path().join("secrets.vault");
        let _file = VaultFile::set(&path);

        store("Arro/database/owners", "sa", &Secret::new("hunter2")).unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the file is readable by its user alone");
    }

    /// The folder of the product is closed to every other user as well.
    #[test]
    fn the_local_vault_folder_is_private() {
        use std::os::unix::fs::PermissionsExt;

        let _guard = lock();
        let folder = test_support::TempDir::new("secrets-vault-folder");
        let product = folder.path().join("Arro");

        vault::private_folder(&product).unwrap();

        let mode = fs::metadata(&product).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "the folder is closed to every other user");
    }

    /// A file the caller names is enough on its own: the password is available without the
    /// program and without a session of D-Bus.
    #[test]
    fn the_local_vault_makes_the_password_storage_available() {
        let _guard = lock();
        let folder = test_support::TempDir::new("secrets-vault-available");
        let _file = VaultFile::set(&folder.path().join("secrets.vault"));

        available().unwrap();
    }
}
