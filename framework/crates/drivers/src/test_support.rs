//! Shared helpers for composing and inspecting launches, checking sessions and reading recorded
//! screens from `tests/cases`. Daemon tests and scenarios also use this module.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::model::agent::WaitKind;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::ProcessIdentity;
use facade_base::programs::{encoded_powershell, powershell_word, shell_word};
use facade_base::system::{SYSTEM, System};
use facade_base::terminal::KeyRecord;
use facade_base::test_support::TestFolder;
use facade_kernel::interface::entries::{Entry, find, read, select};
use facade_kernel::interface::environment::clean_inherited;
use facade_kernel::interface::hooks::{Hook, HookOutcome};
use facade_kernel::interface::launch::{CommandLine, GivenTools, Project, Run, plan};
use facade_kernel::interface::mcp::Relay;
use facade_kernel::interface::reading::{CliState, Frame, control_row, read_wait, state};
use facade_kernel::interface::session::{LastSession, Resume, resume_args};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner};
use facade_kernel::interface::typing::{self, LineBreakKey};
use facade_kernel::interface::{Catalog, Cli, Env, Registration};
use facade_screen::Screen;
use serde_json::{Value, json};

use crate::catalog;

/// SET-6. Returns CLI names in catalog order for rule files that match `include`. Reading the files
/// directly lets tests check the generated catalog independently.
pub fn names(include: impl Fn(&Value) -> bool) -> Vec<String> {
    let mut rules = Vec::new();
    for entry in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let path = entry.path().join(format!("{name}.json"));
        if !path.is_file() {
            continue;
        }
        let rule: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let catalog = &rule["catalog"];
        assert_eq!(catalog["cli"], name.as_str());
        if include(&rule) {
            let test = catalog["test_only"] == true;
            let order = catalog["order"].as_u64().unwrap();
            rules.push((test, order, name));
        }
    }
    rules.sort();
    rules.into_iter().map(|(_, _, name)| name).collect()
}

/// Lists the folders under `src` whose rule files match `include`, sorted by name. The build script
/// and [`names`] skip folders without a matching `<cli>.json` file. This helper fails the test if
/// that file is missing.
pub fn folders(include: impl Fn(&Value) -> bool) -> Vec<String> {
    let src = recorded::files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    let folders = src.iter().filter(|path| path.is_dir());
    let mut names: Vec<String> = folders
        .map(|path| path.file_name().unwrap().to_str().unwrap().into())
        .collect();
    names.retain(|name| include(&rule_file(name)));
    assert!(!names.is_empty());
    names
}

/// `cli`'s JSON.
pub fn rule_file(cli: &str) -> serde_json::Value {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let text = std::fs::read(src.join(cli).join(format!("{cli}.json"))).unwrap();
    serde_json::from_slice(&text).unwrap()
}

pub fn built_in(name: &str) -> &'static Cli {
    catalog().get(name).unwrap().unwrap()
}

pub const PERSON: LaunchPolicy<'static> = LaunchPolicy {
    unattended: false,
    yolo: None,
};

/// A launch's folder that holds dots, as every `.worktrees` folder does, and quotes.
pub const YOLO_FOLDER: &str = "/work/app.worktrees/it's \"quoted\"";

pub const RUN_TOKEN: &str = "3333333333333333333333333333333333333333333333333333333333333333";

/// What a session-start hook in these tests runs, up to the name of its CLI.
const HOOK: &str =
    "'/opt/facade' hook session-start '/home/.facade/framework/runs/a3/1f/session' --cli ";

/// The session-start hook of `cli`'s runs in these tests, for the shell `cli` runs it with.
pub fn hook(cli: &str) -> String {
    if SYSTEM == System::Windows && cli != "claude" {
        encoded_powershell(&format!(
            "& '/opt/facade' 'hook' 'session-start' '/home/.facade/framework/runs/a3/1f/session' '--cli' '{cli}' '--home' '/home/.facade'; exit $LASTEXITCODE"
        ))
    } else {
        format!("{HOOK}{cli} --home '/home/.facade'")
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

/// Undoes the changes a test run of `cli` made to `env`, as a child launch would.
pub fn leave_run(cli: &str, env: &mut Env) {
    built_in(cli).leave_run(env, Path::new("/home/.facade/framework/runs"));
}

/// `name` in the run folder of these tests, as the system joins it.
pub fn in_run(name: &str) -> String {
    Path::new("/home/.facade/framework/runs/a3/1f")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// The session file of the runs of these tests.
pub const SESSION: &str = "/home/.facade/framework/runs/a3/1f/session";

/// Where the runs of these tests report their session.
pub fn report() -> SessionReport<'static> {
    let (file, cwd) = (
        std::path::Path::new(SESSION),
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

/// Creates a link at `link` to the folder `target`. On Unix, creates a symbolic link. On Windows,
/// creates a directory junction so the test can run without the privilege to create symbolic links.
pub fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Use backslashes because `mklink` treats a forward slash as the start of an option.
        let [link, target] = [link, target].map(|path| path.components().collect::<PathBuf>());
        // Pass the paths through environment variables because `cmd.exe` treats an unquoted `&` in
        // a path as a command separator.
        let made = std::process::Command::new("cmd.exe")
            .envs([("LINK", link), ("TARGET", target)])
            .args(["/d", "/v:off", "/c"])
            .raw_arg(r#"mklink /j "%LINK%" "%TARGET%""#)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// Builds a `Project` for `folder` with the Facade home and program paths used in these tests.
pub fn project(folder: &Path) -> Project<'_> {
    Project {
        folder,
        home: "/home/.facade",
        facade: "/opt/facade",
        facade_mcp: "/opt/facade-mcp",
    }
}

/// Returns the contents of the files that the driver for `cli` adds to an empty project. Any hooks
/// in those files invoke `facade`.
pub fn shared_texts(cli: &str, facade: &str) -> Vec<String> {
    let folder = scratch(&format!("shared-{cli}"));
    let project = Project {
        facade,
        ..project(&folder)
    };
    built_in(cli).on_start(&project, true).unwrap();
    contents(&folder).into_values().flatten().collect()
}

/// Returns every path under `folder`, with the text of each file and `None` for each folder.
pub fn contents(folder: &Path) -> BTreeMap<PathBuf, Option<String>> {
    let (mut folders, mut found) = (vec![folder.to_path_buf()], BTreeMap::new());
    while let Some(folder) = folders.pop() {
        for path in recorded::files(&folder) {
            let is_file = path.is_file();
            let text = is_file.then(|| std::fs::read_to_string(&path).unwrap());
            if text.is_none() {
                folders.push(path.clone());
            }
            found.insert(path, text);
        }
    }
    found
}

/// SEC-21, SEC-43. Runs the command in the server entry that the driver for `cli` writes to the
/// project file `file`. The JSON Pointer `entry` locates that entry. A stand-in for the relay
/// prints its arguments and environment. The command must start the stand-in only if the run
/// credential has the expected format. It must pass the credential as an argument and keep it out
/// of the stand-in's environment. The entry's arguments must contain no `${…}` references that the
/// CLI might expand.
#[cfg(unix)]
pub fn starts_only_a_run_s_relay(cli: &str, file: &str, entry: &str) {
    let root = scratch(&format!("relay-{cli}"));
    let (folder, relay) = (root.join("project"), root.join("relay"));
    std::fs::create_dir_all(&folder).unwrap();
    // A separate process writes the script. If this process wrote it, a child process started by
    // another test could inherit the file descriptor and keep the script open for writing. That
    // would prevent the script from running.
    let written = std::process::Command::new("/bin/sh")
        .args(["-c", r#"printf %s "$0" > "$1" && chmod 700 "$1""#])
        .arg("#!/bin/sh\nprintf '%s\\n' \"$@\"\nexec /usr/bin/env\n")
        .arg(&relay)
        .status();
    assert!(written.unwrap().success());
    let project = Project {
        facade_mcp: relay.to_str().unwrap(),
        ..project(&folder)
    };
    built_in(cli).on_start(&project, true).unwrap();
    let text = std::fs::read_to_string(folder.join(file)).unwrap();
    let config: Value = match file.ends_with(".toml") {
        true => toml::from_str(&text).unwrap(),
        false => serde_json::from_str(&text).unwrap(),
    };
    let server = config.pointer(entry).unwrap();
    let args = server["args"].as_array().unwrap().iter();
    let args: Vec<_> = args.map(|arg| arg.as_str().unwrap()).collect();
    assert!(args.iter().all(|arg| !arg.contains("${")), "{args:?}");
    let start = |credential: Option<&str>| {
        let mut command = std::process::Command::new(server["command"].as_str().unwrap());
        // Clear the environment so the shell does not inherit a variable named `token`. Since
        // 0.1.0, the command has stored the run credential in a shell variable of that name. If the
        // shell inherited `token`, it would export the new value to the relay.
        command.args(&args).env_clear();
        if let Some(credential) = credential {
            command.env("FACADE_RUN_TOKEN", credential);
        }
        let output = command.output().unwrap();
        let printed = String::from_utf8(output.stdout).unwrap();
        output.status.success().then_some(printed)
    };
    let printed = start(Some(RUN_TOKEN)).expect("a run's credential starts the relay");
    let environment = printed.strip_prefix(&format!("--run-credential\n{RUN_TOKEN}\n"));
    let environment = environment.expect("the relay gets the credential as an argument");
    assert!(!environment.contains(RUN_TOKEN), "{environment}");
    for credential in [
        None,
        Some(""),
        Some("${FACADE_RUN_TOKEN}"),
        Some("abc"),
        Some(&RUN_TOKEN[1..]),
        Some(&format!("{RUN_TOKEN}3")),
        Some(&"ABCDEF0123456789".repeat(4)),
    ] {
        assert_eq!(start(credential), None, "{credential:?}");
    }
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
        cli: built_in(cli),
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

/// Whether the launch is unattended and whether YOLO is on at the destination.
#[derive(Clone, Copy)]
pub struct LaunchPolicy<'a> {
    pub unattended: bool,
    /// The folder the run starts in, where YOLO is on.
    pub yolo: Option<&'a Path>,
}

/// Where a run reports its session.
#[derive(Clone, Copy)]
pub struct SessionReport<'a> {
    pub facade: &'a str,
    pub file: &'a Path,
    pub cwd: &'a Path,
}

impl SessionReport<'_> {
    pub fn folder(&self) -> &Path {
        self.file.parent().unwrap()
    }
}

/// The relay of a run, and the folders and program it runs with.
#[derive(Clone, Copy)]
pub struct Server<'a> {
    pub program: &'a str,
    pub folder: &'a Path,
    pub instructions: &'a str,
    pub cwd: &'a Path,
    pub facade: &'a str,
    pub credential: &'a str,
    /// The run's agent.
    pub agent: &'a str,
    /// The Facade home.
    pub home: &'a str,
}

/// What a test asks for: a start, or a resume of a session.
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    pub cli: &'a Cli,
    pub resume: Option<&'a str>,
    pub words: &'a [String],
    pub session: Option<&'a SessionReport<'a>>,
    pub server: Option<&'a Server<'a>>,
    pub env: &'a Env,
    pub policy: LaunchPolicy<'a>,
}

impl Asked<'_> {
    /// The launch, where `installed` says whether the relay's program exists. It starts in YOLO's
    /// folder, else in the server's or the session's.
    pub fn compose(&self, installed: impl FnOnce() -> bool) -> Result<CommandLine, ErrorBody> {
        self.compose_from(&self.cli.profile().program.name, installed)
    }

    /// Builds the same launch as [`Self::compose`], using `program` to start the CLI.
    pub fn compose_from(
        &self,
        program: &str,
        installed: impl FnOnce() -> bool,
    ) -> Result<CommandLine, ErrorBody> {
        let program = [program.to_owned()];
        let (session, server) = (self.session, self.server);
        let cwd = (self.policy.yolo)
            .or(server.map(|server| server.cwd))
            .or(session.map(|session| session.cwd));
        let folder = (server.map(|server| server.folder)).or(session.map(SessionReport::folder));
        let facade = (server.map(|server| server.facade)).or(session.map(|session| session.facade));
        let run = Run {
            cli: self.cli,
            program: &program,
            words: self.words,
            resume: self.resume,
            unattended: self.policy.unattended,
            yolo: self.policy.yolo.is_some(),
            cwd: cwd.unwrap_or(Path::new("/nowhere/project")),
            folder: folder.unwrap_or(Path::new("/nowhere/run")),
            env: self.env,
            facade: facade.unwrap_or("/opt/facade"),
            home: server.map_or("/home/.facade", |server| server.home),
            session_file: session.map(|session| session.file),
            relay: server.map(|server| Relay {
                program: server.program,
                credential: server.credential,
                agent: server.agent,
                home: server.home,
                instructions: server.instructions,
            }),
        };
        plan(&run, installed)
    }
}

/// The launch of a new session.
pub fn start(
    cli: &Cli,
    words: &[String],
    session: Option<&SessionReport>,
    server: Option<&Server>,
    env: &Env,
    policy: LaunchPolicy,
) -> CommandLine {
    let asked = Asked {
        cli,
        resume: None,
        words,
        session,
        server,
        env,
        policy,
    };
    asked.compose(|| true).unwrap()
}

/// Builds a launch for `cli` with Facade Framework's tools. The project and home folders are under
/// `root`. `report` gives the paths to the session file and the `facade` program.
pub fn start_in_a_project(root: &Path, cli: &str, report: &SessionReport) -> CommandLine {
    let (cwd, home) = (root.join("project"), root.join("home"));
    for folder in [&cwd, &home] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let home = home.to_string_lossy().into_owned();
    let names = ["HOME", "USERPROFILE", "APPDATA", "XDG_CONFIG_HOME"];
    let environment = BTreeMap::from(names.map(|name| (name.to_owned(), home.clone())));
    let report = SessionReport {
        cwd: &cwd,
        ..*report
    };
    let server = Server {
        facade: report.facade,
        ..test_server(&cwd, report.folder())
    };
    start(
        built_in(cli),
        &[],
        Some(&report),
        Some(&server),
        &environment,
        PERSON,
    )
}

/// START-16. Checks that the launch from [`start_in_a_project`] enables session capture. The
/// `reports` callback checks the configuration specific to this CLI.
pub fn reports_its_session(cli: &str, reports: impl Fn(&CommandLine) -> bool) {
    let launch = start_in_a_project(&scratch("session-report"), cli, &report());
    assert!(
        launch.captures && reports(&launch),
        "no session report: {launch:#?}"
    );
}

/// The command by which a hook of `cli` runs `facade hook <event>`, which names the CLI after the
/// run's file, where it names one.
pub fn reporting(cli: &str, event: &str, args: &[&str]) -> String {
    let quote: fn(&str) -> String = match SYSTEM {
        System::Unix => shell_word,
        System::Windows => powershell_word,
    };
    let args: String = args.iter().map(|arg| format!("{} ", quote(arg))).collect();
    match SYSTEM {
        System::Unix => {
            format!("'/opt/facade' hook {event} {args}--cli {cli} --home '/home/.facade'")
        }
        System::Windows => encoded_powershell(&format!(
            "& '/opt/facade' 'hook' '{event}' {args}'--cli' '{cli}' '--home' '/home/.facade'; exit $LASTEXITCODE"
        )),
    }
}

/// Whether a `SessionStart` hook among `hooks` reports the session of a run of `cli`.
pub fn starts_with_report(hooks: &Value, cli: &str) -> bool {
    let command = hook(cli);
    let groups = hooks["SessionStart"].as_array().into_iter().flatten();
    groups
        .filter_map(|group| group["hooks"].as_array())
        .flatten()
        .any(|hook| hook["type"] == "command" && hook["command"] == *command)
}

/// Whether the text of an extension holds the path of the session file.
pub fn writes_session(text: &str) -> bool {
    text.contains(&json!(SESSION).to_string())
}

pub fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

pub fn file_of<'a>(launch: &'a CommandLine, name: &str) -> Option<&'a str> {
    let mut files = launch.files.iter();
    files.find_map(|(file, text)| (file == name).then_some(text.as_str()))
}

/// The text of the run's file `name`, where `flag` gives the CLI its path.
pub fn given_file<'a>(launch: &'a CommandLine, flag: &str, name: &str) -> Option<&'a str> {
    let given = [flag.to_owned(), in_run(name)];
    (launch.command.windows(2).any(|words| words == given)).then(|| file_of(launch, name))?
}

/// The word that sets `hooks` in the CLI's configuration.
pub fn hooks_word(launch: &CommandLine) -> Option<&str> {
    let mut words = launch.command.iter().map(String::as_str);
    words.find(|word| word.starts_with("hooks="))
}

/// The launch that resumes session `id`. None for a CLI whose sessions are not resumed.
pub fn resume(
    cli: &Cli,
    id: &str,
    words: &[String],
    session: Option<&SessionReport>,
    server: Option<&Server>,
    env: &Env,
    policy: LaunchPolicy,
) -> Option<CommandLine> {
    let asked = Asked {
        cli,
        resume: Some(id),
        words,
        session,
        server,
        env,
        policy,
    };
    match asked.compose(|| true) {
        Err(error) if error.data.reason == Reason::Unavailable => None,
        launch => Some(launch.unwrap()),
    }
}

/// Lists the arguments in `args` that an entry for `cli` cannot contain. Each result has the form
/// `index:option`, `index:key` or `index:positional`.
pub fn refused(cli: &str, args: &[&str]) -> Vec<String> {
    let problems = built_in(cli).problems_at(&words(args), "args");
    let named = |(index, problem): (usize, String)| {
        let said = problem.strip_prefix(&format!("args[{index}]")).unwrap();
        let (kind, rest) = said.split_once(' ').unwrap();
        let name = match (kind, rest) {
            (":", rest) => rest.split_once(' ').unwrap().0,
            (_, rest) if rest.starts_with("is not an option") => "positional",
            (_, rest) => {
                let named = rest.strip_prefix("is ").or(rest.strip_prefix("sets "));
                named.unwrap().split_once(", which ").unwrap().0
            }
        };
        format!("{index}:{name}")
    };
    problems.into_iter().map(named).collect()
}

/// What `cli`'s grammar refuses when each of `options` is given two values, `<option> a b`, each
/// as `<option> index:positional`.
pub fn second_values_refused(cli: &str, options: &[&str]) -> Vec<String> {
    options
        .iter()
        .flat_map(|&option| {
            let said = refused(cli, &[option, "a", "b"]);
            said.into_iter().map(move |each| format!("{option} {each}"))
        })
        .collect()
}

/// What an entry's `args` of `args` say is wrong for `cli`.
pub fn argument_problems(cli: &str, args: &[&str]) -> Vec<String> {
    let problems = built_in(cli).problems_at(&words(args), &format!("clis.{cli}.args"));
    problems.into_iter().map(|(_, problem)| problem).collect()
}

/// Whether a managed run of `cli` takes `args`, else why it does not.
pub fn check_arguments(cli: &str, args: &[&str]) -> Result<(), String> {
    (built_in(cli).refused_option(&words(args))).map_or(Ok(()), Err)
}

/// The arguments that give `cli` a model and an effort (SET-12).
pub fn choice_args(cli: &str, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
    built_in(cli).profile().choices().args(model, effort)
}

/// Whether a start's own words choose a model, and an effort, as `cli` reads them (SET-12).
pub fn chosen(cli: &str, line: &[&str]) -> (bool, bool) {
    built_in(cli).chosen_in(&words(line))
}

/// `text` as a JSON string literal.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap()
}

pub const SETTINGS_FILE: &str = "~/.facade/facade.json";

/// The entries of a settings file holding `text`.
pub fn entries(text: &str) -> Vec<Entry> {
    read(
        catalog(),
        &facade_base::settings::parse(text, SETTINGS_FILE).expect("the file reads as a whole"),
    )
}

/// The entry `name` of a settings file whose `clis` is `clis`.
pub fn entry(name: &str, clis: &str) -> Entry {
    let entries = entries(&format!("{{\"clis\": {clis}}}"));
    find(&entries, name).expect("the entry is there").clone()
}

/// What is wrong with the entry `name`, `value` in a file of it alone.
pub fn entry_problems(name: &str, value: &str) -> Vec<String> {
    entry(name, &format!("{{{}: {value}}}", quoted(name))).problems
}

pub fn problem_at(column: usize, problem: &str) -> String {
    format!("{SETTINGS_FILE}:1:{column}: {problem}")
}

/// Whether a start of `cli` by a person, with nothing configured, is given Facade Framework's tools.
pub fn given_tools(cli: &str) -> GivenTools {
    let home = TestFolder::new(&format!("start-{cli}"));
    let folder = home.join("run");
    let env =
        Env::from(["HOME", "USERPROFILE"].map(|name| (name.into(), home.to_string_lossy().into())));
    let cli = built_in(cli);
    let run = Run {
        cli,
        program: std::slice::from_ref(&cli.profile().program.name),
        words: &[],
        resume: None,
        unattended: false,
        yolo: false,
        cwd: &home,
        folder: &folder,
        env: &env,
        facade: "/opt/facade",
        home: "/home/.facade",
        session_file: Some(&folder.join("session")),
        relay: Some(Relay {
            program: "/opt/facade-mcp",
            credential: "sample-credential",
            agent: "a3",
            home: "/home/.facade",
            instructions: "You are Facade agent #a3.",
        }),
    };
    plan(&run, || true).unwrap().tools
}

/// Returns three resume decisions for `cli` and session `id`, in order. The session is present in
/// the CLI's history in the first case and missing in the second. In the third, the history cannot
/// be read. `reported_unsaved` indicates whether the last run reported a session the CLI had yet to
/// save. A decision is `None` if the resume fails because the history cannot be read.
pub fn resumed_after(
    cli: &str,
    id: Option<&'static str>,
    reported_unsaved: bool,
) -> [Option<Resume<'static>>; 3] {
    [Some(true), Some(false), None].map(|saved| {
        let saved = || saved.ok_or_else(|| ErrorBody::refused("The history cannot be read"));
        let [resume, unconfirmed] = [false, true].map(|unconfirmed| {
            let last = LastSession {
                id,
                reported_unsaved,
                unconfirmed,
                saved: &saved,
            };
            built_in(cli).session_to_resume(&last).ok()
        });
        assert_eq!(resume, unconfirmed, "{cli}: {id:?}");
        resume
    })
}

/// Which of `texts` `cli` takes as one of its session IDs.
pub fn session_ids<'a>(cli: &str, texts: &[&'a str]) -> Vec<&'a str> {
    let cli = built_in(cli);
    let mut taken = texts.to_vec();
    taken.retain(|text| cli.canonical_session_id(text).as_deref() == Some(*text));
    taken
}

/// A session ID.
pub const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

/// START-64: that a resume of `cli` replays, of each start's words, the second of the pair.
pub fn replays(cli: &str, cases: &[(&[&str], &[&str])]) {
    for (given, kept) in cases {
        assert_eq!(built_in(cli).replayable(&words(given)), *kept, "{given:?}");
    }
}

/// Whether launching `cli` changes the environment supplied in `person`. Also checks that the
/// person's settings survive after the driver undoes its changes and the kernel removes variables
/// that new agents cannot inherit.
pub fn adds_to_environment(cli: &str, person: &[(&str, &str)]) -> bool {
    let mut set: BTreeMap<String, String> = person
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    set.extend(run_variables());
    let mut started = set.clone();
    started.extend(launch(cli, &[], person).env.own);
    let adds = started != set;
    leave_run(cli, &mut started);
    for env in [&mut started, &mut set] {
        clean_inherited(env, catalog());
    }
    assert_eq!(started, set);
    adds
}

/// That a person's start or resume of `cli` with YOLO adds `added` to its arguments and `settings`
/// to its settings, and nothing else.
pub fn yolo_adds(cli: &str, added: &[&str], settings: Option<Value>) {
    let rule = built_in(cli);
    let session = "019a2b3c-4d5e-4f60-8172-839405a6b7c8";
    let environment = BTreeMap::new();
    let yolo = LaunchPolicy {
        yolo: Some(Path::new(YOLO_FOLDER)),
        ..PERSON
    };
    let args = 1 + rule.profile().launch.args.len();
    // Two starts are alike apart from the session IDs Facade Framework picks (LIFE-48).
    let started = |policy| {
        let mut launch = start(rule, &[], Some(&report()), None, &environment, policy);
        if let Some(picked) = launch.new_session.replace(ID.into()) {
            for word in &mut launch.command {
                *word = word.replace(&picked, ID);
            }
        }
        launch
    };
    let off = started(PERSON);
    let on = without_yolo(started(yolo), args, &off, added, settings.as_ref());
    assert!(on == off, "{:?}", on.command);
    let at = args + resume_args(rule.profile(), session).unwrap().len();
    let resumed = |policy| {
        let report = report();
        resume(
            rule,
            session,
            &[],
            Some(&report),
            None,
            &environment,
            policy,
        )
        .unwrap()
    };
    let off = resumed(PERSON);
    let on = without_yolo(resumed(yolo), at, &off, added, settings.as_ref());
    assert!(on == off, "resumed: {:?}", on.command);
}

/// `on`, a launch with YOLO on, less what YOLO added at `at`: its arguments, which must be
/// `added`, and the settings it added to `off`'s, which must be `settings`.
fn without_yolo(
    mut on: CommandLine,
    at: usize,
    off: &CommandLine,
    added: &[&str],
    settings: Option<&Value>,
) -> CommandLine {
    assert_eq!(
        on.command.drain(at..at + added.len()).collect::<Vec<_>>(),
        added,
        "{:?}",
        on.command
    );
    if let Some(settings) = settings {
        let mut expected = passed_settings(off);
        jsonc::merge(&mut expected, settings);
        assert_eq!(passed_settings(&on), expected);
        let place = on
            .command
            .iter()
            .position(|word| word == "--settings")
            .unwrap();
        on.command[place + 1] = off.command[place + 1].clone();
        on.files = off.files.clone();
    }
    on
}

/// START-64: that a resume of `cli` leaves out of `saved`, an earlier start's words, the session they
/// chose, keeps `kept`, and names the recorded session once, with `resumed` and its ID.
pub fn resumes_the_recorded_session(cli: &str, saved: &[&str], resumed: &str, kept: &[&str]) {
    let session = "96da4482-2bae-4a45-b193-a5664c19826b";
    let saved = words(saved);
    let environment = BTreeMap::new();
    let report = report();
    let launch = resume(
        built_in(cli),
        session,
        &saved,
        Some(&report),
        None,
        &environment,
        PERSON,
    );
    let command = launch.unwrap().command;
    assert_eq!(command[1..3], [resumed, session], "{command:?}");
    assert_eq!(
        command.iter().filter(|word| *word == resumed).count(),
        1,
        "{command:?}"
    );
    assert!(!command.iter().any(|word| word == ID), "{command:?}");
    assert!(
        kept.is_empty() || command.windows(kept.len()).any(|at| at == kept),
        "{command:?}"
    );
}

/// A `facade` entry of the person's own, for another server.
pub const MINE: &str = r#"{ "command": "mine", "args": [] }"#;

/// A `facade` entry that runs `facade-mcp`, which is Facade Framework's.
pub const FACADE_MCP: &str = r#"{ "command": "/usr/local/bin/facade-mcp", "args": [] }"#;

/// A configuration whose servers, under `key`, are `entry` as `facade`.
pub fn servers(key: &str, entry: &str) -> String {
    format!("{{ \"{key}\": {{ \"facade\": {entry} }} }}")
}

/// A person's home and a repository, with a launch folder in it, where a test writes configurations
/// with a `facade` server of the person's own.
pub struct OwnServer {
    cli: &'static str,
    pub root: TestFolder,
    pub home: PathBuf,
    pub repository: PathBuf,
    pub cwd: PathBuf,
}

impl OwnServer {
    pub fn new(cli: &'static str) -> Self {
        let root = scratch(&format!("ownserver-{cli}"));
        let (home, repository) = (root.join("home"), root.join("repository"));
        let cwd = repository.join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(repository.join(".git")).unwrap();
        OwnServer {
            cli,
            root,
            home,
            repository,
            cwd,
        }
    }

    fn launch(&self, more: &[(&str, &str)]) -> CommandLine {
        let home = [("HOME", self.home.to_str().unwrap())];
        launch_in(&self.cwd, self.cli, &[], &[&home, more].concat())
    }

    /// That a run with `more` set is without the tools, and says `expected` is why.
    pub fn refused(&self, more: &[(&str, &str)], expected: &str) {
        let launch = self.launch(more);
        match &launch.tools {
            GivenTools::NotGiven(why) => assert!(
                why.replace('\\', "/")
                    .contains(&expected.replace('\\', "/"))
                    && why.ends_with("Facade Framework tools are unavailable for this run"),
                "{why}"
            ),
            other => panic!("given the tools beside {expected}: {other:?}"),
        }
        let tools = |word: &String| {
            word.contains("facade-mcp") || word.ends_with("facade-pi.mjs") || word == "--mcp-config"
        };
        assert!(!launch.command.iter().any(tools), "{:?}", launch.command);
        assert!(
            !launch.env.own.contains_key("OPENCODE_CONFIG_CONTENT"),
            "{:?}",
            launch.env.own.keys()
        );
    }

    /// That a run with `more` set is given the tools.
    pub fn given(&self, more: &[(&str, &str)]) {
        let tools = self.launch(more).tools;
        assert!(tools.given(), "{tools:?}");
    }

    /// Writes `text` to `file` in the home folder.
    pub fn write_home(&self, file: &str, text: &str) {
        write(self.home.join(file), text);
    }
}

/// Passes `event`, `input` and the environment in `variables` to the driver for `cli` and returns
/// its response. The test supplies no run folder, process identity or managed instructions.
pub fn on_hook(cli: &str, event: &str, input: &str, variables: &[(&str, &str)]) -> HookOutcome {
    let env: Env = (variables.iter())
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    built_in(cli).on_hook(&Hook {
        event,
        names_cli: true,
        input: input.as_bytes(),
        env: &env,
        folder: None,
        run_process: &|| None,
        instructions: None,
    })
}

/// Asks the driver for `cli` who owns the relay. The test process stands in for both the CLI and
/// the relay. `helpers` lists the intervening processes.
pub fn relay_owner(
    cli: &str,
    helpers: &[ProcessIdentity],
    session: Option<&str>,
    meta: Option<&Value>,
) -> RelayOwner {
    let own = own_process();
    let relay = NativeRelay {
        helpers,
        cli: &own,
        relay: &own,
        folder: Path::new("/nowhere/project"),
        session,
        meta,
    };
    built_in(cli).relay_owner(&relay).unwrap()
}

/// Returns the identity of the test process.
pub fn own_process() -> ProcessIdentity {
    facade_base::process::own_identity().unwrap()
}

/// Checks that the driver for `cli` accepts a relay with `helpers` as the intervening processes
/// only if the call's metadata contains the recorded session ID `id` under `key` (SEC-25).
pub fn native_mcp_evidence(cli: &str, helpers: &[ProcessIdentity], key: &str, id: &str) {
    let owner = |session, meta| relay_owner(cli, helpers, session, meta);
    let matching = json!({ key: id });
    let other = json!({ key: "96da4482-2bae-4a45-b193-a5664c19826a" });
    assert_eq!(owner(Some(id), Some(&matching)), RelayOwner::Run);
    for (session, meta) in [
        (Some(id), Some(&other)),
        (Some(id), None),
        (None, Some(&matching)),
        (None, None),
    ] {
        let found = owner(session, meta);
        assert_eq!(found, RelayOwner::OtherSession, "{session:?} {meta:?}");
    }
}

/// Checks that the driver for `cli` rejects a relay if the recorded session ID `id` is not in
/// canonical form, even when the call's metadata contains the same ID under `key` (SEC-25).
/// `helpers` lists the processes between the CLI and the relay.
pub fn needs_a_canonical_id(cli: &str, helpers: &[ProcessIdentity], key: &str, id: &str) {
    let call = json!({ key: id });
    let owner = relay_owner(cli, helpers, Some(id), Some(&call));
    assert_eq!(owner, RelayOwner::OtherSession, "{id:?}");
}

/// Checks that the driver for `cli` accepts a relay without a run credential only if the CLI
/// started it directly (SEC-25).
pub fn owns_only_direct_relays(cli: &str) {
    assert_eq!(relay_owner(cli, &[], None, None), RelayOwner::Run);
    let helper = own_process();
    assert_eq!(relay_owner(cli, &[helper], None, None), RelayOwner::Other);
}

/// That `cli`, with nothing configured, runs the program of its own name on the PATH. Returns the
/// folder that holds the program.
pub fn runs_its_name_on_path(cli: &str) -> TestFolder {
    let folder = TestFolder::new(&format!("vendor-path-{cli}"));
    let path = folder.join(format!("{cli}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&path, []).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
    }
    assert_eq!(program_on_path(cli, "{}", &folder), Ok(path));
    folder
}

/// The program that `cli` runs with the settings file `settings` and `folder` as the PATH, else why
/// there is none.
pub fn program_on_path(cli: &str, settings: &str, folder: &Path) -> Result<PathBuf, Reason> {
    let env = BTreeMap::from([("PATH".into(), folder.to_str().unwrap().into())]);
    let entries = entries(settings);
    let selected = select(&entries, cli, &env).map_err(|error| error.data.reason)?;
    assert_eq!(selected.name, cli);
    (selected.find_program(folder, &env, None)).map_err(|error| error.data.reason)
}

/// The driver of `known`, for other JSON under the name `cli`.
pub fn registration(known: &str, cli: &'static str, json: &Value) -> Registration {
    let known = crate::REGISTRATIONS
        .iter()
        .find(|one| one.cli() == known)
        .unwrap();
    known.with(cli, json.to_string().leak())
}

/// Sets the field at `path` in the rule for `cli` to `value`, or removes it if `value` is `None`.
/// Returns the CLI built from the edited rule or the validation error.
pub fn edited(cli: &'static str, path: &str, value: Option<Value>) -> Result<&'static Cli, String> {
    let mut json = rule_file(cli);
    let (parent, key) = path.rsplit_once('/').unwrap();
    let parent = json.pointer_mut(parent).unwrap().as_object_mut().unwrap();
    match value {
        Some(value) => parent.insert(key.into(), value),
        None => Some(parent.remove(key).unwrap()),
    };
    let catalog = Catalog::new(vec![registration(cli, cli, &json)].leak());
    catalog.get(cli).map(Option::unwrap).map_err(|error| {
        assert_eq!(error.cli, cli);
        error.problem
    })
}

/// On a Windows console, a line break in what is typed into `cli` goes as `key`, which `record`
/// writes.
pub fn breaks_lines_with(cli: &str, key: LineBreakKey, record: KeyRecord) {
    let known = built_in(cli);
    let console = &typing::rule(known).windows;
    assert_eq!(console.line_break, Some(key), "{cli}");
    assert!(console.records_above_bmp, "{cli}");
    let typing = typing::console(known, true).unwrap();
    assert_eq!(typing.line_break, Some(record), "{cli}");
    assert!(typing.records_above_bmp, "{cli}");
    assert_eq!(
        typing::console(known, false),
        None,
        "{cli}: elsewhere it reads the terminal's bytes"
    );
}

/// `cli` resumes session [`ID`] with `args`.
pub fn resumes_with(cli: &str, args: &[&str]) {
    assert_eq!(resume_args(built_in(cli).profile(), ID).unwrap(), args);
}

/// Registers the driver for `known` as `copied` and checks that the generated hook command contains
/// `named`, the expected text for that registration.
pub fn hooks_name_the_registered_cli(known: &str, named: &str) {
    let folder = TestFolder::new(&format!("rules-copied-driver-{known}"));
    let (run, project) = (folder.join("run"), folder.join("project"));
    std::fs::create_dir_all(&project).unwrap();
    let mut json = rule_file(known);
    json["catalog"]["cli"] = "copied".into();
    let copied = Catalog::new(vec![registration(known, "copied", &json)].leak());
    let copied = Box::leak(Box::new(copied)).get("copied").unwrap().unwrap();
    let run = Run {
        cli: copied,
        program: std::slice::from_ref(&copied.profile().program.name),
        words: &[],
        resume: None,
        unattended: false,
        yolo: false,
        cwd: &project,
        folder: &run,
        env: &Default::default(),
        facade: "/opt/facade",
        home: "/home/.facade",
        session_file: Some(&run.join("session")),
        relay: Some(Relay {
            program: "/opt/facade-mcp",
            credential: "credential",
            agent: "a1",
            home: "/home/.facade",
            instructions: "Instructions",
        }),
    };
    let launch = plan(&run, || true).unwrap();
    let mut texts = launch.command;
    texts.extend(launch.files.into_iter().map(|(_, text)| text));
    // On Windows a command can be an encoded PowerShell script, which quotes each word.
    let scripts: Vec<String> = (texts.iter())
        .flat_map(|text| encoded_scripts(text))
        .map(|script| script.replace('\'', ""))
        .collect();
    texts.extend(scripts);
    assert!(
        texts.iter().any(|text| text.contains(named)),
        "{known}: {texts:?}"
    );
}

/// What a server entry's launcher runs, as text: its words, or on Windows the script its encoded
/// PowerShell command holds.
pub fn launcher_text(server: &serde_json::Value) -> String {
    let args: Vec<&str> = server["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let encoded = args
        .iter()
        .position(|arg| *arg == "-EncodedCommand")
        .and_then(|at| args.get(at + 1));
    encoded
        .and_then(|text| powershell_script(text))
        .unwrap_or_else(|| args.join(" "))
}

/// Returns the PowerShell scripts decoded from the `-EncodedCommand` arguments in `text`.
pub fn encoded_scripts(text: &str) -> Vec<String> {
    let mut words = text
        .split(|c: char| !c.is_ascii_alphanumeric() && !"+/=-".contains(c))
        .filter(|word| !word.is_empty());
    let mut scripts = Vec::new();
    while words.any(|word| word == "-EncodedCommand") {
        scripts.extend(words.next().and_then(powershell_script));
    }
    scripts
}

/// The script in `encoded`, the word after PowerShell's `-EncodedCommand`; none where it is not
/// base64.
pub fn powershell_script(encoded: &str) -> Option<String> {
    let bytes = facade_base::base64::decode(encoded).ok()?;
    let (pairs, rest) = bytes.as_chunks::<2>();
    assert!(rest.is_empty(), "encoded PowerShell is UTF-16");
    let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    Some(String::from_utf16(&units).expect("encoded PowerShell is UTF-16"))
}

/// Runs `script`, an ES module, with Node, and returns whether it ran: false where this machine
/// has no Node.
pub fn run_with_node(script: &str) -> bool {
    let Ok(output) = std::process::Command::new("node")
        .args(["--input-type=module", "-e", script])
        .output()
    else {
        eprintln!("node is not installed: the plugin and extension code is not run");
        return false;
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

/// What the state screens recorded for `cli` expect, each once and in order, with an error's words
/// left out.
pub fn expected(cli: &str) -> Vec<String> {
    let mut expected: Vec<String> = (recorded::screens(cli, "state", cli).iter())
        .map(|screen| screen["expect"].as_str().unwrap())
        .map(|expect| {
            expect
                .split_once(':')
                .map_or(expect, |(kind, _)| match kind {
                    "error" => kind,
                    _ => expect,
                })
        })
        .map(str::to_owned)
        .collect();
    expected.sort();
    expected.dedup();
    expected
}

/// The screen in `cases/<folder>/<file>.json` of `cli` with `label`.
pub fn labeled(cli: &str, folder: &str, file: &str, label: &str) -> Value {
    recorded::screens(cli, folder, file)
        .into_iter()
        .find(|screen| screen["label"] == label)
        .unwrap_or_else(|| panic!("no screen {label}"))
}

/// The reading after each output record of the daemon screen log `log` from `cases/state`,
/// recorded at `cols` by `rows`, with the screen's top row.
pub fn replay_states(cli: &str, log: &str, (cols, rows): (u16, u16)) -> Vec<(String, String)> {
    let data = std::fs::read(recorded::case(cli, &format!("state/{log}"))).unwrap();
    let cli = built_in(cli);
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    let mut screen = facade_screen::Screen::new(cols, rows, 0);
    let mut readings = Vec::new();
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let length = std::str::from_utf8(&rest[..end]).unwrap();
        let length = length.strip_prefix("output ").unwrap().parse().unwrap();
        let (bytes, after) = rest[end + 1..].split_at(length);
        screen.feed(bytes);
        rest = &after[1..];
        let view = Frame::from(screen.view());
        let top = view.rows[0].iter().map(|cell| cell.text()).collect();
        readings.push((written(read_state(cli, &view)), top));
    }
    readings
}

/// Returns the index of the lowest row in `rows` where a dialog control or notice for `cli` starts.
/// The cursor is hidden.
pub fn control(cli: &str, rows: &[&str]) -> Option<usize> {
    let mut screen = Screen::new(120, 24, 0);
    screen.feed(format!("\x1b[?25l{}", rows.join("\r\n")).as_bytes());
    control_row(built_in(cli).profile(), &screen.view().into())
}

/// What `cli` waits for on a screen `cols` wide that shows `rows` and no cursor.
pub fn wait_on(cli: &str, cols: u16, rows: &[&str]) -> Option<WaitKind> {
    let mut screen = Screen::new(cols, 30, 0);
    screen.feed(format!("\x1b[?25l{}", rows.join("\r\n")).as_bytes());
    read_wait(built_in(cli), &screen.view().into())
}

/// MSG-59. How many rows from the screen's last a control of `cli` counts, 1 for the last row
/// alone, looked for up to 20.
pub fn reach(cli: &str, row: &str) -> usize {
    let mut rows = vec![row];
    while control(cli, &rows) == Some(0) && rows.len() < 20 {
        rows.push("history");
    }
    match control(cli, &rows) {
        Some(0) => rows.len(),
        _ => rows.len() - 1,
    }
}

/// MSG-30. What the status patterns of `cli` read as blocked is a wait of `kind`, on a screen that
/// shows `rows` and neither the rule's own waits nor its dialog controls, also while the next frame
/// is drawn. The same words over `composer` are conversation.
pub fn waits_without_its_composer(cli: &str, rows: &str, kind: WaitKind, composer: &str) {
    let cli = built_in(cli);
    let mut screen = Screen::new(80, 24, 0);
    let read = |screen: &Screen| read_wait(cli, &screen.view().into());
    screen.feed(rows.as_bytes());
    assert_eq!(read(&screen), Some(kind), "{rows}");
    let frame = Frame::from(screen.view());
    let control = control_row(cli.profile(), &frame);
    assert_eq!(control, None, "no dialog control: {rows}");
    screen.feed(b"\x1b[?2026h\x1b[2J");
    assert_eq!(
        read(&screen),
        Some(kind),
        "while the next frame is drawn: {rows}"
    );
    screen.feed(format!("\x1b[?2026l\x1b[H{rows}\r\n\r\n{composer}").as_bytes());
    assert_eq!(read(&screen), None, "over the composer: {rows}");
}

/// Returns the state `cli` shows in `frame`, either directly or as a correction to a report.
/// Returns `None` if the reader recognizes no state.
pub fn read_state(cli: &Cli, frame: &Frame) -> Option<CliState> {
    [None, Some(CliState::Working), Some(CliState::Done)]
        .iter()
        .find_map(|reported| state(cli, frame, reported.as_ref()))
        .filter(|state| *state != CliState::Unrecognized)
}

/// MSG-48. Lists the reported states for which `cli` returns a screen reading with `output` on an
/// 80-column, 24-row screen. The list includes `None` if the reader also returns a state without a
/// report.
pub fn read_over(cli: &str, output: &str) -> Vec<Option<CliState>> {
    let mut screen = Screen::new(80, 24, 0);
    screen.feed(output.as_bytes());
    let frame = Frame::from(screen.view());
    let reports = [
        CliState::Idle,
        CliState::Working,
        CliState::Done,
        CliState::waits(WaitKind::Question),
        CliState::Error { text: None },
        CliState::Asked,
        CliState::TakenBack,
        CliState::Unrecognized,
    ];
    let reads =
        |reported: &Option<CliState>| state(built_in(cli), &frame, reported.as_ref()).is_some();
    (reports.map(Some).into_iter().chain([None]))
        .filter(reads)
        .collect()
}

/// How a recording writes `state`.
pub fn written(state: Option<CliState>) -> String {
    match state {
        None => "none".into(),
        Some(CliState::Working) => "working".into(),
        Some(CliState::Idle) => "idle".into(),
        Some(CliState::Blocked {
            kind: Some(kind), ..
        }) => format!("blocked:{kind:?}").to_lowercase(),
        Some(CliState::Error { text: Some(words) }) => format!("error:{words}"),
        Some(state) => panic!("no recording names {state:?}"),
    }
}

pub mod recorded {
    //! A recording belongs to the CLI named by its folder under `tests/cases/`. Different CLIs can
    //! use the same file name.
    //!
    //! A screen entry can store the width (`cols`) and an array of `rows`. Each row stores its
    //! `cells` as a single string or one string per cell. The `bold`, `dim`, `inverse` and
    //! `colored` ranges include the start index and exclude the end index. The `cursor` field gives
    //! the position, and `cursor_hidden` controls visibility.
    //!
    //! Alternatively, an entry can store the terminal dimensions (`cols` and `rows`) and the
    //! `output` to replay. The first such entry starts with a blank terminal. Later output entries
    //! update that same terminal.
    //!
    //! In `tests/cases/<cli>/input/`, `wait` can say whether the CLI is waiting or specify what it
    //! is waiting for. The `controls` field says whether a dialog control is visible. If the
    //! expected line differs from the text typed, `shown` gives the expected line or `null` for no
    //! line. On a single-row draft, `learns_box` marks a group of screens from which the reader
    //! should learn the shape of the input box.
    //!
    //! In `tests/cases/<cli>/state/`, `label` identifies the CLI version and the screen and may
    //! also name the platform. The `expect` field gives the expected state (`working`, `idle`,
    //! `blocked:<kind>` or `error:<the CLI's words>`), or `none` if the screen provides no evidence
    //! of the state. Tests for individual CLIs specify which states their recordings must cover.

    use std::path::{Path, PathBuf};

    use facade_screen::{Screen, ScreenView, VisibleCell};
    use serde_json::Value;
    use unicode_width::UnicodeWidthStr;

    /// Whether this build has the CLIs for tests.
    pub const TEST_BUILD: bool = cfg!(any(debug_assertions, feature = "perf"));

    fn root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    }

    /// Each CLI of this build, by name, and the folder of its recordings.
    pub fn cases() -> Vec<(String, PathBuf)> {
        cases_in(root())
    }

    /// The same for a crate in `root`.
    pub fn cases_in(root: &Path) -> Vec<(String, PathBuf)> {
        let mut found: Vec<_> = std::fs::read_dir(root.join("src"))
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| (entry.file_name().into_string().unwrap(), entry.path()))
            .filter(|(cli, folder)| {
                let rule = folder.join(format!("{cli}.json"));
                rule.is_file() && (TEST_BUILD || read_json(&rule)["catalog"]["test_only"] != true)
            })
            .map(|(cli, _)| {
                let recordings = root.join("tests/cases").join(&cli);
                (cli, recordings)
            })
            .collect();
        found.sort();
        found
    }

    /// The recording of `cli` at `path` in the CLI's folder of `cases`, such as `state/muse.json`.
    pub fn case(cli: &str, path: &str) -> PathBuf {
        let file = root().join("tests/cases").join(cli).join(path);
        assert!(file.is_file(), "{cli} has no {path}");
        file
    }

    /// The files of `folder` in name order, none where there is no such folder.
    pub fn files(folder: &Path) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(folder).into_iter().flatten();
        let mut files: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
        files.sort();
        files
    }

    /// The JSON files of `folder` in name order.
    pub fn json_files(folder: &Path) -> Vec<PathBuf> {
        let mut files = files(folder);
        files.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
        files
    }

    pub fn read_json(path: &Path) -> Value {
        let file = path.display();
        let bytes = std::fs::read(path).unwrap_or_else(|err| panic!("{file}: {err}"));
        serde_json::from_slice(&bytes).unwrap_or_else(|err| panic!("{file}: {err}"))
    }

    /// The screens recorded in `cases/<folder>/<name>.json` of `cli`.
    pub fn screens(cli: &str, folder: &str, name: &str) -> Vec<Value> {
        entries(&case(cli, &format!("{folder}/{name}.json")))
    }

    /// The entries of the recording at `path`: a list, or the one dialog of a file in `dialogs`.
    pub fn entries(path: &Path) -> Vec<Value> {
        let dialog = path
            .parent()
            .is_some_and(|folder| folder.ends_with("dialogs"));
        match read_json(path) {
            Value::Array(entries) if !dialog && !entries.is_empty() => entries,
            entry @ Value::Object(_) if dialog => vec![entry],
            _ if dialog => panic!("{}: expected one dialog", path.display()),
            _ => panic!("{}: expected a list of screens", path.display()),
        }
    }

    /// Each entry of the recording at `path`, with its screen. The `output` of one entry goes on in
    /// the terminal of the one before it.
    pub fn replay(path: &Path) -> Vec<(Value, ScreenView)> {
        let file = path.display();
        let mut terminal: Option<Screen> = None;
        let views = entries(path).into_iter().map(|entry| {
            let label = &entry["label"];
            let view = if let Some(output) = entry["output"].as_str() {
                let side = |side: &str| {
                    let size = entry[side]
                        .as_u64()
                        .and_then(|size| u16::try_from(size).ok());
                    size.filter(|size| *size > 0)
                        .unwrap_or_else(|| panic!("{file} {label}: no {side}"))
                };
                let (cols, rows) = (side("cols"), side("rows"));
                let screen = terminal.get_or_insert_with(|| Screen::new(cols, rows, 0));
                assert!(!output.is_empty(), "{file} {label}: no output");
                screen.feed(output.as_bytes());
                assert!(
                    screen.output_frame_complete(),
                    "{file} {label}: incomplete final frame"
                );
                let view = screen.view();
                assert_eq!(
                    (view.cols, view.rows.len()),
                    (cols.into(), rows.into()),
                    "{file} {label}: another size than the entry before it"
                );
                view
            } else if entry["rows"].is_array() {
                view_of(&entry)
            } else {
                panic!("{file} {label}: an entry with no screen");
            };
            (entry, view)
        });
        views.collect()
    }

    /// Whether a recorded screen waits for the person. `wait` says it where `expect`, which is what
    /// an earlier reader made of the input, does not: true, false, or what it waits for.
    pub fn waits(screen: &Value) -> bool {
        match &screen["wait"] {
            Value::Null => screen["expect"] == "interaction",
            wait => *wait != false,
        }
    }

    /// Whether character `index` of a row lies in one of `ranges`, each a start and an end index.
    fn within(ranges: &Value, index: usize) -> bool {
        ranges.as_array().is_some_and(|ranges| {
            ranges.iter().any(|range| {
                range[0].as_u64().is_some_and(|start| index as u64 >= start)
                    && range[1].as_u64().is_some_and(|end| (index as u64) < end)
            })
        })
    }

    /// The view of a recorded screen: each row's characters at their columns, padded to the
    /// screen's width.
    pub fn view_of(screen: &Value) -> ScreenView {
        let cols = screen["cols"].as_u64().unwrap() as usize;
        let rows: Vec<Vec<VisibleCell>> = screen["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let chars: Vec<String> = match &row["cells"] {
                    Value::String(text) => text.chars().map(|c| c.to_string()).collect(),
                    Value::Array(cells) => cells
                        .iter()
                        .map(|cell| cell.as_str().unwrap_or(" ").to_string())
                        .collect(),
                    _ => Vec::new(),
                };
                let (mut cells, mut column, mut index) = (Vec::new(), 0, 0);
                while index < chars.len() || column < cols {
                    let text = chars.get(index).cloned().unwrap_or_else(|| " ".into());
                    let width = UnicodeWidthStr::width(text.as_str()).max(1);
                    let mut cell = VisibleCell::new(&text, column);
                    cell.bold = within(&row["bold"], index);
                    cell.dim = within(&row["dim"], index);
                    cell.inverse = within(&row["inverse"], index);
                    cell.colored = within(&row["colored"], index);
                    cell.foreground = u32::from(cell.colored);
                    cells.push(cell);
                    column += width;
                    index += 1;
                }
                cells
            })
            .collect();
        let cursor = &screen["cursor"];
        let cursor = (
            cursor["x"].as_u64().unwrap_or(0) as usize,
            cursor["y"].as_u64().unwrap_or(0) as usize,
        );
        let continues = vec![false; rows.len()];
        ScreenView {
            rows,
            cols,
            continues,
            cursor,
            cursor_visible: screen["cursor_hidden"] != true,
            synchronized_update: false,
        }
    }
}
