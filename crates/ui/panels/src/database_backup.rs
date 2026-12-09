//! Dump and restore of a database as DataGrip offers them: `pg_dump`, `pg_restore`,
//! `psql`, `mysqldump` and `mysql` with their usual options, a preview of the command
//! without the password, and the output of a run as it comes.
//!
//! The tool starts on a thread of its own and the window reads its output through a
//! channel: a slow dump never holds a frame. Cancel ends the process together with the
//! programs it started. A product without a command-line tool, such as H2 or SQLite, says
//! that its `.sql` file runs in the Database console instead.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use database::{
    BackupCommand, BackupTool, DriverKind, DumpFormat, DumpOptions, RestoreOptions, Source,
    SourceId, build_dump_command, build_restore_command, default_dump_tool, default_restore_tool,
    find_cli_tool, service_of,
};
use futures_channel::mpsc::UnboundedSender;
use futures_util::StreamExt;
use proc_sup::ProcessSpec;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_panel::{ActiveDatabase, ActivePasswords};

/// The width of the dialog.
const WIDTH: f32 = 760.;
/// The column of the labels of the form.
const LABEL_WIDTH: f32 = 120.;
/// The height of the list of sources: three rows of the tree.
const SOURCE_HEIGHT: f32 = ROW_HEIGHT * 3. + 2.;
/// The height of the output of a run.
const LOG_HEIGHT: f32 = 160.;
/// How many lines of the output the dialog keeps. A dump that writes more keeps its end.
const LOG_LINES: usize = 4000;
/// How often the thread that reads the output looks whether the tool has ended.
const POLL: Duration = Duration::from_millis(40);
/// How long the dialog waits for the output of a tool that has ended, so that the last
/// lines reach the log.
const AFTER_EXIT: Duration = Duration::from_secs(2);

/// What the dialog does with the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackupMode {
    Dump,
    Restore,
}

impl BackupMode {
    fn title(self) -> &'static str {
        match self {
            Self::Dump => "Dump / Backup Database",
            Self::Restore => "Restore Database from Backup",
        }
    }
}

/// The field of the dialog that takes the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Tool,
    File,
}

/// The options of the form, which the rows name in their selectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackupFlag {
    Clean,
    IfExists,
    NoOwner,
    SchemaOnly,
    DataOnly,
    SingleTransaction,
}

impl BackupFlag {
    fn key(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::IfExists => "if-exists",
            Self::NoOwner => "no-owner",
            Self::SchemaOnly => "schema-only",
            Self::DataOnly => "data-only",
            Self::SingleTransaction => "single-transaction",
        }
    }
}

/// The outcome of the last run, as the status line shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Status {
    /// Whether the run ended well or is still going.
    good: bool,
    text: String,
}

/// One line of a tool or the end of the run, as the background thread sends them.
enum BackupEvent {
    Line(String),
    Finished { code: Option<i32>, cancelled: bool },
}

/// A line of the output or the end of one stream of the tool.
enum Worker {
    Line(String),
    Done,
}

/// The dialog over the window: the source, the tool, the file, the options, the preview
/// of the command and the log of the run.
pub(crate) struct DatabaseBackupDialog {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The focus the window had when the dialog opened: the tree or the editor.
    return_focus: Option<FocusHandle>,
    mode: BackupMode,
    sources: Vec<Source>,
    /// The index of the source in `sources`.
    selected: usize,
    tool: TextField,
    file: TextField,
    active: Field,
    format: DumpFormat,
    clean: bool,
    if_exists: bool,
    no_owner: bool,
    schema_only: bool,
    data_only: bool,
    single_transaction: bool,
    /// Whether a background thread still sends: a tool that runs.
    running: bool,
    /// The flag that ends the running process.
    cancel: Option<Arc<AtomicBool>>,
    log: VecDeque<String>,
    log_scroll: ScrollHandle,
    sources_scroll: ScrollHandle,
    status: Option<Status>,
}

impl DatabaseBackupDialog {
    fn show(
        mode: BackupMode,
        source: Option<SourceId>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let sources = cx
            .try_global::<ActiveDatabase>()
            .map(|active| active.0.read(cx).sources())
            .unwrap_or_default();
        let root = workspace.root().to_path_buf();
        let selected = source
            .as_ref()
            .and_then(|source| sources.iter().position(|known| &known.id == source))
            .unwrap_or(0);
        let (tool, file) = initial_choice(mode, &sources, selected, &root);
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let view = cx.new(|cx| Self {
            workspace: weak,
            focus: cx.focus_handle(),
            return_focus,
            mode,
            sources,
            selected,
            tool,
            file,
            active: Field::File,
            format: DumpFormat::default(),
            clean: false,
            if_exists: false,
            no_owner: false,
            schema_only: false,
            data_only: false,
            single_transaction: false,
            running: false,
            cancel: None,
            log: VecDeque::new(),
            log_scroll: ScrollHandle::new(),
            sources_scroll: ScrollHandle::new(),
            status: None,
        });
        view.update(cx, |dialog, cx| dialog.look_for_tool(cx));
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn selected_source(&self) -> Option<&Source> {
        self.sources.get(self.selected)
    }

    /// The tool the mode and the file of the source call for, when the product has one.
    fn wanted_tool(&self, source: &Source) -> Option<BackupTool> {
        match self.mode {
            BackupMode::Dump => default_dump_tool(source.kind),
            BackupMode::Restore => {
                default_restore_tool(source.kind, Path::new(self.file.text.trim()))
            }
        }
    }

    /// The program of a run: the path the user typed, or the name of the tool on `PATH`.
    fn program(&self, source: &Source) -> PathBuf {
        let typed = self.tool.text.trim();
        if !typed.is_empty() {
            return PathBuf::from(typed);
        }
        self.wanted_tool(source)
            .map(|tool| PathBuf::from(tool.executable_name()))
            .unwrap_or_default()
    }

    /// The command the Run button starts, or the reason it cannot start. The password is
    /// not a part of it: it goes into the environment of the process only.
    fn command(&self, source: &Source) -> Result<BackupCommand, String> {
        let tool_path = self.program(source);
        let file = PathBuf::from(self.file.text.trim());
        match self.mode {
            BackupMode::Dump => build_dump_command(
                source,
                None,
                &DumpOptions {
                    tool_path,
                    file,
                    format: self.format,
                    clean: self.clean,
                    if_exists: self.if_exists,
                    no_owner: self.no_owner,
                    schema_only: self.schema_only,
                    data_only: self.data_only,
                    schema: None,
                },
            ),
            BackupMode::Restore => build_restore_command(
                source,
                None,
                &RestoreOptions {
                    tool_path,
                    file,
                    clean: self.clean,
                    if_exists: self.if_exists,
                    no_owner: self.no_owner,
                    single_transaction: self.single_transaction,
                },
            ),
        }
    }

    /// The text of the Command Preview field.
    fn preview(&self) -> String {
        let Some(source) = self.selected_source() else {
            return "Choose a data source.".to_owned();
        };
        if self.mode == BackupMode::Restore && jdbc_restore(source) {
            return jdbc_restore_hint(source);
        }
        match self.command(source) {
            Ok(command) => command.display_command(),
            Err(reason) => reason,
        }
    }

    /// Asks the system for the file of the tool or of the backup.
    fn browse(&mut self, field: Field, cx: &mut Context<Self>) {
        let prompt = match field {
            Field::Tool => match self.mode {
                BackupMode::Dump => "Choose the Dump Tool".to_owned(),
                BackupMode::Restore => "Choose the Restore Tool".to_owned(),
            },
            Field::File => match self.mode {
                BackupMode::Dump => "Choose the Backup File".to_owned(),
                BackupMode::Restore => "Choose the File to Restore".to_owned(),
            },
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                match field {
                    Field::Tool => {
                        this.tool = TextField::from_text(chosen.display().to_string());
                        this.active = Field::Tool;
                    }
                    Field::File => {
                        this.file = TextField::from_text(chosen.display().to_string());
                        this.active = Field::File;
                        this.file_edited(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A new file: its suffix chooses the format of a dump, and on a restore it chooses
    /// between `psql` and `pg_restore`.
    fn file_edited(&mut self, cx: &mut Context<Self>) {
        let file = PathBuf::from(self.file.text.trim());
        match self.mode {
            BackupMode::Dump => {
                if let Some(format) = format_of(&file) {
                    self.format = format;
                }
            }
            BackupMode::Restore => {
                let wanted = self
                    .selected_source()
                    .and_then(|source| self.wanted_tool(source));
                if let Some(tool) = wanted
                    && !self.tool_matches(tool)
                {
                    self.reset_tool();
                    self.look_for_tool(cx);
                }
            }
        }
    }

    /// Whether the field already names `tool`, so that a file typed one character at a
    /// time does not search the machine on every key.
    fn tool_matches(&self, tool: BackupTool) -> bool {
        Path::new(self.tool.text.trim())
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.to_ascii_lowercase().contains(tool.title()))
    }

    /// Puts the name of the tool of the current source and file into the field.
    fn reset_tool(&mut self) {
        self.tool = self
            .selected_source()
            .and_then(|source| self.wanted_tool(source))
            .map(|tool| TextField::from_text(tool.executable_name()))
            .unwrap_or_default();
    }

    /// Finds the full path of the tool of the field, when it still holds the name of the
    /// default tool: a path the user typed stays as it is.
    fn look_for_tool(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.selected_source().cloned() else {
            return;
        };
        let Some(tool) = self.wanted_tool(&source) else {
            return;
        };
        let expected = tool.executable_name().to_owned();
        let (sender, receiver) = futures_channel::mpsc::unbounded();
        let spawned = std::thread::Builder::new()
            .name("database-backup-tool".into())
            .spawn(move || {
                let _ = sender.unbounded_send(find_cli_tool(tool));
            });
        if spawned.is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut receiver = receiver;
            let Some(found) = receiver.next().await else {
                return;
            };
            let Some(path) = found else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.tool.text.trim() == expected || this.tool.text.trim().is_empty() {
                    this.tool = TextField::from_text(path.display().to_string());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn select_source(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.sources.len() || index == self.selected {
            return;
        }
        self.selected = index;
        if self.mode == BackupMode::Dump {
            let file = self
                .selected_source()
                .cloned()
                .zip(self.root(cx))
                .map(|(source, root)| default_dump_file(&root, &source, self.format));
            if let Some(file) = file {
                self.file = TextField::from_text(file.display().to_string());
            }
        }
        self.reset_tool();
        self.look_for_tool(cx);
        self.status = None;
        cx.notify();
    }

    fn root(&self, cx: &mut Context<Self>) -> Option<PathBuf> {
        self.workspace
            .upgrade()
            .map(|workspace| workspace.read(cx).root().to_path_buf())
    }

    /// The file of a dump changes its suffix with the format, when it still has one of the
    /// suffixes the dialog offers.
    fn choose_format(&mut self, format: DumpFormat, cx: &mut Context<Self>) {
        self.format = format;
        let path = PathBuf::from(self.file.text.trim());
        if self.file.text.trim().is_empty() || format_of(&path).is_some() {
            let file = if self.file.text.trim().is_empty() {
                self.selected_source()
                    .cloned()
                    .zip(self.root(cx))
                    .map(|(source, root)| default_dump_file(&root, &source, format))
                    .unwrap_or_default()
            } else {
                path.with_extension(format.extension())
            };
            if !file.as_os_str().is_empty() {
                self.file = TextField::from_text(file.display().to_string());
            }
        }
        cx.notify();
    }

    fn toggle(&mut self, option: BackupFlag, cx: &mut Context<Self>) {
        match option {
            BackupFlag::Clean => {
                self.clean = !self.clean;
                if !self.clean {
                    // IF EXISTS is a part of a DROP, and without the DROP it means nothing.
                    self.if_exists = false;
                }
            }
            BackupFlag::IfExists => {
                self.if_exists = !self.if_exists;
                if self.if_exists {
                    self.clean = true;
                }
            }
            BackupFlag::NoOwner => self.no_owner = !self.no_owner,
            BackupFlag::SchemaOnly => {
                self.schema_only = !self.schema_only;
                if self.schema_only {
                    self.data_only = false;
                }
            }
            BackupFlag::DataOnly => {
                self.data_only = !self.data_only;
                if self.data_only {
                    self.schema_only = false;
                }
            }
            BackupFlag::SingleTransaction => {
                self.single_transaction = !self.single_transaction;
            }
        }
        cx.notify();
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let Some(source) = self.selected_source().cloned() else {
            self.set_error("Choose a data source.");
            cx.notify();
            return;
        };
        let file = self.file.text.trim().to_owned();
        if file.is_empty() {
            self.set_error("Choose the file of the backup.");
            cx.notify();
            return;
        }
        if self.mode == BackupMode::Restore && jdbc_restore(&source) {
            self.set_error(&jdbc_restore_hint(&source));
            cx.notify();
            return;
        }
        // The command is built once on this thread, so an address with no host or no
        // database shows its reason before a process starts. The line in the log is the
        // same preview the dialog shows: the password is not a part of it.
        let shown = match self.command(&source) {
            Ok(command) => command.display_command(),
            Err(reason) => {
                self.set_error(&reason);
                cx.notify();
                return;
            }
        };
        let mode = self.mode;
        let file_path = PathBuf::from(&file);
        let tool_path = self.program(&source);
        let dump_options = DumpOptions {
            tool_path: tool_path.clone(),
            file: file_path.clone(),
            format: self.format,
            clean: self.clean,
            if_exists: self.if_exists,
            no_owner: self.no_owner,
            schema_only: self.schema_only,
            data_only: self.data_only,
            schema: None,
        };
        let restore_options = RestoreOptions {
            tool_path: tool_path.clone(),
            file: file_path.clone(),
            clean: self.clean,
            if_exists: self.if_exists,
            no_owner: self.no_owner,
            single_transaction: self.single_transaction,
        };
        // `mysql` reads a script from its standard input, and the database is an argument.
        let stdin_file = (mode == BackupMode::Restore
            && tool_path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.to_ascii_lowercase().contains("mysql")))
        .then_some(file_path);
        // A saved password is read from the store of the machine in the thread below; a
        // test gives its own store here, so no test reads a password of a user. A password
        // the window holds only for the session is not a part of the store.
        let store = cx
            .try_global::<ActivePasswords>()
            .map(|store| store.0.clone())
            .unwrap_or_else(|| Arc::new(database::SystemPasswords));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = futures_channel::mpsc::unbounded();
        let worker_sender = sender.clone();
        let worker_cancel = cancel.clone();
        let worker_source = source.clone();
        let service = service_of(&worker_source.id);
        let account = worker_source.user.clone();
        let spawned = std::thread::Builder::new()
            .name("database-backup".into())
            .spawn(move || {
                let password = store.load(&service, &account);
                let command = match mode {
                    BackupMode::Dump => {
                        build_dump_command(&worker_source, password.as_ref(), &dump_options)
                    }
                    BackupMode::Restore => {
                        build_restore_command(&worker_source, password.as_ref(), &restore_options)
                    }
                };
                match command {
                    Ok(command) => run_process(command, stdin_file, worker_sender, worker_cancel),
                    Err(reason) => {
                        let _ = worker_sender.unbounded_send(BackupEvent::Line(reason));
                        let _ = worker_sender.unbounded_send(BackupEvent::Finished {
                            code: None,
                            cancelled: false,
                        });
                    }
                }
            });
        if spawned.is_err() {
            self.set_error("The backup could not start a background thread.");
            cx.notify();
            return;
        }
        self.cancel = Some(cancel);
        self.running = true;
        self.log.clear();
        self.log.push_back(format!("$ {shown}"));
        self.log_scroll.scroll_to_bottom();
        self.status = Some(Status {
            good: true,
            text: "Running…".to_owned(),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut receiver = receiver;
            while let Some(event) = receiver.next().await {
                if this.update(cx, |this, cx| this.event(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn event(&mut self, event: BackupEvent, cx: &mut Context<Self>) {
        match event {
            BackupEvent::Line(line) => {
                if self.log.len() == LOG_LINES {
                    self.log.pop_front();
                }
                self.log.push_back(line);
                self.log_scroll.scroll_to_bottom();
            }
            BackupEvent::Finished { code, cancelled } => {
                self.running = false;
                self.cancel = None;
                self.status = Some(if cancelled {
                    Status {
                        good: false,
                        text: "The backup was cancelled.".to_owned(),
                    }
                } else {
                    match code {
                        Some(0) => Status {
                            good: true,
                            text: "Finished.".to_owned(),
                        },
                        Some(code) => Status {
                            good: false,
                            text: format!("The tool stopped with exit code {code}."),
                        },
                        None => Status {
                            good: false,
                            text: "The tool stopped without an exit code.".to_owned(),
                        },
                    }
                });
            }
        }
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
            self.status = Some(Status {
                good: false,
                text: "Stopping…".to_owned(),
            });
            cx.notify();
        }
    }

    fn set_error(&mut self, reason: &str) {
        self.status = Some(Status {
            good: false,
            text: reason.to_owned(),
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn focus_field(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        self.active = field;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn field_mut(&mut self, field: Field) -> Option<&mut TextField> {
        match field {
            Field::Tool => Some(&mut self.tool),
            Field::File => Some(&mut self.file),
        }
    }

    fn type_into(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let field = self.active;
        let Some(text) = self.field_mut(field) else {
            return;
        };
        let before = text.text.clone();
        if !text.key_with_clipboard(event, false, cx) {
            return;
        }
        let changed = self
            .field_mut(field)
            .is_some_and(|text| text.text != before);
        if changed && field == Field::File {
            self.file_edited(cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn next_field(&mut self) {
        self.active = match self.active {
            Field::Tool => Field::File,
            Field::File => Field::Tool,
        };
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.close(window, cx);
            }
            "enter" => {
                cx.stop_propagation();
                self.run(cx);
            }
            "tab" => {
                cx.stop_propagation();
                self.next_field();
                cx.notify();
            }
            _ => self.type_into(event, cx),
        }
    }

    /// A field of the form: the border of the active field is the accent.
    fn field_view(&self, field: Field, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.active == field;
        let shown = match field {
            Field::Tool => self.tool.clone(),
            Field::File => self.file.clone(),
        };
        div()
            .id(("database-backup-field", field as usize))
            .debug_selector(move || match field {
                Field::Tool => "database-backup-tool".to_owned(),
                Field::File => "database-backup-file".to_owned(),
            })
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(0.))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(if active {
                theme.accent
            } else {
                theme.control_border
            })
            .overflow_hidden()
            .cursor_text()
            .text_color(theme.text)
            .children(text_field_children_named(
                FieldMouse::new(cx, move |this| this.field_mut(field)),
                "database-backup-field",
                &shown,
                theme.text,
                theme.text,
                theme.selection,
                theme.caret,
                TEXT_SMALL,
                active,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.focus_field(field, window, cx)
                }),
            )
    }

    /// The field with the button that asks the disk for a file.
    fn with_browse(
        &self,
        field: Field,
        input: Stateful<Div>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let selector = match field {
            Field::Tool => "database-backup-browse-tool",
            Field::File => "database-backup-browse-file",
        };
        let browse = dialog_button(selector, selector.to_owned(), "…", false, true, theme)
            .on_click(cx.listener(move |this, _, _, cx| this.browse(field, cx)));
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .child(div().flex_1().min_w(px(0.)).child(input))
            .child(browse)
    }

    fn source_list(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.sources.is_empty() {
            return div()
                .debug_selector(|| "database-backup-no-source".to_owned())
                .text_color(theme.text_muted)
                .child("The project has no data sources: add one in the Data Sources window.")
                .into_any_element();
        }
        let rows = self
            .sources
            .iter()
            .enumerate()
            .map(|(index, source)| {
                let selected = index == self.selected;
                div()
                    .id(("database-backup-source", index))
                    .debug_selector(move || format!("database-backup-source-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .h(px(ROW_HEIGHT))
                    .px(px(ROW_PADDING_X))
                    .rounded(px(ROW_RADIUS))
                    .cursor_pointer()
                    .when(selected, |this| this.bg(theme.selection))
                    .hover(move |style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_source(index, cx)))
                    .child(div().flex_1().min_w(px(0.)).child(source.name.clone()))
                    .child(
                        div()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_muted)
                            .child(source.kind.title()),
                    )
            })
            .collect::<Vec<_>>();
        scrollable(
            "database-backup-sources",
            &self.sources_scroll,
            div()
                .id("database-backup-sources-list")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.sources_scroll)
                .children(rows),
            theme,
            window,
            cx,
        )
        .into_any_element()
    }

    fn format_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let choices = DumpFormat::all()
            .into_iter()
            .enumerate()
            .map(|(index, format)| {
                let selected = self.format == format;
                let selector = format!("database-backup-format-{}", format.extension());
                div()
                    .id(("database-backup-format", index))
                    .debug_selector(move || selector.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(CONTROL_HEIGHT))
                    .px(px(SPACE_L))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(if selected {
                        theme.accent
                    } else {
                        theme.control_border
                    })
                    .when(selected, |this| this.bg(theme.selection))
                    .cursor_pointer()
                    .hover(move |style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_format(format, cx)))
                    .child(format.title())
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .children(choices)
    }

    fn option_row(
        &self,
        option: BackupFlag,
        label: &'static str,
        on: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        checkbox_row(
            format!("database-backup-option-{}", option.key()),
            label,
            on,
            theme,
        )
        .debug_selector(move || format!("database-backup-option-{}", option.key()))
        .on_click(cx.listener(move |this, _, _, cx| this.toggle(option, cx)))
    }

    fn options_view(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let mut rows = Vec::new();
        if self.mode == BackupMode::Dump {
            rows.push(
                form_row(LABEL_WIDTH, "Format", self.format_row(theme, cx), theme)
                    .into_any_element(),
            );
        }
        let mut options = vec![(BackupFlag::Clean, "Include DROP statements", self.clean)];
        options.push((BackupFlag::IfExists, "Add IF EXISTS", self.if_exists));
        options.push((BackupFlag::NoOwner, "No owner", self.no_owner));
        if self.mode == BackupMode::Dump {
            options.push((BackupFlag::SchemaOnly, "Schema only", self.schema_only));
            options.push((BackupFlag::DataOnly, "Data only", self.data_only));
        } else {
            options.push((
                BackupFlag::SingleTransaction,
                "Single transaction",
                self.single_transaction,
            ));
        }
        let boxes = options
            .into_iter()
            .map(|(option, label, on)| {
                self.option_row(option, label, on, theme, cx)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        rows.push(
            form_aligned(
                LABEL_WIDTH,
                div().flex().flex_wrap().gap(px(SPACE_M)).children(boxes),
            )
            .into_any_element(),
        );
        div().flex().flex_col().gap(px(SPACE_S)).children(rows)
    }

    fn preview_view(&self, theme: &Theme) -> Div {
        let preview = self.preview();
        let failed = self.selected_source().is_some_and(|source| {
            self.command(source).is_err()
                && !(self.mode == BackupMode::Restore && jdbc_restore(source))
        });
        let view = div()
            .id("database-backup-preview")
            .debug_selector(|| "database-backup-preview".to_owned())
            .w_full()
            .min_w(px(0.))
            .px(px(SPACE_M))
            .py(px(SPACE_S))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .bg(theme.popup_bg)
            .font_family(MONO_FONT)
            .text_size(px(TEXT_SMALL))
            .text_color(if failed { theme.text_muted } else { theme.code })
            .child(preview.clone());
        #[cfg(test)]
        let view = view.child(bounds_probe(
            "database-backup-preview-text",
            Some(preview.into()),
        ));
        div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("Command Preview"),
            )
            .child(view)
    }

    fn log_view(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lines = if self.log.is_empty() {
            vec![
                div()
                    .text_color(theme.text_muted)
                    .child("The output of the tool appears here.")
                    .into_any_element(),
            ]
        } else {
            self.log
                .iter()
                .map(|line| div().child(line.clone()).into_any_element())
                .collect()
        };
        let area = scrollable(
            "database-backup-log",
            &self.log_scroll,
            div()
                .id("database-backup-log-lines")
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.log_scroll)
                .font_family(MONO_FONT)
                .text_size(px(TEXT_SMALL))
                .text_color(theme.code)
                .children(lines),
            theme,
            window,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_muted)
                    .child("Output"),
            )
            .child(
                div()
                    .h(px(LOG_HEIGHT))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(theme.control_border)
                    .child(area),
            )
    }

    fn status_view(&self, theme: &Theme) -> Option<Div> {
        let status = self.status.as_ref()?;
        Some(
            div()
                .debug_selector(|| "database-backup-status".to_owned())
                .text_size(px(TEXT_SMALL))
                .text_color(if status.good {
                    theme.success
                } else {
                    theme.error
                })
                .child(status.text.clone()),
        )
    }

    fn buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let mut buttons = DialogButtons::new();
        if self.running {
            buttons = buttons.extra(
                dialog_button(
                    "database-backup-stop",
                    "database-backup-stop".to_owned(),
                    "Cancel Run",
                    false,
                    true,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            );
        }
        let run = dialog_button(
            "database-backup-run",
            "database-backup-run".to_owned(),
            "Run",
            true,
            !self.running,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.run(cx)));
        let cancel = dialog_button(
            "database-backup-close",
            "database-backup-close".to_owned(),
            "Cancel",
            false,
            true,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        buttons.primary(run).other(cancel).into_row()
    }
}

impl Drop for DatabaseBackupDialog {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Render for DatabaseBackupDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let viewport = window.viewport_size();
        let (view_width, view_height) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = WIDTH.min(view_width - 2. * DIALOG_PADDING);
        let place = DialogPlace {
            left: ((view_width - width) / 2.).max(0.),
            top: (view_height * 0.12).max(0.),
            width,
            height: None,
        };

        let source_row = form_row(
            LABEL_WIDTH,
            "Data source",
            div()
                .h(px(SOURCE_HEIGHT))
                .child(self.source_list(&theme, window, cx)),
            &theme,
        );
        let tool_label = match self
            .selected_source()
            .and_then(|source| self.wanted_tool(source))
        {
            Some(tool) => format!("Path to {}", tool.title()),
            None => "Tool".to_owned(),
        };
        let tool_row = form_row(
            LABEL_WIDTH,
            &tool_label,
            self.with_browse(
                Field::Tool,
                self.field_view(Field::Tool, &theme, cx),
                &theme,
                cx,
            ),
            &theme,
        );
        let file_row = form_row(
            LABEL_WIDTH,
            "Backup file",
            self.with_browse(
                Field::File,
                self.field_view(Field::File, &theme, cx),
                &theme,
                cx,
            ),
            &theme,
        );
        let options = self.options_view(&theme, cx);
        let preview = self.preview_view(&theme);
        let log = self.log_view(&theme, window, cx);
        let status = self.status_view(&theme);
        let buttons = self.buttons(&theme, cx);

        let shell = surface(&theme)
            .id("database-backup")
            .debug_selector(|| "database-backup".to_owned())
            .key_context("DatabaseBackup")
            .track_focus(&self.focus)
            .text_size(px(UI_SIZE))
            .text_color(theme.text)
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| this.key(event, window, cx)),
            );
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(source_row)
            .child(tool_row)
            .child(file_row)
            .child(options)
            .child(preview)
            .child(log)
            .children(status)
            .child(buttons);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-backup",
                title: self.mode.title().into(),
                extra: None,
                place,
                min: (600., 420.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
    }
}

/// The initial tool and file of the dialog: the name of the default tool, which a search
/// of the machine later turns into a path, and the suggested file of a dump.
fn initial_choice(
    mode: BackupMode,
    sources: &[Source],
    selected: usize,
    root: &Path,
) -> (TextField, TextField) {
    let Some(source) = sources.get(selected) else {
        return (TextField::default(), TextField::default());
    };
    match mode {
        BackupMode::Dump => {
            let format = DumpFormat::default();
            let tool = default_dump_tool(source.kind)
                .map(|tool| TextField::from_text(tool.executable_name()))
                .unwrap_or_default();
            let file = TextField::from_text(
                default_dump_file(root, source, format)
                    .display()
                    .to_string(),
            );
            (tool, file)
        }
        BackupMode::Restore => {
            let tool = default_restore_tool(source.kind, Path::new(""))
                .map(|tool| TextField::from_text(tool.executable_name()))
                .unwrap_or_default();
            (tool, TextField::default())
        }
    }
}

/// The file of a dump of `source` in the format, next to the project.
fn default_dump_file(root: &Path, source: &Source, format: DumpFormat) -> PathBuf {
    root.join(format!(
        "{}.{}",
        safe_name(&source.name),
        format.extension()
    ))
}

fn safe_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let name = name.trim_matches('_').to_owned();
    if name.is_empty() {
        "backup".to_owned()
    } else {
        name
    }
}

fn format_of(file: &Path) -> Option<DumpFormat> {
    let extension = file.extension()?.to_str()?.to_ascii_lowercase();
    DumpFormat::all()
        .into_iter()
        .find(|format| format.extension().eq_ignore_ascii_case(&extension))
        .or(match extension.as_str() {
            "custom" => Some(DumpFormat::Custom),
            "backup" => Some(DumpFormat::Custom),
            _ => None,
        })
}

/// Whether a restore of `source` has no native tool and goes through its JDBC connection.
fn jdbc_restore(source: &Source) -> bool {
    matches!(source.kind, DriverKind::H2 | DriverKind::Sqlite)
}

fn jdbc_restore_hint(source: &Source) -> String {
    format!(
        "{} has no command-line restore tool. Run the .sql file in the Database console \
         with Run SQL Script.",
        source.kind.title()
    )
}

/// Starts the tool and streams its output. The password is already in the environment of
/// `command`, and no line of the log holds it.
fn run_process(
    command: BackupCommand,
    stdin_file: Option<PathBuf>,
    sender: UnboundedSender<BackupEvent>,
    cancel: Arc<AtomicBool>,
) {
    let mut spec = ProcessSpec::new(&command.program).label("Database backup");
    spec = spec.args(command.args.iter());
    for (name, value) in &command.env {
        spec = spec.env(name, value.expose());
    }
    let mut process = match spec.start() {
        Ok(process) => process,
        Err(error) => {
            let _ = sender.unbounded_send(BackupEvent::Line(format!(
                "The tool {} did not start: {error}",
                command.program.display()
            )));
            let _ = sender.unbounded_send(BackupEvent::Finished {
                code: None,
                cancelled: false,
            });
            return;
        }
    };
    let (lines, received) = std::sync::mpsc::channel();
    let mut readers: usize = 0;
    if let Some(stdout) = process.take_stdout()
        && spawn_reader(stdout, lines.clone())
    {
        readers += 1;
    }
    if let Some(stderr) = process.take_stderr()
        && spawn_reader(stderr, lines.clone())
    {
        readers += 1;
    }
    drop(lines);
    if let Some(path) = stdin_file
        && let Some(stdin) = process.take_stdin()
    {
        // The file of `mysql` goes in on a thread of its own: a client that stops reading
        // its standard input must not keep Cancel from ending it.
        let feed_sender = sender.clone();
        let _ = std::thread::Builder::new()
            .name("database-backup-input".into())
            .spawn(move || feed(stdin, &path, &feed_sender));
    }
    let mut exited = false;
    let mut code = None;
    let mut cancelled = false;
    let mut deadline = None;
    loop {
        match received.recv_timeout(POLL) {
            Ok(Worker::Line(line)) => {
                let _ = sender.unbounded_send(BackupEvent::Line(line));
            }
            Ok(Worker::Done) => readers = readers.saturating_sub(1),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => readers = 0,
        }
        if !exited {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                let _ = process.stop();
                exited = true;
            } else {
                match process.try_wait() {
                    Ok(Some(status)) => {
                        code = status.code();
                        exited = true;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = sender.unbounded_send(BackupEvent::Line(error.to_string()));
                        exited = true;
                    }
                }
            }
            if exited {
                deadline = Some(Instant::now());
            }
        }
        if exited
            && (readers == 0 || deadline.is_some_and(|started| started.elapsed() > AFTER_EXIT))
        {
            break;
        }
    }
    let _ = sender.unbounded_send(BackupEvent::Finished { code, cancelled });
}

fn spawn_reader(source: impl Read + Send + 'static, sender: Sender<Worker>) -> bool {
    std::thread::Builder::new()
        .name("database-backup-log".into())
        .spawn(move || {
            let mut reader = BufReader::new(source);
            let mut bytes = Vec::new();
            loop {
                bytes.clear();
                match reader.read_until(b'\n', &mut bytes) {
                    Ok(0) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&bytes);
                        let text = text.trim_end_matches(['\r', '\n']).to_owned();
                        let _ = sender.send(Worker::Line(text));
                    }
                    Err(_) => break,
                }
            }
            let _ = sender.send(Worker::Done);
        })
        .is_ok()
}

/// Sends the file of a restore to the standard input of `mysql`.
fn feed(mut stdin: impl Write, path: &Path, sender: &UnboundedSender<BackupEvent>) {
    match std::fs::File::open(path) {
        Ok(mut file) => {
            if let Err(error) = std::io::copy(&mut file, &mut stdin) {
                let _ = sender.unbounded_send(BackupEvent::Line(format!(
                    "The file {} is not read: {error}",
                    path.display()
                )));
            }
        }
        Err(error) => {
            let _ = sender.unbounded_send(BackupEvent::Line(format!(
                "The file {} is not read: {error}",
                path.display()
            )));
        }
    }
}

/// Dump / Backup Database: the dialog over the window.
pub(crate) fn show_dump(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    show_dump_for(workspace, None, window, cx);
}

/// Dump / Backup Database: the dialog over the window, on `source` when it names one.
pub(crate) fn show_dump_for(
    workspace: &mut Workspace,
    source: Option<SourceId>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    DatabaseBackupDialog::show(BackupMode::Dump, source, workspace, window, cx);
}

/// Restore Database from Backup: the dialog over the window.
pub(crate) fn show_restore(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    show_restore_for(workspace, None, window, cx);
}

/// Restore Database from Backup: the dialog over the window, on `source` when it names one.
pub(crate) fn show_restore_for(
    workspace: &mut Workspace,
    source: Option<SourceId>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    DatabaseBackupDialog::show(BackupMode::Restore, source, workspace, window, cx);
}

#[cfg(test)]
impl DatabaseBackupDialog {
    /// The mode the dialog opened in, for the window tests.
    pub(crate) fn mode_for_test(&self) -> BackupMode {
        self.mode
    }

    /// The text of the tool field, for the window tests.
    pub(crate) fn tool_for_test(&self) -> String {
        self.tool.text.clone()
    }

    /// The id of the selected source, for the window tests.
    pub(crate) fn selected_source_for_test(&self) -> Option<SourceId> {
        self.selected_source().map(|source| source.id.clone())
    }

    /// The text of the Command Preview, for the window tests.
    pub(crate) fn preview_for_test(&self) -> String {
        self.preview()
    }
}
