//! What a run's command line is made of, before runs prepares it: its configured CLI entry
//! (CLI, program, arguments and environment) and whether that CLI can start in the folder.
//!
//! `facade_kernel::entries` reads the entry, locates the program and prepares arguments to save
//! and replay. `facade_kernel::arguments` parses the command line. `facade_kernel::environment`
//! defines which variables the run adds or omits. The `runs` module assembles the final command
//! line with `facade_kernel::launch::plan`.

#[cfg(unix)]
mod login_inventory;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use crate::operations::StartRequest;
use facade_base::model::agent::{CliInfo, Overrides};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::CliListResult;
use facade_base::settings::Settings;
use facade_kernel::arguments;
use facade_kernel::catalog::Cli;
use facade_kernel::entries::{self, ChoiceWording, Entry, LaunchOptions};
use facade_kernel::session;

use crate::catalog::catalog;
use tokio::io::AsyncReadExt;

use crate::{Daemon, blocking_in_place};

#[cfg(unix)]
pub(crate) use login_inventory::LoginInventory;

/// The settings file, read for a start or a resume: its problems refuse either.
pub(crate) fn read_settings() -> Result<Settings, ErrorBody> {
    blocking_in_place(facade_base::settings::read)
        .map_err(|problems| ErrorBody::new(Reason::InvalidSettings, problems))
}

/// The settings file's `names`, for an agent named outside a start: a guest, or an agent renamed
/// to a blank name (LIFE-9, LIFE-19). A file that cannot be read gives none, and the built-in names
/// stand in.
pub(crate) fn settings_names() -> Option<Vec<String>> {
    blocking_in_place(facade_base::settings::read)
        .ok()
        .and_then(|settings| settings.names)
}

/// What a start runs (SET-6 to SET-9, SET-10 to SET-12, SET-16).
pub(crate) struct Configured {
    /// The CLI its agent records: the configured entry's name.
    pub(crate) cli: String,
    /// The built-in it runs as: its entry's type; none for a program.
    pub(crate) built_in: Option<&'static Cli>,
    /// The settings file entry that supplies this CLI.
    entry: Entry,
    /// The program its entry names in place of its rule's, once found where it starts
    /// ([`Configured::find_program`]).
    pub(crate) program: Option<String>,
    pub(crate) options: LaunchOptions,
    /// The start's environment with its entry's `env` over it.
    pub(crate) env: BTreeMap<String, String>,
}

/// Selects the configured CLI for a start. Unknown entries get the choices available here.
pub(crate) fn configure(
    settings: &Settings,
    args: &StartRequest,
    folder: &str,
    by_model: bool,
) -> Result<Configured, ErrorBody> {
    let entries = entries::read(catalog(), settings);
    let folder = Path::new(folder);
    let entry = entries::select(&entries, &args.cli, folder, &args.env).map_err(|error| {
        let available = available_clis(&entries, &args.env, folder);
        let mut error = with_available_clis(error, &available);
        if error.data.reason == Reason::NotFound && error.data.entry.is_none() {
            error.data.available_clis = available;
        }
        error
    })?;
    let (model, effort) = (args.model.as_deref(), args.effort.as_deref());
    let wording = if by_model {
        ChoiceWording::Mcp
    } else {
        ChoiceWording::CommandLine
    };
    if let Some(message) = entry.choice_refusal(model, effort, wording) {
        return Err(ErrorBody::new(Reason::Unsupported, message));
    }
    let options = entry.launch_options(model, effort, &args.args)?;
    Ok(Configured {
        cli: entry.name.clone(),
        built_in: entry.cli(),
        entry: entry.clone(),
        program: None,
        options,
        env: entry.environment(&args.env),
    })
}

fn available_clis(entries: &[Entry], env: &BTreeMap<String, String>, folder: &Path) -> Vec<String> {
    blocking_in_place(|| {
        entries
            .iter()
            .filter(|entry| entry.enabled && entry.problems_with(env).is_empty())
            .filter(|entry| {
                entry
                    .resolve_program(folder, &entry.environment(env))
                    .is_ok()
            })
            .map(|entry| entry.name.clone())
            .collect()
    })
}

fn with_available_clis(mut error: ErrorBody, available: &[String]) -> ErrorBody {
    let available = if available.is_empty() {
        "none".into()
    } else {
        available.join(", ")
    };
    error
        .message
        .push_str(&format!("\nAvailable CLIs: {available}."));
    error
}

/// What this machine's login shell reads for its PATH, where a start's environment came from it,
/// as on a start from another machine, rather than from a terminal: a CLI set up in `~/.zshrc` or
/// `~/.bashrc` runs in a terminal but not there. None on Windows, which has no login shell.
fn login_shell_hint(env: &BTreeMap<String, String>) -> Option<String> {
    let shell = facade_base::system::login_shell()?;
    Some(facade_base::system::login_path_hint(&shell, env))
}

impl Configured {
    /// The launch options its agent saves for a resume: its words without the CLI's own choice of a
    /// session and without its start prompt, which the CLI still gets at start (START-64).
    pub(crate) fn saved_options(&self) -> LaunchOptions {
        let mut options = self.options.clone();
        if let Some(cli) = self.built_in {
            options.args = arguments::replayable(cli, &options.args);
        }
        options
    }

    /// The variables its entry's `env` sets or removes (SET-10).
    pub(crate) fn entry_variables(&self) -> Vec<String> {
        entry_variables(&self.entry)
    }

    /// Finds its entry's own program from `cwd`, the folder it starts in, once that folder is made
    /// (a worktree it asks for: SET-7, SET-9, SET-13, SET-14). Refuses the start where the program its entry
    /// or its type names cannot run there (SET-5, SET-9, SET-13, SET-17, SEC-45).
    /// Where `from_login_shell`, `env` came from the login shell, and a program missing from its
    /// PATH says which file that shell reads.
    pub(crate) fn find_program(
        &mut self,
        cwd: &str,
        settings: &Settings,
        env: &BTreeMap<String, String>,
        from_login_shell: bool,
    ) -> Result<(), ErrorBody> {
        let folder = Path::new(cwd);
        let program =
            blocking_in_place(
                || match from_login_shell.then(|| login_shell_hint(env)).flatten() {
                    Some(hint) => self
                        .entry
                        .resolve_program_from_login_shell(folder, &self.env, &hint),
                    None => self.entry.resolve_program(folder, &self.env),
                },
            )
            .map_err(|error| {
                with_available_clis(
                    error,
                    &available_clis(&entries::read(catalog(), settings), env, folder),
                )
            })?;
        self.program = Some(program.to_string_lossy().into_owned());
        Ok(())
    }

    /// Checks the explicit launch's supported version before any run is created.
    pub(crate) async fn check_launch_version(
        &self,
        folder: &str,
        budget: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let Some(program) = self.program.as_deref() else {
            return Ok(());
        };
        let words = blocking_in_place(|| {
            self.entry.launch_version_probe(
                Path::new(program),
                Path::new(folder),
                &self.env,
                &self.options.args,
            )
        })?;
        let Some(words) = words else {
            return Ok(());
        };
        let Some((runner, args)) = words.split_first() else {
            return Ok(());
        };
        let mut env = self.env.clone();
        crate::runs::clean_inherited(&mut env);
        let mut command = tokio::process::Command::from(facade_base::programs::command(runner));
        command
            .args(args)
            .current_dir(folder)
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let limit = Duration::from_secs(2);
        facade_base::perf_count!("spawn.version", 1);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => return Ok(()),
        };
        let read = async {
            const MAX_VERSION_BYTES: u64 = 4096;
            let mut output = Vec::new();
            let mut stdout = child.stdout.take()?.take(MAX_VERSION_BYTES + 1);
            stdout.read_to_end(&mut output).await.ok()?;
            if output.len() as u64 > MAX_VERSION_BYTES || !child.wait().await.ok()?.success() {
                return None;
            }
            String::from_utf8(output).ok()
        };
        if let Ok(Some(output)) =
            tokio::time::timeout(budget.map_or(limit, |budget| budget.min(limit)), read).await
        {
            self.entry.check_launch_version(&output)?;
        }
        Ok(())
    }
}

/// Checks session support before the configured CLI starts.
pub(crate) fn check_session(configured: &Configured) -> Result<(), ErrorBody> {
    match configured.built_in {
        Some(cli) if session::resumes(cli) => Ok(()),
        _ => {
            let message = format!(
                "{} does not support resuming sessions through Facade Framework",
                configured.cli
            );
            Err(ErrorBody::new(Reason::Unsupported, message))
        }
    }
}

/// `error`, which `entry` caused, naming the entry, such as `claude`.
fn by_entry(mut error: ErrorBody, entry: &Entry) -> ErrorBody {
    error.data.entry = Some(entry.name.clone());
    error
}

/// What a resume runs (SET-16, LIFE-25): the entry `cli` names in `settings` as they are now,
/// which must still run `rule`'s CLI, with its words and program found from `cwd` in the
/// environment `env` its entry gives.
pub(crate) struct Resumed {
    pub(crate) words: Vec<String>,
    pub(crate) program: Option<String>,
    pub(crate) env: BTreeMap<String, String>,
    /// The variables its entry's `env` sets or removes in `env` (SET-10).
    pub(crate) entry_variables: Vec<String>,
}

/// The entry an agent of `rule`, that ran entry `cli`, resumes with in `cwd` and environment
/// `env`: refused where the entry is gone, its settings stop it, its program cannot run there,
/// or it runs another CLI now. Where `from_login_shell`, `env` came from the login shell, and a
/// program missing from its PATH says which file that shell reads, as for a start. A resume takes
/// no model or effort of its own.
pub(crate) fn resume_entry(
    settings: &Settings,
    built_in: &'static Cli,
    cli: &str,
    cwd: &str,
    env: &BTreeMap<String, String>,
    from_login_shell: bool,
    saved: LaunchOptions,
) -> Result<Resumed, ErrorBody> {
    let all = entries::read(catalog(), settings);
    let Some(entry) = entries::find(&all, cli) else {
        let file = facade_base::settings::settings_file()
            .map(|file| facade_base::settings::shown(&file))
            .unwrap_or_default();
        let message = format!(
            "{} is no longer listed under clis in {file}. This session cannot be resumed with \
             that CLI entry.",
            quoted(cli)
        );
        return Err(ErrorBody::new(Reason::Unavailable, message));
    };
    entries::select(&all, cli, Path::new(cwd), env)?;
    let hint = from_login_shell.then(|| login_shell_hint(env)).flatten();
    let env = entry.environment(env);
    let program = blocking_in_place(|| match &hint {
        Some(hint) => entry.resolve_program_from_login_shell(Path::new(cwd), &env, hint),
        None => entry.resolve_program(Path::new(cwd), &env),
    })?;
    let runs_now = entry.cli();
    if runs_now.is_none_or(|now| now.name() != built_in.name()) {
        let now = runs_now.map_or("a program", Cli::display_name);
        let message = format!(
            "{} now uses {now}, but this session belongs to {}. It cannot be resumed with the \
             current CLI entry",
            entry.setting,
            built_in.display_name()
        );
        return Err(by_entry(
            ErrorBody::new(Reason::Unsupported, message),
            entry,
        ));
    }
    arguments::check_managed_options(built_in, &saved.args).map_err(ErrorBody::invalid_argument)?;
    let mut words = arguments::replay_choices(
        built_in,
        saved.model.as_deref(),
        saved.effort.as_deref(),
        &saved.args,
    );
    words.extend(saved.args);
    Ok(Resumed {
        words,
        program: Some(program.to_string_lossy().into_owned()),
        env,
        entry_variables: entry_variables(entry),
    })
}

/// The variables `entry`'s `env` sets or removes (SET-10).
fn entry_variables(entry: &Entry) -> Vec<String> {
    entry.env.iter().map(|(name, _)| name.clone()).collect()
}

/// `text` quoted as a problem quotes it: a JSON string.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a string is JSON")
}

/// The environment a creator's CLI started with, `read` from its process, less the wiring and
/// launch settings its rule added and what its entry's `env` set or removed, so one CLI's settings
/// never reach another's (START-41, START-57). The caller read the running process by its
/// keeper-verified identity.
pub(crate) fn creator_environment(
    read: Option<BTreeMap<String, String>>,
    cli: Option<&Cli>,
) -> Result<BTreeMap<String, String>, &'static str> {
    let Some(mut env) = read else {
        return Err("its CLI is not running");
    };
    crate::runs::restore_launch_environment(&mut env, cli);
    env.retain(|name, _| !name.eq_ignore_ascii_case("FACADE_AGENT"));
    Ok(env)
}

impl Daemon {
    pub(crate) async fn cli_list(
        &self,
        folder: Option<String>,
        environment: BTreeMap<String, String>,
    ) -> Result<CliListResult, ErrorBody> {
        #[cfg(unix)]
        if environment.is_empty() {
            let login = self
                .login_inventory
                .context(async {
                    let (mut environment, home) = read_login_environment().await?;
                    blocking_in_place(|| {
                        crate::runs::restore_launch_environment(&mut environment, None);
                    });
                    Ok(login_inventory::LoginContext { environment, home })
                })
                .await?;
            return Ok(clis_from(
                &login.environment,
                folder.as_deref().unwrap_or(&login.home),
            ));
        }

        let (environment, folder) = self.launch_context(folder, environment).await?;
        Ok(clis_from(&environment, &folder))
    }

    /// Carries the initiating environment on local starts and queries. An absent folder or
    /// environment uses the login defaults of the machine that will run the CLI.
    pub(crate) async fn launch_context(
        &self,
        folder: Option<String>,
        environment: BTreeMap<String, String>,
    ) -> Result<(BTreeMap<String, String>, String), ErrorBody> {
        let (mut environment, folder) = match (folder, environment.is_empty()) {
            (Some(folder), false) => (environment, folder),
            (folder, empty) => {
                let (login, home) = self.login_environment().await?;
                let environment = if empty { login } else { environment };
                (environment, folder.unwrap_or(home))
            }
        };
        blocking_in_place(|| crate::runs::restore_launch_environment(&mut environment, None));
        Ok((environment, folder))
    }

    pub(crate) async fn login_environment(
        &self,
    ) -> Result<(BTreeMap<String, String>, String), ErrorBody> {
        read_login_environment().await
    }
}

async fn read_login_environment() -> Result<(BTreeMap<String, String>, String), ErrorBody> {
    let env = facade_base::system::login_environment(Duration::from_secs(3))
        .await
        .map_err(|error| {
            ErrorBody::new(
                Reason::Unavailable,
                format!("Could not read this machine's login environment: {error:#}"),
            )
        })?;
    let home = facade_base::system::home_folder_in(&env)
        .and_then(|path| path.into_os_string().into_string().ok())
        .ok_or_else(|| {
            ErrorBody::new(
                Reason::Unavailable,
                "This machine's login environment has no user home folder",
            )
        })?;
    Ok((env, home))
}

/// The CLIs a start with `environment` can run in `folder` (SET-5, SET-9, SET-13, SET-17, SEC-45): the settings
/// file's, built-ins then those it adds, without those turned off that are right there. Each says
/// whether it can start there, else why not: what is wrong with its entry, or that its program
/// cannot run there. A settings file wrong as a whole lists none, and its problems, which stand
/// for every start, are said once.
fn clis_from(environment: &BTreeMap<String, String>, folder: &str) -> CliListResult {
    let settings = match blocking_in_place(facade_base::settings::read) {
        Ok(settings) => settings,
        Err(problems) => {
            return CliListResult {
                clis: Vec::new(),
                settings_problem: Some(problems),
            };
        }
    };
    let clis = entries::read(catalog(), &settings)
        .iter()
        .filter_map(|entry| {
            let checked = cli_problem(entry, environment, folder)?;
            // A built-in CLI whose own program is not found where it would start.
            let not_installed = entry.built_in
                && entry.program.is_none()
                && checked
                    .as_ref()
                    .is_err_and(|error| error.data.reason == Reason::NotFound);
            Some(CliInfo {
                cli: entry.name.clone(),
                display_name: entry.display_name().to_string(),
                available: checked.is_ok(),
                problem: checked.err().map(|error| error.message),
                not_installed,
                overrides: Overrides {
                    model: entry.takes("model"),
                    effort: entry.takes("effort"),
                },
            })
        })
        .collect();
    CliListResult {
        clis,
        settings_problem: None,
    }
}

/// Whether `entry` can start in `folder` with `env`. A valid disabled entry is omitted.
fn cli_problem(
    entry: &Entry,
    env: &BTreeMap<String, String>,
    folder: &str,
) -> Option<Result<(), ErrorBody>> {
    let problems = entry.problems_with(env);
    if !problems.is_empty() {
        let message = problems.join("; ");
        return Some(Err(ErrorBody::new(Reason::InvalidSettings, message)));
    }
    if !entry.enabled {
        return None;
    }
    let program =
        blocking_in_place(|| entry.resolve_program(Path::new(folder), &entry.environment(env)));
    Some(program.map(|_| ()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A verified run supplies its ordinary environment without relay wiring or old identity.
    #[test]
    fn a_creator_s_environment_comes_without_what_its_rule_added() {
        let fake = crate::catalog::cli(Some("fake")).unwrap();
        let read: BTreeMap<String, String> = [
            ("FACADE_AGENT", "a1"),
            ("FAKECLI_MCP", "/opt/facade-mcp"),
            ("FAKECLI_SESSION_HOOK", "/opt/facade hook"),
            ("MINE", "kept"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        let env = creator_environment(Some(read.clone()), Some(fake)).unwrap();
        assert_eq!(
            env.keys().collect::<Vec<_>>(),
            ["MINE"],
            "the person's own stays and the rule's goes"
        );
        assert_eq!(
            creator_environment(Some(read.clone()), None).unwrap(),
            read.iter()
                .filter(|(name, _)| name.as_str() != "FACADE_AGENT")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            "only the legacy identity is removed without a rule"
        );
        let hidden = read
            .into_iter()
            .filter(|(name, _)| name != "FACADE_AGENT")
            .collect();
        assert_eq!(creator_environment(Some(hidden), Some(fake)).unwrap(), env);
        assert_eq!(
            creator_environment(None, Some(fake)),
            Err("its CLI is not running")
        );
    }

    /// START-57: The source agent ID identifies the private directory Copilot added.
    #[test]
    fn a_copilot_child_keeps_only_the_person_s_instruction_directories() {
        let read = BTreeMap::from([
            ("FACADE_HOME".into(), "/home/.facade".into()),
            ("FACADE_AGENT".into(), "a1".into()),
            (
                "COPILOT_CUSTOM_INSTRUCTIONS_DIRS".into(),
                "/person,/home/.facade/framework/runs/a1/1f/copilot-instructions,/project".into(),
            ),
        ]);
        let copilot = crate::catalog::cli(Some("copilot")).unwrap();
        let inherited = creator_environment(Some(read.clone()), Some(copilot)).unwrap();
        assert_eq!(
            inherited["COPILOT_CUSTOM_INSTRUCTIONS_DIRS"],
            "/person,/project"
        );
        assert!(!inherited.contains_key("FACADE_AGENT"));

        let mut shell = read;
        facade_kernel::environment::leave_runs(crate::catalog::catalog(), &mut shell);
        assert_eq!(
            shell["COPILOT_CUSTOM_INSTRUCTIONS_DIRS"],
            "/person,/project"
        );
    }
}
