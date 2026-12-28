//! Resolves the command, arguments and environment for each launch. Runs any commands the driver
//! requests to check the CLI's version.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use facade_base::model::agent::LaunchCommand;
use facade_base::model::error::ErrorBody;
use facade_base::system::set_env_var;
use facade_kernel::interface::Cli;
use facade_kernel::interface::entries::{Entry, LaunchOptions};
use facade_kernel::interface::history::SavedSession;

use super::environment::clean_inherited;

/// The maximum time allowed for a command the kernel runs on behalf of a driver.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_ANSWER_BYTES: u64 = 4096;

/// What a start or a resume asks to run.
pub struct ProgramRequest<'a> {
    /// The CLI's entry, as the settings file has it now.
    pub entry: &'a Entry,
    /// The words, model and effort: a start's own, or those its agent saved, for a resume.
    pub options: LaunchOptions,
    /// The environment the request brought, which the entry's `env` then changes.
    pub env: &'a BTreeMap<String, String>,
    /// Whether `env` came from this machine's login shell. A program missing from its `PATH` then
    /// says which file that shell reads.
    pub from_login_shell: bool,
    /// The folder the CLI starts in.
    pub folder: &'a str,
}

/// The command, arguments, environment and working folder for a launch. Callers obtain this value
/// through [`Runtime::resolve`](crate::runtime::Runtime::resolve), so each start and resume goes
/// through the driver's version check where one applies (START-68).
pub struct ResolvedProgram {
    pub(super) entry: Entry,
    /// What starts the program: its file, or what its wrapper runs, such as Node and a script.
    pub(super) command: Vec<String>,
    /// The entry's and the person's words, after the choice of the saved model and effort where
    /// they make none.
    pub(super) words: Vec<String>,
    pub(super) env: BTreeMap<String, String>,
    pub(super) folder: String,
}

impl ProgramRequest<'_> {
    /// Finds the program using the requested working folder and environment, then returns the
    /// command to start it. This call blocks.
    pub fn command(&self) -> Result<Vec<String>, ErrorBody> {
        let env = self.entry.environment(self.env);
        // A CLI set up in `~/.zshrc` or `~/.bashrc` runs in a terminal but not with the PATH of a
        // login shell, so its refusal says what that shell reads. Windows has no login shell.
        let login = (self.from_login_shell)
            .then(facade_base::system::login_shell)
            .flatten()
            .map(|shell| facade_base::system::login_path(&shell, self.env));
        (self.entry).command(Path::new(self.folder), &env, login.as_ref())
    }

    /// Builds a [`ResolvedProgram`] from this request and the `command` returned by
    /// [`Self::command`]. Rejects arguments that managed runs cannot use and CLI versions that the
    /// driver does not support (START-68). Runs each command the driver requests with `FACADE_HOME`
    /// set to `home`. The time limit is two seconds, or `left` if it is shorter. Blocking.
    pub(super) fn resolve(
        self,
        command: Vec<String>,
        home: &Path,
        left: Option<Duration>,
    ) -> Result<ResolvedProgram, ErrorBody> {
        let (entry, folder) = (self.entry, Path::new(self.folder));
        let env = entry.environment(self.env);
        let LaunchOptions {
            args,
            model,
            effort,
        } = self.options;
        let mut words = Vec::new();
        if let Some(cli) = entry.cli() {
            // Check only the saved arguments that the resume replays. These exclude the original
            // session choice (START-64).
            if let Some(why) = cli.refused_option(&cli.replayable(&args)) {
                return Err(ErrorBody::invalid_argument(why));
            }
            words = cli.replay_choices(model.as_deref(), effort.as_deref(), &args);
        }
        words.extend(args);
        let limit = left.map_or(ANSWER_TIMEOUT, |left| left.min(ANSWER_TIMEOUT));
        let ask = |command: &[String]| answer(command, folder, &env, home, limit);
        entry.check_version(&command, &words, &ask)?;
        Ok(ResolvedProgram {
            entry: entry.clone(),
            command,
            words,
            env,
            folder: self.folder.to_owned(),
        })
    }
}

/// Runs `command` in `folder` using `env` with `FACADE_HOME` set to `home`. Returns up to 4 KiB of
/// standard output, or `None` if the command fails, exceeds `limit` or produces invalid UTF-8.
fn answer(
    command: &[String],
    folder: &Path,
    env: &BTreeMap<String, String>,
    home: &Path,
    limit: Duration,
) -> Option<String> {
    let (program, args) = command.split_first()?;
    let mut env = env.clone();
    let home = home.to_string_lossy().into_owned();
    set_env_var(&mut env, "FACADE_HOME", home);
    clean_inherited(&mut env);
    let mut command = tokio::process::Command::from(facade_base::programs::command(program));
    command.args(args).current_dir(folder).env_clear().envs(env);
    facade_base::perf_count!("spawn.version", 1);
    let answer = facade_base::process::output_within(command, limit, MAX_ANSWER_BYTES);
    // A separate runtime enforces the timeout even if every thread in the daemon's runtime is
    // waiting for a command to finish.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let answer = runtime.block_on(answer);
    // On Windows, dropping the runtime here could block as long as a child process keeps the version
    // command's stdout pipe open.
    runtime.shutdown_background();
    let (status, output) = answer.ok()??;
    if !status.success() {
        return None;
    }
    String::from_utf8(output).ok()
}

impl ResolvedProgram {
    /// The built-in CLI it runs. None for a custom program.
    pub(in crate::runtime) fn cli(&self) -> Option<&'static Cli> {
        self.entry.cli()
    }

    /// Finds the saved `session` as its run would, where `report` is what a hook of the agent's
    /// last run wrote. Blocking.
    pub(super) fn saved_session(
        &self,
        session: &str,
        report: Option<&Path>,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        let Some(cli) = self.cli() else {
            return Ok(None);
        };
        let folder = Path::new(&self.folder);
        cli.saved_session(folder, &self.env, &self.words, session, report)
    }

    /// Its program, started with `args`.
    pub(super) fn started_with(&self, args: impl IntoIterator<Item = String>) -> LaunchCommand {
        let command = self.command.iter().cloned().chain(args).collect();
        LaunchCommand::from_words(command, self.folder.clone())
    }
}
