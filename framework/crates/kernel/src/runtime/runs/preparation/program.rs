//! Resolves the command, arguments and environment for each launch.

use std::collections::BTreeMap;
use std::path::Path;

use facade_base::model::agent::LaunchCommand;
use facade_base::model::error::ErrorBody;
use facade_kernel::interface::Cli;
use facade_kernel::interface::entries::{Entry, LaunchOptions};
use facade_kernel::interface::history::SavedSession;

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

/// The command, arguments, environment and working folder for a launch, obtained through
/// [`ProgramRequest::resolve`].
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
    /// [`Self::command`]. Rejects arguments that managed runs cannot use.
    pub fn resolve(self, command: Vec<String>) -> Result<ResolvedProgram, ErrorBody> {
        let entry = self.entry;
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
        Ok(ResolvedProgram {
            entry: entry.clone(),
            command,
            words,
            env,
            folder: self.folder.to_owned(),
        })
    }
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
