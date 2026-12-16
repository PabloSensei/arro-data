//! The Arro Data binary: `arro-data [--state-dir DIR] [--script STEPS]
//! [--script-file PATH] [--near X,Y] [--new-instance]`. The window has no project: the
//! Database tool on the left and editor tabs is the whole application. `--state-dir`
//! keeps both the state and the settings inside one folder, for a scripted run on a
//! machine where the profile of the user must stay untouched. `--near` is the middle of
//! the display the window opens on. `--new-instance` is accepted for the scripts of the
//! tests; the first version never hands a start to a running program.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use editor_view::{Languages, TemplateLanguage};
use panels::{ScratchFileType, ScratchFileTypes, SearchSetup};
use syntax::LanguageConfig;
use workspace::{AppInfo, FileIcons, Launch, OpenRequests};

/// What a file is in the window: the formats of the editor crate that need no project.
fn language_for(path: &std::path::Path) -> Option<LanguageConfig> {
    file_syntax::language_for(path)
}

fn file_icons() -> FileIcons {
    FileIcons {
        by_name: vec![
            ("sql", "fileTypes/sql"),
            ("txt", "fileTypes/text"),
            ("json", "fileTypes/json"),
        ],
        fallback: "fileTypes/text",
    }
    .with_languages()
}

/// The name, the build and the update product of this binary.
fn app_info() -> AppInfo {
    AppInfo {
        name: "Arro Data",
        version: env!("IDE_VERSION"),
        commit: env!("IDE_COMMIT"),
        date: env!("IDE_BUILD_DATE"),
        channel: env!("IDE_CHANNEL"),
        updates: true,
        logo: "brand/arro-data.svg",
        report_problem_url: None,
    }
}

/// `%LOCALAPPDATA%/Arro Data`, where the state and the caches live.
fn state_folder() -> PathBuf {
    store::state_dir(base::app::product_folder())
}

/// `%APPDATA%/Arro Data`, where the settings live.
fn settings_folder() -> PathBuf {
    base::app::folder("APPDATA")
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Args {
    state_dir: Option<PathBuf>,
    script: Option<String>,
    script_file: Option<PathBuf>,
    near: Option<(f32, f32)>,
    new_instance: bool,
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--state-dir" => {
                parsed.state_dir = Some(PathBuf::from(
                    args.next().ok_or("--state-dir needs a folder")?,
                ));
            }
            "--script" => parsed.script = Some(args.next().ok_or("--script needs steps")?),
            "--script-file" => {
                parsed.script_file = Some(PathBuf::from(
                    args.next().ok_or("--script-file needs a path")?,
                ));
            }
            "--near" => {
                let value = args.next().ok_or("--near needs X,Y")?;
                let (x, y) = value
                    .split_once(',')
                    .ok_or_else(|| format!("--near wants X,Y, not {value}"))?;
                let x = x
                    .trim()
                    .parse()
                    .map_err(|_| format!("--near wants X,Y, not {value}"))?;
                let y = y
                    .trim()
                    .parse()
                    .map_err(|_| format!("--near wants X,Y, not {value}"))?;
                parsed.near = Some((x, y));
            }
            "--new-instance" => parsed.new_instance = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(parsed)
}

/// The steps of a scenario file run after the steps of `--script`, as in the Arro binary.
fn script_of(mut args: Args) -> Result<Option<String>, String> {
    if let Some(path) = args.script_file.take() {
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("{} is not read: {error}", path.display()))?;
        return Ok(Some(match args.script.take() {
            Some(script) => format!("{script};{text}"),
            None => text,
        }));
    }
    Ok(args.script)
}

fn main() -> ExitCode {
    // The name of the product before any path or password is read: the settings folder,
    // the state folder and the password entries carry it.
    base::app::set_product("Arro Data", "Arro Data");
    workspace::choose_platform_keymap();
    let parsed = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let script = match script_of(parsed.clone()) {
        Ok(script) => script,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let state_dir = parsed.state_dir.clone().unwrap_or_else(state_folder);
    // The first version starts no listener for a second start, so every start is a new
    // instance; the flag stays accepted for the scripts of the tests.
    let _ = parsed.new_instance;
    let settings_dir = parsed.state_dir.clone().unwrap_or_else(settings_folder);
    let root = state_dir.join("workspace");
    if let Err(error) = std::fs::create_dir_all(&root) {
        eprintln!("{} is not created: {error}", root.display());
        return ExitCode::FAILURE;
    }
    let launch = Launch {
        root,
        open: None,
        state_dir: state_dir.clone(),
        settings_dir,
        icons: file_icons(),
        background: script.is_some(),
        info: app_info(),
    };
    // The JDBC helper of the database window comes from the database support crate; the
    // driver files live in the state folder of this product. The window has no project, so
    // there are no migrations to show.
    let database = Arc::new(database_support::StandaloneSupport::new(
        launch.state_dir.clone(),
    ));
    panels::set_database_support(database);
    let languages = Languages {
        resolve: language_for,
        templates: |_: &std::path::Path| -> Option<&'static TemplateLanguage> { None },
    };
    let scratch = ScratchFileTypes(vec![ScratchFileType {
        extension: "sql",
        label: "SQL",
    }]);
    // The window needs a JDK for the helper and the drivers: it says so when the machine
    // has none, and offers its download page and a second search.
    let runtime_check = panels::RuntimeCheck {
        available: Arc::new(|| database_support::find_jdk().is_some()),
        missing_title: database_support::JDK_MISSING_TITLE,
        missing_detail: database_support::JDK_MISSING_DETAIL,
        download_label: database_support::JDK_DOWNLOAD_LABEL,
        download_url: database_support::jdk_download_url(),
        found_title: database_support::JDK_FOUND_TITLE,
    };
    panels::run_data(
        launch,
        OpenRequests::default(),
        languages,
        scratch,
        SearchSetup::default(),
        Some(runtime_check),
        script,
        parsed.near,
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::{Args, app_info, parse_args, script_of};
    use std::path::PathBuf;

    fn parse(args: &[&str]) -> Result<Args, String> {
        parse_args(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn the_binary_updates_from_the_releases_of_arro_data() {
        let info = app_info();
        assert_eq!(info.name, "Arro Data");
        assert!(info.updates);
        assert_eq!(info.update_product().name(), "Arro Data");
    }

    #[test]
    fn a_start_without_arguments_has_no_folder_and_no_script() {
        assert_eq!(parse(&[]), Ok(Args::default()));
    }

    #[test]
    fn the_folder_script_and_display_are_read() {
        assert_eq!(
            parse(&[
                "--state-dir",
                "E:/state",
                "--script",
                "wait 1",
                "--near",
                "3800,700",
                "--new-instance"
            ]),
            Ok(Args {
                state_dir: Some(PathBuf::from("E:/state")),
                script: Some("wait 1".to_string()),
                script_file: None,
                near: Some((3800., 700.)),
                new_instance: true,
            })
        );
    }

    #[test]
    fn a_broken_near_and_an_unknown_argument_are_reported() {
        assert!(parse(&["--near", "3800"]).is_err());
        assert!(parse(&["--near", "left,700"]).is_err());
        assert!(parse(&["--project", "x"]).is_err());
        assert!(parse(&["--script"]).is_err());
    }

    #[test]
    fn the_steps_of_a_file_follow_the_steps_of_the_argument() {
        let folder = test_support::scratch("data-script");
        let path = folder.join("steps.txt");
        std::fs::write(&path, "wait 2").unwrap();
        let args = parse(&["--script", "wait 1", "--script-file"])
            .expect_err("--script-file needs a path");
        assert!(args.contains("path"), "{args}");
        let args = Args {
            script: Some("wait 1".into()),
            script_file: Some(path),
            ..Args::default()
        };
        assert_eq!(script_of(args).unwrap().as_deref(), Some("wait 1;wait 2"));
    }
}
