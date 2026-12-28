//! Finds what a launch runs, once for all of its steps: the program of its CLI entry, the command
//! that starts it, its words and its environment. Checks the CLI's version.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use facade_base::launch::LaunchCommand;
use facade_base::model::error::ErrorBody;
use facade_base::system::set_env_var;
use facade_base::task::blocking_in_place;
use facade_kernel::interface::arguments::{check_managed_options, replay_choices};
use facade_kernel::interface::catalog::{Cli, direct_command};
use facade_kernel::interface::entries::{Entry, LaunchOptions};
use facade_kernel::interface::history::SavedSession;

use super::environment::clean_inherited;

/// How long a CLI may take to tell its version.
const VERSION_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_VERSION_BYTES: u64 = 4096;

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

/// What a launch runs, as [`ProgramRequest::resolve`] found it.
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

/// What a launch runs, once the version of its CLI was checked (START-68). Only that check gives
/// one, so no launch goes without it.
pub struct CheckedProgram(pub(super) ResolvedProgram);

impl CheckedProgram {
    /// The built-in CLI it runs. None for a custom program.
    pub(crate) fn cli(&self) -> Option<&'static Cli> {
        self.0.cli()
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
        let ResolvedProgram {
            env, words, folder, ..
        } = &self.0;
        cli.saved_session(Path::new(folder), env, words, session, report)
    }
}

impl ProgramRequest<'_> {
    /// Finds the program in the folder with the entry's environment, and what a wrapper runs in its
    /// place. Refuses a program that cannot run there, and words that a managed run cannot have.
    /// Blocking.
    pub fn resolve(self) -> Result<ResolvedProgram, ErrorBody> {
        let (entry, folder) = (self.entry, Path::new(self.folder));
        let env = entry.environment(self.env);
        let hint = (self.from_login_shell)
            .then(|| login_shell_hint(self.env))
            .flatten();
        let file = match hint {
            Some(hint) => entry.resolve_program_from_login_shell(folder, &env, &hint)?,
            None => entry.resolve_program(folder, &env)?,
        };
        let LaunchOptions {
            args,
            model,
            effort,
        } = self.options;
        let mut words = Vec::new();
        if let Some(cli) = entry.cli() {
            check_managed_options(cli, &args).map_err(ErrorBody::invalid_argument)?;
            words = replay_choices(cli, model.as_deref(), effort.as_deref(), &args);
        }
        words.extend(args);
        Ok(ResolvedProgram {
            command: direct_command(entry.cli(), &file, &env, folder),
            entry: entry.clone(),
            words,
            env,
            folder: self.folder.to_owned(),
        })
    }
}

/// What this machine's login shell reads for its `PATH`, where `env` came from it: a CLI set up in
/// `~/.zshrc` or `~/.bashrc` runs in a terminal but not there. None on Windows, which has no login
/// shell.
fn login_shell_hint(env: &BTreeMap<String, String>) -> Option<String> {
    let shell = facade_base::system::login_shell()?;
    Some(facade_base::system::login_path_hint(&shell, env))
}

impl ResolvedProgram {
    /// The built-in CLI it runs. None for a custom program.
    pub(super) fn cli(&self) -> Option<&'static Cli> {
        self.entry.cli()
    }

    /// Its program, started with `args`.
    pub(super) fn started_with(&self, args: impl IntoIterator<Item = String>) -> LaunchCommand {
        let command = self.command.iter().cloned().chain(args).collect();
        LaunchCommand::from_words(command, self.folder.clone())
    }

    /// START-68: refuses a version that the CLI's driver does not support. The program is asked in
    /// the Facade home `home`. One that does not answer within two seconds, or `left` where that is
    /// less, may start, as may one whose answer says no version.
    pub(super) async fn check_version(
        self,
        home: &Path,
        left: Option<Duration>,
    ) -> Result<CheckedProgram, ErrorBody> {
        let probe = || self.entry.launch_version_probe(&self.command, &self.words);
        let words = blocking_in_place(probe)?.unwrap_or_default();
        let Some((program, args)) = words.split_first() else {
            return Ok(CheckedProgram(self));
        };
        let mut env = self.env.clone();
        let home = home.to_string_lossy().into_owned();
        set_env_var(&mut env, "FACADE_HOME", home);
        clean_inherited(&mut env);
        let mut command = tokio::process::Command::from(facade_base::programs::command(program));
        command
            .args(args)
            .current_dir(&self.folder)
            .env_clear()
            .envs(env);
        let limit = left.map_or(VERSION_TIMEOUT, |left| left.min(VERSION_TIMEOUT));
        facade_base::perf_count!("spawn.version", 1);
        let answer = facade_base::process::output_within(command, limit, MAX_VERSION_BYTES).await;
        if let Ok(Some((status, output))) = answer
            && status.success()
            && let Ok(output) = String::from_utf8(output)
        {
            self.entry.check_launch_version(&output)?;
        }
        Ok(CheckedProgram(self))
    }
}
