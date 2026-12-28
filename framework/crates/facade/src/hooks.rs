//! `facade hook …`: what a CLI's hooks run. A hook reads its input from standard input, at most 1
//! MiB and for at most one second, prints its output in the format of the CLI it names, as
//! `facade_kernel::interface::hooks` gives it, and never stands in the CLI's way: it exits 0
//! whatever happens.
//!
//! Hooks of a run Facade Framework started:
//!
//! - `session-start [<session-file>] [--cli <cli>] [--instructions]` saves the session the input
//!   names in the run's session file. Without a file it uses the run's folder in `FACADE_RUN`, or
//!   that of `FACADE_AGENT` for a CLI whose process it checks (LIFE-48) and for hooks of earlier
//!   versions. The run's environment can restrict this to its own session. With `--instructions` it then prints the
//!   managed instructions as `instructions` does. The old `--skill` flag is accepted and ignored.
//! - `session-prompt <session-file> <cli>` saves the session the CLI names when a prompt is
//!   submitted, using the same run folder and session checks.
//! - `title <session-file> [<command>] [--cli <cli>]` saves the session the title input names in the same way,
//!   then hands the same input to `command`, the person's own title command, whose output alone
//!   reaches the CLI.
//! - `instructions <cli> [<instructions-file>]` prints the managed instructions that the run's start
//!   wrote in the run's folder, where the CLI wants them at that hook. Without a file it uses the
//!   folder of `FACADE_AGENT`.
//! - `approve <cli>` prints an approval for a call of one of Facade Framework's own tools, and decides
//!   nothing about any other tool.
//!
//! START-67: `--home <home>` names the Facade home of the run, whatever `FACADE_HOME` holds. A hook
//! given a run of another home leaves it alone and writes a line to `framework/logs/hook.log` in its
//! own. Hooks of runs that earlier versions started name no home.
//!
//! A hook that finds no run does nothing more. One that finds a run reads only the rule of the CLI
//! it names. Hooks of runs that earlier versions started name none and go by every CLI's rule. The
//! session hooks skip background jobs of their session.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use facade_base::process::ProcessIdentity;
use facade_base::system::{SYSTEM, System};
use facade_base::{files::same_path, log, paths, process};
use facade_kernel::interface::catalog::{Catalog, Cli};
use facade_kernel::interface::environment::RUN_FOLDER;
use facade_kernel::interface::hooks::HookRules;
use facade_kernel::interface::launch::INSTRUCTIONS_FILE;
use facade_kernel::interface::session::{SESSION_FILE, SessionChange};
use serde_json::Value;

use crate::output::{print_or_end, println_or_end};

/// The most hook input read.
const MAX_INPUT_BYTES: u64 = 1024 * 1024;
/// How long a hook waits for the end of its input.
const INPUT_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(clap::Subcommand)]
pub(crate) enum HookEvent {
    /// Record the session the CLI selected. Reads the hook's input from standard input and exits 0
    /// whatever happens.
    SessionStart {
        /// The run's session file. Defaults to the run of FACADE_RUN or FACADE_AGENT.
        file: Option<PathBuf>,
        /// Accepted and ignored for older run hooks.
        #[arg(long)]
        skill: bool,
        /// The CLI whose hook runs it. Older run hooks leave it out.
        #[arg(long, hide = true)]
        cli: Option<String>,
        /// Also print the instructions of the run's agent, as `instructions` does.
        #[arg(long, hide = true, requires = "cli")]
        instructions: bool,
    },
    /// Record the session the CLI reports when a prompt is submitted.
    SessionPrompt {
        /// The run's session file, an absolute path in the private run folder.
        file: PathBuf,
        /// The CLI whose hook runs it.
        cli: String,
    },
    /// Antigravity's title command: write the conversation it shows to the run's session file, then
    /// run the person's own title command with the same input. Reads the input from standard input
    /// and exits 0 whatever happens.
    Title {
        /// The run's session file, an absolute path in the private run folder.
        file: PathBuf,
        /// The person's own title command, a shell command.
        command: Option<String>,
        /// The CLI whose hook runs it. Older run hooks leave it out.
        #[arg(long, hide = true)]
        cli: Option<String>,
    },
    /// Print the instructions of the run's agent, as its run's start wrote them in the run's
    /// folder, as the CLI's hook output, for a CLI that shows its model no MCP server's
    /// instructions. Reads the hook's input from standard input and exits 0 whatever happens.
    Instructions {
        /// The CLI whose hook runs it: muse or agy.
        cli: String,
        /// The run's instructions, an absolute path in the private run folder. Defaults to those of
        /// the run of FACADE_AGENT.
        file: Option<PathBuf>,
    },
    /// Approve, as the CLI's hook output, a call of one of Facade Framework's own tools that the CLI would
    /// ask the person about, for a CLI with no rule that approves one server's tools. Reads the
    /// hook's input from standard input and exits 0 whatever happens.
    Approve {
        /// The CLI whose hook runs it: muse.
        cli: String,
    },
}

/// START-67: the Facade home that a hook's command names, which `FACADE_HOME` holds by now.
pub(crate) struct NamedHome {
    pub(crate) home: PathBuf,
    /// Another home that `FACADE_HOME` held, whose agent `FACADE_AGENT` then names.
    pub(crate) foreign: Option<PathBuf>,
}

impl NamedHome {
    fn framework(&self) -> PathBuf {
        self.home.join("framework")
    }

    /// Whether `file`, a run's session file or another in its folder, lies where this home keeps
    /// its runs. The run itself can be gone.
    fn holds(&self, file: &Path) -> bool {
        (file.ancestors().nth(3))
            .is_some_and(|runs| same_path(runs, &self.framework().join("runs")))
    }

    /// Notes that the hook was given `received`, a run's file or the home of a run's environment,
    /// which is another home's.
    fn note_mismatch(&self, received: &Path) {
        log::append(
            &self.framework().join("logs/hook.log"),
            "hook",
            "warn",
            &format!(
                "ignored hook for a run in another Facade home (received {})",
                received.display()
            ),
        );
    }
}

/// Runs a hook: reads its input and prints its output in the CLI's format, never failing. `agent`
/// is the run's `FACADE_AGENT`, whose folder holds the run's instructions. `named` is the home that
/// the hook's command names.
pub(crate) fn run(event: HookEvent, agent: Option<&str>, named: Option<&NamedHome>) {
    // START-36: the session file of the run whose folder the environment names to a shared hook.
    let shared = match &event {
        HookEvent::SessionStart {
            file: None,
            cli: Some(_),
            ..
        } => std::env::var_os(RUN_FOLDER)
            .filter(|folder| !folder.is_empty())
            .map(|folder| Path::new(&folder).join(SESSION_FILE)),
        _ => None,
    };
    let file = match &event {
        HookEvent::SessionStart { file, .. } => file.as_deref(),
        HookEvent::SessionPrompt { file, .. } | HookEvent::Title { file, .. } => Some(&**file),
        HookEvent::Instructions { file, .. } => file.as_deref(),
        HookEvent::Approve { .. } => None,
    };
    // A file says which run it is, so only a hook without one goes by the run's environment.
    let foreign = named.and_then(|named| match file {
        Some(file) => (!named.holds(file)).then_some(file),
        None if matches!(event, HookEvent::Approve { .. }) => None,
        None => (shared.as_deref().filter(|file| !named.holds(file)))
            .or(agent.and(named.foreign.as_deref())),
    });
    if let (Some(named), Some(foreign)) = (named, foreign) {
        named.note_mismatch(foreign);
    }
    let agent = agent.filter(|_| file.is_some() || foreign.is_none());
    match event {
        HookEvent::SessionStart {
            file,
            cli,
            instructions,
            ..
        } => {
            let run = match file {
                Some(file) => HookRun::File(file),
                None => HookRun::Shared {
                    file: shared,
                    agent,
                },
            };
            let start = report_run_session(run, cli.as_deref(), HookRules::session_start);
            if instructions
                && let Some((folder, input)) = start
                && let Some(cli) = cli.as_deref().and_then(built_in)
            {
                print_run_start(cli, serde_json::from_slice(&input).ok(), Some(&folder));
            }
        }
        HookEvent::SessionPrompt { file, cli } => {
            report_run_session(HookRun::File(file), Some(&cli), HookRules::session_prompt);
        }
        HookEvent::Title { file, command, cli } => {
            retitle(&file, command.as_deref(), cli.as_deref())
        }
        HookEvent::Instructions { cli, file } => {
            let input = read_json();
            // START-27: a hook that names the run's file reads it only from the agent's sole run
            // folder.
            let folder = match file {
                Some(file) => run_folder(&file, INSTRUCTIONS_FILE),
                None => agent_run_folder(agent),
            };
            if let Some(cli) = built_in(&cli) {
                print_run_start(cli, input, folder.as_deref());
            }
        }
        HookEvent::Approve { cli } => print_approval(&cli),
    }
}

/// The CLI a hook names. None where this build has no such CLI.
fn built_in(cli: &str) -> Option<&'static Cli> {
    Catalog::installed().cli_if_valid(Some(cli))
}

/// START-17: the rules a hook goes by: those of the CLI its command names, or of every CLI where
/// it names none. None where this build has no such CLI.
fn rules(cli: Option<&str>) -> Option<HookRules<'static>> {
    match cli {
        Some(cli) => built_in(cli).map(HookRules::Of),
        None => Some(HookRules::Every(Catalog::installed())),
    }
}

/// LIFE-48: an inherited agent hint only selects a candidate. The nearest native CLI must be
/// exactly the committed active run, including its birth identity. No credential is read here.
fn session_hook_is_current_run(cli: &str, agent: Option<&str>) -> bool {
    let Some(agent) = agent else { return false };
    let Some(expected) = facade_daemon::saved::run_process(agent, cli) else {
        return false;
    };
    let Some(image) = process::executable(&expected).ok().flatten() else {
        return false;
    };
    let Ok(mut child) = process::own_identity() else {
        return false;
    };
    let parents = std::iter::from_fn(|| {
        let parent = process::parent_identity(&child).ok().flatten()?;
        let image = process::executable(&parent).ok().flatten();
        child = parent.clone();
        Some((parent, image))
    });
    nearest_session_process_is_run(built_in(cli), &expected, &image, parents)
}

fn nearest_session_process_is_run(
    cli: Option<&Cli>,
    expected: &ProcessIdentity,
    managed_image: &Path,
    parents: impl IntoIterator<Item = (ProcessIdentity, Option<PathBuf>)>,
) -> bool {
    for (process, image) in parents {
        let Some(image) = image else { return false };
        if cli.is_some_and(|cli| cli.is_hook_process(&image, managed_image)) {
            return process == *expected;
        }
    }
    false
}

/// What tells a session hook its run.
enum HookRun<'a> {
    /// The session file its command names.
    File(PathBuf),
    /// The CLI's environment, for a hook that the runs in a project share: the session file in the
    /// folder that [`RUN_FOLDER`] names, and the agent.
    Shared {
        file: Option<PathBuf>,
        agent: Option<&'a str>,
    },
}

/// Saves the run's own session the hook input names in its session file. START-17: the run is
/// looked for before anything is read, so that a hook without one costs its CLI no more. Returns
/// the run's folder and the input, where it read one.
fn report_run_session(
    run: HookRun,
    cli: Option<&str>,
    report: fn(&HookRules<'static>, &[u8]) -> SessionChange,
) -> Option<(PathBuf, Vec<u8>)> {
    let named = |file: &Path| run_folder(file, SESSION_FILE);
    let (by_file, by_agent, agent) = match &run {
        HookRun::File(file) => (named(file), None, None),
        HookRun::Shared { file, agent } => (
            file.as_deref().and_then(named),
            agent_run_folder(*agent),
            *agent,
        ),
    };
    if by_file.is_none() && by_agent.is_none() {
        return None;
    }
    let rules = rules(cli)?;
    // LIFE-48, START-36: only a CLI whose process is checked, or a command of an earlier version,
    // goes by the agent.
    let shared = matches!(run, HookRun::Shared { .. });
    let checked = cli.filter(|name| shared && built_in(name).is_some_and(Cli::needs_hook_process));
    let by_agent_alone = shared && (cli.is_none() || checked.is_some());
    let folder = if by_agent_alone { by_agent } else { by_file }?;
    if in_background_job(rules) {
        return None;
    }
    let input = read_input()?;
    // Bind the folder before checking the source. A resume removes that folder rather than
    // reusing its name, so a late event can never resolve the replacement run after attribution.
    let change = report(&rules, &input);
    if change != SessionChange::Ignore
        && checked.is_none_or(|name| session_hook_is_current_run(name, agent))
    {
        save_session(rules, &folder, &change);
    }
    Some((folder, input))
}

/// `title <file> [<command>]`: saves the session the title input names in `file`, then hands the
/// same input to the person's own title command `command`.
fn retitle(file: &Path, command: Option<&str>, cli: Option<&str>) {
    let input = read_input().unwrap_or_default();
    if let Some(folder) = run_folder(file, SESSION_FILE)
        && let Some(rules) = rules(cli)
    {
        save_session(rules, &folder, &rules.title(&input));
    }
    if let Some(command) = command.filter(|command| !command.is_empty()) {
        pipe_to_shell(command, &input);
    }
}

/// Keeps a CLI running if its managed hook cannot be parsed.
pub(crate) fn skip(error: &clap::Error) -> ! {
    let mut words = std::env::args_os().skip(2);
    let event = words.next();
    let cli = words.next();
    facade_base::log::write(
        "facade",
        "warn",
        &format!("ignored a hook this build cannot use: {:?}", error.kind()),
    );
    if event.as_deref().is_some_and(|word| word == "instructions")
        && let Some(output) = cli
            .as_deref()
            .and_then(std::ffi::OsStr::to_str)
            .and_then(|cli| Catalog::installed().cli_if_valid(Some(cli)))
            .and_then(|cli| cli.run_start_output(None, None, |_| None))
    {
        println_or_end!("{output}");
    }
    std::process::exit(0)
}

/// The canonical runs root in the selected Facade home.
fn runs_root() -> Option<PathBuf> {
    paths::framework_folder()
        .ok()?
        .join("runs")
        .canonicalize()
        .ok()
}

/// The private folder of the agent's sole run under the canonical runs root.
fn private_run_folder(runs: &Path, agent: &str) -> Option<PathBuf> {
    let digits = agent.strip_prefix('a')?;
    if digits.is_empty() || !digits.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let folder = facade_kernel::interface::session::run_folder(runs, agent)?;
    (folder.canonicalize().ok()? == folder).then_some(folder)
}

fn agent_run_folder(agent: Option<&str>) -> Option<PathBuf> {
    let agent = agent?;
    private_run_folder(&runs_root()?, agent)
}

/// The folder of `file`, an absolute path of a run's file called `name`, where that is the agent's
/// sole run folder in this home.
fn run_folder(file: &Path, name: &str) -> Option<PathBuf> {
    if !file.is_absolute() || file.file_name() != Some(OsStr::new(name)) {
        return None;
    }
    let runs = runs_root()?;
    let folder = file.parent()?.canonicalize().ok()?;
    let agent = folder.parent()?.strip_prefix(&runs).ok()?.to_str()?;
    (private_run_folder(&runs, agent)? == folder).then_some(folder)
}

/// Returns the hook's environment variables whose names and values are valid UTF-8.
fn own_environment() -> BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// Applies the hook's session change in `folder`. A write failure must not interrupt the CLI.
fn save_session(rules: HookRules, folder: &Path, change: &SessionChange) {
    let env = || own_environment();
    let _ = facade_kernel::interface::hooks::save_session(rules, folder, change, env);
}

/// Runs the shell command `command`, with the shell the CLI that runs title hooks uses, with
/// `input` on its standard input and the hook's standard output and error as its own, and waits
/// for it.
fn pipe_to_shell(command: &str, input: &[u8]) {
    let (program, arguments): (_, &[&str]) = match SYSTEM {
        System::Unix => ("/bin/sh", &["-c"]),
        System::Windows => ("cmd.exe", &["/d", "/s", "/c"]),
    };
    let shell = Command::new(program)
        .args(arguments)
        .arg(command)
        .stdin(Stdio::piped())
        .spawn();
    if let Ok(mut shell) = shell {
        if let Some(mut stdin) = shell.stdin.take() {
            let _ = stdin.write_all(input);
        }
        let _ = shell.wait();
    }
}

/// Prints the managed instructions in `folder`, the run's, in the format of `cli`'s hooks. `input`
/// is the hook's.
fn print_run_start(cli: &Cli, input: Option<Value>, folder: Option<&Path>) {
    let instructions =
        folder.and_then(|folder| std::fs::read_to_string(folder.join(INSTRUCTIONS_FILE)).ok());
    if let Some(output) = cli.run_start_output(input.as_ref(), instructions.as_deref(), variable) {
        print_or_end!("{output}");
    }
}

/// `approve <cli>`: prints the approval of a call of one of Facade Framework's own tools.
fn print_approval(cli: &str) {
    let Some(cli) = built_in(cli) else { return };
    if let Some(output) = read_json().and_then(|input| cli.approval_output(&input, variable)) {
        print_or_end!("{output}");
    }
}

/// Reads `name` from the hook's environment.
fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Whether the hook runs in a background job of its session.
fn in_background_job(rules: HookRules) -> bool {
    rules
        .background_job_variables()
        .any(|name| std::env::var_os(name).is_some_and(|dir| !dir.is_empty()))
}

/// The hook's input as JSON, or None where it is not.
fn read_json() -> Option<Value> {
    serde_json::from_slice(&read_input()?).ok()
}

/// The hook's input: None where it is over 1 MiB, cannot be read, or has not ended after a second.
fn read_input() -> Option<Vec<u8>> {
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let mut input = Vec::new();
        let limit = MAX_INPUT_BYTES + 1;
        let whole = std::io::stdin().take(limit).read_to_end(&mut input).is_ok()
            && input.len() as u64 <= MAX_INPUT_BYTES;
        let _ = done.send(whole.then_some(input));
    });
    finished.recv_timeout(INPUT_TIMEOUT).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LIFE-48: the nearest CLI, not an inherited agent hint, owns the hook event.
    #[test]
    fn shared_session_hook_requires_the_nearest_cli_and_its_birth() {
        let managed = ProcessIdentity {
            pid: 20,
            birth: "old".into(),
        };
        let grok = facade_drivers::catalog().get("grok").unwrap();
        let image = Path::new("/tools/grok");
        let parent = |pid, birth: &str, executable: Option<&str>| {
            (
                ProcessIdentity {
                    pid,
                    birth: birth.into(),
                },
                executable.map(PathBuf::from),
            )
        };
        assert!(nearest_session_process_is_run(
            grok,
            &managed,
            image,
            [
                parent(21, "shell", Some("/bin/sh")),
                parent(20, "old", Some("/tools/grok")),
            ]
        ));
        // A nested CLI from another installation still terminates the search.
        assert!(!nearest_session_process_is_run(
            grok,
            &managed,
            image,
            [
                parent(30, "nested", Some("/other/grok")),
                parent(20, "old", Some("/tools/grok")),
            ]
        ));
        assert!(!nearest_session_process_is_run(
            grok,
            &managed,
            image,
            [parent(20, "reused", Some("/tools/grok")),]
        ));
        assert!(!nearest_session_process_is_run(
            grok,
            &managed,
            image,
            [
                parent(21, "unreadable", None),
                parent(20, "old", Some("/tools/grok")),
            ]
        ));
        assert!(!nearest_session_process_is_run(grok, &managed, image, []));
        assert!(!nearest_session_process_is_run(
            None,
            &managed,
            image,
            [parent(20, "old", Some("/tools/grok")),]
        ));
        // A configured executable is also a CLI root, including nested copies.
        let custom = Path::new("/tools/facade-fakecli");
        assert!(!nearest_session_process_is_run(
            grok,
            &managed,
            custom,
            [
                parent(30, "nested", Some("/tools/facade-fakecli")),
                parent(20, "old", Some("/tools/facade-fakecli")),
            ]
        ));
    }
}
