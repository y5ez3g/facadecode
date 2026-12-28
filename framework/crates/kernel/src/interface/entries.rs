//! Reads the `clis` table in `facade.json` (SET-6 to SET-9). Each key names a CLI. An entry can
//! specify `type`, `icon`, `program`, `args`, `env`, `model`, `effort` and `enabled`.
//!
//! An entry for a built-in CLI overrides only the fields it specifies. An added CLI can use a
//! built-in type without inheriting that CLI's entry. With type `custom`, the program starts with
//! the common run environment and any changes in the entry's `env` (START-1).
//!
//! An error affects only the entry that contains it. Diagnostics identify the setting and its
//! location in the file. For a launch, this module resolves the program, arguments, model, effort
//! and environment for the selected entry.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use facade_base::model::error::{ErrorBody, ProgramNotOnPath, Reason};
use facade_base::programs::{on_path, program_of, runnable};
use facade_base::settings::{Json, Member, Node, Settings};
use facade_base::system::{env_var, same_variable};
use facade_base::texts::is_space;
use regex::{Captures, Regex};

use crate::interface::arguments::{check_managed_options, untold_session};
use crate::interface::catalog::{self, Catalog, Cli, Env, PROGRAM_TYPE};

/// Every field an entry may have. Problems with an entry come in this order
/// (SET-7, SET-9, SET-13, SET-14, SET-5, SET-17, SEC-45).
const FIELDS: [&str; 8] = [
    "type", "icon", "program", "args", "env", "model", "effort", "enabled",
];

/// The robot icons an entry can pick by name (SET-7, SEC-45).
pub const ROBOTS: [&str; 16] = [
    "facade-red",
    "facade-orange",
    "facade-amber",
    "facade-lime",
    "facade-green",
    "facade-teal",
    "facade-sky",
    "facade-blue",
    "facade-violet",
    "facade-pink",
    "facade-aurora",
    "facade-sunset",
    "facade-ocean",
    "facade-orchid",
    "facade-pearl",
    "facade-graphite",
];

/// What a bare program shows when its entry picks no icon (SET-7, SEC-45).
const BARE_PROGRAM_ICON: &str = "facade-pearl";

/// `${env:NAME}` inside an `env` value: the variable `NAME` as the start passes it in
/// (SET-10).
static ENV_REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{env:([^}]+)\}").expect("the reference pattern is valid"));

/// Unicode's format characters (category Cf). They take no room on screen, so a name made only of
/// them and spaces looks empty.
const INVISIBLE: [RangeInclusive<char>; 21] = [
    '\u{ad}'..='\u{ad}',
    '\u{600}'..='\u{605}',
    '\u{61c}'..='\u{61c}',
    '\u{6dd}'..='\u{6dd}',
    '\u{70f}'..='\u{70f}',
    '\u{890}'..='\u{891}',
    '\u{8e2}'..='\u{8e2}',
    '\u{180e}'..='\u{180e}',
    '\u{200b}'..='\u{200f}',
    '\u{202a}'..='\u{202e}',
    '\u{2060}'..='\u{2064}',
    '\u{2066}'..='\u{206f}',
    '\u{feff}'..='\u{feff}',
    '\u{fff9}'..='\u{fffb}',
    '\u{110bd}'..='\u{110bd}',
    '\u{110cd}'..='\u{110cd}',
    '\u{13430}'..='\u{1343f}',
    '\u{1bca0}'..='\u{1bca3}',
    '\u{1d173}'..='\u{1d17a}',
    '\u{e0001}'..='\u{e0001}',
    '\u{e0020}'..='\u{e007f}',
];

/// How an entry runs: as a built-in, or as a bare program.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// An entry that uses the selected built-in CLI and its driver.
    BuiltIn(&'static Cli),
    /// A `custom` entry for a program with no CLI rule.
    Program,
}

impl Kind {
    /// The built-in behind it; a bare program has none.
    pub fn cli(&self) -> Option<&'static Cli> {
        match *self {
            Kind::BuiltIn(cli) => Some(cli),
            Kind::Program => None,
        }
    }

    /// What `type` says for it: the built-in's ID, or `custom` for a bare program.
    pub fn id(&self) -> &'static str {
        self.cli().map_or(PROGRAM_TYPE, Cli::name)
    }
}

/// One key of `clis` after reading (SET-7, SET-9, SET-13, SET-14, SET-5, SET-17, SEC-45). Fields
/// hold only valid values; every mistake found is listed in `problems`.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The key, which is also the CLI's ID everywhere a CLI is named (SET-6, SET-8, SET-17).
    pub name: String,
    /// The path problems use for it, `clis.name` or `clis["name · work"]`.
    pub setting: String,
    /// True for the entry keyed by a built-in's own ID.
    pub built_in: bool,
    /// How to run the entry. A missing or unknown `type` or an invalid built-in rule leaves this
    /// field as `None` and adds an error to `problems`.
    pub kind: Option<Kind>,
    /// The icon on its card (SET-7, SEC-45): its own pick, or else its type's. Terminal
    /// commands of Facade Framework show no icon.
    pub icon: String,
    /// The program as written in `program` or legacy `command`. None means the type's program,
    /// looked up on `PATH`.
    pub program: Option<String>,
    program_key: &'static str,
    /// `args`, literally and in order.
    pub args: Vec<String>,
    /// `env` in file order: a value to set, or None to unset.
    pub env: Vec<(String, Option<String>)>,
    /// The default model if neither the launch request nor the CLI arguments specify one.
    pub model: Option<String>,
    /// The default effort if neither the launch request nor the CLI arguments specify one.
    pub effort: Option<String>,
    /// Whether the entry is enabled for starting agents.
    pub enabled: bool,
    /// Every mistake in it, with the setting path and its place in the file.
    pub problems: Vec<String>,
    program_location: Option<String>,
    enabled_location: Option<String>,
    env_locations: BTreeMap<String, String>,
}

/// A launch's replayable CLI arguments and the model and effort they select when known.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LaunchOptions {
    /// The CLI arguments in launch order.
    pub args: Vec<String>,
    /// The selected model, if known.
    pub model: Option<String>,
    /// The selected effort, if known.
    pub effort: Option<String>,
}

/// How to describe an unsupported model or effort choice in a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceWording {
    /// Use the wording for an MCP tool call.
    Mcp,
    /// Use the wording for a command-line request.
    CommandLine,
}

/// Reads all CLI entries, using defaults for built-ins omitted from `settings` (SET-6, SET-8,
/// SET-17). Built-ins with valid rules come first in display order, followed by built-ins with
/// invalid rules. Added entries come last, in file order.
pub fn read(catalog: &'static Catalog, settings: &Settings) -> Vec<Entry> {
    let broken = catalog.broken().iter().map(|error| error.cli.as_str());
    let built_ins: Vec<&str> = (catalog.clis().iter())
        .map(|cli| cli.name())
        .chain(broken)
        .collect();
    let mut entries = Vec::new();
    for name in &built_ins {
        let written = settings.clis.iter().find(|member| member.key == *name);
        entries.push(Entry::read(catalog, settings, name, written));
    }
    for member in &settings.clis {
        if !built_ins.contains(&member.key.as_str()) {
            entries.push(Entry::read(catalog, settings, &member.key, Some(member)));
        }
    }
    entries
}

/// The entry keyed exactly `name`.
pub fn find<'a>(entries: &'a [Entry], name: &str) -> Option<&'a Entry> {
    entries.iter().find(|entry| entry.name == name)
}

/// Selects a configured CLI and checks its settings in the incoming environment.
/// Program discovery happens separately once the working folder and entry environment are ready.
pub fn select<'a>(
    entries: &'a [Entry],
    name: &str,
    folder: &Path,
    env: &Env,
) -> Result<&'a Entry, ErrorBody> {
    if !name.is_empty()
        && let Some(entry) = find(entries, name)
    {
        let problems = entry.problems_with(env);
        if !problems.is_empty() {
            return Err(entry.error(Reason::InvalidSettings, problems.join("; ")));
        }
        if !entry.enabled {
            let problem = format!(
                "{} is disabled by {}.enabled",
                entry.display_name(),
                entry.setting
            );
            return Err(entry.error(
                Reason::Unavailable,
                located(entry.enabled_location.as_deref(), problem),
            ));
        }
        return Ok(entry);
    }
    let listed: Vec<_> = entries
        .iter()
        .filter(|entry| entry.listed(env))
        .map(|entry| entry.name.as_str())
        .collect();
    let listed = if listed.is_empty() {
        "none".into()
    } else {
        listed.join(", ")
    };
    let folder = folder.display();
    let message = if name.is_empty() {
        format!("Choose a CLI by name. Configured CLIs at {folder}: {listed}.")
    } else {
        format!(
            "No CLI {} is configured at {folder}; the CLIs there are {listed}.",
            quoted(name)
        )
    };
    Err(ErrorBody::new(Reason::NotFound, message))
}

/// The path of the key `name` in problems: `clis.<name>` when the name is a plain identifier
/// (letters, digits, `_`, `-`, not starting with a digit or `-`), else `clis["<name>"]`.
pub fn setting_of(name: &str) -> String {
    let identifier = name.char_indices().all(|(at, char)| {
        char.is_ascii_alphabetic()
            || char == '_'
            || (at > 0 && (char.is_ascii_digit() || char == '-'))
    });
    if identifier && !name.is_empty() {
        format!("clis.{name}")
    } else {
        format!("clis[{}]", quoted(name))
    }
}

impl Entry {
    /// The built-in it runs as; none for a bare program.
    pub fn cli(&self) -> Option<&'static Cli> {
        self.kind?.cli()
    }

    /// What lists show: the product name for a built-in's own entry, the key for every other.
    pub fn display_name(&self) -> &str {
        match (self.built_in, self.kind) {
            (true, Some(Kind::BuiltIn(cli))) => cli.display_name(),
            _ => &self.name,
        }
    }

    /// Whether it appears among the CLIs a start can pick, when started with `env` (SET-7, SET-9,
    /// SET-13, SET-14). `enabled: false` hides it, except when it has problems: those are shown,
    /// not hidden.
    pub fn listed(&self, env: &Env) -> bool {
        self.enabled || !self.problems_with(env).is_empty()
    }

    /// Its problems when started with `env` (SET-10, SET-5, SET-9, SET-13, SET-17, SEC-45): the ones
    /// found in reading, and then one for every `${env:NAME}` whose variable `env` does not have. A
    /// missing variable is a problem, never an empty value.
    pub fn problems_with(&self, env: &Env) -> Vec<String> {
        let mut problems = self.problems.clone();
        for (name, value) in &self.env {
            let Some(value) = value else { continue };
            for found in ENV_REFERENCE.captures_iter(value) {
                let variable = &found[1];
                if env_var(env, variable).is_some() {
                    continue;
                }
                let problem = format!(
                    "{}.env.{name} references ${{env:{variable}}}, but {variable} is not set in \
                     the launch environment. Set the environment variable or specify the value \
                     directly",
                    self.setting
                );
                problems.push(located(
                    self.env_locations.get(name).map(String::as_str),
                    problem,
                ));
            }
        }
        problems
    }

    /// Where the program was set, or where to set it when the entry has none.
    pub fn program_setting(&self) -> String {
        format!("{}.{}", self.setting, self.program_key)
    }

    /// Finds the program in `folder` with the entry's effective environment.
    pub fn resolve_program(&self, folder: &Path, env: &Env) -> Result<PathBuf, ErrorBody> {
        self.find_program(folder, env, None)
    }

    /// As [`Self::resolve_program`], where `env`'s PATH came from a login shell without a terminal:
    /// a program not on it says so, and then `login_shell`, what that shell reads.
    pub fn resolve_program_from_login_shell(
        &self,
        folder: &Path,
        env: &Env,
        login_shell: &str,
    ) -> Result<PathBuf, ErrorBody> {
        self.find_program(folder, env, Some(login_shell))
    }

    /// Returns the command to run if the driver needs one to check the version of what `command`
    /// starts. The driver can also read the version from package metadata.
    pub fn launch_version_probe(
        &self,
        command: &[String],
        launch_args: &[String],
    ) -> Result<Option<Vec<String>>, ErrorBody> {
        let Some(cli) = self.cli() else {
            return Ok(None);
        };
        catalog::version_probe(cli, command, launch_args)
            .map_err(|reason| self.error(Reason::Unsupported, reason))
    }

    /// Checks the version probe output against the built-in CLI's requirements.
    pub fn check_launch_version(&self, output: &str) -> Result<(), ErrorBody> {
        let Some(cli) = self.cli() else {
            return Ok(());
        };
        catalog::check_version(cli, output)
            .map_err(|reason| self.error(Reason::Unsupported, reason))
    }

    /// Whether its type accepts a model from Facade Framework (SET-12).
    pub fn takes_model(&self) -> bool {
        self.takes("model")
    }

    /// Whether its type accepts an effort from Facade Framework (SET-12).
    pub fn takes_effort(&self) -> bool {
        self.takes("effort")
    }

    fn takes(&self, choice: &str) -> bool {
        self.cli()
            .is_some_and(|cli| cli.profile().choices().takes(choice))
    }

    /// Explains all the choices this start cannot use, in MCP or command-line wording.
    pub fn choice_refusal(
        &self,
        model: Option<&str>,
        effort: Option<&str>,
        wording: ChoiceWording,
    ) -> Option<String> {
        let cli = self.display_name();
        let (choice, what) = match (
            model.is_some() && !self.takes_model(),
            effort.is_some() && !self.takes_effort(),
        ) {
            (false, false) => return None,
            (true, false) => ("model", "a model"),
            (false, true) => ("effort", "a reasoning effort"),
            (true, true) if wording == ChoiceWording::Mcp => {
                return Some(format!(
                    "Facade Framework cannot set model or effort for {cli}. Omit `model` and \
                     `effort` to use the CLI's defaults."
                ));
            }
            (true, true) => {
                return Some(format!(
                    "Facade Framework cannot set model or effort for {cli}. Omit model and effort \
                     to use the CLI's defaults"
                ));
            }
        };
        Some(if wording == ChoiceWording::Mcp {
            format!(
                "Facade Framework cannot set {cli}'s {choice} for this run. Omit `{choice}` to use \
                 the CLI's default."
            )
        } else {
            format!(
                "For {cli}, Facade Framework cannot set {what}. Omit {choice} to use the CLI's \
                 default"
            )
        })
    }

    /// The arguments that pass its model and effort (SET-12). For each one the start's choice wins,
    /// then the entry's; but when the start's own `words` already pick it, the words carry it and
    /// only the start's choice is added.
    pub fn choices(
        &self,
        model: Option<&str>,
        effort: Option<&str>,
        words: &[String],
    ) -> Vec<String> {
        let Some(cli) = self.cli() else {
            return Vec::new();
        };
        let profile = cli.profile();
        let (model_in_words, effort_in_words) =
            profile.choices().chosen_in(profile.arguments(), words);
        let own_model = self.model.as_deref().filter(|_| !model_in_words);
        let own_effort = self.effort.as_deref().filter(|_| !effort_in_words);
        profile
            .choices()
            .args(model.or(own_model), effort.or(own_effort))
    }

    /// Builds the arguments to save and replay, in the same order used to start the CLI.
    pub fn launch_options(
        &self,
        model: Option<&str>,
        effort: Option<&str>,
        args: &[String],
    ) -> Result<LaunchOptions, ErrorBody> {
        if let Some(message) = self.choice_refusal(model, effort, ChoiceWording::Mcp) {
            return Err(self.error(Reason::Unsupported, message));
        }
        let mut words = self.choices(model, effort, args);
        words.extend_from_slice(&self.args);
        words.extend_from_slice(args);
        let cli = self.cli();
        if let Some(cli) = cli
            && let Some((_, option)) = cli.profile().arguments().exits_at(&words).next()
        {
            let cli = cli.display_name();
            return Err(self.error(
                Reason::InvalidArgument,
                format!(
                    "{cli}'s {option} exits before a managed agent can start. Run {cli} directly \
                     for this output."
                ),
            ));
        }
        if let Some(cli) = cli
            && let Some(option) = untold_session(cli.profile(), &words)
        {
            let resume = cli
                .profile()
                .session
                .resume
                .as_deref()
                .and_then(<[String]>::first);
            let resume = resume.map_or("", String::as_str);
            let cli = cli.display_name();
            return Err(self.error(
                Reason::InvalidArgument,
                format!(
                    "{cli} does not report which session {option} opens, so Facade Framework \
                     could not resume this agent. Use '{resume} <session ID>' to name the session, \
                     or run 'facade resume' to choose a saved session."
                ),
            ));
        }
        let [model, effort] = match cli {
            Some(cli) => {
                check_managed_options(cli, &words).map_err(ErrorBody::invalid_argument)?;
                let profile = cli.profile();
                profile.choices().values_in(profile.arguments(), &words)
            }
            None => [None, None],
        };
        Ok(LaunchOptions {
            args: words,
            model,
            effort,
        })
    }

    /// The environment it runs with (SET-10): `env`, as the start passes it, changed by the entry's
    /// `env` one variable at a time. A value is set with each `${env:NAME}` read from the start's
    /// `env`, once; a None unsets. On Windows a name is the same variable in any letter case, and a
    /// set one takes the place of each spelling.
    pub fn environment(&self, env: &Env) -> Env {
        let mut result = env.clone();
        for (name, value) in &self.env {
            result.retain(|each, _| !same_variable(each, name));
            if let Some(value) = value {
                let lookup =
                    |found: &Captures| env_var(env, &found[1]).unwrap_or_default().to_string();
                let value = ENV_REFERENCE.replace_all(value, lookup).into_owned();
                result.insert(name.clone(), value);
            }
        }
        result
    }

    /// Reads the settings entry named `name` (SET-7, SET-9, SET-13, SET-14). The key decides
    /// whether it edits a built-in or adds a CLI.
    fn read(
        catalog: &'static Catalog,
        settings: &Settings,
        name: &str,
        written: Option<&Member>,
    ) -> Entry {
        let keeps_named_type = written.is_some_and(|member| uses_previous_type(catalog, member));
        let (built_in, broken) = match catalog.get(name) {
            Ok(cli) => (
                cli.filter(|cli| !keeps_named_type || cli.legacy_entry()),
                None,
            ),
            Err(error) => (None, Some(error)),
        };
        let mut reader = Reader {
            catalog,
            settings,
            entry_at: written.map(|member| member.at),
            setting: setting_of(name),
            problems: Vec::new(),
        };
        if built_in.is_none() && broken.is_none() {
            reader.check_name(name, keeps_named_type);
        }
        let mut entry = Entry {
            name: name.to_string(),
            setting: reader.setting.clone(),
            built_in: built_in.is_some() || broken.is_some(),
            kind: built_in.map(Kind::BuiltIn),
            icon: String::new(),
            program: None,
            program_key: "program",
            args: Vec::new(),
            env: Vec::new(),
            model: None,
            effort: None,
            enabled: true,
            problems: Vec::new(),
            program_location: None,
            enabled_location: None,
            env_locations: BTreeMap::new(),
        };
        if let Some(error) = broken {
            reader.problems.push(error.to_string());
        } else if let Some(Member { value, .. }) = written {
            match &value.json {
                Json::Object(fields) => reader.fill(&mut entry, fields, built_in),
                other => reader.say(
                    Some(value.at),
                    format!(
                        "{} must be an object with settings such as type, icon, program, args, \
                         env, model, effort and enabled; received {}",
                        reader.setting,
                        other.shown()
                    ),
                ),
            }
        }
        if entry.icon.is_empty() {
            entry.icon = default_icon(entry.kind);
        }
        entry.problems = reader.problems;
        entry
    }

    fn find_program(
        &self,
        folder: &Path,
        env: &Env,
        login_shell: Option<&str>,
    ) -> Result<PathBuf, ErrorBody> {
        if !folder.is_dir() {
            let message = format!("Folder {} is unavailable", folder.display());
            return Err(ErrorBody::new(Reason::Unavailable, message));
        }
        let path = env_var(env, "PATH");
        let setting = self.program_setting();
        let searched = match login_shell {
            None => format!("the terminal's PATH in {}", folder.display()),
            Some(_) => format!("the login shell's PATH in {}", folder.display()),
        };
        // The program looked for on the PATH, where it is not there.
        let mut missing = None;
        let found = match self.program.as_deref() {
            Some(command)
                if command.contains('/')
                    || command.contains(std::path::MAIN_SEPARATOR)
                    || command == "~" =>
            {
                let file = PathBuf::from(program_of(command, env, &folder.to_string_lossy()));
                if runnable(&file) {
                    Ok(file)
                } else {
                    Err(format!(
                        "{setting} is {}, and {} is not a program that can be run",
                        quoted(command),
                        file.display()
                    ))
                }
            }
            Some(command) => on_path(command, path, folder).ok_or_else(|| {
                missing = Some(command);
                format!(
                    "{setting} is set to {}, which was not found on {searched}",
                    quoted(command)
                )
            }),
            None => {
                let program = self
                    .cli()
                    .map_or("", |cli| cli.profile().program.name.as_str());
                on_path(program, path, folder)
                    .or_else(|| self.own_install(env))
                    .ok_or_else(|| {
                        missing = Some(program);
                        format!(
                            "{program} was not found on {searched}, and {setting} does not specify \
                             its location"
                        )
                    })
            }
        };
        found.map_err(|problem| {
            let mut problem = located(self.program_location.as_deref(), problem);
            if let (Some(_), Some(login_shell)) = (missing, login_shell) {
                problem = format!("{problem}. {login_shell}");
            }
            let mut error = self.error(Reason::NotFound, problem);
            error.data.program_not_on_path = missing.map(|program| ProgramNotOnPath {
                program: program.to_owned(),
                login_shell: login_shell.map(str::to_owned),
            });
            error
        })
    }

    fn own_install(&self, env: &Env) -> Option<PathBuf> {
        let home = facade_base::system::home_folder_in(env)?;
        let paths = &self.cli()?.profile().program.home_paths;
        let mut files = paths.iter().map(|path| home.join(path));
        files.find(|file| runnable(file))
    }

    fn error(&self, reason: Reason, problem: String) -> ErrorBody {
        let mut error = ErrorBody::new(reason, problem);
        error.data.entry = Some(self.name.clone());
        error
    }
}

/// Whether the entry explicitly sets `type` to `custom` or to an earlier built-in CLI's ID
/// ([`Cli::legacy_entry`]). The entry keeps that type even if its key now matches a newer built-in
/// CLI's ID (SET-15).
fn uses_previous_type(catalog: &Catalog, member: &Member) -> bool {
    let Json::Object(fields) = &member.value.json else {
        return false;
    };
    fields
        .iter()
        .find(|field| field.key == "type")
        .is_some_and(|field| {
            let Json::String(kind) = &field.value.json else {
                return false;
            };
            kind == PROGRAM_TYPE
                || catalog
                    .get(kind)
                    .ok()
                    .flatten()
                    .is_some_and(Cli::legacy_entry)
        })
}

/// The icon an entry shows when it picks none: its built-in's, or the bare-program robot.
fn default_icon(kind: Option<Kind>) -> String {
    match kind {
        Some(Kind::BuiltIn(cli)) => cli.name().to_owned(),
        _ => BARE_PROGRAM_ICON.to_string(),
    }
}

/// Reads one entry's fields, collecting the problems in the order they are found.
struct Reader<'a> {
    catalog: &'static Catalog,
    settings: &'a Settings,
    entry_at: Option<usize>,
    setting: String,
    problems: Vec<String>,
}

impl Reader<'_> {
    fn location(&self, at: Option<usize>) -> Option<String> {
        self.settings
            .source_location(at.or(self.entry_at)?)
            .map(|place| place.to_string())
    }

    fn say(&mut self, at: Option<usize>, problem: String) {
        self.problems
            .push(located(self.location(at).as_deref(), problem));
    }

    /// Adds the entry's setting path to a field problem at its key or value.
    fn say_at(&mut self, at: Option<usize>, field_and_problem: String) {
        self.say(at, format!("{}.{field_and_problem}", self.setting));
    }

    /// An added CLI's key shows in every list of CLIs (SET-6, SET-8, SET-17). It must contain
    /// something visible, have no space at either end and no control character, and differ from
    /// every built-in's ID and name, ignoring case: two rows reading the same give no real choice.
    fn check_name(&mut self, name: &str, keeps_named_type: bool) {
        let invisible = |char: char| is_space(char) || INVISIBLE.iter().any(|r| r.contains(&char));
        let problem = if name.chars().all(invisible) {
            "A CLI name must contain at least one visible character".to_string()
        } else if name.starts_with(is_space) || name.ends_with(is_space) {
            "A CLI name cannot start or end with whitespace".to_string()
        } else if name.chars().any(char::is_control) {
            "A CLI name cannot contain control characters".to_string()
        } else {
            let lower = name.to_lowercase();
            let names_of =
                |cli: &Cli| [cli.name().to_lowercase(), cli.display_name().to_lowercase()];
            match self.catalog.clis().iter().find(|cli| {
                (!keeps_named_type || cli.legacy_entry()) && names_of(cli).contains(&lower)
            }) {
                Some(cli) => format!(
                    "This name is reserved for {}. Choose a different CLI name",
                    cli.display_name()
                ),
                None => return,
            }
        };
        self.say(None, format!("{}: {problem}", self.setting));
    }

    /// Reads every field of an entry written as an object, into `entry`.
    fn fill(&mut self, entry: &mut Entry, fields: &[Member], built_in: Option<&'static Cli>) {
        for unknown in fields
            .iter()
            .filter(|field| field.key != "command" && !FIELDS.contains(&field.key.as_str()))
        {
            let known = FIELDS.join(", ");
            self.say_at(
                Some(unknown.at),
                format!(
                    "{} is not a supported CLI setting. Supported settings: {known}",
                    unknown.key
                ),
            );
        }
        let field = |key: &str| fields.iter().find(|field| field.key == key);
        let get = |key: &str| field(key).map(|member| &member.value);
        entry.kind = match built_in {
            Some(cli) => {
                self.keep_type(cli, get("type"));
                Some(Kind::BuiltIn(cli))
            }
            None => self.added_type(get("type")),
        };
        match (get("program"), get("command")) {
            (Some(_), Some(_)) => self.say_at(
                field("program").map(|member| member.at),
                "program and command are both set. Remove command and keep program.".into(),
            ),
            (Some(value), None) => entry.program = self.text("program", Some(value)),
            (None, Some(value)) => {
                entry.program_key = "command";
                entry.program = self.text("command", Some(value));
            }
            (None, None) if matches!(entry.kind, Some(Kind::Program)) => {
                self.say_at(
                    None,
                    "program is missing. Set it to the executable to run".into(),
                );
            }
            (None, None) => {}
        }
        entry.program_location = self.location(get(entry.program_key).map(|node| node.at));
        entry.args = self.args(get("args"), entry.kind);
        entry.env = self.env(get("env"));
        if let Some(Node {
            json: Json::Object(variables),
            ..
        }) = get("env")
        {
            entry.env_locations = variables
                .iter()
                .filter_map(|member| {
                    let Json::String(value) = &member.value.json else {
                        return None;
                    };
                    if !ENV_REFERENCE.is_match(value) {
                        return None;
                    }
                    Some((member.key.clone(), self.location(Some(member.value.at))?))
                })
                .collect();
        }
        entry.model = self.choice("model", get("model"), entry.kind);
        entry.effort = self.choice("effort", get("effort"), entry.kind);
        match get("enabled") {
            Some(Node {
                json: Json::Bool(on),
                at,
            }) => {
                entry.enabled = *on;
                if !on {
                    entry.enabled_location = self.location(Some(*at));
                }
            }
            Some(other) => {
                self.say_at(
                    Some(other.at),
                    format!(
                        "enabled must be true or false; received {}",
                        other.json.shown_choice()
                    ),
                );
            }
            None => {}
        }
        if let Some(icon) = self.icon(get("icon")) {
            entry.icon = icon;
        }
    }

    /// A built-in's `type`, if written, may only repeat the built-in's ID.
    fn keep_type(&mut self, cli: &Cli, written: Option<&Node>) {
        let Some(written) = written else { return };
        if matches!(&written.json, Json::String(id) if id == cli.name()) {
            return;
        }
        let id = cli.name();
        self.say_at(
            Some(written.at),
            format!(
                "type cannot change the built-in {id} entry for {}. Set it to \"{id}\" or remove \
                 the type setting",
                cli.display_name()
            ),
        );
    }

    /// An added CLI's `type`: `custom` or a built-in's ID. A wrong one is reported with the
    /// allowed types, never with what was written (SET-5, SET-9, SET-13, SET-17, SEC-45).
    fn added_type(&mut self, written: Option<&Node>) -> Option<Kind> {
        let shipping: Vec<_> = self.catalog.shipping().collect();
        let allowed = shipping.join(", ") + ", " + PROGRAM_TYPE;
        let Some(written) = written else {
            self.say_at(
                None,
                format!("type is missing. Set it to one of: {allowed}"),
            );
            return None;
        };
        if let Json::String(id) = &written.json {
            if id == PROGRAM_TYPE {
                return Some(Kind::Program);
            }
            match self.catalog.get(id) {
                Ok(Some(cli)) => return Some(Kind::BuiltIn(cli)),
                Ok(None) => {}
                Err(error) => {
                    self.say(Some(written.at), error.to_string());
                    return None;
                }
            }
        }
        self.say_at(
            Some(written.at),
            format!(
                "type must be one of {allowed}; received {}",
                written.json.shown_choice()
            ),
        );
        None
    }

    /// A string field: present, not just spaces, and free of NUL.
    fn text(&mut self, key: &str, written: Option<&Node>) -> Option<String> {
        let written = written?;
        let problem = match &written.json {
            Json::String(text) if text.chars().all(is_space) => {
                format!("{key} is empty. Set a value or remove the setting")
            }
            Json::String(text) if text.contains('\0') => {
                format!("{key} contains a NUL character, which is not allowed")
            }
            Json::String(text) => return Some(text.clone()),
            other => format!("{key} must be a string; received {}", other.shown()),
        };
        self.say_at(Some(written.at), problem);
        None
    }

    /// `args`: an array of strings without NUL. One bad item discards them all.
    fn args(&mut self, written: Option<&Node>, kind: Option<Kind>) -> Vec<String> {
        let Some(written) = written else {
            return Vec::new();
        };
        let Json::Array(items) = &written.json else {
            self.say_at(
                Some(written.at),
                format!(
                    "args must be an array of strings; received {}",
                    written.json.shown()
                ),
            );
            return Vec::new();
        };
        let found_before = self.problems.len();
        let mut args = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            match &item.json {
                Json::String(arg) if !arg.contains('\0') => args.push(arg.clone()),
                Json::String(_) => self.say_at(
                    Some(item.at),
                    format!(
                        "args[{index}] contains a NUL character, which is not allowed in arguments"
                    ),
                ),
                other => {
                    self.say_at(
                        Some(item.at),
                        format!("args[{index}] must be a string; received {}", other.shown()),
                    );
                }
            }
        }
        if self.problems.len() != found_before {
            return Vec::new();
        }
        if let Some(Kind::BuiltIn(cli)) = kind {
            let arguments = cli.profile().arguments();
            let path = format!("{}.args", self.setting);
            for (index, problem) in arguments.problems_at(&args, &path) {
                self.say(Some(items[index].at), problem);
            }
            for (index, option) in arguments.exits_at(&args) {
                self.say(
                    Some(items[index].at),
                    format!(
                        "{path}[{index}] uses {option}, which exits before a managed session can \
                         start"
                    ),
                );
            }
        }
        args
    }

    /// `env`: variable names mapped to a string or null. One bad variable discards them all.
    fn env(&mut self, written: Option<&Node>) -> Vec<(String, Option<String>)> {
        let Some(written) = written else {
            return Vec::new();
        };
        let Json::Object(variables) = &written.json else {
            self.say_at(
                Some(written.at),
                format!(
                    "env must be an object mapping variable names to strings or null; received {}",
                    written.json.shown()
                ),
            );
            return Vec::new();
        };
        let found_before = self.problems.len();
        let mut env = Vec::with_capacity(variables.len());
        for variable in variables {
            let name = &variable.key;
            if name.is_empty() || name.contains(['=', '\0']) {
                let shown = shown_name(name);
                self.say_at(
                    Some(variable.at),
                    format!("env contains an invalid variable name: {shown}"),
                );
                continue;
            }
            match &variable.value.json {
                Json::Null => env.push((name.clone(), None)),
                Json::String(value) if !value.contains('\0') => {
                    env.push((name.clone(), Some(value.clone())));
                }
                Json::String(_) => self.say_at(
                    Some(variable.value.at),
                    format!(
                        "env.{name} contains a NUL character, which is not allowed in environment \
                         variables"
                    ),
                ),
                other => self.say_at(
                    Some(variable.value.at),
                    format!(
                        "env.{name} must be a string or null; received {}",
                        other.shown()
                    ),
                ),
            }
        }
        if self.problems.len() == found_before {
            env
        } else {
            Vec::new()
        }
    }

    /// `model` or `effort`, kept only when the entry's type accepts it from Facade Framework.
    fn choice(&mut self, key: &str, written: Option<&Node>, kind: Option<Kind>) -> Option<String> {
        let written = written?;
        let value = self.text(key, Some(written))?;
        let refusal = match kind {
            Some(Kind::Program) => format!(
                "{key} is not supported for a custom program. Pass the program's options in args"
            ),
            Some(Kind::BuiltIn(cli)) if !cli.profile().choices().takes(key) => format!(
                "{key} cannot be set through Facade Framework for {}. Set it in the CLI's own \
                 configuration",
                cli.display_name()
            ),
            _ => return Some(value),
        };
        self.say_at(Some(written.at), refusal);
        None
    }

    /// `icon`: a built-in's ID or a robot's name. A wrong one is reported with the allowed
    /// icons, never with what was written (SET-7, SEC-45, SET-5, SET-9, SET-13, SET-17).
    fn icon(&mut self, written: Option<&Node>) -> Option<String> {
        let written = written?;
        let allowed: Vec<&str> = self.catalog.shipping().chain(ROBOTS).collect();
        if let Json::String(icon) = &written.json
            && allowed.contains(&icon.as_str())
        {
            return Some(icon.clone());
        }
        let allowed = allowed.join(", ");
        self.say_at(
            Some(written.at),
            format!(
                "icon must be one of {allowed}; received {}",
                written.json.shown_choice()
            ),
        );
        None
    }
}

fn located(location: Option<&str>, problem: String) -> String {
    match location {
        Some(place) => format!("{place}: {problem}"),
        None => problem,
    }
}

/// A variable name for a problem, quoted and cut after the first `=` in case a value follows it.
fn shown_name(name: &str) -> String {
    let cut = name
        .split_once('=')
        .map(|(before, _)| format!("{before}=…"));
    quoted(cut.as_deref().unwrap_or(name))
}

/// `text` as a JSON string literal, the way problems quote names.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a string is JSON")
}
