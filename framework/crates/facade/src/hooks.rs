//! Handles `facade hook <EVENT> [ARGS]...` commands. A hook accepts up to 1 MiB of standard input
//! and waits up to one second for it. The hook finds the run and the CLI, then hands the event,
//! the words after it and the input to that CLI's driver, which interprets the input and prepares
//! any reply. The hook always exits with status 0 so a failure does not interrupt the CLI.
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
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use facade_base::{files::same_path, log, paths};
use facade_daemon::saved;
use facade_kernel::interface::hooks::{Hook, save_session};
use facade_kernel::interface::{Catalog, Cli};

use crate::output::print_or_end;

/// The most hook input read.
const MAX_INPUT_BYTES: u64 = 1024 * 1024;
/// How long a hook waits for the end of its input.
const INPUT_TIMEOUT: Duration = Duration::from_secs(1);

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

/// Takes the `--home <path>` pair out of a hook command's `words`, where it names an absolute
/// path. The home is selected before anything else reads it (START-67).
pub(crate) fn take_home(words: &mut Vec<String>) -> Option<PathBuf> {
    if let Some(at) = words.iter().position(|word| word == "--home") {
        let home = PathBuf::from(words.get(at + 1)?);
        if home.is_absolute() {
            words.drain(at..at + 2);
            return Some(home);
        }
        return None;
    }
    let at = words.iter().position(|word| word.starts_with("--home="))?;
    let home = PathBuf::from(words[at]["--home=".len()..].to_owned());
    if home.is_absolute() {
        words.remove(at);
        return Some(home);
    }
    None
}

/// Runs the hook without propagating errors to the CLI. `words` is the event and the words after
/// it, without the `--home` pair. `agent` is the value of `FACADE_AGENT` for this run. `named` is
/// the Facade home the hook command names, if any.
pub(crate) fn run(words: Vec<String>, agent: Option<&str>, named: Option<&NamedHome>) {
    let Some((word, arguments)) = words.split_first() else {
        return;
    };
    if word == "--help" || word == "-h" {
        print_or_end!("{}", crate::arguments::HOOK_HELP);
        return;
    }
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    // A file path identifies the run. Only commands without one rely on the environment to
    // identify it (START-67).
    let file = (arguments.iter().map(Path::new)).find(|word| word.is_absolute());
    let foreign = named.and_then(|named| match file {
        Some(file) => (!named.holds(file)).then_some(file),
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
        Some(file) => run_folder(file),
        None => agent_run_folder(agent),
    };
    let recorded = || (folder.as_deref().and_then(agent_of)).and_then(saved::agent_cli);
    // The CLI after `--cli`, else the first word that is a built-in CLI's name, else the CLI in
    // the agent's record. A driver is asked without a run too, where the command names its CLI.
    let named_cli = cli_in(&arguments)
        .or_else(|| (arguments.iter().copied()).find(|word| built_in(word).is_some()));
    let cli = match named_cli {
        Some(name) => built_in(name),
        None => recorded().as_deref().and_then(built_in),
    };
    let Some(cli) = cli else {
        return;
    };
    // The environment can name the agent of another CLI, whose shell started this one.
    let of_another = file.is_none() && recorded().is_some_and(|name| name != cli.name());
    let folder = folder.filter(|_| !of_another);
    let input = read_input().unwrap_or_default();
    let hook = Hook {
        event: word,
        arguments: &arguments,
        input: &input,
        env: &own_environment(),
        folder: folder.as_deref(),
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

/// The CLI that a hook command's `arguments` name with `--cli`, in either spelling.
fn cli_in<'a>(arguments: &[&'a str]) -> Option<&'a str> {
    let pair = (arguments.windows(2)).find(|pair| pair[0] == "--cli");
    pair.map(|pair| pair[1])
        .or_else(|| (arguments.iter()).find_map(|word| word.strip_prefix("--cli=")))
}

/// The CLI a hook names. None where this build has no such CLI.
fn built_in(cli: &str) -> Option<&'static Cli> {
    Catalog::installed().cli_if_valid(Some(cli))
}

/// Keeps a CLI running if its managed hook cannot be parsed.
pub(crate) fn skip(error: &clap::Error) -> ! {
    facade_base::log::write(
        "facade",
        "warn",
        &format!("ignored a hook this build cannot use: {:?}", error.kind()),
    );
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

/// The folder of `file`, an absolute path, where that is the sole run folder of an agent in this
/// home.
fn run_folder(file: &Path) -> Option<PathBuf> {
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

    #[test]
    fn take_home_takes_an_absolute_home_out_of_the_words() {
        let home = std::env::current_dir().unwrap().join("home");
        let home_word = home.to_string_lossy().into_owned();
        let mut words = vec![
            "session-start".to_owned(),
            "/runs/a1/x/session".to_owned(),
            "--cli".to_owned(),
            "claude".to_owned(),
            "--home".to_owned(),
            home_word.clone(),
        ];
        assert_eq!(take_home(&mut words), Some(home.clone()));
        assert_eq!(
            words,
            ["session-start", "/runs/a1/x/session", "--cli", "claude"]
        );
        let mut words = vec![
            "approve".to_owned(),
            "muse".to_owned(),
            format!("--home={home_word}"),
        ];
        assert_eq!(take_home(&mut words), Some(home));
        assert_eq!(words, ["approve", "muse"]);
        // A relative or missing value stays where it is.
        let mut words = vec![
            "approve".to_owned(),
            "--home".to_owned(),
            "relative".to_owned(),
        ];
        assert_eq!(take_home(&mut words), None);
        let mut words = vec!["approve".to_owned(), "--home".to_owned()];
        assert_eq!(take_home(&mut words), None);
    }

    #[test]
    fn cli_in_reads_the_cli_pair_in_either_spelling() {
        assert_eq!(cli_in(&["--cli", "grok"]), Some("grok"));
        assert_eq!(cli_in(&["--cli=muse"]), Some("muse"));
        assert_eq!(cli_in(&["muse"]), None);
    }
}
