//! The launches that several CLIs' tests compose, and what those tests read of them.
#![allow(dead_code, reason = "each user composes some of the launches")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::model::error::ErrorBody;
use facade_base::system::{SYSTEM, System};
use facade_base::test_folder::TestFolder;
use facade_kernel::catalog::Cli;
use facade_kernel::launch::{CommandLine, LaunchOrigin};
use serde_json::Value;

use crate::catalog;
use crate::composed::{Asked, LaunchPolicy, Server, SessionReport, start};

pub fn cli(name: &str) -> &'static Cli {
    catalog().get(name).unwrap().unwrap()
}

pub const PERSON: LaunchPolicy<'static> = LaunchPolicy {
    origin: LaunchOrigin::Person,
    unattended: false,
    yolo: None,
};

/// A launch's folder that holds dots, as every `.worktrees` folder does, and quotes.
pub const YOLO_FOLDER: &str = "/work/app.worktrees/it's \"quoted\"";

pub const RUN_TOKEN: &str = "3333333333333333333333333333333333333333333333333333333333333333";

pub const HOOK: &str =
    "'/opt/facade' hook session-start '/home/.facade/framework/runs/a3/1f/session'";

/// The session-start hook of `cli`'s runs in these tests, for the shell `cli` runs it with.
pub fn hook(cli: &str) -> String {
    if SYSTEM == System::Windows && cli != "claude" {
        facade_kernel::config::encoded_powershell(
            "& '/opt/facade' 'hook' 'session-start' '/home/.facade/framework/runs/a3/1f/session'; exit $LASTEXITCODE",
        )
    } else {
        HOOK.to_string()
    }
}

/// `unix` on Unix, `windows` on Windows.
pub fn by_system(unix: &str, windows: &str) -> String {
    match SYSTEM {
        System::Unix => unix,
        System::Windows => windows,
    }
    .to_string()
}

/// `name` in the run folder of these tests, as the system joins it.
pub fn in_run(name: &str) -> String {
    Path::new("/home/.facade/framework/runs/a3/1f")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// Where the runs of these tests report their session.
pub fn report() -> SessionReport<'static> {
    let (file, cwd) = (
        std::path::Path::new("/home/.facade/framework/runs/a3/1f/session"),
        std::path::Path::new("/nowhere/project"),
    );
    SessionReport {
        facade: "/opt/facade",
        file,
        cwd,
    }
}

pub fn test_server<'a>(cwd: &'a Path, folder: &'a Path) -> Server<'a> {
    Server {
        program: "/opt/facade-mcp",
        folder,
        instructions: "You are Facade agent #a3.",
        cwd,
        facade: "/opt/facade",
        credential: RUN_TOKEN,
        agent: "a3",
        home: "/home/.facade",
    }
}

/// The variables of the run, which Facade Framework sets in its CLI's environment besides what the launch
/// adds.
pub fn run_variables() -> [(String, String); 2] {
    [
        ("FACADE_AGENT".to_string(), "a3".to_string()),
        ("FACADE_HOME".to_string(), "/home/.facade".to_string()),
    ]
}

pub fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| word.to_string()).collect()
}

/// An environment whose home is `home`, with `more` set.
pub fn home_environment(home: &Path, more: &[(&str, &str)]) -> BTreeMap<String, String> {
    let mut environment: BTreeMap<String, String> = more
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let home = home.to_string_lossy().into_owned();
    environment.insert("HOME".into(), home.clone());
    environment.insert("USERPROFILE".into(), home);
    environment
}

/// A folder of its own for one test, empty.
pub fn scratch(test: &str) -> TestFolder {
    TestFolder::new(&format!("rules-{test}"))
}

pub fn write(file: PathBuf, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// Starts `cli` with Facade Framework's server, in an environment holding `environment`.
pub fn launch(cli: &str, given: &[&str], environment: &[(&str, &str)]) -> CommandLine {
    launch_in(Path::new("/nowhere/project"), cli, given, environment)
}

/// Starts `cli` in `cwd` with Facade Framework's server, in an environment holding `environment`.
pub fn launch_in(
    cwd: &Path,
    cli: &str,
    given: &[&str],
    environment: &[(&str, &str)],
) -> CommandLine {
    launch_with_server(cli, given, test_server(cwd, report().folder()), environment)
}

pub fn launch_with_server(
    cli: &str,
    given: &[&str],
    server: Server<'_>,
    environment: &[(&str, &str)],
) -> CommandLine {
    try_launch(cli, given, server, environment).unwrap()
}

/// The launch, or why the CLI's driver refuses it.
pub fn try_launch(
    cli: &str,
    given: &[&str],
    server: Server<'_>,
    environment: &[(&str, &str)],
) -> Result<CommandLine, ErrorBody> {
    let mut environment: BTreeMap<String, String> = environment
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    // The home a test names is the CLIs' home on either system.
    if let Some(home) = environment.get("HOME").cloned() {
        environment.entry("USERPROFILE".into()).or_insert(home);
    }
    let asked = Asked {
        cli: crate::launches::cli(cli),
        resume: None,
        words: &words(given),
        session: Some(&report()),
        server: Some(&server),
        env: &environment,
        policy: PERSON,
    };
    asked.compose(|| true)
}

/// Why the driver of `cli` refuses the launch of `given`.
pub fn refusal(cli: &str, given: &[&str], environment: &[(&str, &str)]) -> ErrorBody {
    let report = report();
    let server = test_server(report.cwd, report.folder());
    try_launch(cli, given, server, environment).expect_err("a refused launch")
}

pub fn after<'a>(launch: &'a CommandLine, word: &str) -> &'a str {
    &launch.command[launch
        .command
        .iter()
        .position(|each| each == word)
        .unwrap_or_else(|| panic!("no {word} in {:?}", launch.command))
        + 1]
}

/// The JSON a `-c <key>=<json>` argument of `launch` gives `key`.
pub fn config(launch: &CommandLine, key: &str) -> Value {
    let prefix = format!("{key}=");
    let given = launch
        .command
        .iter()
        .find_map(|word| word.strip_prefix(prefix.as_str()))
        .unwrap_or_else(|| panic!("no -c {key} in {:?}", launch.command));
    serde_json::from_str(given).unwrap()
}

/// The settings `launch` passes with `--settings`: the text of the run's file it names, else its
/// JSON.
pub fn passed_settings(launch: &CommandLine) -> serde_json::Value {
    let at = launch.command.iter().position(|word| word == "--settings");
    let given = &launch.command[at.expect("a --settings argument") + 1];
    let file = launch
        .files
        .iter()
        .find(|(name, _)| Path::new(given).ends_with(name));
    serde_json::from_str(file.map_or(given.as_str(), |(_, text)| text.as_str())).unwrap()
}

/// Two launches of `cli` with Facade Framework's tools and session report, one for a person and one for
/// an agent with YOLO, each with an option of the person's that holds a secret.
pub fn described_launches(cli: &Cli) -> Vec<CommandLine> {
    let root = scratch(&format!("launch-notes-{}", cli.name()));
    let (cwd, folder, home) = (
        root.join("project"),
        root.join("runs/a3/run"),
        root.join("home"),
    );
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let report = SessionReport {
        cwd: &cwd,
        ..report()
    };
    let environment = home_environment(&home, &[]);
    let agent = LaunchPolicy {
        origin: LaunchOrigin::Agent,
        unattended: true,
        yolo: Some(&cwd),
    };
    let launched = |policy| {
        start(
            cli,
            &words(&[PERSON_OPTION]),
            Some(&report),
            Some(&test_server(&cwd, &folder)),
            &environment,
            policy,
        )
    };
    vec![launched(PERSON), launched(agent)]
}

/// The person's option of [`described_launches`].
pub const PERSON_OPTION: &str = "--person-option=person-secret";
