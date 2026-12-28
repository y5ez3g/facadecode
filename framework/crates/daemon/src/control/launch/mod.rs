//! What a run's command line is made of, before the runtime prepares it: its configured CLI entry
//! (CLI, program, arguments and environment) and whether that CLI can start in the folder.
//!
//! `facade_kernel::interface::entries` reads the entry and prepares arguments to save and replay.
//! `facade_kernel::interface::arguments` parses the command line. `facade_kernel::runtime` finds
//! the program ([`ProgramRequest::command`]), adds the variables and arguments of the run itself,
//! such as those of its tools, and assembles the final command line.

#[cfg(unix)]
mod login_inventory;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use facade_base::api_v1::daemon::{self as wire, Caller};
use facade_base::model::agent::{CliInfo, Overrides};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::CliListResult;
use facade_base::model::message::MessageRef;
use facade_base::model::terminal::TerminalColors;
use facade_base::settings::Settings;
use facade_base::task::blocking_in_place;
use facade_kernel::interface::Cli;
use facade_kernel::interface::entries::{self, ChoiceWording, Entry, LaunchOptions};
use facade_kernel::runtime::{ProgramRequest, Runtime};

use crate::control::Control;
use crate::records::{api, catalog};

#[cfg(unix)]
pub(super) use login_inventory::LoginInventory;

/// The settings file, read for a start or a resume: its problems refuse either.
pub(crate) fn read_settings() -> Result<Settings, ErrorBody> {
    blocking_in_place(facade_base::settings::read)
        .map_err(|problems| ErrorBody::new(Reason::InvalidSettings, problems))
}

/// The settings file's `names`, for an agent named outside a start: a guest, or an agent renamed
/// to a blank name (LIFE-9, LIFE-19). A file that cannot be read gives none, and the built-in names
/// stand in.
pub(super) fn settings_names() -> Option<Vec<String>> {
    blocking_in_place(facade_base::settings::read)
        .ok()
        .and_then(|settings| settings.names)
}

/// This machine's login environment and the user's home folder in it.
pub(super) struct LoginContext {
    pub(super) environment: BTreeMap<String, String>,
    pub(super) home: String,
}

/// Launch options resolved by the daemon before reserving a run.
pub(super) struct StartRequest {
    pub(super) cli: String,
    pub(super) args: Vec<String>,
    pub(super) folder: Option<String>,
    pub(super) worktree: Option<String>,
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) name: Option<String>,
    pub(super) prompt: Option<String>,
    pub(super) env: BTreeMap<String, String>,
    /// `env` came from this machine's login shell rather than from a terminal.
    pub(super) from_login_shell: bool,
    pub(super) cols: u16,
    pub(super) rows: u16,
    pub(super) colors: TerminalColors,
    pub(super) call_id: Option<String>,
    /// The message reserved on the creator's machine for the result of this start.
    pub(super) result_message: Option<MessageRef>,
    pub(super) request_id: Option<String>,
}

/// What a start runs (SET-6 to SET-9, SET-10 to SET-12, SET-16).
pub(super) struct Configured {
    /// The CLI its agent records: the configured entry's name.
    pub(super) cli: String,
    /// The built-in it runs as: its entry's type; none for a program.
    pub(super) built_in: Option<&'static Cli>,
    /// The settings file entry that supplies this CLI.
    entry: Entry,
    options: LaunchOptions,
}

/// Selects the configured CLI for a start. Unknown entries get the choices available here.
pub(super) fn configure(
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
        options,
    })
}

fn available_clis(entries: &[Entry], env: &BTreeMap<String, String>, folder: &Path) -> Vec<String> {
    blocking_in_place(|| {
        entries
            .iter()
            .filter(|entry| entry.enabled && entry.problems_with(env).is_empty())
            .filter(|entry| {
                entry
                    .find_program(folder, &entry.environment(env), None)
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

impl Configured {
    /// The launch options its agent saves for a resume: its words without the CLI's own choice of a
    /// session and without its start prompt, which the CLI still gets at start (START-64).
    pub(super) fn saved_options(&self) -> LaunchOptions {
        let mut options = self.options.clone();
        if let Some(cli) = self.built_in {
            options.args = cli.replayable(&options.args);
        }
        options
    }

    /// Builds a program request for the start described by `args` in the working folder `cwd`.
    pub(super) fn request<'a>(
        &'a self,
        cwd: &'a str,
        args: &'a StartRequest,
    ) -> ProgramRequest<'a> {
        ProgramRequest {
            entry: &self.entry,
            options: self.options.clone(),
            env: &args.env,
            from_login_shell: args.from_login_shell,
            folder: cwd,
        }
    }

    /// Finds what the start `args` runs in `cwd`, once that folder is made (a worktree it asks for:
    /// SET-7, SET-9, SET-13, SET-14). Refuses the start where the program its entry or its type
    /// names cannot run there (SET-5, SET-9, SET-13, SET-17, SEC-45), with the CLIs that can.
    pub(super) fn command(
        &self,
        cwd: &str,
        settings: &Settings,
        args: &StartRequest,
    ) -> Result<Vec<String>, ErrorBody> {
        blocking_in_place(|| self.request(cwd, args).command()).map_err(|error| {
            let entries = entries::read(catalog(), settings);
            with_available_clis(error, &available_clis(&entries, &args.env, Path::new(cwd)))
        })
    }
}

/// `error`, which `entry` caused, naming the entry, such as `claude`.
fn by_entry(mut error: ErrorBody, entry: &Entry) -> ErrorBody {
    error.data.entry = Some(entry.name.clone());
    error
}

/// The entry with which an agent of `built_in` that ran entry `cli` resumes in `cwd` with `env`
/// (SET-16, LIFE-25). Refused where `settings`, as they are now, no longer have it, its settings
/// stop it or it runs another CLI now.
pub(super) fn resume_entry(
    settings: &Settings,
    built_in: &'static Cli,
    cli: &str,
    cwd: &str,
    env: &BTreeMap<String, String>,
) -> Result<Entry, ErrorBody> {
    let all = entries::read(catalog(), settings);
    if entries::find(&all, cli).is_none() {
        let file = facade_base::settings::settings_file()
            .map(|file| facade_base::settings::shown(&file))
            .unwrap_or_default();
        let message = format!(
            "{} is no longer listed under clis in {file}. This session cannot be resumed with \
             that CLI entry.",
            quoted(cli)
        );
        return Err(ErrorBody::new(Reason::Unavailable, message));
    }
    let entry = entries::select(&all, cli, Path::new(cwd), env)?;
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
    Ok(entry.clone())
}

/// `text` quoted as a problem quotes it: a JSON string.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a string is JSON")
}

impl Control {
    /// Lists the configured CLIs and reports whether each can start in `folder` with `environment`.
    /// Defaults to the user's home folder and this machine's login environment.
    pub(crate) async fn list_clis(
        &self,
        folder: Option<String>,
        environment: BTreeMap<String, String>,
    ) -> Result<CliListResult, ErrorBody> {
        #[cfg(unix)]
        if environment.is_empty() {
            let runtime = self.runtime.clone();
            let login = self
                .login_inventory
                .context(async move { restored_login_environment(&runtime).await })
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
    pub(super) async fn launch_context(
        &self,
        folder: Option<String>,
        environment: BTreeMap<String, String>,
    ) -> Result<(BTreeMap<String, String>, String), ErrorBody> {
        let (mut environment, folder) = match (folder, environment.is_empty()) {
            (Some(folder), false) => (environment, folder),
            (folder, empty) => {
                let login = read_login_environment().await?;
                let environment = if empty {
                    login.environment
                } else {
                    environment
                };
                (environment, folder.unwrap_or(login.home))
            }
        };
        blocking_in_place(|| self.runtime.restore_environment(&mut environment));
        Ok((environment, folder))
    }
}

/// The login environment as [`Control::launch_context`] gives it to a launch that brings neither a
/// folder nor an environment.
pub(super) async fn restored_login_environment(
    runtime: &Runtime,
) -> Result<LoginContext, ErrorBody> {
    let mut login = read_login_environment().await?;
    blocking_in_place(|| runtime.restore_environment(&mut login.environment));
    Ok(login)
}

/// Reads this machine's login environment and the user's home folder.
pub(super) async fn read_login_environment() -> Result<LoginContext, ErrorBody> {
    let environment = facade_base::system::login_environment(Duration::from_secs(3))
        .await
        .map_err(|error| {
            ErrorBody::new(
                Reason::Unavailable,
                format!("Could not read this machine's login environment: {error:#}"),
            )
        })?;
    let home = facade_base::system::home_folder_in(&environment)
        .and_then(|path| path.into_os_string().into_string().ok())
        .ok_or_else(|| {
            ErrorBody::new(
                Reason::Unavailable,
                "This machine's login environment has no user home folder",
            )
        })?;
    Ok(LoginContext { environment, home })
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
                    model: entry.takes_model(),
                    effort: entry.takes_effort(),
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
    let env = entry.environment(env);
    let program = blocking_in_place(|| entry.find_program(Path::new(folder), &env, None));
    Some(program.map(|_| ()))
}

pub(super) fn start_args(
    args: wire::StartArgs,
    result: Option<wire::MessageRef>,
    colors: TerminalColors,
) -> StartRequest {
    StartRequest {
        cli: args.cli,
        args: args.args,
        folder: args.folder,
        worktree: args.worktree,
        model: args.model,
        effort: args.effort,
        name: args.name,
        prompt: args.prompt,
        env: args.env.unwrap_or_default(),
        from_login_shell: false,
        cols: args.size.cols,
        rows: args.size.rows,
        colors,
        call_id: args.call_id,
        request_id: args.request_id,
        result_message: result.map(api::message_ref),
    }
}

pub(crate) fn check_size(cols: u16, rows: u16) -> Result<(), ErrorBody> {
    if cols < 2 || rows < 1 {
        let message = "Terminal size must be at least 2 columns and 1 row";
        return Err(ErrorBody::invalid_argument(message));
    }
    Ok(())
}

pub(super) fn start_folder(
    supplied: Option<String>,
    caller_folder: Option<String>,
    login_folder: Option<String>,
) -> Result<String, ErrorBody> {
    let folder = match (supplied, caller_folder) {
        (Some(folder), Some(caller)) if !folder.is_empty() && Path::new(&folder).is_relative() => {
            Path::new(&caller)
                .join(folder)
                .to_string_lossy()
                .into_owned()
        }
        (Some(folder), _) => folder,
        (None, caller) => caller.or(login_folder).unwrap_or_default(),
    };
    if !Path::new(&folder).is_absolute() {
        return Err(ErrorBody::invalid_argument(format!(
            "folder must be an absolute path; received {folder}"
        )));
    }
    Ok(folder)
}

/// Takes the launch context out of any caller's environment and returns a Terminal caller's colors.
pub(super) fn shell_launch_colors(
    caller: &Caller,
    env: Option<&mut BTreeMap<String, String>>,
) -> Option<TerminalColors> {
    env.and_then(facade_base::launch::take_terminal_colors)
        .filter(|_| matches!(caller, Caller::Terminal { .. }))
}

/// Takes the private Shell launch choice from the environment before a CLI can inherit it.
pub(super) fn shell_unattended(
    caller: &Caller,
    env: Option<&mut BTreeMap<String, String>>,
) -> bool {
    env.is_some_and(facade_base::launch::take_unattended)
        && matches!(caller, Caller::Terminal { .. })
}

/// The only environment a start or resume forwards to another machine.
pub(crate) fn launch_environment(
    colors: Option<&TerminalColors>,
    unattended: bool,
) -> Option<BTreeMap<String, String>> {
    let mut env = BTreeMap::new();
    if let Some(colors) = colors {
        facade_base::launch::carry_terminal_colors(&mut env, colors);
    }
    facade_base::launch::carry_unattended(&mut env, unattended);
    (!env.is_empty()).then_some(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_folders_default_only_when_omitted() {
        let (caller, login) = if cfg!(windows) {
            (r"C:\caller", r"D:\login")
        } else {
            ("/caller", "/login")
        };
        let from_caller = |folder| start_folder(folder, Some(caller.into()), None);
        let on_remote = |folder| start_folder(folder, None, Some(login.into()));
        assert_eq!(from_caller(None).unwrap(), caller);
        assert_eq!(
            Path::new(&from_caller(Some("inside".into())).unwrap()),
            Path::new(caller).join("inside")
        );
        assert_eq!(on_remote(None).unwrap(), login);
        assert_eq!(on_remote(Some(caller.into())).unwrap(), caller);
        assert!(on_remote(Some("inside".into())).is_err());
        assert!(on_remote(Some(String::new())).is_err());
        assert!(from_caller(Some(String::new())).is_err());
        assert!(start_folder(None, None, None).is_err());
    }
}
