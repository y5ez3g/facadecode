//! Handles `facade hook …` commands. A hook accepts up to 1 MiB of standard input and waits up to
//! one second for it. The CLI's driver interprets the input and prepares any reply. The hook always
//! exits with status 0 so a failure does not interrupt the CLI.
//!
//! Facade Framework can configure the following hooks for a managed run.
//!
//! - `session-start [<session-file>] [--cli <cli>] [--instructions]` records the reported session
//!   in the run's session file. If the command omits the file, the hook uses `FACADE_AGENT` to find
//!   the run folder. The driver can restrict reports to the run's own session. With
//!   `--instructions`, the hook also prints the managed instructions as `instructions` does.
//! - `session-prompt <session-file> <cli>` records the session the CLI reports when a prompt is
//!   submitted. It uses the same run folder and session checks as `session-start`.
//! - `title <session-file> [<command>] [--cli <cli>]` records the session identified in the title
//!   input. It then passes the same input to `command`, the person's title command, if supplied.
//!   Only that command's output reaches the CLI.
//! - `instructions <cli> [<instructions-file>]` prints the managed instructions saved in the run
//!   folder at launch, in the format the CLI expects. If the command omits the file, the hook uses
//!   `FACADE_AGENT` to find the run folder.
//! - `approve <cli>` prints the driver's response to a tool approval request. The hook approves
//!   calls only to Facade Framework's tools on the run's server.
//!
//! With `--home <home>`, the hook uses the specified Facade home regardless of the inherited
//! `FACADE_HOME`. If a run belongs to another home, the hook leaves it untouched and logs the
//! mismatch in `framework/logs/hook.log` under the specified home. Hook commands from earlier
//! versions omit `--home` (START-67).
//!
//! A hook that finds no run records nothing. If the command names a CLI, the hook uses only that
//! CLI's rule file and driver. If a command from 0.1.0 or 0.1.1 omits the CLI's name, the hook
//! looks it up in the agent's record (START-17).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use facade_base::system::{SYSTEM, System};
use facade_base::{files::same_path, log, paths};
use facade_daemon::saved;
use facade_kernel::interface::hooks::{Hook, save_session};
use facade_kernel::interface::launch::INSTRUCTIONS_FILE;
use facade_kernel::interface::session::SESSION_FILE;
use facade_kernel::interface::{Catalog, Cli};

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

/// Runs the hook without propagating errors to the CLI. `agent` is the value of `FACADE_AGENT` for
/// this run. `named` is the Facade home specified by the hook command.
pub(crate) fn run(event: HookEvent, agent: Option<&str>, named: Option<&NamedHome>) {
    // Read the event, file path, expected file name and CLI name from the command. Also check
    // whether to pass the run's managed instructions to the driver.
    let (word, file, name, instructs) = match &event {
        HookEvent::SessionStart {
            file,
            cli,
            instructions,
            ..
        } => {
            let file = file.as_deref().map(|file| (file, SESSION_FILE));
            ("session-start", file, cli.as_deref(), *instructions)
        }
        HookEvent::SessionPrompt { file, cli } => {
            let file = Some((&**file, SESSION_FILE));
            ("session-prompt", file, Some(&**cli), false)
        }
        HookEvent::Title { file, cli, .. } => {
            let file = Some((&**file, SESSION_FILE));
            ("title", file, cli.as_deref(), false)
        }
        HookEvent::Instructions { cli, file } => {
            let file = file.as_deref().map(|file| (file, INSTRUCTIONS_FILE));
            ("instructions", file, Some(&**cli), true)
        }
        HookEvent::Approve { cli } => ("approve", None, Some(&**cli), false),
    };
    // An approval hook needs no run folder, so it skips the agent lookup.
    let agent = agent.filter(|_| word != "approve");
    // A file path identifies the run. Only commands without a file rely on the environment to
    // identify it (START-67).
    let foreign = named.and_then(|named| match file {
        Some((file, _)) => (!named.holds(file)).then_some(file),
        None => agent.and(named.foreign.as_deref()),
    });
    if let (Some(named), Some(foreign)) = (named, foreign) {
        named.note_mismatch(foreign);
    }
    // Look up the run folder before reading the hook's input or any CLI rule file (START-17). A
    // resume removes the old folder and creates one with a different name, so a late event
    // addressed to the old folder cannot affect the new run.
    let folder = match file {
        _ if foreign.is_some() => None,
        Some((file, name)) => run_folder(file, name),
        None => agent_run_folder(agent),
    };
    let agent = folder.as_deref().and_then(agent_of);
    let cli = match name {
        // Only `instructions` and `approve` can return a driver response without a run.
        _ if agent.is_none() && !matches!(word, "instructions" | "approve") => None,
        Some(name) => built_in(name),
        None => (agent.and_then(saved::agent_cli)).and_then(|name| built_in(&name)),
    };
    let theirs = match &event {
        HookEvent::Title { command, .. } => command.as_deref().filter(|line| !line.is_empty()),
        _ => None,
    };
    if cli.is_none() && theirs.is_none() {
        return;
    }
    let input = read_input().unwrap_or_default();
    if let Some(cli) = cli {
        let instructions = (folder.as_deref().filter(|_| instructs))
            .and_then(|folder| std::fs::read_to_string(folder.join(INSTRUCTIONS_FILE)).ok());
        let hook = Hook {
            event: word,
            names_cli: name.is_some(),
            input: &input,
            env: &own_environment(),
            folder: folder.as_deref(),
            run_process: &|| saved::run_process(agent?, cli.name()),
            instructions: instructions.as_deref(),
        };
        let outcome = cli.on_hook(&hook);
        if let Some(folder) = &folder {
            // A write failure must not interrupt the CLI.
            let _ = save_session(cli, folder, &outcome.session);
        }
        if let Some(output) = outcome.output {
            print_or_end!("{output}");
        }
    }
    if let Some(command) = theirs {
        pipe_to_shell(command, &input);
    }
}

/// The CLI a hook names. None where this build has no such CLI.
fn built_in(cli: &str) -> Option<&'static Cli> {
    Catalog::installed().cli_if_valid(Some(cli))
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
        && let Some(cli) = cli.as_deref().and_then(OsStr::to_str).and_then(built_in)
    {
        let hook = Hook {
            event: "instructions",
            names_cli: true,
            input: b"",
            env: &BTreeMap::new(),
            folder: None,
            run_process: &|| None,
            instructions: None,
        };
        if let Some(output) = cli.on_hook(&hook).output {
            println_or_end!("{output}");
        }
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

/// Returns the agent ID for the run in `folder`. The parent folder's name is the agent ID.
fn agent_of(folder: &Path) -> Option<&str> {
    folder.parent()?.file_name()?.to_str()
}

/// Returns the hook's environment variables whose names and values are valid UTF-8.
fn own_environment() -> BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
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
